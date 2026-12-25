# Honya Project Workflow & Tag Transfer Rules

## Honya Project Files (`translation_project`)

HikariSub shares Honya's four Markdown + embedded JSON (`<!-- honya:data ... honya:data -->`) project files:

- **`PROJECT.md`:** Show synopsis, setting, and global localization notes.
- **`GLOSSARY.md`:** Controlled terminology with explicit policies:
  - `hard_locked`: MUST use the exact canonical target rendering.
  - `forbidden` / forbidden renderings: NEVER use the banned translation.
  - `do_not_translate` ("keep as is"): leave untouched in the target text.
- **`CHARACTERS.md`:** Character names, relationships, speech register, honorific usage, pronouns, and catchphrases.
- **`STYLE.md`:** House punctuation, italics, ellipsis, capitalization, and worked before/after examples.

Never contradict locked glossary entries or established character voice; if a new recurring name/term appears, note it in your reply so the user can add it to the glossary.

## Override Tag & Marker Transfer

- **Single leading block (`{\i1}Line`):** Keep at the start of the translated text.
- **Inline paired toggles (`Normal {\i1}emphasized{\i0} end`):** Wrap the exact translated equivalent of `emphasized`, keeping both opening and closing tags in matching order.
- **Never introduce unmatched `{` or `}`** or drop a tag block silently.
- **Multi-clause `\N` splits:** Balance top and bottom line lengths naturally (prefer bottom-heavy or syntactic clause breaks; never orphan articles/prepositions).

## Quality Checks Before Committing

1. Every source Line in the pass is answered with its exact Line ID.
2. Zero stray braces `{`/`}` outside original override blocks.
3. No glossary `forbidden` hits; all `hard_locked` terms rendered verbatim.
4. No cross-scene drift in names, titles, or honorifics.
