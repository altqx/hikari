#!/usr/bin/env bash
# Runs each heap-gated workload alone under heaptrack in --heap-pass mode and writes "<workload>\t<peak bytes>"
# lines (tools/perf/heap-compare.py reads them).
#
#   tools/perf/heap-pass.sh BUILD_DIR OUT_DIR    (from the checkout root; CI runs a copy of it on the base tree)
set -euo pipefail

BUILD_DIR="$1"
OUT="$2"
HOSTS="$PWD/tests/perf/reference-hosts.json"
[[ -f "$HOSTS" ]] || { echo "run from the checkout root: no $HOSTS" >&2; exit 1; }
WORKLOADS=(
    hikari_core_perf:core.ass_load.50k_lines
    hikari_spelling_perf:spelling.load.en_TEST
    hikari_spelling_perf:spelling.load.ko_TEST
    hikari_spelling_perf:spelling.load.pl_TEST
    hikari_spelling_perf:spelling.load.ta_TEST
)

mkdir -p "$OUT"
: >"$OUT/peaks.tsv"
for entry in "${WORKLOADS[@]}"; do
    binary="${entry%%:*}"
    workload="${entry#*:}"
    rm -f "$OUT/$workload".zst
    # Without --record-only, a heaptrack built with its GUI opens it after the run and hangs.
    heaptrack --record-only -o "$OUT/$workload" "$BUILD_DIR/tests/perf/$binary" "$OUT/$workload-report.json" "$HOSTS" \
        --heap-pass --only "$workload" >"$OUT/$workload.log" 2>&1
    # heaptrack_print prints decimal units with two decimals ("10.20M" is 10,200,000 bytes).
    peak=$(heaptrack_print -p 0 -a 0 -T 0 -f "$OUT/$workload.zst" | sed -n 's/^peak heap memory consumption: \([0-9.]*\)\([KMG]\?\)B\?$/\1 \2/p')
    [[ -n "$peak" ]] || { echo "no heaptrack peak for $workload" >&2; exit 1; }
    awk -v w="$workload" -v v="${peak% *}" -v u="${peak#* }" \
        'BEGIN { m = u == "K" ? 1e3 : u == "M" ? 1e6 : u == "G" ? 1e9 : 1; printf "%s\t%d\n", w, v * m + 0.5 }' \
        >>"$OUT/peaks.tsv"
done
cat "$OUT/peaks.tsv"
