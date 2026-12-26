#!/usr/bin/env bash
# Builds the AI sidecar's release assets into <out> (ADR 0031):
#   hikari-ai-<version>.zip                                                          the bundle and its provider SDK files, each with its bytecode, for every platform
#   hikari-ai-runtime-<runtime>-{linux-x64,linux-arm64,windows-x64,windows-arm64}.gz the runtime that runs it
#   build.json                                                                       what the manifest says about this build
#   tools/release/build-ai-sidecar.sh <version> <out> [<commit>]
# Each part is built twice and must come out byte-identical, the split must start about as fast as one executable,
# and the notices must name Bun, JavaScriptCore and tinycc. HIKARI_BUN_DOWNLOADS seeds the pinned Bun archives.
set -euo pipefail

version=${1:?usage: build-ai-sidecar.sh <version> <out> [<commit>]}
out=$(mkdir -p "${2:?usage: build-ai-sidecar.sh <version> <out> [<commit>]}" && cd "$2" && pwd)
root=$(cd "$(dirname "$0")/../.." && pwd)
commit=${3:-${GITHUB_SHA:-$(git -C "$root" rev-parse HEAD)}}
downloads=${HIKARI_BUN_DOWNLOADS:-$out/bun-downloads}
platforms=(linux-x64 linux-arm64 windows-x64 windows-arm64)

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

bun_for() {
    python3 "$root/tools/release/fetch-bun.py" "$downloads" "$1"
}
fetch_pids=()
for platform in "${platforms[@]}"; do
    bun_for "$platform" > "$tmp/bun-$platform" &
    fetch_pids+=($!)
done
failed=0
for pid in "${fetch_pids[@]}"; do
    wait "$pid" || failed=1
done
(( failed == 0 ))
bun=$(cat "$tmp/bun-linux-x64")
api=$(tr -d '[:space:]' < "$root/tools/release/api-version.txt")
[[ -n "$api" ]] || { echo "::error::no API version in tools/release/api-version.txt"; exit 1; }
build_id="$version+${commit:0:12}"
bundle_files="hikari-ai.js hikari-ai.js.jsc"
for sdk in anthropic gemini openai; do
    bundle_files+=" hikari-ai-$sdk.js hikari-ai-$sdk.js.jsc"
done

cd "$root/src/ai-sidecar"
"$bun" ci --ignore-scripts --omit=optional
build_pids=()
for platform in "${platforms[@]}"; do
    runtime=$(cat "$tmp/bun-$platform")
    single=()
    if [[ $platform == linux-x64 ]]; then
        single=(--single)
    fi
    for pass in 1 2; do
        ("$bun" tools/build.ts --target "$platform" --runtime "$runtime" --out "$out/pass-$pass/$platform" \
            --version "$version" --build-id "$build_id" --api-version "$api" "${single[@]}") &
        build_pids+=($!)
    done
done
failed=0
for pid in "${build_pids[@]}"; do
    wait "$pid" || failed=1
done
(( failed == 0 ))
for platform in "${platforms[@]}"; do
    exe=
    [[ $platform == windows-* ]] && exe=.exe
    for file in "hikari-ai-runtime$exe" $bundle_files build.json; do
        if ! cmp "$out/pass-1/$platform/$file" "$out/pass-2/$platform/$file"; then
            echo "::error::the two $platform builds of $file differ"
            exit 1
        fi
    done
    if ! grep -qF '"NOTICES.txt"' "$out/pass-1/$platform/hikari-ai.meta.json"; then
        echo "::error::the $platform bundle doesn't hold NOTICES.txt"
        exit 1
    fi
done
for platform in "${platforms[@]}"; do
    [[ $platform == linux-x64 ]] && continue
    for file in $bundle_files build.json; do
        if ! cmp "$out/pass-1/linux-x64/$file" "$out/pass-1/$platform/$file"; then
            echo "::error::$file differs between linux-x64 and $platform, so one bundle can't serve all platforms"
            exit 1
        fi
    done
done

built="$out/pass-1/linux-x64"
cp "$built/build.json" "$out/build.json"
runtime_id=$(sed -n 's/^  "runtime": "\(.*\)",$/\1/p' "$out/build.json")
python3 - "$built" "$out/hikari-ai-$version.zip" $bundle_files <<'EOF'
import sys, zipfile
built, archive = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for name in sys.argv[3:]:
        info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = 0o644 << 16
        with open(f"{built}/{name}", "rb") as f:
            z.writestr(info, f.read(), compresslevel=9)
EOF
gz_pids=()
for platform in "${platforms[@]}"; do
    exe=
    [[ $platform == windows-* ]] && exe=.exe
    (gzip -n -9 -c "$out/pass-1/$platform/hikari-ai-runtime$exe" > "$out/hikari-ai-runtime-$runtime_id-$platform.gz") &
    gz_pids+=($!)
done
failed=0
for pid in "${gz_pids[@]}"; do
    wait "$pid" || failed=1
done
(( failed == 0 ))

"$bun" tools/startup.ts --runtime "$built/hikari-ai-runtime" --bundle "$built/hikari-ai.js" \
    --single "$built/hikari-ai-single"

"$built/hikari-ai-runtime" --licenses > "$out/hikari-ai-runtime-notices.txt"
"$built/hikari-ai-runtime" "$built/hikari-ai.js" --licenses > "$out/hikari-ai-notices.txt"
for notices in "$out/hikari-ai-runtime-notices.txt" "$out/hikari-ai-notices.txt"; do
    for notice in "Bun itself is MIT-licensed" "JavaScriptCore and WebCore" "GNU LIBRARY GENERAL PUBLIC LICENSE" \
        "tinycc, statically linked into Bun (LGPL-2.1)" "GNU LESSER GENERAL PUBLIC LICENSE"; do
        if ! grep -qF "$notice" "$notices"; then
            echo "::error::$(basename "$notices") lacks \"$notice\""
            exit 1
        fi
    done
done
(cd "$out" && sha256sum -- hikari-ai-*.zip hikari-ai-runtime-*.gz)
