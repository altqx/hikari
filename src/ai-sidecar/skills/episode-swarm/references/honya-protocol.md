# Honya Bible, `auditLine` & Live Snapshot Protocol

## Single-Writer Honya Authority

Only `glossary-bible` holds a `HonyaFilesScope` lease for:
- `PROJECT.md` — show synopsis, setting, and global localization notes.
- `GLOSSARY.md` — controlled terminology (`<!-- honya:data ... honya:data -->` JSON block + Markdown table).
- `CHARACTERS.md` — character IDs, canonical names, honorifics, pronouns, aliases, and speech style.
- `STYLE.md` — punctuation, italics, line-break style, and worked examples.

All other workers read Honya files via `translation_project` and propose additions or raise disputes on `#bible` mentioning `@glossary-bible`.

## Term Policies & Conflict Resolution

| Honya `policy` / flag | `HonyaTermPolicy` (Swarm) | Enforcement |
|---|---|---|
| `hard_locked` (or `protected: true`) | `locked` | Mandatory exact rendering; `auditLine` rejects any line missing it. |
| `do_not_translate: true` | `do_not_translate` | Source form MUST remain verbatim in translation. |
| `forbidden` / `forbidden_translations[]` | `forbidden` | `auditLine` rejects any line containing a forbidden rendering. |
| `preferred` / `context_dependent` | `preferred` | Recommended rendering; deviations require TLC/coordinator note. |

When two translators propose different renderings for the same term (or a typesetter's sign contradicts spoken dialogue):
1. Post the conflict on `#bible` mentioning `@coordinator`, with the entry and both values.
2. `glossary-bible` adjudicates using show canon / prior episodes, writes the authoritative policy (`locked` or `do_not_translate`), clears `conflict: false`, and broadcasts the decision on `#bible` mentioning affected workers (`@honya-translator-1`, `@typesetter-1`).

## Deterministic `auditLine` Gate

Every `honya-translator-*` and `tlc-editor` batch MUST satisfy `auditLine(key, source, translation, reference)` before committing:
1. **Override markers (`⟦1⟧`, `⟦2⟧`, ...):** Every source marker appears exactly once in identical order.
2. **No raw braces:** Zero `{` or `}` characters introduced into translated text outside original override blocks.
3. **Non-empty:** Non-empty source text never maps to an empty translation.
4. **Controlled terms:** Every `hard_locked`, `do_not_translate`, and `forbidden` / `forbidden_translations` rule passes with zero findings.

## `HonyaLiveSnapshot` Projection Contract

`SwarmSnapshot.honya` projects live Honya status to `SwarmProjection` and the GPUI Swarm UI:

```json
{
  "glossaryTerms": 24,
  "lockedTerms": 12,
  "characters": 8,
  "conflictCount": 0,
  "unconfirmedLines": 2,
  "auditFindings": 0,
  "auditClean": true
}
```

- `auditClean` is `true` only when `auditFindings === 0` AND `conflictCount === 0`.
- The app fills this projection; workers can't set it. Stage 4 (`muxer`) starts final release muxing only once `@qc-verifier` posted a clean controlled-term audit, unless the user explicitly overrides.
