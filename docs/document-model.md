# Subtitle document model and format boundaries

**Accepted on 2026-09-27 in the live Wayfinder review:** the full record/interface and preservation contract below, following the earlier named product-outcome approvals. [ADR 0013](adr/0013-source-preserving-document-model.md) records the decision for [Design the subtitle document model and format boundaries](https://github.com/altqx/hikari/issues/41). Uses accepted [vocabulary](../CONTEXT.md), [architecture](architecture.md), [compatibility](compatibility.md), [typed time semantics](time-semantics.md) and [isolated Lua boundary](automation.md). This is a design contract, not an implemented parser or a passing round-trip result. Evidence: [core inventory](https://github.com/altqx/hikari/blob/5d392a10c98b97c9b2b92f4b3f9dc49cd429752c/docs/research/core-inventory.md), [corrected data inventory](https://github.com/altqx/hikari/blob/1eea34cd5db8db276f2e71cdff3f43f345cefd5b/docs/research/data-inventory.md) and [UI inventory](https://github.com/altqx/hikari/blob/6f91fd28eab4c42d2c00f848606b47585c2b6bc8/docs/research/ui-inventory.md).

## Authoritative records

| Record | Contents / invariant |
| --- | --- |
| Document | Identity, revision, ordered Sections containing ordered Records. Records distinguish Lines, Styles, Script properties and opaque/non-dialogue content. This order is authoritative; grid Line order is a projection, not a second store. |
| Line | Stable LineId; speech/sign/drawing/comment classification only where represented; original text, optional translated text, Unconfirmed, timing, style-name reference, actor, layer, margins and effect. Keep original versus absent/empty translated text distinct. Preserve raw ASS tags, commas and wraps; parsing caches never replace authored text. |
| Timing | Timed range, start-only or untimed representation, plus original frame/time lexemes and provenance. Consume the separate time/frame contract; do not invent end times, select FPS, round or clamp during structural modeling. |
| Style / Script property | Ordered records with stable identities, known typed fields and retained original spellings/unknown fields. Duplicate names/keys, missing style references and absent versus explicit values remain representable with diagnostics; never silently deduplicate or install defaults into authored data. |
| Line group / annotations | Description and contiguous member LineIds; groups nest as stacked Actor markers ([#696](https://github.com/altqx/hikari/issues/696), see [Grid operations](ux/grid-operations.md#nested-line-groups)). Explicit bookmark, Unconfirmed and imported visibility/group flags retain provenance. Collapse state is a view projection with a legacy persistence mapping. Group-breaking edits require defined command semantics, not implicit repair. |
| Source representation | Immutable input bytes, encoding/BOM/newlines, ordered raw spans, section/Format declarations, embedded Fonts/Graphics payload and source-to-record links. Untouched unknown content remains available even when no semantic decoder understands it. |

Speech/sign/drawing are user content, not a new mandatory classification field. ASS Dialogue/Comment is a format distinction. A raw non-dialogue record is not automatically an editable subtitle Line.

LineIds survive reorder, filtering and edits; duplication creates new IDs, deletion removes IDs, undo restores them. IDs are not row numbers or ASS serialization fields. IDs need only survive the open-document/undo lifetime; reload/recovery reconciliation remains explicit application design, not a legacy identity guarantee.

Application state owns selection/active/marker LineIds, Grid filters, edit drafts, targets, undo and view positions. Hidden Lines remain content; command scope explicitly supplies included IDs and hidden-line policy. Protected references cannot receive mutations. Commands change semantic records and invalidate affected raw spans/caches together; source spans never become competing mutable truth.

Application resource context owns media/keyframe/automation paths, provenance, resolved locations and missing-resource diagnostics. Preserve recognized ASS/session association fields on export; decoding handles/caches and Workspace layout are not document content. The exception, by the owner's decision (WS2-hikari-section): an ASS file's `[Hikari]` section, which a save writes the tab's arrangement into, is source the Document keeps like Script Info; changing the arrangement is not an edit. Styles belong to Documents; external Style/font catalogs retain separate readers. Existing session/autosave readers remain required; no new Project format or invented legacy autosave index.

Aegisub's per-line data (FA3, [#560](https://github.com/altqx/hikari/issues/560)) is Document content too. That covers folds, the perspective tool's outer quad and script values. An ASS file keeps it in an `[Aegisub Extradata]` section of `Data: id,key,value` lines, and each event names its entries in a `{=id=id}` block before its text. The loader keeps the section's lines as source and reads every entry into the Document, unused ones too. A Line carries its values by copy (`LineRecord::extra`) together with the ids it was loaded with, and its text never holds the block. Undo, copy and paste, duplicate and split therefore carry the values with the Line. A save keeps a Line's ids while they still name its values. Otherwise each value reuses an equal entry or gets a new id, which is added after the section's last entry; a file without the section gains one at its end, before embedded Fonts or Graphics. Unchanged files save byte for byte, which takes two deliberate differences from Aegisub's save: unused entries stay, and an id with no entry stays in its Line's block. New ids go above every id a Line names, so such a Line never gains a value it didn't have. Insert line starts the new Line without values, as Aegisub's does. The renderer's copy of a file writes no new blocks. Copied rows carry their values to other documents in a second clipboard format, `application/x-hikarisub-extradata`, which is used only when it has one row per pasted Line.

Hikari writes these keys itself (XD1, [#659](https://github.com/altqx/hikari/issues/659)). Where Aegisub 3.5 or arch1t3cht's Aegisub has a key, Hikari uses it with the same value format, so each editor reads the other's data. Hikari-only data goes under a `_hikari_` prefix. A value is written only when it differs from the default, and never holds paths, user names or secrets.

| Key | Written by | Value |
| --- | --- | --- |
| `_aegi_perspective_ambient_plane` | The perspective tool, as arch1t3cht's Aegisub does: on every edit made while Show surrounding plane is on, for each Line edited | The outer quad's four corners in script coordinates, top left first and clockwise, as `x;y` at two decimals joined by `\|`, e.g. `600.00;300.00\|1000.00;300.00\|1000.00;500.00\|600.00;500.00` |
| `_hikari_kara_source` and `_hikari_kara_from` | The karaoke templater, in its run's undo step: `_hikari_kara_source` on each karaoke Line a run generated Lines from, `_hikari_kara_from` on each generated Line | `1;` and a token of eight base32 letters (`a`–`z`, `2`–`7`), the same on a karaoke Line and the Lines generated from it, e.g. `1;k3vq7mzd`. A karaoke Line keeps its token. A new one is random, and so is the token of a karaoke Line that holds one an earlier Line also holds, as a pasted copy does. A generated Line carries no `_hikari_kara_source`, which templates copy from the karaoke Line. On load each `_hikari_kara_from` Line is generated from the first Line holding its token as `_hikari_kara_source` (`LineRecord::generatedFrom`); a malformed token links nothing |
| `_hikari_tm_order` | The Line editor in TLMode, with the translation's commit, for a translation that reads back differently without the order its runs were placed in | `1;`, a 64-bit FNV-1a hash of the translation's UTF-8 bytes as 16 lowercase hex digits, `;`, then the runs' numbers in the order they are placed, joined by `,`, e.g. `1;3a0c9e1f72b4d685;2`. It is read only while the hash matches the Line's translation |
| `_hikari_kanji_skip` | The Kanji timer, at Apply: on each romaji or kanji Line skipped, and taken off each Line paired again | `1` |

`[Aegisub Project Garbage]` stays an unknown section, kept line for line. `Document::projectGarbage` reads one of its `Key: Value` lines; `setProjectGarbage` and `removeProjectGarbage` change only that line, and a file without the section gains one after Script Info, where Aegisub writes it. Saving an ASS file writes Aegisub 3.2's keys from the tab ([#1328](https://github.com/altqx/hikari/issues/1328)), with Aegisub's names, value formats and order for keys the section doesn't have yet:

- `Audio File`, `Video File`, `Timecodes File` and `Keyframes File`: the tab's files, relative to the subtitle file with `/` separators (an absolute path when there is no relative one; dummy video and audio keep their `?dummy:` and `dummy-audio:` strings). A key is removed only when this tab closed that file; a file the tab never opened keeps its value.
- `Video AR Mode` and `Video AR Value`: `4` and the shown aspect (width / height, six decimals) when it isn't the video's own; otherwise both are removed.
- `Video Zoom Percent` and `Video Position`: the zoom and frame of the window showing the tab. A tab that no window shows keeps the file's aspect, zoom and position.
- `Scroll Position` and `Active Line`: the grid's first row and the active Line. Active Line also stays in Script Info, as HikariSub legacy writes it, with the same value.
- `Automation Scripts` moves here from Script Info; an existing Script Info copy is updated in place, and no new one is added.

Unknown keys stay ([ADR 0013](adr/0013-source-preserving-document-model.md)). On open each key is read from Project Garbage first, then from Script Info. Opening restores the aspect (modes 1–3 are 4:3, 16:9 and 2.35, mode 4 the value), the frame and the active Line when the associated video loads; the zoom is written but not restored.

On save, [Script Info] starts with `; Script generated by HikariSub v<version>` and `; https://hikarisub.org/` ([#1329](https://github.com/altqx/hikari/issues/1329)). They replace an earlier generator pair, Aegisub's or HikariSub's; other `;` lines stay.

## Legacy encodings
A subtitle file opens as it always has: its bytes are kept, and text that isn't UTF-8 shows as it reads. When the file isn't UTF-8, uchardet's answer (`legacyDetectCharset`, or a UTF-16 byte order mark) names an encoding, and the tab gets a bar ([#1214](https://github.com/altqx/hikari/issues/1214)): "… looks like Shift-JIS, not UTF-8.", with **Reopen as Shift-JIS**, **Other encoding…** and close. Close hides it for that tab until the file is opened again. No bar shows for UTF-8 or when uchardet names nothing ICU can read.

**File › Reopen with encoding…** (Global 5371) lists the detected encoding first, marked Detected, then UTF-8, UTF-16 LE and BE, Shift-JIS, GB18030, Big5, EUC-KR, Windows-1250, 1251, 1252, 1253, 1254 and 1257, ISO-8859-1, 2 and 15, and KOI8-R. Reopening reads the file through ICU into UTF-8, strictly (a byte the encoding doesn't have refuses it, and the Document stays as it was). The new Document starts modified: no byte-exact round trip is claimed, and the next save writes UTF-8. The list is a quick pick with the detected encoding selected. Reopening drops unsaved changes: the bar says so, and choosing an encoding from the list asks first when the tab has any. The encoding unit is `src/backends/text_encoding.{h,cpp}`; Import lyrics uses its reader too.

## Earlier saves
A save that replaces a file keeps the file as it was in the Recovery folder, under `saves/`, not beside the file ([#1214](https://github.com/altqx/hikari/issues/1214)). This covers Save, Save as over an existing file, and writing over a change made outside HikariSub. A save that writes the same bytes, a new file or a failed write keeps nothing. **Settings › General › Saving › Backup copies kept** (`autosave.savedCopies`, 0 to 100, default 3) is how many copies each file keeps; 0 keeps none, and a lower number applies at that file's next save. The copies are never pruned by age.

The Autosaves window lists them with the autosaves, tagged "Earlier save", one row per file with its copies newest first. **Open copy** opens one as a new unsaved Document titled "<name> (earlier save)"; Delete removes every copy of that file, and Delete older than… leaves them. The copies are a second `RecoveryStore`.

## Attachments
An ASS file carries fonts in `[Fonts]` and graphics in `[Graphics]`, each as a `fontname:` or `filename:` line followed by Aegisub's uuencoding ([#1214](https://github.com/altqx/hikari/issues/1214)). **Subtitles › Attachments…** (Global 5372, ASS only) shows the [Attachments panel](ux/attachments.md), which lists them with their type and decoded size.

- **Attach font…** and **Attach graphic…** take several files and add them in one undo step, "Attach fonts" or "Attach graphics"; fonts and images dropped together are one "Attach files" step. A font is named as Aegisub names it, with `_0` before the extension (`Noto Sans.ttf` becomes `Noto Sans_0.ttf`), and a graphic keeps its file name. The data is written in lines of 80 characters.
- **Before attaching, HikariSub asks** when a file is over 10 MB, when the attachments would total over 50 MB, or when a font's licence restricts embedding. A font is restricted when its OS/2 `fsType` has bit 1 set and neither bit 2 nor bit 3. Attach goes on with every file; the user decides.
- **Extract…** writes one attachment to a file the user names, or several to a folder under their own names. An existing file is replaced only after asking: **Replace**, **Replace all** when more files are waiting, or **Skip**. A notice then tells how many were extracted and offers **Show the folder**.
- **Remove** takes the selected attachments out in one undo step, "Remove attachment", without asking; the notice offers Undo. A section left without attachments goes.
- **Collect fonts › Attach to subtitles** attaches the fonts the active tab uses, in one "Attach fonts" step, with the same names and warnings. A font already attached under the same name is replaced in that step, or kept if the user says so ([exporting-mode.md](ux/exporting-mode.md#collect-fonts)).

A new attachment goes after the last one of its kind. A file without the section gains one at its end, after a blank line. Every other byte of the file stays: a data line that begins with `[`, which the loader reads as a section header, stays part of the attachment before it. Attached fonts are used to draw the subtitles, and the renderer's copy of the file still leaves `[Fonts]` out.

## Interfaces and ownership

Conceptual interfaces, not production declarations:

- parse(bytes, formatHint, encodingChoice) → LoadResult(Document, source, associationHints, diagnostics).
- inspectConversion(snapshot, targetFormat, timePolicy, textRole) → SavePlan(output mapping, losses, diagnostics).
- encode(snapshot, approvedPlan) → bytes + report; application file service owns destination checks and atomic replacement.
- apply(documentId, expectedRevision, explicitScope, edits) → changed IDs / diagnostics through the application transaction boundary.

Diagnostics identify severity, byte/record/field position, raw excerpt, interpretation and recovery choice. Distinguish malformed syntax, unsupported input, ambiguous decoding and missing resources. Retain undecodable bytes; fallback text/default-document behavior must match characterized legacy rules until a named departure approves replacement. A save plan is revision-bound; changing data/options invalidates it.

Use standard C++ value records, std::u8string for decoded UTF-8, byte vectors for original input, optional/variant for presence/kinds. No automatic Unicode normalization; invalid bytes stay in source storage. Qt Core conversion belongs at application adapters; QML/QObject pointers never enter core records. Container/ID encodings are internal choices, not new user behavior.

Lua IPC serializes versioned value snapshots with document/revision/run identities and explicit selection. The helper adapter exposes legacy row-indexed tables, fields and coercions; it never sees native pointers or raw C++/Qt layouts. Retain an index-to-ID mapping for each staged revision; validate returned edits against target/revision. Process isolation does not approve new script fields, marker interpretation or C06–C08 transaction semantics.

## Format boundary and review examples

Same-format saving and conversion are separate plans. Unchanged same-format save can reuse exact bytes; changed records regenerate only affected spans where encoding/structure permits. Otherwise report normalization before writing. This is the accepted preservation contract, not proof of universal byte-exact regeneration after edits.

Adapters retain:

- ASS/SSA: ordered sections, embedded/unknown data, field declarations and legacy style distinctions; SSA→ASS is an explicit conversion, with losses reported.
- SRT: cue numbers, multiline payload, whitespace and malformed/raw records alongside decoded timing.
- MicroDVD: original frame integers and missing end; timing context is explicit.
- MPL2/TMPlayer: source precision/markup and start-only semantics; quantization/end synthesis belongs to approved format/time policy.
- Plain text: physical records and absent timing, without silently adding meaningful timestamps.

Recognize TLMode pairs, generated original styles, form-feed+D and Actor markers using characterized legacy precedence. Keep source spans/diagnostics for collisions or malformed pairs; do not assume markers combine independently.

Retaining Format declarations does not approve replacing legacy positional parsing. Changed interpretation, SSA normalization and other parser fixes require separately named outcomes; raw retention alone proves neither semantic nor byte-exact parity.

1. ASS contains an unknown section between Events sections. Editing one Line should retain that section and untouched payload under approved **C03-preservation**. Existing loader can move colon records into Script Info.
2. One Line has original “Gate”, empty translation and Unconfirmed. Preserve all three; translated export states its fallback role. ASS→SRT preflight lists tag/style/group loss, row deletion/deduplication and synthesized timing separately (**C02**).
3. Session A has Audio; B omits it. Store each association's provenance; the approved **C05-audio-association** outcome prevents B from inheriting A's Audio.

## Accepted compatibility outcomes

The user approved these named outcomes and subsequently the full model on 2026-09-27. The [approved-departure ledger](compatibility-decisions.md) records the narrower defect scopes. Old/new fixtures remain required; accepting the model does not approve unlisted parser or script behavior changes.

1. **C03-preservation:** retain unknown sections/unchanged raw content on save, replacing legacy structural loss.
2. **C02-loss-preview:** use revision-bound conversion preview and explicit acceptance of listed losses, retaining the source Document. Individual conversion/parser fixes still need named outcomes.
3. **C05-audio-association:** resolve B from its own media context or none, never a preceding tab. Catalog/recovery behaviors remain unchanged pending their own dispositions.

The named outcome approvals do not approve every parser change or demonstrate byte/semantic round-trip correctness.
