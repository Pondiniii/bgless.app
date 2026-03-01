#!/usr/bin/env bash
set -euo pipefail

SCRIPT_NAME="$(basename "$0")"

show_help() {
  cat <<USAGE
Usage:
  $SCRIPT_NAME [--yes] /path/to/photo-or-folder [SERVER_URL]

Description:
  Upload one image or all supported images from a folder to bgless API,
  and save outputs as *-bgless.png.

Options:
  -h, --help   Show this help and exit
  -y, --yes    Skip confirmation prompt

Environment:
  BGLESS_OUT_DIR   Output directory (default: ./bgless-out)

Examples:
  ./$SCRIPT_NAME ./photo.jpg
  ./$SCRIPT_NAME ./photos https://bgless.app
  BGLESS_OUT_DIR=/tmp/bgless-out ./$SCRIPT_NAME ./photos https://bgless.app
USAGE
}

json_string() {
  local body="$1"
  local key="$2"
  printf '%s' "$body" | sed -n "s/.*\"$key\":\"\([^\"]*\)\".*/\1/p"
}

json_number() {
  local body="$1"
  local key="$2"
  printf '%s' "$body" | sed -n "s/.*\"$key\":\([0-9][0-9]*\).*/\1/p"
}

json_bool() {
  local body="$1"
  local key="$2"
  printf '%s' "$body" | sed -n "s/.*\"$key\":\(true\|false\).*/\1/p"
}

YES=0
POSITIONAL=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    -h|--help)
      show_help
      exit 0
      ;;
    -y|--yes)
      YES=1
      shift
      ;;
    --)
      shift
      while [ "$#" -gt 0 ]; do
        POSITIONAL+=("$1")
        shift
      done
      ;;
    *)
      POSITIONAL+=("$1")
      shift
      ;;
  esac
done

if [ "${#POSITIONAL[@]}" -lt 1 ] || [ "${#POSITIONAL[@]}" -gt 2 ]; then
  show_help
  exit 1
fi

INPUT="${POSITIONAL[0]}"
# Default server is production; pass SERVER_URL to override
BASE_URL="${POSITIONAL[1]:-https://bgless.app}"
BASE_URL="${BASE_URL%/}"
OUT_DIR="${BGLESS_OUT_DIR:-./bgless-out}"
mkdir -p "$OUT_DIR"

shopt -s nocasematch
is_image_ext() {
  case "$1" in
    *.jpg|*.jpeg|*.png|*.webp|*.bmp|*.tiff|*.avif|*.jxl) return 0 ;;
    *) return 1 ;;
  esac
}
shopt -u nocasematch

process_one() {
  local file="$1"
  local index="$2"
  local total="$3"
  local name stem out_file ticket_json ticket_id upload_token status can_upload poll pos result_id
  local last_queue_pos="" last_status=""

  name="$(basename "$file")"
  stem="${name%.*}"
  out_file="$OUT_DIR/${stem}-bgless.png"

  echo "[$index/$total] ticket   $name"
  ticket_json="$(curl -fsS -X POST "$BASE_URL/v1/ticket")" || {
    echo "[$index/$total] error    queue full or server unavailable"
    return 1
  }

  ticket_id="$(json_string "$ticket_json" ticket_id)"
  upload_token="$(json_string "$ticket_json" upload_token)"
  status="$(json_string "$ticket_json" status)"
  can_upload="$(json_bool "$ticket_json" can_upload)"
  pos="$(json_number "$ticket_json" position)"

  if [ -z "$ticket_id" ] || [ -z "$upload_token" ]; then
    echo "[$index/$total] error    cannot parse ticket credentials"
    return 1
  fi

  while [ "$can_upload" != "true" ] && [ "$status" != "can_upload" ]; do
    if [ "${pos:-?}" != "$last_queue_pos" ]; then
      echo "[$index/$total] queue    position: ${pos:-?}"
      last_queue_pos="${pos:-?}"
    fi
    sleep 2

    poll="$(curl -fsS -H "x-ticket-token: $upload_token" "$BASE_URL/v1/ticket/$ticket_id")" || {
      echo "[$index/$total] error    ticket expired"
      return 1
    }

    status="$(json_string "$poll" status)"
    can_upload="$(json_bool "$poll" can_upload)"
    pos="$(json_number "$poll" position)"

    if [ "$status" = "failed" ]; then
      echo "[$index/$total] error    processing failed"
      return 1
    fi
  done

  echo "[$index/$total] upload   $name"
  curl --fail --show-error --silent \
    -X POST "$BASE_URL/v1/upload/$ticket_id" \
    -H "x-ticket-token: $upload_token" \
    -F "file=@$file" \
    -o /dev/null

  while :; do
    sleep 1
    poll="$(curl -fsS -H "x-ticket-token: $upload_token" "$BASE_URL/v1/ticket/$ticket_id")" || {
      echo "[$index/$total] error    ticket expired"
      return 1
    }

    status="$(json_string "$poll" status)"
    if [ "$status" = "failed" ]; then
      echo "[$index/$total] error    processing failed"
      return 1
    fi

    if [ "$status" = "done" ]; then
      result_id="$(json_string "$poll" result_id)"
      break
    fi

    if [ "${status:-unknown}" != "$last_status" ]; then
      echo "[$index/$total] status   ${status:-unknown}"
      last_status="${status:-unknown}"
    fi
  done

  if [ -z "$result_id" ]; then
    echo "[$index/$total] error    missing result_id"
    return 1
  fi

  echo "[$index/$total] download $name"
  curl --fail --show-error --silent \
    "$BASE_URL/v1/result/$result_id" \
    -o "$out_file"

  echo "[$index/$total] done     $out_file"
}

FILES=()
if [ -f "$INPUT" ]; then
  FILES+=("$INPUT")
elif [ -d "$INPUT" ]; then
  while IFS= read -r -d '' f; do
    if is_image_ext "$f"; then
      FILES+=("$f")
    fi
  done < <(find "$INPUT" -type f -print0)
else
  echo "Input not found: $INPUT"
  exit 2
fi

if [ "${#FILES[@]}" -eq 0 ]; then
  echo "No supported image files found."
  exit 3
fi

echo "Input: $INPUT"
echo "Server: $BASE_URL"
echo "Output directory: $OUT_DIR"
echo "Total files: ${#FILES[@]}"
echo "Output pattern: <basename>-bgless.png"
echo "Note: full source paths are stripped from output names."
echo "Note: originals are not deleted."

if [ "$YES" -ne 1 ]; then
  read -r -p "Continue? [y/N] " confirm
  case "$confirm" in
    y|Y|yes|YES)
      ;;
    *)
      echo "Cancelled."
      exit 0
      ;;
  esac
fi

ok=0
fail=0
for i in "${!FILES[@]}"; do
  file="${FILES[$i]}"
  idx=$((i + 1))

  if process_one "$file" "$idx" "${#FILES[@]}"; then
    ok=$((ok + 1))
  else
    fail=$((fail + 1))
  fi
  echo

done

echo "Summary: ok=$ok fail=$fail"
if [ "$fail" -gt 0 ]; then
  exit 4
fi
