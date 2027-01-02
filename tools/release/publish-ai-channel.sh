#!/usr/bin/env bash
# Uploads the AI sidecar's assets to the ai-channel release, then the signed manifest (ADR 0031):
#   tools/release/publish-ai-channel.sh <version> <built> <signing>
# Uploads are tried again. If the manifest still can't be replaced, or the job is stopped meanwhile, the one that
# was published goes back: gh deletes an asset before it uploads the new one, and apps find no update without it.
# HIKARI_PUBLISH_BACKOFF is the first wait between tries in seconds.
set -euo pipefail

version=${1:?usage: publish-ai-channel.sh <version> <built> <signing>}
built=${2:?usage: publish-ai-channel.sh <version> <built> <signing>}
signing=${3:?usage: publish-ai-channel.sh <version> <built> <signing>}
channel=ai-channel
manifest=(hikari-ai-update.json hikari-ai-update.json.minisig)
tries=5

published=$(mktemp -d)
can_restore=false
is_replacing=false

retry() {
    local wait=${HIKARI_PUBLISH_BACKOFF:-5} try
    for (( try = 1; try <= tries; try++ )); do
        "$@" && return 0
        (( try < tries )) || break
        echo "::warning::try $try of $tries failed: $*" >&2
        sleep "$wait"
        wait=$(( wait * 2 ))
    done
    echo "::error::failed $tries times: $*" >&2
    return 1
}
reads_back() {
    local got
    got=$(gh release view "$channel" --json assets --jq ".assets[] | select(.name == \"$(basename "$1")\") | .digest") &&
        [[ "$got" == "sha256:$(sha256sum < "$1" | cut -d' ' -f1)" ]]
}
put() {
    reads_back "$1" || { gh release upload "$channel" "$1" --clobber && reads_back "$1"; }
}
finish() {
    local status=$? name
    trap - EXIT
    trap '' INT TERM
    if [[ $is_replacing == true ]]; then
        if [[ $can_restore == true ]]; then
            echo "::warning::Putting the published manifest back."
            for name in "${manifest[@]}"; do
                retry put "$published/$name" || echo "::error::$channel has no valid $name, so apps find no AI update. Run this job again."
            done
        else
            echo "::error::$channel has no valid manifest, so apps find no AI update. Run this job again."
        fi
    fi
    rm -rf "$published"
    exit "$status"
}
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if ! gh release view "$channel" > /dev/null 2>&1; then
    gh release create "$channel" --target "$GITHUB_SHA" --latest=false --title "HikariSub AI components" --notes ""
fi
list_assets() {
    assets=$(gh release view "$channel" --json assets --jq '.assets[].name')
}
retry list_assets
if grep -qxF "${manifest[0]}" <<< "$assets"; then
    retry gh release download "$channel" --dir "$published" --pattern "${manifest[0]}" --clobber
    live=$(jq -r .version "$published/${manifest[0]}")
    newest=$(printf '%s\n%s\n' "$live" "$version" | sort -V | tail -n 1)
    if [[ "$newest" == "$live" ]] && ! cmp -s "$published/${manifest[0]}" "$signing/${manifest[0]}"; then
        echo "::error::ai-v$version is not newer than the published ai-v$live."
        exit 1
    fi
    if grep -qxF "${manifest[1]}" <<< "$assets"; then
        retry gh release download "$channel" --dir "$published" --pattern "${manifest[1]}" --clobber
        can_restore=true
    fi
fi

mapfile -t uploads < "$signing/uploads.txt"
for name in "${uploads[@]}"; do
    retry put "$built/$name"
done
is_replacing=true
for name in "${manifest[@]}"; do
    retry put "$signing/$name"
done
is_replacing=false
