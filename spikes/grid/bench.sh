#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
BIN="${BIN:-$REPO_ROOT/out/cargo/ui/release/hikari-spike-grid}"
OUT_DIR="${OUT_DIR:-$REPO_ROOT/out/tmp/grid-bench}"
OPEN_RUNS="${OPEN_RUNS:-20}"
REPS="${REPS:-5}"
STEPS="${STEPS:-250}"
PRIMING="${PRIMING:-5}"
CYCLES="${CYCLES:-30}"

mkdir -p "$OUT_DIR"
export PATH="/home/altq/Work/hikari-wt/bin:$PATH"

record_env() {
    local phase="$1"
    echo "=== ENV $phase $(date -Is) host=$(hostname) kernel=$(uname -r) ==="
    echo "uptime: $(uptime)"
    echo "mem_avail_kib: $(awk '/MemAvailable/{print $2}' /proc/meminfo)"
    echo "active_hk_units:"
    systemctl --user list-units 'hk-*' --state=active --no-legend 2>/dev/null || echo "  (none)"
}

record_env START

"$BIN" --generate "$OUT_DIR/grid-100k.ass" 100000
"$BIN" --generate "$OUT_DIR/grid-50k.ass" 50000

inner_script="$OUT_DIR/inner.sh"
cat > "$inner_script" <<'EOF'
#!/bin/bash
set -euo pipefail
BIN="$1"
OUT_DIR="$2"
OPEN_RUNS="$3"
REPS="$4"
STEPS="$5"
PRIMING="$6"
CYCLES="$7"

for n in 100k 50k; do
    ass="$OUT_DIR/grid-${n}.ass"
    echo "=== OPEN_WARM_${n} (1 priming + ${OPEN_RUNS} fresh processes) ==="
    "$BIN" --bench-open "$ass" >/dev/null
    for i in $(seq 1 "$OPEN_RUNS"); do
        "$BIN" --bench-open "$ass"
    done

    echo "=== INTERACT_${n} (${REPS}x${STEPS} scroll + ${REPS}x${STEPS} select) ==="
    "$BIN" --bench-interact "$ass" "$REPS" "$STEPS"
done

echo "=== SCALE_150_CHECK_100k ==="
GPUI_X11_SCALE_FACTOR=1.5 "$BIN" --bench-interact "$OUT_DIR/grid-100k.ass" 1 "$STEPS"

echo "=== CYCLES_100k (${PRIMING} priming + ${CYCLES} measured) ==="
"$BIN" --bench-cycles "$OUT_DIR/grid-100k.ass" "$PRIMING" "$CYCLES"
EOF
chmod +x "$inner_script"

ui-slot vx11 "$inner_script" "$BIN" "$OUT_DIR" "$OPEN_RUNS" "$REPS" "$STEPS" "$PRIMING" "$CYCLES"

record_env END
