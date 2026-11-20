#!/usr/bin/env bash
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

if [[ "${1:-}" == x86_64 ]]; then
    shift
fi
BUILD_DIR="${1:-${MINIX_BUILD_DIR:-$ROOT/build}/x86_64}"
if [[ "$#" -gt 0 ]]; then
    shift
fi
export QEMU_DISPLAY="${QEMU_DISPLAY:-${DISPLAY_BACKEND:-}}"
exec bash "$SCRIPT_DIR/run.sh" x86_64 "$BUILD_DIR" "$@"
