#!/usr/bin/env bash
# Opens each top-level menu of the qt-final app and the Rust app under Xvfb and screenshots it.
#
#   tools/rewrite/ui_menu_clickthrough.sh [--rust <binary>] [--no-rust] [--no-qt] [--display <n>] [--out <dir>]
#
# Defaults: --rust target/debug/hikarisub, both apps, --display 114, --out out/ui-menus.
# Both apps get a fresh profile, a 1280x800 window at 0,0 and the same sample .ass; stray windows
# (first-run Getting started) get Escape. Each menu is opened with its Alt mnemonic, then, if no
# dropdown appeared, by clicking its title (title positions are read from that app's own menu bar).
# A menu counts as opened only when pixels below the menu bar change.
# Writes <out>/<app>-<menu>.png, <out>/side-by-side-<menu>.png (qt left, rust right) and <out>/summary.md.
set -uo pipefail

repo=$(cd "$(dirname "$0")/../.." && pwd)
uix=${UI_XVFB:-$repo/tools/rewrite/ui_xvfb}
rust_bin="$repo/target/debug/hikarisub"
want_rust=1
want_qt=1
display=114
out="$repo/out/ui-menus"
settle=${SETTLE:-1.5}

while [ $# -gt 0 ]; do
    case "$1" in
        --rust) rust_bin=$(realpath "$2"); shift 2 ;;
        --no-rust) want_rust=0; shift ;;
        --no-qt) want_qt=0; shift ;;
        --display) display=$2; shift 2 ;;
        --out) out=$2; shift 2 ;;
        *) sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
    esac
done

[ -x "$uix" ] || { echo "missing $uix" >&2; exit 1; }
if [ "$want_qt" = 1 ] && [ ! -x "${QT_APPIMAGE:-}" ]; then
    echo "set QT_APPIMAGE to the qt-final AppImage, or pass --no-qt" >&2
    exit 1
fi
mkdir -p "$out"/{cache,config,data}
out=$(realpath "$out")
export XDG_CACHE_HOME="$out/cache" XDG_CONFIG_HOME="$out/config" XDG_DATA_HOME="$out/data"
[ -e /dev/fuse ] || export APPIMAGE_EXTRACT_AND_RUN=1
sample="$out/clickthrough-sample.ass"
python3 -c "import sys; sys.path.insert(0, sys.argv[1]); import ui_command_sweep as s; open(sys.argv[2], 'w').write(s.SAMPLE_ASS)" \
    "$repo/tools/rewrite" "$sample"

menus=(file:f edit:e subtitles:s video:v audio:u automation:a view:w help:h)
bar_height=30

xrun() { env -u DBUS_SESSION_BUS_ADDRESS "$uix" run "$display" "$@"; }
shoot() { "$uix" shot "$display" "$1" >/dev/null; }

menu_open() {
    python3 - "$1" "$2" "$bar_height" <<'PY'
import sys
from PIL import Image, ImageChops
a, b = (Image.open(p).convert("RGB") for p in sys.argv[1:3])
if a.size != b.size:
    sys.exit(0)
box = (0, int(sys.argv[3]), a.width, a.height)
diff = ImageChops.difference(a.crop(box), b.crop(box)).convert("L").point(lambda v: 255 if v > 24 else 0)
sys.exit(0 if diff.histogram()[255] > 1500 else 1)
PY
}

title_centres() {
    python3 - "$1" "$bar_height" <<'PY'
import sys
from PIL import Image
img = Image.open(sys.argv[1]).convert("L")
top, bottom = 4, int(sys.argv[2]) - 6
lit = [any(img.getpixel((x, y)) > 150 for y in range(top, bottom)) for x in range(min(img.width, 900))]
words, start, gap = [], None, 0
for x, on in enumerate(lit + [False] * 12):
    if on:
        start = x if start is None else start
        gap = 0
    elif start is not None:
        gap += 1
        if gap > 10:
            words.append((start + x - gap) // 2)
            start, gap = None, 0
print(" ".join(str(w) for w in words[:8]))
PY
}

launch() {
    local app=$1 profile="$out/profile-$1" pid wid="" deadline
    shift
    rm -rf "$profile"
    mkdir -p "$profile"
    if [ "$app" = qt ]; then
        xrun setsid env HIKARISUB_USER_DIR="$profile" QT_QPA_PLATFORM=xcb QT_AUDIO_BACKEND=alsa \
            "$QT_APPIMAGE" "$sample" > "$out/$app.log" 2>&1 &
    else
        xrun setsid env HIKARISUB_USER_DIR="$profile" "$1" --no-single-instance "$sample" > "$out/$app.log" 2>&1 &
    fi
    pid=$!
    echo "$pid" > "$out/$app.pid"
    deadline=$((SECONDS + ${WAIT:-120}))
    while [ $SECONDS -lt $deadline ]; do
        wid=$(xrun xdotool search --onlyvisible --name 'HikariSub$' 2>/dev/null | head -1)
        [ -n "$wid" ] && break
        kill -0 "$pid" 2>/dev/null || return 1
        sleep 0.5
    done
    [ -n "$wid" ] || return 1
    sleep 4
    for extra in $(xrun xdotool search --onlyvisible --name '.' 2>/dev/null); do
        [ "$extra" = "$wid" ] && continue
        xrun xdotool windowactivate --sync "$extra" key Escape >/dev/null 2>&1
    done
    sleep 1
    xrun xdotool windowmove "$wid" 0 0 windowsize "$wid" 1280 800 >/dev/null 2>&1
    sleep 1
    echo "$wid"
}

stop_app() {
    local pid
    pid=$(cat "$out/$1.pid" 2>/dev/null) || return 0
    kill -TERM -- "-$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null
    sleep 1
    kill -KILL -- "-$pid" 2>/dev/null
    rm -f "$out/$1.pid"
}

run_app() {
    local app=$1 wid
    shift
    "$uix" stop "$display" >/dev/null 2>&1
    "$uix" start "$display" >/dev/null || return 1
    if [ -z "$(xrun printenv DBUS_SESSION_BUS_ADDRESS)" ]; then
        echo "display :$display has no D-Bus session of its own" >&2
        "$uix" stop "$display" >/dev/null 2>&1
        exit 1
    fi
    if ! wid=$(launch "$app" "$@"); then
        echo "| $app | (app did not start; see $out/$app.log) | | |" >> "$out/summary.rows"
        stop_app "$app"
        "$uix" stop "$display" >/dev/null 2>&1
        return 1
    fi
    xrun xdotool windowactivate --sync "$wid" mousemove 900 700 click 1 mousemove 1590 990 >/dev/null 2>&1
    sleep 0.5
    shoot "$out/$app-closed.png"
    local -a xs
    read -r -a xs <<< "$(title_centres "$out/$app-closed.png")"
    local i=0
    for entry in "${menus[@]}"; do
        local name=${entry%%:*} key=${entry##*:} how status x=${xs[$i]:-}
        i=$((i + 1))
        how="alt+$key"
        xrun xdotool key --clearmodifiers Escape Escape >/dev/null 2>&1
        sleep 0.3
        xrun xdotool key --clearmodifiers "alt+$key" >/dev/null 2>&1
        sleep "$settle"
        shoot "$out/$app-$name.png"
        if ! menu_open "$out/$app-closed.png" "$out/$app-$name.png" && [ -n "$x" ]; then
            how="click x=$x"
            xrun xdotool key --clearmodifiers Escape >/dev/null 2>&1
            xrun xdotool mousemove "$x" 14 click 1 >/dev/null 2>&1
            sleep "$settle"
            shoot "$out/$app-$name.png"
        fi
        if menu_open "$out/$app-closed.png" "$out/$app-$name.png"; then
            status="opened"
        else
            status="**did not open**"
        fi
        echo "| $app | $name | $how | $status |" >> "$out/summary.rows"
        xrun xdotool key --clearmodifiers Escape Escape mousemove 1590 990 >/dev/null 2>&1
        sleep 0.3
    done
    stop_app "$app"
    "$uix" stop "$display" >/dev/null 2>&1
}

rm -f "$out/summary.rows"
[ "$want_qt" = 1 ] && run_app qt
if [ "$want_rust" = 1 ]; then
    if [ -x "$rust_bin" ]; then
        run_app rust "$rust_bin"
    else
        echo "| rust | (no binary at $rust_bin) | | |" >> "$out/summary.rows"
    fi
fi

python3 - "$out" <<'PY'
import pathlib, sys
from PIL import Image
out = pathlib.Path(sys.argv[1])
for name in "file edit subtitles video audio automation view help".split():
    shots = [out / f"{app}-{name}.png" for app in ("qt", "rust")]
    if not all(s.exists() for s in shots):
        continue
    a, b = (Image.open(s).convert("RGB").crop((0, 0, 1280, 800)) for s in shots)
    canvas = Image.new("RGB", (a.width + b.width + 8, max(a.height, b.height)), "white")
    canvas.paste(a, (0, 0))
    canvas.paste(b, (a.width + 8, 0))
    canvas.save(out / f"side-by-side-{name}.png")
PY

{
    echo "# Menu click-through"
    echo
    echo "side-by-side-<menu>.png: qt-final left, Rust right."
    echo
    echo "| App | Menu | Opened with | Result |"
    echo "|---|---|---|---|"
    cat "$out/summary.rows" 2>/dev/null
} > "$out/summary.md"
cat "$out/summary.md"
