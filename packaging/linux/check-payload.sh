#!/bin/sh
# Fails when an ELF file needs glibc above --min-glibc or has a run path that is not $ORIGIN-relative, or a file
# matches a glob of packaging/linux/appimage/host-libs.txt (never bundled).
#
#   check-payload.sh --min-glibc <version> [--max-glibcxx <version>] <dir>...
set -euf
LC_ALL=C
export LC_ALL

here=$(cd "$(dirname "$0")" && pwd)
host_list=$here/appimage/host-libs.txt
min_glibc=''
max_glibcxx=''
while [ $# -gt 0 ]; do
    case "$1" in
        --min-glibc) min_glibc=$2; shift 2 ;;
        --max-glibcxx) max_glibcxx=$2; shift 2 ;;
        *) break ;;
    esac
done
[ -n "$min_glibc" ] && [ $# -ge 1 ] || { echo "usage: $0 --min-glibc <version> [--max-glibcxx <version>] <dir>..." >&2; exit 2; }

status=0
elves=$(mktemp)
optional_elves=$(mktemp)
trap 'rm -f "$elves" "$optional_elves"' EXIT
for dir in "$@"; do
    find "$dir" -type f | while IFS= read -r f; do
        if [ "$(od -An -tx1 -N4 "$f" 2>/dev/null | tr -d ' \n')" = 7f454c46 ]; then
            if [ "${f##*/}" = libhikari_webview.so ]; then
                printf '%s\n' "$f" >> "$optional_elves"
            else
                printf '%s\n' "$f" >> "$elves"
            fi
        fi
    done
done
[ -s "$elves" ] || { echo "error: no ELF files under $*" >&2; exit 1; }

check_ceiling() {
    list=$1 prefix=$2 floor=$3 label=$4
    top=$(tr '\n' '\0' < "$list" | xargs -0 objdump -T 2>/dev/null | grep -o "${prefix}_[0-9.]*" | sed "s/${prefix}_//" |
        sort -uV | tail -1)
    if [ -n "$top" ] && [ "$(printf '%s\n%s\n' "$top" "$floor" | sort -V | tail -1)" != "$floor" ]; then
        echo "error: the $label needs ${prefix}_$top, above the floor $floor:" >&2
        while IFS= read -r f; do
            objdump -T "$f" 2>/dev/null | grep -q "${prefix}_$top" && echo "  $f" >&2
        done < "$list"
        status=1
    fi
    echo "$label ceiling: ${prefix}_${top:-none} (floor $floor)"
}

check_ceiling "$elves" GLIBC "$min_glibc" payload
if [ -s "$optional_elves" ]; then
    check_ceiling "$optional_elves" GLIBC 2.35 'optional web view add-on'
fi
if [ -n "$max_glibcxx" ]; then
    check_ceiling "$elves" GLIBCXX "$max_glibcxx" payload
fi

cat "$elves" "$optional_elves" | while IFS= read -r f; do
    readelf -dW "$f" 2>/dev/null | sed -n 's/.*(R\(UN\)\{0,1\}PATH).*\[\(.*\)\]/\2/p' | tr ':' '\n' |
    while IFS= read -r entry; do
        case "$entry" in
            '$ORIGIN'|'$ORIGIN/'*|'${ORIGIN}'|'${ORIGIN}/'*) ;;
            *) echo "error: $f has the run path entry '$entry'" >&2; echo bad ;;
        esac
    done
done | grep -q bad && status=1

globs=$(grep -v '^[[:space:]]*#' "$host_list" | grep -v '^[[:space:]]*$')
for dir in "$@"; do
    find "$dir" \( -type f -o -type l \) -name '*.so*'
done | while IFS= read -r f; do
    name=${f##*/}
    for g in $globs; do
        # shellcheck disable=SC2254
        case "$name" in
            $g) echo "error: $f is on the host list ($g) and must not be bundled" >&2; echo bad ;;
        esac
    done
done | grep -q bad && status=1

[ $status -eq 0 ] && echo "payload checks passed: $*"
exit $status
