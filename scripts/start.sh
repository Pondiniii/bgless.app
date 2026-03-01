#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RUN_DIR="$ROOT/run"
LOG_DIR="$ROOT/logs"
mkdir -p "$RUN_DIR" "$LOG_DIR"

PID_FILE="$RUN_DIR/bgless.pid"
LOG_FILE="$LOG_DIR/bgless.log"

if [ -f "$PID_FILE" ] && kill -0 "$(cat "$PID_FILE")" 2>/dev/null; then
  echo "bgless already running (pid $(cat "$PID_FILE"))"
  exit 0
fi

export BIND="${BIND:-0.0.0.0:8788}"
export MODEL_PATH="${MODEL_PATH:-$ROOT/BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx}"
export MODEL_WIDTH="${MODEL_WIDTH:-1024}"
export MODEL_HEIGHT="${MODEL_HEIGHT:-1024}"
export ORT_INTRA_OP_THREADS="${ORT_INTRA_OP_THREADS:-4}"
export ORT_INTER_OP_THREADS="${ORT_INTER_OP_THREADS:-1}"
export FRONTEND_DIR="${FRONTEND_DIR:-$ROOT/frontend}"
export ASSETS_DIR="${ASSETS_DIR:-$ROOT/static/assets}"

BIN="$ROOT/rust-api/target/release/bgless-api"

cargo build --release --manifest-path "$ROOT/rust-api/Cargo.toml" >/dev/null

nohup "$BIN" >"$LOG_FILE" 2>&1 &
PID=$!
echo "$PID" > "$PID_FILE"

echo "bgless started"
echo "pid: $PID"
echo "bind: $BIND"
echo "log: $LOG_FILE"
