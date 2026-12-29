#!/usr/bin/env bash
# Verifies a release file and its .minisig against the pinned release key (or an explicit pubkey file for dry runs)
# and trusted comment "hikarisub <tag> <file>".
#
#   tools/release/verify-release-signature.sh <minisign> <file> <sig> <tag> [<pubkey-file>]
set -euo pipefail

if [[ $# -lt 4 || $# -gt 5 ]]; then
  echo "usage: $0 <minisign> <file> <sig> <tag> [<pubkey-file>]" >&2
  exit 2
fi
minisign=$1 file=$2 sig=$3 tag=$4 pubkey_file=${5-}

# Owner's minisign public keys (key id A97C7A20EFD98999, ADR 0027).
release_keys=(
  "RWSZidnvIHp8qW7ynpUV8iDc/FH3riGpLuA+tz6zSeqwE3Q9Y+jmY5TH"
)

expected="Trusted comment: hikarisub $tag $(basename "$file")"
if [[ -n "$pubkey_file" ]]; then
  key_flag=-p keys=("$pubkey_file") against=$pubkey_file
else
  key_flag=-P keys=("${release_keys[@]}") against="trusted release keys"
fi

for key in "${keys[@]}"; do
  if out=$("$minisign" -V "$key_flag" "$key" -m "$file" -x "$sig" 2>&1); then
    if grep -Fxq "$expected" <<< "$out"; then
      exit 0
    fi
    echo "::error::$(basename "$file"): trusted comment did not match '$expected'" >&2
    exit 1
  fi
done

echo "::error::$(basename "$file"): signature failed verification against $against" >&2
exit 1
