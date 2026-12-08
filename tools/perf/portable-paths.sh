# Sourced by the perf scripts. Recorded files name no user, checkout or font folder:
# portable_paths <worktree> <sdk or ""> <file>... rewrites them in place to <worktree>, <sdk>,
# ~/.local/share/fonts/<folder>/ and ~.

regex_literal() { printf '%s' "$1" | sed 's/[][\.*^$#]/\\&/g'; }

portable_paths() {
    local worktree="$1" sdk="$2" home
    shift 2
    home="$(regex_literal "$HOME")"
    local rules=()
    [[ -n "$sdk" ]] && rules+=(-e "s#$(regex_literal "$sdk")#<sdk>#g")
    rules+=(-e "s#$(regex_literal "$worktree")#<worktree>#g"
        -e "s#$home/\.local/share/fonts/[^/,\"']*/#~/.local/share/fonts/<folder>/#g"
        -e "s#$home#~#g")
    sed -i "${rules[@]}" "$@"
}
