#!/usr/bin/env bash
set -euo pipefail
LC_ALL=C
export LC_ALL
umask 022

here=$(cd "$(dirname "$0")" && pwd)
source_dir=$(cd "$here/../.." && pwd)

payload='' desktop_dir='' version='' out_dir='' arch=''
while [ $# -gt 0 ]; do
    case "$1" in
        --payload) payload=$2; shift 2 ;;
        --desktop-dir) desktop_dir=$2; shift 2 ;;
        --version) version=$2; shift 2 ;;
        --out) out_dir=$2; shift 2 ;;
        --arch) arch=$2; shift 2 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
[ -n "$payload" ] && [ -n "$desktop_dir" ] && [ -n "$version" ] && [ -n "$out_dir" ] || {
    echo "usage: $0 --payload <dir> --desktop-dir <dir> --version <V> --out <dir> [--arch x86_64|aarch64]" >&2
    exit 2
}
if [ -z "$arch" ]; then
    arch=$(uname -m)
fi
case "$arch" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) echo "error: unsupported Flatpak architecture: $arch" >&2; exit 2 ;;
esac
if ! [[ $version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$ ]]; then
    echo "error: $version is not a SemVer release version without build metadata" >&2
    exit 2
fi

payload=$(cd "$payload" && pwd)
desktop_dir=$(cd "$desktop_dir" && pwd)
mkdir -p "$out_dir"
out_dir=$(cd "$out_dir" && pwd)

work_dir=$(mktemp -d)
trap 'rm -rf "$work_dir"' EXIT

stage=$work_dir/src
mkdir -p "$stage/payload" "$stage/desktop" "$stage/mime" "$stage/icons"
cp -a "$payload/." "$stage/payload/"
cp -a "$desktop_dir/io.github.altqx.HikariSub.desktop" "$desktop_dir/io.github.altqx.HikariSub.metainfo.xml" "$stage/desktop/"
cp -a "$source_dir/packaging/linux/mime/hikarisub.xml" "$stage/mime/"
cp -a "$source_dir/packaging/linux/icons/hicolor" "$stage/icons/"
cp -a "$here/flatpak/io.github.altqx.HikariSub.yaml" "$stage/"

repo=$work_dir/repo
build_dir=$work_dir/build
flatpak-builder --force-clean --disable-rofiles-fuse --arch="$arch" --repo="$repo" "$build_dir" \
    "$stage/io.github.altqx.HikariSub.yaml"
for bin in hikarisub hikari-media-helper hikari-plugin-host hikari-lua-helper harper-ls; do
    [ -x "$build_dir/files/lib/hikarisub/$bin" ] || {
        echo "error: Flatpak build lacks /app/lib/hikarisub/$bin" >&2
        exit 1
    }
done

bundle=$out_dir/HikariSub-$version-linux-$arch.flatpak
rm -f "$bundle"
flatpak build-bundle "$repo" "$bundle" io.github.altqx.HikariSub --arch="$arch"
test -s "$bundle"
echo "built $(basename "$bundle")"
