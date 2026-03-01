#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PID_FILE="$ROOT/run/bgless.pid"

if [ ! -f "$PID_FILE" ]; then
  echo "status: stopped"
  exit 0
fi

PID="$(cat "$PID_FILE")"
if kill -0 "$PID" 2>/dev/null; then
  echo "status: running"
  echo "pid: $PID"
else
  echo "status: stale pid"
fi
