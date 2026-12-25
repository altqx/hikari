# Bulk Editing Patterns & ASS Tag Safety

## Safe ASS Tag Rewriting

- An ASS Line consists of alternating `{override_block}` segments and visible text.
- Never run naive regexes across the whole `text` string when editing visible words — you can corrupt `\fn`, `\1c`, or `\clip(...)` arguments. Split or match outside `{...}` only.
- Inside `\t(t1,t2,accel,\tags)`: do not strip closing `)` or nest `\t(...)` inside `\t(...)`.
- Preserve `\h` (hard space) and `\N` / `\n` (line breaks); never replace `\N` with a literal newline `\n`.
- Preserve `\p1`..`\p0` vector drawing coordinates untouched during text/punctuation cleanups.

## Choosing Batch Boundaries

- **Document edits (`document_apply`):** Batch 30–60 related Line edits per call so the payload stays compact and the user's AI Review queue groups them logically (e.g. `"Shift Act 2 timing +1250ms"`, `"Normalize Sign_Board blur"`).
- **`.hss` awareness:** Read `blocks_list` or `hikari://document/hss` first. Do not manually edit generated Lines (`kind: "generated"`): modify their source `[karaoke]`, `[template]`, `[graph]`, `[effect]`, or `[motion]` block instead, or bake first (`generated_bake`).

## Minimal `automation_run` Template

When a transform genuinely requires looping over hundreds of Lines with custom Lua logic:

```lua
script_name = "Shift Act 2 Dialogue"
script_description = "Shifts dialogue lines after 11:30 by +1250ms."

local function shift_act2(subs, sel)
    local cutoff = 11 * 60 * 1000 + 30 * 1000
    for i = 1, #subs do
        local line = subs[i]
        if line.class == "dialogue" and not line.comment and line.start_time >= cutoff then
            line.start_time = line.start_time + 1250
            line.end_time = line.end_time + 1250
            subs[i] = line
        end
    end
end

aegisub.register_macro(script_name, script_description, shift_act2)
```

Keep macros short, pure over `subs`, with zero filesystem or shell calls so the user can audit and approve them quickly.
