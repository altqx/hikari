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

top=$(tr '\n' '\0' < "$elves" | xargs -0 objdump -T 2>/dev/null | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' |
    sort -uV | tail -1)
if [ -n "$top" ] && [ "$(printf '%s\n%s\n' "$top" "$min_glibc" | sort -V | tail -1)" != "$min_glibc" ]; then
    echo "error: the payload needs GLIBC_$top, above the floor $min_glibc:" >&2
    while IFS= read -r f; do
        objdump -T "$f" 2>/dev/null | grep -q "GLIBC_$top" && echo "  $f" >&2
    done < "$elves"
    status=1
fi
echo "glibc ceiling: GLIBC_${top:-none} (floor $min_glibc)"

if [ -s "$optional_elves" ]; then
    addon_floor=2.35
    addon_top=$(tr '\n' '\0' < "$optional_elves" | xargs -0 objdump -T 2>/dev/null | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' |
        sort -uV | tail -1)
    if [ -n "$addon_top" ] && [ "$(printf '%s\n%s\n' "$addon_top" "$addon_floor" | sort -V | tail -1)" != "$addon_floor" ]; then
        echo "error: optional web view add-on needs GLIBC_$addon_top, above floor $addon_floor" >&2
        status=1
    fi
    echo "optional web view add-on glibc ceiling: GLIBC_${addon_top:-none} (floor $addon_floor)"
fi

if [ -n "$max_glibcxx" ]; then
    top_cxx=$(tr '\n' '\0' < "$elves" | xargs -0 objdump -T 2>/dev/null | grep -o 'GLIBCXX_[0-9.]*' | sed 's/GLIBCXX_//' |
        sort -uV | tail -1)
    if [ -n "$top_cxx" ] && [ "$(printf '%s\n%s\n' "$top_cxx" "$max_glibcxx" | sort -V | tail -1)" != "$max_glibcxx" ]; then
        echo "error: the payload needs GLIBCXX_$top_cxx, above the floor $max_glibcxx:" >&2
        while IFS= read -r f; do
            objdump -T "$f" 2>/dev/null | grep -q "GLIBCXX_$top_cxx" && echo "  $f" >&2
        done < "$elves"
        status=1
    fi
    echo "libstdc++ ceiling: GLIBCXX_${top_cxx:-none} (floor $max_glibcxx)"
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
