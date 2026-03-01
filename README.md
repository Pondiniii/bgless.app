# bgless.app

A production-style background removal service powered by Rust, ONNX Runtime, and a modern web frontend.

## Overview

`bgless.app` removes image backgrounds and returns transparent PNG output through a simple web interface and API workflow.
The project combines model inference, queue-based request handling, frontend UX, and container-ready deployment.

## Features

- AI-powered foreground segmentation pipeline
- Rust API with ticket-based upload flow
- Queueing and polling for controlled processing under load
- Multi-image frontend workflow with progress feedback
- Downloadable Linux helper script for CLI usage
- Containerized runtime suitable for Podman/bootc environments

## Architecture

- `rust-api/` backend API and inference pipeline
- `frontend-svelte/` frontend source code
- `frontend/` built frontend assets served at runtime
- `static/` static files and CLI helper script
- `scripts/` local service management scripts

## Tech Stack

- Rust, Axum, Tokio
- ONNX Runtime (`ort`)
- Svelte + Vite
- Podman / bootc deployment workflow

## Quick Start

### 1. Build

```bash
cargo build --release --manifest-path rust-api/Cargo.toml
npm --prefix frontend-svelte ci
npm --prefix frontend-svelte run build
cp -r frontend-svelte/dist/* frontend/
```

### 2. Run locally

```bash
./scripts/start.sh
./scripts/status.sh
```

Default bind address: `0.0.0.0:8788`

### 3. Stop

```bash
./scripts/stop.sh
```

## API Endpoints

- `POST /v1/ticket`
- `GET /v1/ticket/{id}`
- `POST /v1/upload/{id}` (requires `x-ticket-token`)
- `GET /v1/result/{id}`

## Model File

The ONNX model file is intentionally not committed.
Download the model and place it at:

`./BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx`

or set:

`MODEL_PATH=/path/to/model.onnx`

## License

GNU GPL v3.0
