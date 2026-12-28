---
name: karaoke-templater
description: Writing, explaining and fixing karaoke templates for the karaoke templater, and timing the karaoke Lines they run on. Use it for template and code Lines (Effect "template syl", "code once" and the like), .hss [karaoke] and [template] blocks, their modifiers, $variables, !expressions!, applying templates to timed karaoke Lines with \k tags, and splitting and timing syllables.
---

# Karaoke templater

The karaoke templater turns timed karaoke Lines into effect Lines. Template and code Lines are Comment Lines whose Effect starts with `template` or `code` (or `[template]` blocks in `.hss`). Each karaoke Line (timed with `\k`/`\kf`/`\ko`, or a `[karaoke]` block in `.hss`) runs through every template matching its Style. See [language reference](references/language.md) and `hikari://spec/karaoke-templates` for full syntax; consider `node-editor` (`hikari://spec/node-editor`) for deterministic visual/texture effects without Lua trust.

## Steps

1. **Read the karaoke.** Inspect karaoke Lines and Styles with `lines_find` (and `hikari://document/hss` for `.hss` `[karaoke]` blocks). Activate `karaoke` via `search_tools` and run `karaoke_check`; time untimed Lines first (below).
2. **Write the template** as a Comment Line with the karaoke Lines' Style via `document_apply` (or a `[template]` block in `.hss`). Start from one `template syl` Line and add `code` Lines only for shared helpers.
3. **Preview it.** `karaoke_template_preview` on one karaoke Line returns generated Lines without mutating the Document. Fix any `Template Line: N` or `Code Line: N` reported by `templater_failed`. On `lua_not_trusted`, ask the user to click Preview in the Template editor bar before retrying.
4. **Apply it.** `karaoke_apply_template` with the Document's revision runs the templater as one reviewable undo step (on `.hss`, templates recompile automatically).
5. **Check the result.** Inspect generated Lines and check a mid-syllable frame with `video_frame`. Always edit the template, never the generated Lines.

## Timing

1. **Split.** `karaoke_split` splits into syllables (`bySyllable: false` splits at spaces); write with `document_apply`.
2. **Time.** `karaoke_onsets` detects vocal onsets; `karaoke_snap` snaps syllable boundaries to onsets; `karaoke_time` sets exact ms ends.
3. **Align (only when asked).** `karaoke_align` invokes user-installed WhisperX or Montreal Forced Aligner (user approves every run; do not retry `missing`).
4. **Kanji & furigana.** `karaoke_kanji` transfers timed romaji syllables onto kanji (inspect any `clean: false` result); `karaoke_furigana` suggests readings.
5. Re-run `karaoke_check` before applying templates.

## Rules

- Applying again replaces the previous generated Lines — always fix the template, not generated Lines.
- Never use `io`, `os`, or `require` in template Lua; stay within the 500,000-iteration / 64 MB output limit.
- Keep `\pos` built from syllable position variables (`$scenter`/`$smiddle` or `$x`/`$y`) so syllables stay anchored.
- `\t` and `\move` times inside template text are relative to the generated Line's start after `retime()`.
- Note templater flavor (`aegisub` 2.1.7 rounds to integer px and drops 0-duration syllables; `karaok` rounds to 0.1 px and keeps 0-duration syllables; `hikari` uses `karaok` layout rules with `$variables` only and forbids Lua `!expr!`/`code` so it needs no Lua trust; `0x539` is parsed in `.hss` but not yet supported for line generation).
- Name each edit clearly, such as `"Added syllable glow template"`.
