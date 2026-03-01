use std::{
    collections::{HashMap, VecDeque},
    env,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration as StdDuration,
};

use anyhow::{Context, Result};
use axum::{
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Multipart, Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use image::{imageops::FilterType, DynamicImage, GenericImageView, ImageDecoder, ImageReader, Limits};
use jxl_oxide::integration::JxlDecoder;
use ort::{inputs, session::Session, value::TensorRef};
use serde::Serialize;
use tokio::{io::AsyncWriteExt, net::TcpListener, process::Command, time::sleep};
use tower_http::{limit::RequestBodyLimitLayer, services::ServeDir, trace::TraceLayer};
use tracing::{error, info};
use uuid::Uuid;

const MAX_UPLOAD_BYTES: usize = 12 * 1024 * 1024;
const MAX_REQUEST_BYTES: usize = 13 * 1024 * 1024;
const MAX_QUEUE: usize = 256;
const PREUPLOAD_WINDOW: usize = 10;
const PREUPLOAD_MAX_BYTES: usize = 120 * 1024 * 1024;

const RESULT_TTL_SECONDS: i64 = 5 * 60;
const RESULT_MAX_ITEMS: usize = 50;
const RESULT_MAX_BYTES: usize = 300 * 1024 * 1024;
const RESULT_MAX_ITEM_BYTES: usize = 20 * 1024 * 1024;

const MAX_PIXELS: u64 = 33_177_600; // 8K UHD
const MAX_IMAGE_WIDTH: u32 = 8192;
const MAX_IMAGE_HEIGHT: u32 = 8192;
const MAX_DECODE_ALLOC_BYTES: u64 = 256 * 1024 * 1024;
const TICKET_TTL_MINUTES: i64 = 20;
const UPLOAD_TIMEOUT_SECS: u64 = 32;
const INFER_TIMEOUT_SECS: u64 = 15;
const RATE_WINDOW_SECS: i64 = 60;
const RATE_MAX_TICKETS_PER_WINDOW: u32 = 40;
const RATE_MAX_UPLOADS_PER_WINDOW: u32 = 40;

#[derive(Clone)]
struct AppState {
    queue: Arc<Mutex<QueueState>>,
    results: Arc<Mutex<ResultState>>,
    rate: Arc<Mutex<RateState>>,
    trust_proxy_headers: bool,
    worker: WorkerConfig,
}

#[derive(Clone)]
struct WorkerConfig {
    exec_path: PathBuf,
    model_path: String,
    model_width: usize,
    model_height: usize,
    intra_threads: usize,
    inter_threads: usize,
}

#[derive(Default)]
struct QueueState {
    order: VecDeque<Uuid>,
    tickets: HashMap<Uuid, Ticket>,
    processing_ticket: Option<Uuid>,
    uploaded_bytes: usize,
}

#[derive(Clone)]
struct Ticket {
    expires_at: DateTime<Utc>,
    upload_token: String,
    state: TicketState,
    upload: Option<Vec<u8>>,
    result_id: Option<Uuid>,
    result_expires_at: Option<DateTime<Utc>>,
    last_error: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TicketState {
    Queued,
    Uploaded,
    Processing,
    Done,
    Failed,
}

#[derive(Default)]
struct ResultState {
    order: VecDeque<Uuid>,
    items: HashMap<Uuid, ResultItem>,
    total_bytes: usize,
}

struct ResultItem {
    png: Vec<u8>,
    expires_at: DateTime<Utc>,
}

#[derive(Default)]
struct RateState {
    entries: HashMap<IpAddr, RateEntry>,
}

struct RateEntry {
    window_start: DateTime<Utc>,
    tickets: u32,
    uploads: u32,
}

enum RateKind {
    Ticket,
    Upload,
}

#[derive(Serialize)]
struct TicketResponse {
    ticket_id: Uuid,
    upload_token: Option<String>,
    status: &'static str,
    position: usize,
    can_upload: bool,
    expires_at: DateTime<Utc>,
    result_id: Option<Uuid>,
    result_expires_at: Option<DateTime<Utc>>,
    message: Option<&'static str>,
}

#[derive(Serialize)]
struct UploadResponse {
    ticket_id: Uuid,
    status: &'static str,
    message: &'static str,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: &'static str,
    message: &'static str,
}

struct Engine {
    session: Mutex<Session>,
    model_width: usize,
    model_height: usize,
}

impl Engine {
    fn new(
        model_path: &str,
        model_width: usize,
        model_height: usize,
        intra_threads: usize,
        inter_threads: usize,
    ) -> Result<Self> {
        let mut builder =
            Session::builder()?.with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)?;
        if intra_threads > 0 {
            builder = builder.with_intra_threads(intra_threads)?;
        }
        if inter_threads > 0 {
            builder = builder.with_inter_threads(inter_threads)?;
        }

        let session = builder
            .commit_from_file(model_path)
            .with_context(|| format!("failed to load ONNX model from {model_path}"))?;

        Ok(Self {
            session: Mutex::new(session),
            model_width,
            model_height,
        })
    }

    fn run(&self, image_bytes: &[u8]) -> Result<Vec<u8>> {
        let decoded = decode_dynamic_image(image_bytes).context("invalid image")?;
        let (ow, oh) = decoded.dimensions();
        if (ow as u64) * (oh as u64) > MAX_PIXELS {
            anyhow::bail!("image exceeds max 8K pixel budget")
        }

        let rgb = decoded.to_rgb8();
        let resized = DynamicImage::ImageRgb8(rgb)
            .resize_exact(
                self.model_width as u32,
                self.model_height as u32,
                FilterType::Triangle,
            )
            .to_rgb8();

        let mut input = vec![0_f32; 3 * self.model_height * self.model_width];
        for y in 0..self.model_height {
            for x in 0..self.model_width {
                let px = resized.get_pixel(x as u32, y as u32).0;
                let hw = self.model_height * self.model_width;
                let idx = y * self.model_width + x;
                input[idx] = px[0] as f32 / 255.0;
                input[hw + idx] = px[1] as f32 / 255.0;
                input[(2 * hw) + idx] = px[2] as f32 / 255.0;
            }
        }

        let mut session = self
            .session
            .lock()
            .map_err(|_| anyhow::anyhow!("session lock poisoned"))?;
        let outputs = session.run(inputs! {
            "input_image" => TensorRef::from_array_view(([1usize, 3, self.model_height, self.model_width], &*input))?
        })?;

        let (_shape, output) = outputs
            .get("output_image")
            .context("missing output_image")?
            .try_extract_tensor::<f32>()?;

        let mut mask = output.to_vec();
        let mut min = f32::MAX;
        let mut max = f32::MIN;
        for v in &mask {
            min = min.min(*v);
            max = max.max(*v);
        }
        let logits = min < 0.0 || max > 1.0;
        for v in &mut mask {
            let mut p = *v;
            if logits {
                p = 1.0 / (1.0 + (-p).exp());
            }
            *v = p.clamp(0.0, 1.0);
        }

        let mut alpha = image::GrayImage::new(self.model_width as u32, self.model_height as u32);
        for y in 0..self.model_height {
            for x in 0..self.model_width {
                let idx = y * self.model_width + x;
                let v = mask[idx];
                alpha.put_pixel(x as u32, y as u32, image::Luma([(v * 255.0) as u8]));
            }
        }

        let alpha_resized = DynamicImage::ImageLuma8(alpha)
            .resize_exact(ow, oh, FilterType::Triangle)
            .to_luma8();

        let mut rgba = decoded.to_rgba8();
        for y in 0..oh {
            for x in 0..ow {
                let a = alpha_resized.get_pixel(x, y).0[0];
                let px = rgba.get_pixel_mut(x, y);
                px.0[3] = a;
                // Preserve visual output, but drop hidden RGB under full transparency.
                // This dramatically reduces PNG size for photo-like inputs.
                if a == 0 {
                    px.0[0] = 0;
                    px.0[1] = 0;
                    px.0[2] = 0;
                }
            }
        }

        let mut out = Vec::new();
        DynamicImage::ImageRgba8(rgba)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .context("failed to encode PNG")?;

        Ok(out)
    }
}

fn decode_dynamic_image(image_bytes: &[u8]) -> Result<DynamicImage> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_WIDTH);
    limits.max_image_height = Some(MAX_IMAGE_HEIGHT);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);

    let mut reader = ImageReader::new(std::io::Cursor::new(image_bytes))
        .with_guessed_format()
        .context("unable to guess image format")?;
    reader.limits(limits.clone());

    match reader.decode() {
        Ok(img) => Ok(img),
        Err(_) => {
            let mut decoder = JxlDecoder::new(std::io::Cursor::new(image_bytes))?;
            decoder.set_limits(limits)?;
            let (w, h) = decoder.dimensions();
            if (w as u64) * (h as u64) > MAX_PIXELS {
                anyhow::bail!("image exceeds max 8K pixel budget")
            }
            DynamicImage::from_decoder(decoder).context("jpeg xl decode failed")
        }
    }
}

fn worker_once_main() -> Result<()> {
    let model_path = env::var("MODEL_PATH")
        .unwrap_or_else(|_| "BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx".to_string());
    let model_width: usize = env::var("MODEL_WIDTH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024);
    let model_height: usize = env::var("MODEL_HEIGHT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024);
    let intra_threads: usize = env::var("ORT_INTRA_OP_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let inter_threads: usize = env::var("ORT_INTER_OP_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);

    let mut input = Vec::new();
    std::io::Read::read_to_end(&mut std::io::stdin(), &mut input)?;
    if input.is_empty() {
        eprintln!("INVALID_IMAGE");
        std::process::exit(2);
    }

    let engine = match Engine::new(
        &model_path,
        model_width,
        model_height,
        intra_threads,
        inter_threads,
    ) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("WORKER_ERROR: {err}");
            std::process::exit(3);
        }
    };

    match engine.run(&input) {
        Ok(png) => {
            std::io::Write::write_all(&mut std::io::stdout(), &png)?;
            Ok(())
        }
        Err(err) => {
            let msg = format!("{err:#}");
            if msg.contains("invalid image")
                || msg.contains("jpeg xl decode failed")
                || msg.contains("unable to guess image format")
                || msg.contains("image exceeds max 8K pixel budget")
            {
                eprintln!("INVALID_IMAGE");
                std::process::exit(2);
            }
            eprintln!("WORKER_ERROR: {msg}");
            std::process::exit(3);
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    if env::args().any(|arg| arg == "--worker-once") {
        return worker_once_main();
    }

    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let bind = env::var("BIND").unwrap_or_else(|_| "0.0.0.0:8788".to_string());
    let model_path = env::var("MODEL_PATH")
        .unwrap_or_else(|_| "BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx".to_string());
    let model_width: usize = env::var("MODEL_WIDTH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024);
    let model_height: usize = env::var("MODEL_HEIGHT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024);
    let intra_threads: usize = env::var("ORT_INTRA_OP_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let inter_threads: usize = env::var("ORT_INTER_OP_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);

    let frontend_dir = env::var("FRONTEND_DIR").unwrap_or_else(|_| "frontend".to_string());
    let assets_dir = env::var("ASSETS_DIR").unwrap_or_else(|_| "static/assets".to_string());
    let trust_proxy_headers = env::var("TRUST_PROXY_HEADERS")
        .ok()
        .map(|v| matches!(v.as_str(), "1" | "true" | "TRUE" | "yes" | "YES"))
        .unwrap_or(false);

    let state = AppState {
        queue: Arc::new(Mutex::new(QueueState::default())),
        results: Arc::new(Mutex::new(ResultState::default())),
        rate: Arc::new(Mutex::new(RateState::default())),
        trust_proxy_headers,
        worker: WorkerConfig {
            exec_path: env::current_exe().context("failed to detect current executable path")?,
            model_path: model_path.clone(),
            model_width,
            model_height,
            intra_threads,
            inter_threads,
        },
    };

    tokio::spawn(worker_loop(state.clone()));

    let assets_path = PathBuf::from(assets_dir);
    let frontend_path = PathBuf::from(frontend_dir);

    let app = Router::new()
        .route("/v1/ticket", post(create_ticket))
        .route("/v1/ticket/{id}", get(get_ticket))
        .route("/v1/upload/{id}", post(upload_image))
        .route("/v1/result/{id}", get(download_result))
        .nest_service("/assets", ServeDir::new(assets_path))
        .fallback_service(ServeDir::new(frontend_path))
        .layer(RequestBodyLimitLayer::new(MAX_REQUEST_BYTES))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES))
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let addr: SocketAddr = bind.parse().context("invalid BIND address")?;
    info!(%addr, "bgless api listening");
    let listener = TcpListener::bind(addr).await?;
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}

async fn worker_loop(state: AppState) {
    loop {
        let maybe_job = if let Ok(mut q) = state.queue.lock() {
            cleanup_expired_tickets(&mut q);

            if q.processing_ticket.is_some() {
                None
            } else {
                let next = q.order.iter().copied().find(|id| {
                    q.tickets
                        .get(id)
                        .map(|t| t.state == TicketState::Uploaded && t.upload.is_some())
                        .unwrap_or(false)
                });

                if let Some(id) = next {
                    if let Some(ticket) = q.tickets.get_mut(&id) {
                        if let Some(payload) = ticket.upload.take() {
                            ticket.state = TicketState::Processing;
                            ticket.last_error = None;
                            q.uploaded_bytes = q.uploaded_bytes.saturating_sub(payload.len());
                            q.processing_ticket = Some(id);
                            Some((id, payload))
                        } else {
                            ticket.state = TicketState::Queued;
                            None
                        }
                    } else {
                        q.order.retain(|v| *v != id);
                        None
                    }
                } else {
                    None
                }
            }
        } else {
            error!("queue lock poisoned");
            None
        };

        let (ticket_id, image_bytes) = match maybe_job {
            Some(v) => v,
            None => {
                sleep(StdDuration::from_millis(120)).await;
                continue;
            }
        };

        match run_inference_subprocess(&state.worker, image_bytes).await {
            Ok(png) => {
                let stored = store_result(&state, png);
                let mut q = match state.queue.lock() {
                    Ok(v) => v,
                    Err(_) => {
                        error!("queue lock poisoned after inference");
                        continue;
                    }
                };
                q.processing_ticket = None;
                q.order.retain(|v| *v != ticket_id);

                if let Some(t) = q.tickets.get_mut(&ticket_id) {
                    t.expires_at = Utc::now() + ChronoDuration::seconds(RESULT_TTL_SECONDS);
                    match stored {
                        Ok((rid, rex)) => {
                            t.state = TicketState::Done;
                            t.result_id = Some(rid);
                            t.result_expires_at = Some(rex);
                            t.last_error = None;
                        }
                        Err(msg) => {
                            t.state = TicketState::Failed;
                            t.result_id = None;
                            t.result_expires_at = None;
                            t.last_error = Some(msg);
                        }
                    }
                }
            }
            Err(msg) => {
                mark_ticket_failed(&state, ticket_id, msg);
            }
        }
    }
}

async fn run_inference_subprocess(
    worker: &WorkerConfig,
    image_bytes: Vec<u8>,
) -> std::result::Result<Vec<u8>, &'static str> {
    let mut cmd = Command::new(&worker.exec_path);
    cmd.arg("--worker-once")
        .kill_on_drop(true)
        .env("MODEL_PATH", &worker.model_path)
        .env("MODEL_WIDTH", worker.model_width.to_string())
        .env("MODEL_HEIGHT", worker.model_height.to_string())
        .env("ORT_INTRA_OP_THREADS", worker.intra_threads.to_string())
        .env("ORT_INTER_OP_THREADS", worker.inter_threads.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(v) => v,
        Err(err) => {
            error!(error = %err, "failed to spawn worker subprocess");
            return Err("internal worker failure");
        }
    };

    let mut stdin = match child.stdin.take() {
        Some(v) => v,
        None => return Err("internal worker failure"),
    };
    if stdin.write_all(&image_bytes).await.is_err() {
        return Err("internal worker failure");
    }
    drop(stdin);

    let output_fut = child.wait_with_output();
    let output = match tokio::time::timeout(StdDuration::from_secs(INFER_TIMEOUT_SECS), output_fut).await {
        Ok(Ok(v)) => v,
        Ok(Err(err)) => {
            error!(error = %err, "worker subprocess wait failed");
            return Err("internal worker failure");
        }
        Err(_) => {
            // kill_on_drop(true) ensures child process is terminated on timeout.
            return Err("processing timeout");
        }
    };

    if output.status.success() {
        return Ok(output.stdout);
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("INVALID_IMAGE") {
        return Err("unsupported or invalid image");
    }

    error!("worker subprocess failed: {}", stderr.trim());
    Err("internal worker failure")
}

async fn create_ticket(
    State(state): State<AppState>,
    headers: HeaderMap,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
) -> Response {
    let ip = client_ip(&headers, remote.ip(), state.trust_proxy_headers);
    if let Some(resp) = enforce_rate_limit(&state, ip, RateKind::Ticket) {
        return resp;
    }

    let mut q = match state.queue.lock() {
        Ok(v) => v,
        Err(_) => return internal_error(),
    };
    cleanup_expired_tickets(&mut q);

    if q.order.len() >= MAX_QUEUE {
        return queue_full();
    }

    let id = Uuid::new_v4();
    let expires_at = Utc::now() + ChronoDuration::minutes(TICKET_TTL_MINUTES);
    let upload_token = Uuid::new_v4().to_string();
    q.order.push_back(id);
    q.tickets.insert(
        id,
        Ticket {
            expires_at,
            upload_token,
            state: TicketState::Queued,
            upload: None,
            result_id: None,
            result_expires_at: None,
            last_error: None,
        },
    );

    match q.tickets.get(&id) {
        Some(ticket) => (StatusCode::OK, Json(ticket_response(&q, id, ticket))).into_response(),
        None => internal_error(),
    }
}

async fn get_ticket(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let mut q = match state.queue.lock() {
        Ok(v) => v,
        Err(_) => return internal_error(),
    };
    cleanup_expired_tickets(&mut q);

    let ticket = match q.tickets.get(&id) {
        Some(v) => v,
        None => {
            return (
                StatusCode::GONE,
                Json(ErrorResponse {
                    error: "expired",
                    message: "ticket expired or not found",
                }),
            )
                .into_response();
        }
    };

    if !ticket_token_valid(ticket, &headers) {
        return unauthorized_token();
    }

    (StatusCode::OK, Json(ticket_response(&q, id, ticket))).into_response()
}

async fn upload_image(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    {
        let mut q = match state.queue.lock() {
            Ok(v) => v,
            Err(_) => return internal_error(),
        };
        cleanup_expired_tickets(&mut q);

        let ticket = match q.tickets.get(&id) {
            Some(v) => v,
            None => {
                return (
                    StatusCode::GONE,
                    Json(ErrorResponse {
                        error: "expired",
                        message: "ticket expired or not found",
                    }),
                )
                    .into_response();
            }
        };

        if !ticket_token_valid(ticket, &headers) {
            return unauthorized_token();
        }

        if ticket.state != TicketState::Queued {
            return (
                StatusCode::CONFLICT,
                Json(ErrorResponse {
                    error: "bad_state",
                    message: "ticket is not waiting for upload",
                }),
            )
                .into_response();
        }

        if !ticket_can_upload(&q, id) {
            return (
                StatusCode::CONFLICT,
                Json(ErrorResponse {
                    error: "not_ready",
                    message: "wait until your ticket enters upload window",
                }),
            )
                .into_response();
        }
    }

    let ip = client_ip(&headers, remote.ip(), state.trust_proxy_headers);
    if let Some(resp) = enforce_rate_limit(&state, ip, RateKind::Upload) {
        return resp;
    }

    if let Some(len) = content_length(&headers) {
        if len > MAX_REQUEST_BYTES {
            drop_ticket(&state, id);
            return payload_too_large("max upload is 12MB");
        }
    }

    let read_result = tokio::time::timeout(
        StdDuration::from_secs(UPLOAD_TIMEOUT_SECS),
        read_single_image(&mut multipart),
    )
    .await;

    let image_bytes = match read_result {
        Ok(Ok(v)) => v,
        Ok(Err(resp)) => {
            drop_ticket(&state, id);
            return resp;
        }
        Err(_) => {
            drop_ticket(&state, id);
            return (
                StatusCode::REQUEST_TIMEOUT,
                Json(ErrorResponse {
                    error: "upload_timeout",
                    message: "upload timed out",
                }),
            )
                .into_response();
        }
    };

    let mut q = match state.queue.lock() {
        Ok(v) => v,
        Err(_) => return internal_error(),
    };
    cleanup_expired_tickets(&mut q);

    let current_state = q.tickets.get(&id).map(|t| t.state);
    if current_state.is_none() {
        return (
            StatusCode::GONE,
            Json(ErrorResponse {
                error: "expired",
                message: "ticket expired or not found",
            }),
        )
            .into_response();
    }

    if q.uploaded_bytes + image_bytes.len() > PREUPLOAD_MAX_BYTES {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse {
                error: "upload_buffer_full",
                message: "server busy, upload buffer full",
            }),
        )
            .into_response();
    }

    if let Some(ticket) = q.tickets.get_mut(&id) {
        if ticket.state != TicketState::Queued {
            return (
                StatusCode::CONFLICT,
                Json(ErrorResponse {
                    error: "bad_state",
                    message: "ticket is not waiting for upload",
                }),
            )
                .into_response();
        }

        ticket.upload = Some(image_bytes);
        ticket.state = TicketState::Uploaded;
        ticket.last_error = None;
        ticket.expires_at = Utc::now() + ChronoDuration::minutes(TICKET_TTL_MINUTES);
    }

    q.uploaded_bytes += q
        .tickets
        .get(&id)
        .and_then(|t| t.upload.as_ref().map(std::vec::Vec::len))
        .unwrap_or(0);

    (
        StatusCode::ACCEPTED,
        Json(UploadResponse {
            ticket_id: id,
            status: "uploaded",
            message: "upload accepted",
        }),
    )
        .into_response()
}

async fn download_result(Path(id): Path<Uuid>, State(state): State<AppState>) -> Response {
    let mut rs = match state.results.lock() {
        Ok(v) => v,
        Err(_) => return internal_error(),
    };
    cleanup_expired_results(&mut rs);

    let item = match rs.items.remove(&id) {
        Some(v) => v,
        None => {
            return (
                StatusCode::GONE,
                Json(ErrorResponse {
                    error: "expired",
                    message: "result expired or already downloaded",
                }),
            )
                .into_response();
        }
    };

    rs.order.retain(|v| *v != id);
    rs.total_bytes = rs.total_bytes.saturating_sub(item.png.len());

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline; filename=\"bgless.png\""),
    );
    (StatusCode::OK, headers, Body::from(item.png)).into_response()
}

async fn read_single_image(multipart: &mut Multipart) -> std::result::Result<Vec<u8>, Response> {
    let mut file_data = Vec::new();
    let mut got_file = false;

    while let Ok(Some(mut field)) = multipart.next_field().await {
        let name = field.name().unwrap_or_default().to_string();
        if name != "file" && name != "files" {
            continue;
        }

        if got_file {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(ErrorResponse {
                    error: "too_many_files",
                    message: "upload exactly one file",
                }),
            )
                .into_response());
        }

        got_file = true;
        while let Ok(Some(chunk)) = field.chunk().await {
            file_data.extend_from_slice(&chunk);
            if file_data.len() > MAX_UPLOAD_BYTES {
                return Err(payload_too_large("max upload is 12MB"));
            }
        }
    }

    if !got_file || file_data.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "missing_file",
                message: "field 'file' is required",
            }),
        )
            .into_response());
    }

    Ok(file_data)
}

fn content_length(headers: &HeaderMap) -> Option<usize> {
    headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
}

fn cleanup_expired_tickets(q: &mut QueueState) {
    let now = Utc::now();
    let expired_ids: Vec<Uuid> = q
        .tickets
        .iter()
        .filter_map(|(id, ticket)| (ticket.expires_at <= now).then_some(*id))
        .collect();

    for id in expired_ids {
        if let Some(mut ticket) = q.tickets.remove(&id) {
            if let Some(upload) = ticket.upload.take() {
                q.uploaded_bytes = q.uploaded_bytes.saturating_sub(upload.len());
            }
        }
        q.order.retain(|v| *v != id);
        if q.processing_ticket == Some(id) {
            q.processing_ticket = None;
        }
    }
}

fn cleanup_expired_results(rs: &mut ResultState) {
    let now = Utc::now();
    let stale_ids: Vec<Uuid> = rs
        .items
        .iter()
        .filter_map(|(id, item)| (item.expires_at <= now).then_some(*id))
        .collect();

    for id in stale_ids {
        if let Some(item) = rs.items.remove(&id) {
            rs.total_bytes = rs.total_bytes.saturating_sub(item.png.len());
        }
        rs.order.retain(|v| *v != id);
    }
}

fn store_result(state: &AppState, png: Vec<u8>) -> std::result::Result<(Uuid, DateTime<Utc>), &'static str> {
    if png.len() > RESULT_MAX_ITEM_BYTES {
        return Err("result too large");
    }

    let mut rs = state
        .results
        .lock()
        .map_err(|_| "result store unavailable")?;
    cleanup_expired_results(&mut rs);

    while rs.items.len() >= RESULT_MAX_ITEMS || rs.total_bytes + png.len() > RESULT_MAX_BYTES {
        let oldest = match rs.order.pop_front() {
            Some(v) => v,
            None => break,
        };
        if let Some(item) = rs.items.remove(&oldest) {
            rs.total_bytes = rs.total_bytes.saturating_sub(item.png.len());
        }
    }

    if rs.items.len() >= RESULT_MAX_ITEMS || rs.total_bytes + png.len() > RESULT_MAX_BYTES {
        return Err("result cache full");
    }

    let id = Uuid::new_v4();
    let expires_at = Utc::now() + ChronoDuration::seconds(RESULT_TTL_SECONDS);
    rs.total_bytes += png.len();
    rs.order.push_back(id);
    rs.items.insert(id, ResultItem { png, expires_at });

    Ok((id, expires_at))
}

fn drop_ticket(state: &AppState, id: Uuid) {
    let mut q = match state.queue.lock() {
        Ok(v) => v,
        Err(_) => return,
    };

    if let Some(mut ticket) = q.tickets.remove(&id) {
        if let Some(upload) = ticket.upload.take() {
            q.uploaded_bytes = q.uploaded_bytes.saturating_sub(upload.len());
        }
    }

    q.order.retain(|v| *v != id);
    if q.processing_ticket == Some(id) {
        q.processing_ticket = None;
    }
}

fn mark_ticket_failed(state: &AppState, id: Uuid, msg: &'static str) {
    let mut q = match state.queue.lock() {
        Ok(v) => v,
        Err(_) => return,
    };

    q.processing_ticket = None;
    q.order.retain(|v| *v != id);

    let mut released_bytes = 0usize;
    if let Some(ticket) = q.tickets.get_mut(&id) {
        if let Some(upload) = ticket.upload.take() {
            released_bytes = upload.len();
        }
        ticket.state = TicketState::Failed;
        ticket.last_error = Some(msg);
        ticket.result_id = None;
        ticket.result_expires_at = None;
        ticket.expires_at = Utc::now() + ChronoDuration::seconds(RESULT_TTL_SECONDS);
    }

    q.uploaded_bytes = q.uploaded_bytes.saturating_sub(released_bytes);
}

fn ticket_can_upload(q: &QueueState, id: Uuid) -> bool {
    q.order
        .iter()
        .position(|v| *v == id)
        .map(|idx| idx < PREUPLOAD_WINDOW)
        .unwrap_or(false)
}

fn ticket_position(q: &QueueState, id: Uuid) -> usize {
    q.order.iter().position(|v| *v == id).unwrap_or(0)
}

fn ticket_response(q: &QueueState, id: Uuid, ticket: &Ticket) -> TicketResponse {
    let can_upload = ticket.state == TicketState::Queued && ticket_can_upload(q, id);
    let status = match ticket.state {
        TicketState::Queued => {
            if can_upload {
                "can_upload"
            } else {
                "queued"
            }
        }
        TicketState::Uploaded => "uploaded",
        TicketState::Processing => "processing",
        TicketState::Done => "done",
        TicketState::Failed => "failed",
    };

    TicketResponse {
        ticket_id: id,
        upload_token: Some(ticket.upload_token.clone()),
        status,
        position: ticket_position(q, id),
        can_upload,
        expires_at: ticket.expires_at,
        result_id: ticket.result_id,
        result_expires_at: ticket.result_expires_at,
        message: ticket.last_error,
    }
}

fn ticket_token_valid(ticket: &Ticket, headers: &HeaderMap) -> bool {
    headers
        .get("x-ticket-token")
        .and_then(|v| v.to_str().ok())
        .map(|v| v == ticket.upload_token)
        .unwrap_or(false)
}

fn client_ip(headers: &HeaderMap, remote_ip: IpAddr, trust_proxy_headers: bool) -> IpAddr {
    if !trust_proxy_headers {
        return remote_ip;
    }

    if let Some(raw) = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
    {
        for part in raw.split(',') {
            if let Ok(ip) = part.trim().parse::<IpAddr>() {
                return ip;
            }
        }
    }

    if let Some(raw) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
        if let Ok(ip) = raw.trim().parse::<IpAddr>() {
            return ip;
        }
    }

    remote_ip
}

fn enforce_rate_limit(state: &AppState, ip: IpAddr, kind: RateKind) -> Option<Response> {
    let mut rate = match state.rate.lock() {
        Ok(v) => v,
        Err(_) => return Some(internal_error()),
    };

    let now = Utc::now();
    let stale_before = now - ChronoDuration::seconds(RATE_WINDOW_SECS * 2);
    rate.entries.retain(|_, entry| entry.window_start > stale_before);

    let entry = rate.entries.entry(ip).or_insert(RateEntry {
        window_start: now,
        tickets: 0,
        uploads: 0,
    });

    if entry.window_start + ChronoDuration::seconds(RATE_WINDOW_SECS) <= now {
        entry.window_start = now;
        entry.tickets = 0;
        entry.uploads = 0;
    }

    match kind {
        RateKind::Ticket => {
            if entry.tickets >= RATE_MAX_TICKETS_PER_WINDOW {
                return Some(rate_limited());
            }
            entry.tickets += 1;
        }
        RateKind::Upload => {
            if entry.uploads >= RATE_MAX_UPLOADS_PER_WINDOW {
                return Some(rate_limited());
            }
            entry.uploads += 1;
        }
    }

    None
}

fn unauthorized_token() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(ErrorResponse {
            error: "invalid_token",
            message: "missing or invalid ticket token",
        }),
    )
        .into_response()
}

fn rate_limited() -> Response {
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(ErrorResponse {
            error: "rate_limited",
            message: "too many requests, slow down",
        }),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("30"));
    response
}

fn payload_too_large(message: &'static str) -> Response {
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        Json(ErrorResponse {
            error: "payload_too_large",
            message,
        }),
    )
        .into_response()
}

fn queue_full() -> Response {
    let mut response = (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(ErrorResponse {
            error: "queue_full",
            message: "server busy, try again later",
        }),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("10"));
    response
}

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorResponse {
            error: "internal_error",
            message: "internal server error",
        }),
    )
        .into_response()
}
