#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -eq 0 ]; then
    echo "usage: $0 <package>..." >&2
    exit 2
fi

apt_bin=${HIKARI_APT_GET:-apt-get}
if [ "${HIKARI_APT_SUDO+x}" = "x" ]; then
    sudo_bin=$HIKARI_APT_SUDO
elif [ "$(id -u)" -eq 0 ]; then
    sudo_bin=''
else
    sudo_bin='sudo'
fi
attempts=${HIKARI_APT_ATTEMPTS:-3}
backoff=${HIKARI_APT_BACKOFF:-5}

run_apt() {
    if [ -n "$sudo_bin" ]; then
        "$sudo_bin" env DEBIAN_FRONTEND=noninteractive "$apt_bin" "$@"
    else
        DEBIAN_FRONTEND=noninteractive "$apt_bin" "$@"
    fi
}

attempt=1
while [ "$attempt" -le "$attempts" ]; do
    echo "apt-install: attempt ${attempt}/${attempts}: apt-get update" >&2
    if run_apt update -o Acquire::Retries=3; then
        echo "apt-install: attempt ${attempt}/${attempts}: installing $*" >&2
        if run_apt install -y --no-install-recommends -o Acquire::Retries=3 "$@"; then
            exit 0
        fi
        echo "apt-install: attempt ${attempt}/${attempts}: apt-get install failed" >&2
    else
        echo "apt-install: attempt ${attempt}/${attempts}: apt-get update failed" >&2
    fi

    if [ "$attempt" -lt "$attempts" ]; then
        delay=$((attempt * backoff))
        echo "apt-install: retrying in ${delay}s" >&2
        sleep "$delay"
    fi
    attempt=$((attempt + 1))
done

echo "apt-install: failed after ${attempts} attempts for: $*" >&2
exit 1
