#!/bin/sh
# Installs rustup from the pinned rustup-init when no rustup is on PATH or in $CARGO_HOME/bin, then the toolchain
# rust-toolchain.toml pins, with its components and targets. Prints the bin folder to put on PATH.
# An existing rustup is used as it is, so a distro rustup with self-update off works too.
#
#   tools/rust/install-rustup.sh
set -eu

RUSTUP_VERSION=1.29.3
RUSTUP_INIT_SHA256_X86_64=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
RUSTUP_INIT_SHA256_AARCH64=9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282

root=$(cd "$(dirname "$0")/../.." && pwd)
CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}
export CARGO_HOME
PATH="$CARGO_HOME/bin:$PATH"

if ! command -v rustup >/dev/null 2>&1; then
    case "$(uname -m)" in
        x86_64)
            triple=x86_64-unknown-linux-gnu
            sha256=$RUSTUP_INIT_SHA256_X86_64 ;;
        aarch64)
            triple=aarch64-unknown-linux-gnu
            sha256=$RUSTUP_INIT_SHA256_AARCH64 ;;
        *) echo "install-rustup.sh: no pinned rustup-init for $(uname -m)" >&2; exit 1 ;;
    esac
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    curl -fsSL --retry 3 -o "$tmp/rustup-init" \
        "https://static.rust-lang.org/rustup/archive/$RUSTUP_VERSION/$triple/rustup-init"
    echo "$sha256  $tmp/rustup-init" | sha256sum -c - >/dev/null
    chmod +x "$tmp/rustup-init"
    "$tmp/rustup-init" -y -q --no-modify-path --profile minimal --default-toolchain none >&2
fi

toml_value() {
    sed -n "s/^$1 = //p" "$root/rust-toolchain.toml" | tr -d '[]" \r' | tr ',' "$2"
}
channel=$(toml_value channel ' ')
components=$(toml_value components ',')
targets=$(toml_value targets ',')
cd "$root"
rustup toolchain install "$channel" --profile "$(toml_value profile ' ')" --component "$components" \
    --target "$targets" >&2
{ rustup --version; rustc --version; cargo --version; } >&2
dirname "$(command -v rustup)"
