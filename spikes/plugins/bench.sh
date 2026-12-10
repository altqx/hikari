#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TARGET="${CARGO_TARGET_DIR:-$ROOT/out/cargo/n10}"
HOST="$TARGET/release/hikari-plugin-host"
WASM_DIR="$TARGET/wasm32-wasip2/release"
CACHE_DIR="$ROOT/out/tmp/cwasm-cache"

echo "=== Machine & Load ==="
echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
echo "uname: $(uname -srmo)"
echo "cpu: $(lscpu | awk -F: '/Model name/ {gsub(/^[ \t]+/, "", $2); print $2; exit}')"
echo "cores: $(nproc)"
echo "ram: $(free -h | awk '/^Mem:/ {print $2 " total, " $7 " available"}')"
echo "uptime: $(uptime)"
echo "active_hk_units: $(systemctl --user list-units --state=running --no-legend 'hk-*' 2>/dev/null | awk '{print $1}' | tr '\n' ' ')"
echo ""
echo "=== Binary & Component Sizes (bytes) ==="
stat -c '%n: %s' \
  "$HOST" \
  "$TARGET/release/hikari-plugin-harness" \
  "$WASM_DIR/hikari_plugin_ass_tags.wasm" \
  "$WASM_DIR/hikari_plugin_glossary.wasm" \
  "$WASM_DIR/hikari_plugin_test_probes.wasm"
echo ""
echo "=== Benchmark & Isolation Report ==="
cd "$ROOT/spikes/plugins"
"$HOST" --bench "$WASM_DIR" "$CACHE_DIR"
echo ""
echo "=== Cached .cwasm Sizes (bytes) ==="
stat -c '%n: %s' "$CACHE_DIR"/*.cwasm
