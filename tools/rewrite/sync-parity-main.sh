#!/usr/bin/env bash
set -euo pipefail

remote="origin"
dry_run=0
repo=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run)
      dry_run=1
      shift
      ;;
    --remote)
      remote="$2"
      shift 2
      ;;
    --repo)
      repo="$2"
      shift 2
      ;;
    -h|--help)
      echo "Usage: $0 [--dry-run] [--remote <name>] [--repo <path>]"
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

if [[ -z "$repo" ]]; then
  repo="$(git rev-parse --show-toplevel)"
fi

git -C "$repo" fetch --quiet "$remote" main --tags
git -C "$repo" rev-parse --verify --quiet qt-final >/dev/null || {
  echo "error: qt-final tag is missing after fetch" >&2
  exit 1
}

base_sha="$(git -C "$repo" rev-parse "${remote}/main")"
tmp_wt="$(mktemp -d)"
cleanup() {
  git -C "$repo" worktree remove --force "$tmp_wt" >/dev/null 2>&1 || true
  rm -rf "$tmp_wt"
}
trap cleanup EXIT

git -C "$repo" worktree add --quiet --detach "$tmp_wt" "$base_sha"

count_rows() {
  python3 -B - "$1" <<'PY'
import sys
from pathlib import Path
root = Path(sys.argv[1])
sys.path.insert(0, str(root / "tools" / "rewrite"))
import generate_parity as gp
_, existing = gp.load_parity_row_keys(root / "docs" / "rewrite" / "parity.md")
print(sum(1 for v in existing.values() if not v.strip().upper().startswith("DROP")))
PY
}

before_rows="$(count_rows "$tmp_wt")"

python3 -B "$tmp_wt/tools/rewrite/generate_parity.py" --git-ref qt-final --sync-rust --write
python3 -B "$tmp_wt/tools/rewrite/generate_parity.py" --git-ref qt-final --sync-rust --check

status_out="$(git -C "$tmp_wt" status --porcelain --untracked-files=all)"
if [[ -z "$status_out" ]]; then
  echo "Sync parity checklist: +0 rows (${before_rows} total; already up to date at ${base_sha:0:9})"
  exit 0
fi

bad_paths="$(awk '{ p = substr($0, 4); if (p != "docs/rewrite/parity.md") print $0 }' <<< "$status_out")"
if [[ -n "$bad_paths" ]]; then
  echo "error: refusing to commit because files other than docs/rewrite/parity.md changed:" >&2
  echo "$bad_paths" >&2
  exit 1
fi

after_rows="$(count_rows "$tmp_wt")"
delta=$((after_rows - before_rows))
if (( delta >= 0 )); then
  delta_fmt="+${delta}"
else
  delta_fmt="${delta}"
fi

git -C "$tmp_wt" add -- docs/rewrite/parity.md
git -C "$tmp_wt" commit --quiet -m "Sync parity checklist"

committed_files="$(git -C "$tmp_wt" diff-tree --no-commit-id --name-only -r HEAD)"
if [[ "$committed_files" != "docs/rewrite/parity.md" ]]; then
  echo "error: unexpected files in commit: $committed_files" >&2
  exit 1
fi

new_sha="$(git -C "$tmp_wt" rev-parse --short=9 HEAD)"
echo "Sync parity checklist: ${delta_fmt} rows (${before_rows} -> ${after_rows}) [${base_sha:0:9} -> ${new_sha}]"

if (( dry_run )); then
  echo "dry-run: skipped push to ${remote}/main"
  exit 0
fi

git -C "$tmp_wt" push --force-with-lease="refs/heads/main:${base_sha}" "$remote" HEAD:refs/heads/main
