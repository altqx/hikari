# Sourced by tools/perf/run-observations.sh: one JSON line per snapshot of the load, CPU pressure, temperature and the
# busiest processes. Entries in the measured workload's process tree carry "own": true, so the app it launches and the
# app's helpers never count as other work.

process_tree() { # <root pid>: that pid and its descendants as a JSON array
    [[ -n "${1:-}" ]] || { echo '[]'; return; }
    ps -e -o pid=,ppid= | awk -v root="$1" '
        { parent[$1] = $2 }
        END {
            own[root] = 1
            for (changed = 1; changed;) {
                changed = 0
                for (p in parent) if (!(p in own) && (parent[p] in own)) { own[p] = 1; changed = 1 }
            }
            printf "["; sep = ""
            for (p in own) { printf "%s%d", sep, p; sep = "," }
            print "]"
        }'
}

snapshot() { # [root pid]
    local la psi temp top tree_before tree_after
    read -r la < /proc/loadavg
    psi="$(sed -n 's/^some avg10=\([0-9.]*\).*/\1/p' /proc/pressure/cpu 2>/dev/null)"
    temp="$(sensors 2>/dev/null | grep -E '^(Tctl|Package id 0):' | head -n 1 | awk '{print $2}' | tr -d '+°C')"
    tree_before="$(process_tree "${1:-}")"
    # top's second iteration measures the last second, not the process lifetime.
    top="$(top -b -n 2 -d 1 -w 512 -o %CPU 2>/dev/null | awk '/^top -/{n++} n == 2 && $1 ~ /^[0-9]+$/ && $9+0 >= 5 {print $1 "\t" $9 "\t" $12}' | head -n 8 |
        jq -R -s '[split("\n")[] | select(length > 0) | split("\t") | {pid: (.[0] | tonumber), cpu: (.[1] | tonumber), command: .[2]}]')"
    tree_after="$(process_tree "${1:-}")"
    jq -n -c --arg at "$(date --iso-8601=ns)" --arg la "$la" --arg psi "${psi:-}" --arg temp "${temp:-}" --argjson top "${top:-[]}" \
        --argjson tree "$(jq -n -c --argjson a "$tree_before" --argjson b "$tree_after" '$a + $b | unique')" \
        '{at: $at, load1: ($la | split(" ")[0] | tonumber), load5: ($la | split(" ")[1] | tonumber), load15: ($la | split(" ")[2] | tonumber),
          cpuPressureSome10: (if $psi == "" then null else ($psi | tonumber) end), cpuTempC: (if $temp == "" then null else ($temp | tonumber) end),
          busiest: [$top[] | .pid as $p | . + {own: ($tree | any(.[]; . == $p))}]}'
}

sampler() { # <file> <stop file> <root pid>
    until [[ -e "$2" ]]; do snapshot "$3" >>"$1"; sleep 1; done
}
