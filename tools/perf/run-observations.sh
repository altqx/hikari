#!/usr/bin/env bash
# Runs the implemented performance-harness workloads on this host and
# stores raw results with the CPU contention seen during each run.
#
#   tools/perf/run-observations.sh [--build-dir DIR] [--out DIR] [--label NAME]
#                                  [--only NAMES] [--diagnostics] [--drop-caches]
#                                  [--wait-idle SECONDS] [--shell-only GROUPS]
#
# Workloads: perf.core, perf.ui, perf.subtitles, perf.spelling, perf.app, perf.app.rs (the Rust runner's
# startups, while both runners exist) and perf.shell (--only perf.core,perf.app picks some). The in-process ones run five
# repetitions of at least 200 timed operations after ten seconds of warmup,
# reporting nearest-rank p95/p99/max per run (tests/support/perf). perf.app
# starts the app 20 times per workload in the current session and times each
# start from spawn to its first frame; --drop-caches makes its new-folder
# workload cold (needs sudo -n).
# --wait-idle waits up to SECONDS for load1 < 1.5 and no fossilize_replay
# before starting, records the wait in environment.txt, and exits 3 if the
# host stays busy.
# --shell-only passes --only GROUPS to perf.shell (tabs,overlay runs two).
# --diagnostics adds the single-shot timing observations printed by backend
# tests (helper startup, frame transfer, simulated-device audition tail);
# they are not harness workloads.
#
# A sampler records the load average, CPU pressure and the busiest other
# processes every two seconds. tools/perf/summarize-observations.py marks a
# run contaminated when other work competed for the CPU, and compares each
# workload with docs/performance.md. Every result is an uncalibrated
# observation unless the host is calibrated (tests/perf/reference-hosts.json).
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BUILD_DIR="$ROOT/out/build/ubuntu-x64-release"
OUT=""
LABEL="run-$(date +%H%M%S)"
ONLY=""
DIAGNOSTICS=0
DROP_CACHES=0
WAIT_IDLE=""
SHELL_ONLY=()
while [[ $# -gt 0 ]]; do
    case "$1" in
    --build-dir) BUILD_DIR="$2"; shift ;;
    --out) OUT="$2"; shift ;;
    --label) LABEL="$2"; shift ;;
    --only) ONLY=",$2," ; shift ;;
    --diagnostics) DIAGNOSTICS=1 ;;
    --drop-caches) DROP_CACHES=1 ;;
    --wait-idle) WAIT_IDLE="$2"; shift ;;
    --shell-only) SHELL_ONLY=(--only "$2"); shift ;;
    # MUST KILL: --help prints this file's header lines 2-28
    -h | --help) sed -n '2,28p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done
PERF="$BUILD_DIR/tests/perf"
APP_BIN="$BUILD_DIR/src/app/hikarisub"
OUT="${OUT:-$ROOT/docs/perf/observations/$(date +%F)/$LABEL}"
REFERENCE_HOSTS="$ROOT/tests/perf/reference-hosts.json"
wanted() { [[ -z "$ONLY" || "$ONLY" == *",$1,"* ]]; }
for pair in perf.core:hikari_core_perf perf.ui:hikari_ui_perf perf.subtitles:hikari_subtitle_perf \
    perf.spelling:hikari_spelling_perf perf.app:hikari_perf_app perf.shell:hikari_perf_shell; do
    wanted "${pair%%:*}" || continue
    [[ -x "$PERF/${pair#*:}" ]] || { echo "missing $PERF/${pair#*:}" >&2; exit 1; }
done
[[ -x "$APP_BIN" ]] || { echo "missing $APP_BIN" >&2; exit 1; }
command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }
[[ -z "$WAIT_IDLE" || "$WAIT_IDLE" =~ ^[0-9]+$ ]] || { echo "--wait-idle needs whole seconds" >&2; exit 2; }

busy_reasons() {
    local load1
    read -r load1 _ </proc/loadavg
    awk -v l="$load1" 'BEGIN { exit !(l >= 1.5) }' && echo "load1 $load1"
    pgrep -f '[f]ossilize_replay' >/dev/null && echo "fossilize_replay running"
}
IDLE_WAIT="not requested"
if [[ -n "$WAIT_IDLE" ]]; then
    wait_start=$SECONDS
    while busy="$(busy_reasons)"; [[ -n "$busy" ]]; do
        if ((SECONDS - wait_start >= WAIT_IDLE)); then
            echo "host still busy after ${WAIT_IDLE}s: ${busy//$'\n'/, }" >&2
            exit 3
        fi
        echo "waiting for an idle host: ${busy//$'\n'/, }"
        sleep 10
    done
    IDLE_WAIT="$((SECONDS - wait_start))s (limit ${WAIT_IDLE}s), load $(cut -d' ' -f1-3 /proc/loadavg) at the start"
fi
mkdir -p "$OUT/raw"

snapshot() {
    local la psi temp top
    read -r la < /proc/loadavg
    psi="$(sed -n 's/^some avg10=\([0-9.]*\).*/\1/p' /proc/pressure/cpu 2>/dev/null)"
    temp="$(sensors 2>/dev/null | grep -E '^(Tctl|Package id 0):' | head -n 1 | awk '{print $2}' | tr -d '+°C')"
    # top's second iteration measures the last second, not the process lifetime.
    top="$(top -b -n 2 -d 1 -w 512 -o %CPU 2>/dev/null | awk '/^top -/{n++} n == 2 && $1 ~ /^[0-9]+$/ && $9+0 >= 5 {print $1 "\t" $9 "\t" $12}' | head -n 8 |
        jq -R -s '[split("\n")[] | select(length > 0) | split("\t") | {pid: (.[0] | tonumber), cpu: (.[1] | tonumber), command: .[2]}]')"
    jq -n -c --arg at "$(date --iso-8601=ns)" --arg la "$la" --arg psi "${psi:-}" --arg temp "${temp:-}" --argjson top "${top:-[]}" \
        '{at: $at, load1: ($la | split(" ")[0] | tonumber), load5: ($la | split(" ")[1] | tonumber), load15: ($la | split(" ")[2] | tonumber),
          cpuPressureSome10: (if $psi == "" then null else ($psi | tonumber) end), cpuTempC: (if $temp == "" then null else ($temp | tonumber) end),
          busiest: $top}'
}

sampler() { # <file> <stop file>
    until [[ -e "$2" ]]; do snapshot >>"$1"; sleep 1; done
}

run_workload() { # <name> <binary> [env... --] [arguments...]
    local name="$1" bin="$2" env=() args=()
    shift 2
    while [[ $# -gt 0 && "$1" != "--" ]]; do env+=("$1"); shift; done
    [[ $# -gt 0 ]] && shift
    args=("$@")
    wanted "$name" || return 0
    local samples="$OUT/raw/$name-samples.jsonl" stop="$OUT/raw/$name.sampler-stop" pid spid started ended code
    : >"$samples"
    echo "== $name ($(date +%T)), load $(cut -d' ' -f1-3 /proc/loadavg)"
    snapshot >"$OUT/raw/$name-before.json"
    rm -f "$stop"
    sampler "$samples" "$stop" &
    spid=$!
    started="$(date --iso-8601=ns)"
    env "${env[@]}" "$bin" "$OUT/raw/$name-report.json" "$REFERENCE_HOSTS" "${args[@]}" >"$OUT/raw/$name.stdout" 2>"$OUT/raw/$name.stderr" &
    pid=$!
    echo "$pid" >"$OUT/raw/$name.pid"
    wait "$pid"
    code=$?
    ended="$(date --iso-8601=ns)"
    touch "$stop"
    wait "$spid"
    rm -f "$stop"
    snapshot >"$OUT/raw/$name-after.json"
    jq -n --arg name "$name" --arg bin "$bin" --arg sha "$(sha256sum "$bin" | cut -d' ' -f1)" \
        --arg built "$(date -r "$bin" --iso-8601=seconds)" --arg started "$started" --arg ended "$ended" \
        --argjson code "$code" --argjson pid "$pid" \
        '{name: $name, binary: $bin, sha256: $sha, builtAt: $built, started: $started, ended: $ended, exitCode: $code, pid: $pid}' \
        >"$OUT/raw/$name-run.json"
    cat "$OUT/raw/$name.stdout"
}

{
    echo "label: $LABEL"
    echo "started: $(date --iso-8601=seconds)"
    echo "host: $(hostname)"
    echo "kernel: $(uname -r)"
    echo "governors: $(cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor 2>/dev/null | sort | uniq -c | tr -s ' ' | paste -sd ',')"
    echo "power profile: $(powerprofilesctl get 2>/dev/null || echo unknown)"
    echo "qpa platform: ${QT_QPA_PLATFORM:-offscreen}"
    echo "build dir: $BUILD_DIR"
    echo "idle wait: $IDLE_WAIT"
} >"$OUT/environment.txt"

APP_ARGS=(--app "$APP_BIN" --work "$ROOT/out/perf-app/$LABEL" --quit-samples 3)
((DROP_CACHES)) && APP_ARGS+=(--drop-caches)
run_workload perf.core "$PERF/hikari_core_perf"
run_workload perf.ui "$PERF/hikari_ui_perf" QT_QPA_PLATFORM=offscreen
run_workload perf.subtitles "$PERF/hikari_subtitle_perf"
run_workload perf.spelling "$PERF/hikari_spelling_perf"
run_workload perf.shell "$PERF/hikari_perf_shell" QT_QPA_PLATFORM="${QT_QPA_PLATFORM:-offscreen}" -- \
    --work "$ROOT/out/perf-shell/$LABEL" --video "$BUILD_DIR/tests/backends/media-fixtures/cfr.mkv" \
    --video-1080p "$BUILD_DIR/tests/backends/media-fixtures/slowseek.mkv" "${SHELL_ONLY[@]}"
run_workload perf.app "$PERF/hikari_perf_app" QT_QPA_PLATFORM="${QT_QPA_PLATFORM:-offscreen}" -- "${APP_ARGS[@]}"
if [[ -x "$BUILD_DIR/rust/hikari-perf-app" ]]; then
    RS_APP_ARGS=(--app "$APP_BIN" --work "$ROOT/out/perf-app-rs/$LABEL" --quit-samples 3)
    ((DROP_CACHES)) && RS_APP_ARGS+=(--drop-caches)
    run_workload perf.app.rs "$BUILD_DIR/rust/hikari-perf-app" QT_QPA_PLATFORM="${QT_QPA_PLATFORM:-offscreen}" -- \
        "${RS_APP_ARGS[@]}"
fi

if ((DIAGNOSTICS)); then
    # HIKARI_TEST_AUDIO_DEVICE is unset so the PortAudio test skips instead of playing a loud ramp.
    diag() { # <name> <binary> <gtest filter>
        local name="$1" bin="$2" filter="$3"
        [[ -x "$bin" ]] || { echo "skip $name: $bin missing"; return; }
        echo "== diagnostic $name"
        snapshot >"$OUT/raw/diag-$name-before.json"
        env -u HIKARI_TEST_AUDIO_DEVICE QT_QPA_PLATFORM=offscreen "$bin" --gtest_filter="$filter" \
            >"$OUT/raw/diag-$name.stdout" 2>"$OUT/raw/diag-$name.stderr"
        echo "exit $?" >>"$OUT/raw/diag-$name.stdout"
        snapshot >"$OUT/raw/diag-$name-after.json"
        grep -E ' ms|MiB' "$OUT/raw/diag-$name.stderr" || true
    }
    for i in 1 2 3 4 5; do
        diag "indexed-source-$i" "$BUILD_DIR/tests/backends/hikari_backends_indexed_source_tests" \
            'Fixture.FrameTransferObservation:Fixture.HelperLossClosesTheGenerationUntilAnExplicitRestart'
        diag "line-audition-$i" "$BUILD_DIR/tests/backends/hikari_backends_line_audition_tests" \
            'Audition.StopTailAndDrainAreSeparateMoments'
    done
fi

echo "ended: $(date --iso-8601=seconds)" >>"$OUT/environment.txt"
source "$ROOT/tools/perf/portable-paths.sh"
portable_paths "$ROOT" "$(sed -n 's/^HIKARI_SDK_DIR:[A-Z]*=//p' "$BUILD_DIR/CMakeCache.txt" 2>/dev/null)" "$OUT/environment.txt" $(find "$OUT/raw" -type f)
echo "raw results in $OUT"
