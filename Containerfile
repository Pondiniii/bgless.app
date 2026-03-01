FROM localhost/bootc-base-homelab:latest AS rust-builder
RUN set -xeuo pipefail && \
    dnf install -y curl gcc gcc-c++ make openssl-devel perl pkgconf-pkg-config && \
    curl https://sh.rustup.rs -sSf | sh -s -- -y --profile minimal --default-toolchain 1.89.0 && \
    dnf clean all && \
    rm -rf /var/cache/dnf /var/log/dnf*
ENV PATH=/root/.cargo/bin:$PATH
WORKDIR /src/rust-api
COPY rust-api/Cargo.toml rust-api/Cargo.lock ./
COPY rust-api/src ./src
RUN cargo build --release

FROM localhost/bootc-base-homelab:latest
RUN set -xeuo pipefail && \
    dnf install -y curl && \
    dnf clean all && \
    rm -rf /var/cache/dnf /var/log/dnf*

WORKDIR /app

COPY --from=rust-builder /src/rust-api/target/release/bgless-api /app/bgless-api
COPY frontend /app/frontend
COPY static /app/static
COPY BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx /app/models/BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx

ENV BIND=0.0.0.0:8788
ENV MODEL_PATH=/app/models/BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx
ENV MODEL_WIDTH=1024
ENV MODEL_HEIGHT=1024
ENV ORT_INTRA_OP_THREADS=4
ENV ORT_INTER_OP_THREADS=1
ENV FRONTEND_DIR=/app/frontend
ENV ASSETS_DIR=/app/static/assets

EXPOSE 8788

HEALTHCHECK --interval=30s --timeout=5s --start-period=25s --retries=3 \
  CMD curl -fsS http://127.0.0.1:8788/ >/dev/null || exit 1

CMD ["/app/bgless-api"]
