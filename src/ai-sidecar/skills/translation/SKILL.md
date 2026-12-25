---
name: translation
description: Translating subtitles from one language to another, or checking a translation with Honya project glossaries and character bibles. Use it to translate Lines, keep names, terms and character voice consistent, preserve ASS override tags and line breaks, and keep lines readable within CPS limits.
---

# Translation

A subtitle translation carries meaning, tone, and character voice in words a viewer can comfortably read in the Line's duration. See [Honya workflow & tag transfer](references/honya-workflow.md) for glossary locks, character sheets, and tag placement rules.

## Steps

1. **Load project references and scene context.**
   - Activate `translate` via `search_tools` and call `translation_project` to read `PROJECT.md`, `GLOSSARY.md`, `CHARACTERS.md`, and `STYLE.md` when a Honya folder is linked.
   - Read surrounding Lines with `lines_list` (noting `actor` / `speaker` and earlier translated episodes/scenes) before translating.
2. **Lock terms and voice.** Enforce every `hard_locked`, `forbidden`, and `do_not_translate` glossary rule. Match each character's established pronouns, register, honorifics, and verbal habits; ask the user when an unsettled choice matters.
3. **Translate in scene passes** (30–60 Lines per atomic `document_apply` named for the user, e.g. `"Translated Lines 1–48"`):
   - In Translation mode (`translation` field active), write ONLY `translation` and leave `text` (the source) untouched; mark genuinely uncertain lines `unconfirmed: true`.
   - Otherwise replace `text`, unless the user asks to preserve the original as a Comment Line.
4. **Audit the pass.** Re-read translated Lines to verify glossary consistency, character voice, CPS/line-length bounds, and intact ASS tags and `\N` breaks.

## Rules

- Keep every `{...}` override block verbatim and place it immediately before the corresponding words in the target language. Keep `\N` breaks at natural phrase boundaries.
- Target ≤ 17–20 CPS and at most 2 rows of ~42 characters; tighten wording before ever changing timings.
- Never alter `start`, `end`, `style`, `actor`, or `effect` unless asked.
- Leave Comment Lines, karaoke template/code Lines, generated Lines, and non-source-language Lines untouched.
- Translate onscreen signs and songs only when asked (they usually need typesetting or timing too).
- Translate idioms, jokes, and wordplay into natural target-language equivalents; report tricky choices in your reply instead of embedding notes inside subtitle text.
