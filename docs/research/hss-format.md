# A subtitle source format (`.hss`): prior art for text, diffs and merges

Researched 2026-12-01 for [#859](https://github.com/altqx/hikari/issues/859), HikariSub's own subtitle source format. The format must hold everything the app edits, be easy to diff, merge and hand-edit, compile to ASS byte-stably and to SRT, WebVTT, TTML and srv3, and import ASS losslessly. This note covers:

- ASS as the baseline, and how Aegisub stores its extra data;
- how other timed-text formats handle ids, styles, metadata and versions;
- what makes a text format merge well in Git, with a small experiment;
- candidate syntaxes and their C++ parsers;
- text markup inside events;
- versioning, byte-stable output and Git hooks.

It ends with the open choices. It does not make them. Repo paths are at main `a6d62e58e`.

Sources. Source links pin these commits. Each prefix stands for the URL after it.

- `A/` Aegisub v3.5.1 (`088ca6caa`): `https://github.com/TypesettingTools/Aegisub/blob/088ca6caa878209e279871f8897273f49342372b/`
- `AF/` arch1t3cht's Aegisub, `feature` at `2cdf00436` (2026-12-01): `https://github.com/arch1t3cht/Aegisub/blob/2cdf00436027383d0c7680e79890af13ef60f935/`
- `LA/` libass `841c52561` (the same commit as [source-control.md](source-control.md)): `https://github.com/libass/libass/blob/841c52561c39df6767e3948efa8e5307efb11f1f/`
- `G/` godot-docs `master` at `a2772d72d`: `https://github.com/godotengine/godot-docs/blob/a2772d72d17da9186e374e348a15a7f6d0d80b2a/`
- `J/` Jupyter enhancement proposals `master` at `6e4edce44`: `https://github.com/jupyter/enhancement-proposals/blob/6e4edce4445bd6d4cbd57741723d33f27a57cc4f/`
- `K/` KDL spec repo at `89c1087d5`: `https://github.com/kdl-org/kdl/blob/89c1087d5e7f530de328f18b6a0fad54ca8ea227/`
- `TL/` TOML spec at tag `1.1.0`: `https://github.com/toml-lang/toml/blob/1.1.0/`
- `TP/` toml++ at `efd80e033` (v3.5.1 is the latest release): `https://github.com/marzer/tomlplusplus/blob/efd80e03356af65c7d4e61c56ffb326b34f8d0f4/`
- `CK/` ckdl at `c9c33fe64` (release 1.0): `https://github.com/tjol/ckdl/blob/c9c33fe64446287215e80705545139d92a48f829/`
- `YC/` yaml-cpp at `f473f3bdf` (latest release 0.9.0): `https://github.com/jbeder/yaml-cpp/blob/f473f3bdfed25271ebd3d268caedc1b0b7f5ff50/`
- `NJ/` nlohmann/json at `322063822` (latest release v3.12.0): `https://github.com/nlohmann/json/blob/322063822f66533bb81ef8e938fd07e5f6394917/`
- `RY/` Ryu at `4c0618b0e`: `https://github.com/ulfjack/ryu/blob/4c0618b0e44f7ef027ebae05d2cc7812048f7c8f/`
- `NF/` Netflix ttal-dapt-conv at `d34cea7c2`: `https://github.com/Netflix/ttal-dapt-conv/blob/d34cea7c2f98837ce67309641059e88b805ccbc1/`
- Specs and vendor docs (w3.org, yaml.org, toml.io, json5.org, json-schema.org, rfc-editor.org, git-scm.com, docs.unity.com, dev-docs.kicad.org, fountain.io, lilypond.org, nbformat and nbdime readthedocs, opentimelineio readthedocs, matroska.org, support.google.com, tech.ebu.ch, figma.com, reproducible-builds.org, apache.org, eel.is) were fetched on 2026-12-01.

The ASS v4.00+ spec has no first-party home: the SSA author's site (`eswat.demon.co.uk`) is gone. This note cites a mirror of the Word file, `ass-specs.doc` by Kotus, last saved by Gabest in June 2002 ([mirror](http://moodub.free.fr/video/ass-specs.doc)). libass and Aegisub source back up its claims where they matter. YouTube's srv3 has no public spec (§2.4), so it is described from the app's port of YTSubConverter. gnu.org did not answer on 2026-12-01, so the FSF licence list is not cited (§4.7).

No binaries from the clones were run. The merge experiment in §3.1 used the local `git` 2.56.1.

---

## 0. Summary

- **Git merges line by line, and any two changes on the same or adjacent lines conflict.** One unchanged line between two edits is enough for a clean merge (§3.1 experiment). That single rule decides most of the layout choices below.
- **ASS is close to merge-hostile.** Each event is one long comma-separated line, so two edits to different fields of the same event always conflict. Both branches appending events at the end conflict. Aegisub's `[Aegisub Extradata]` ids come from a counter, so two branches that both add data will conflict there too (§1).
- **Formats built for version control converge on the same moves.** Each record gets a stable id that is not its position (Godot `unique_id`, Unity `&fileID`, KiCad UUIDs, Jupyter cell `id`, Netflix TTAL UUID keys). Only non-default values are written (Godot). File counters are removed (Godot deprecated `load_steps` in 4.6). The file carries a format version (Godot `format=3`, KiCad `version YYYYMMDD`, nbformat major/minor, OTIO per-type `Name.N`) (§3, §6).
- **Where the format alone was not enough, tools added semantic merge drivers.** Examples are UnityYAMLMerge and nbdime. Both drivers are set up in git config, not in the repository, so a fresh clone does not have them (§8).
- **Every syntax has a trap for ASS text.** TOML basic strings reject `\N`: unknown escapes are errors. YAML double-quoted `\N` decodes to U+0085. JSON has no multi-line strings. KDL v2 forbids literal bidi controls (U+200E/F, U+202A–E, U+2066–9) anywhere, even in raw strings. A custom line format has no such trap, but needs its own parser and escaping rules (§4).
- **C++ parsers under GPL-3-compatible licences exist for all candidates.** toml++ (MIT) is already in the app at 3.4.0 through vcpkg, and 3.5.1 supports TOML 1.1. ckdl/kdlpp (MIT) support KDL 2.0, but have no vcpkg port and give no line or column in parse errors. yaml-cpp and nlohmann/json are MIT and in vcpkg. None of these keeps comments in its DOM, so a load-and-save round trip drops comments (§4.7).
- **Byte-stable output needs fixed rules, not a library default.** Examples: sorted or schema-ordered keys, shortest round-trip floats (C++17 `std::to_chars` guarantees this), LF and a final newline. RFC 8785 is a worked example for JSON. toml++ tables are `std::map`, so keys come out sorted by byte order whatever the input order (§7).

---

## 1. ASS as the baseline

### 1.1 The shape of the file

- **Sections and line descriptors.** "Scripts are plain (DOS) text files." The script is "divided into ini file style sections", but "SSA scripts are not true Windows .ini files". "Most lines in each section begin with ... a 'line descriptor'" ending in a colon ([ASS spec](http://moodub.free.fr/video/ass-specs.doc) §1).
- **Comma-separated fields.** "The information fields in each line are separated by a commas. This makes it illegal to use commas in character names and style names" (same, §1 rule 3).
  - Aegisub writes a comma in Style, Actor or Effect as `;` (`A/src/ass_dialogue.cpp#L153-L161`).
- **One line per entry.** "Lines cannot be split. Each entry in a script contains all its information in a single line" (spec §1 rule 6).
  - Aegisub drops `\r` and `\n` from the text when writing (`A/src/ass_dialogue.cpp#L163-L190`).
- **Text is the last field.** "The last field will always be the Text field, so that it can contain commas" (spec, `[Events]`).
  - libass copies everything after the last named field as `Text`. It trims trailing `\r`, `\t` and spaces (`LA/libass/ass.c#L481-L511`).
- **Fields are positional, named by a `Format:` line.** The Format line "allows new fields to be added to the script format in future, and yet allow old versions of the software to read the fields it recognises - even if the field order is changed" (spec, `[V4+ Styles]` and `[Events]`).
  - libass defaults to `Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text` when no Format line is present (`LA/libass/ass.c#L49-L51`).
- **Unknown lines are dropped, not kept.** "SSA will discard any lines it doesn't understand" (spec §1 rule 5). This is SSA's forward-compatibility story. It loses data instead of keeping it.
- **Order and layers.** "SSA does not care what order events are entered in" (spec §1 rule 4). But:
  - "Higher numbered layers will be drawn over the lower numbered" (spec, Layer field).
  - Within a layer, libass breaks ties by `ReadOrder`, which is the file order (`LA/libass/ass_render.c#L3100-L3112`).
  - So file order is visible output for events that overlap on one layer. A format that sorts events freely would change the rendering.

### 1.2 `[Aegisub Project Garbage]`

- Aegisub writes these keys only when they are non-empty or non-zero (`A/src/subtitle_format_ass.cpp#L90-L112`):
  - script and filter state: `Automation Scripts`, `Export Filters`, `Export Encoding`, `Last Style Storage`;
  - media paths: `Audio File`, `Video File`, `Timecodes File`, `Keyframes File`;
  - `Video AR Mode` and `Video AR Value`.
- With the "Save UI State" option on, it also writes `Video Zoom Percent`, `Scroll Position`, `Active Line` and `Video Position` (`#L106-L111`). These change whenever the user scrolls or seeks, so a save with no content change still produces a diff.
- The reader also accepts older `Aegisub Active Line` and `Aegisub Video Position` spellings (`A/src/ass_parser.cpp#L59-L66`).
- Each save writes `; Script generated by Aegisub <version>` into `[Script Info]` (`A/src/subtitle_format_ass.cpp#L68`). Two people on different Aegisub builds therefore change that line on every save.

### 1.3 `[Aegisub Extradata]`

- **Line format.** `Data: <id>,<key>,<type><value>` (`A/src/subtitle_format_ass.cpp#L125-L150`).
  - The key is "inline_string" encoded: bytes `0x00–0x1F`, `#`, `,`, `:` and `|` become `#XX` hex (`A/libaegisub/ass/string_codec.cpp#L44-L54`).
  - The value is either `e` plus the same encoding, or `u` plus Aegisub's uuencoding (§1.4) without line breaks. It uses `u` when escaping would grow the value more than uuencoding would (`#L139-L147`).
- **Parsing.** The parser matches `Data:\s*(\d+),([^,]+),(.)(.*)`. An unknown type letter gives an empty value (`A/src/ass_parser.cpp#L214-L240`).
- **How events refer to it.** An event's text starts with `{=id=id…}` (`A/src/ass_dialogue.cpp#L120-L140`), and the writer puts that block back before the text (`#L176-L183`).
- **Ids are a file counter.**
  - `next_extradata_id` is kept at least one above the largest id read (`A/src/ass_parser.cpp#L236-L238`).
  - `AddExtradata` reuses an id when key and value match exactly. Otherwise it takes the next counter value (`A/src/ass_file.cpp#L252-L261`).
  - `CleanExtradata` drops entries no event uses and keeps one id per key per event (`A/src/ass_file.cpp#L297-L330`).
  - So two branches that each add a new value both take the same next id, with different contents. Git sees an id clash in an appended block (§3.1 case "extradata counter").
- **Who writes what.**
  - arch1t3cht's Aegisub stores folds as `_aegi_folddata` with value `side;collapsed;id`, written on the start and end lines of each fold (`AF/src/fold_controller.cpp#L30`, `#L56-L57`).
  - HikariSub reads and writes the same section. It uses Aegisub's keys where they exist and a `_hikari_` prefix otherwise, for example `_hikari_kara_source`/`_hikari_kara_from` and `_hikari_tm_order` ([document-model.md](../document-model.md)).
  - The app also writes a `[Hikari]` section with the tab's arrangement, by the owner's decision (same file).

### 1.4 `[Fonts]` and `[Graphics]`

- Each embedded file starts with `fontname: <name of file>` (or `filename:` for graphics). The data follows on lines that are "80 characters long, except the last one which may be less" (spec, `[Fonts]`).
- **The encoding.** "three bytes at a time ... converts the 24bits of those bytes into four 6-bit numbers. 33 is added to each". A 1- or 2-byte tail becomes 2 or 3 characters. "There is no terminating code": a new section, a new filename line or the end of the file ends the data (spec, Appendix B).
- libass decodes it this way (`LA/libass/ass.c#L1054-L1067`, `#L1079-L1117`). Aegisub encodes with 80-character line breaks by default (`A/libaegisub/include/libaegisub/ass/uuencode.h#L24`; `A/src/ass_attachment.cpp#L53`).
- **Size cost.** Four characters per three bytes, plus CRLF every 80 characters. That is about 36% bigger than the font, and every byte sits inside the text file that Git diffs. A changed font rewrites almost every line of its block.

### 1.5 Why ASS diffs and merges badly

These rest on §1.1–1.4 and the experiment in §3.1.

1. **Positional fields on one line.** A timing change and a text change to the same event touch one line, so they conflict (§3.1 "ASS same line, different fields"). A diff shows the whole line changed. `--word-diff` helps only for reading, not for merging.
2. **No ids.** Events are matched by content and position only. A moved event shows as a delete plus an add. Two people editing "the 40th event" have nothing but the line text to match on.
3. **Comma-separated text.** Commas in the text are fine, but Style, Actor and Effect cannot hold them (§1.1). Override tags, `\N` and karaoke timings are packed into the same field as the words.
4. **File order is meaningful within a layer (§1.1).** So a format cannot sort events by time without changing what renders.
5. **Header churn.** The generator comment and UI state in Project Garbage change on saves that change no content (§1.2).
6. **Counters and appends.** Extradata ids come from a counter, and both branches append at the end of the events (§1.3, §3.1).
7. **Big blobs inline.** Uuencoded fonts sit in the same file as the text (§1.4).

---

## 2. Other timed-text formats

### 2.1 WebVTT

- **Status.** W3C Candidate Recommendation Draft, 20 May 2026. "It is inappropriate to cite this document as other than a work in progress" ([WebVTT](https://www.w3.org/TR/webvtt1/)).
- **Ids.** A cue identifier is "any sequence of one or more characters not containing the substring '-->'", with no CR or LF. It "must be unique amongst all the WebVTT cue identifiers of all WebVTT cues of a WebVTT file", and "can be used to reference a specific cue, for example from script or CSS" (§4.1).
- **Comments and blocks.**
  - `NOTE` blocks "start with the word 'NOTE' (followed by a space or newline), and end at the first blank line" (§1.5). "A WebVTT comment block is ignored by the parser" (§4.1).
  - `STYLE` and `REGION` blocks come after the header and before the first cue. "Style blocks cannot appear after the first cue" (§1.3, §4.1).
- **Styling.** CSS through `::cue` selectors in `STYLE` blocks. Cue text tags are `c`, `i`, `b`, `u`, `ruby`/`rt`, `v` (voice, annotation required), `lang` (annotation required), and timestamp tags `<00:00:01.000>`. Classes attach with `.` notation (§4.2.2).
- **Escaping.** Text spans exclude raw `&` and `<`. These are written as HTML character references, for example `&lrm;`, `&#x2068;` (§4.2.2, §3.3).
- **Versioning.** None. The file starts with `WEBVTT` and optional free text. There is no version field (§4.1).
- **Metadata extension.** Only `NOTE` comments, which parsers drop.

### 2.2 TTML2 and IMSC 1.2

- **Status.** TTML2 is a W3C Recommendation of 8 November 2018 ([TTML2](https://www.w3.org/TR/ttml2/)). IMSC 1.2 is a Recommendation of 4 August 2020 ([IMSC 1.2](https://www.w3.org/TR/ttml-imsc1.2/)).
- **Content model.** `tt > head/body > div > p > span`, with `br` for line breaks ([TTML2 §8.1.6 `span`](https://www.w3.org/TR/ttml2/#content-vocabulary-span), [§8.1.7 `br`](https://www.w3.org/TR/ttml2/#content-vocabulary-br)). Spans nest (feature `#nested-span`).
- **Style inheritance.**
  - TTML2 §10.4 defines inline, referential, chained referential and nested style association. Styles inherit from content (parent to child) and from region ([TTML2 §10.4](https://www.w3.org/TR/ttml2/#semantics-style-association)).
  - Region styles apply only "in the case that a style is not already explicitly specified on content or inherited via the content hierarchy" (TTML2 §1.2).
  - IMSC 1.2 permits all of these (`#styling-referential`, `#styling-chained`, `#styling-inheritance-content`, `#styling-inheritance-region`) and uses TTML2's style resolution (IMSC §7, §8.11).
- **Ids.** `xml:id` on elements. Styles and regions are referenced by id (IMSC §8.8.2 note).
- **Profiles and versions.** `ttp:contentProfiles` "SHOULD be present on the tt element, with exactly one of its values equal to the designator of the profile". It may list "designators for other versions of this specification" (IMSC §8.9.1). Versions are signalled by profile URI, not by a number in the file.
- **Extension.** "A Document Instance MAY contain elements and attributes that are neither specifically permitted nor forbidden by a profile." A transformation processor "SHOULD preserve such elements or attributes whenever possible". Foreign-namespace items are pruned before checking conformance (IMSC §8.2). TTML `metadata` allows "arbitrary metadata drawn from other namespaces" (TTML2 §1.2).
- **What the app writes today.** TTML1 with the IMSC1 text profile, one `<style>` per Style used, `<span>` for tag changes, and up to three regions ([export.md](../export.md)).

### 2.3 SRT

- There is no formal SRT spec. The Matroska subtitle page is the closest first-party description. It lists four parts per cue: "A number indicating which subtitle it is in the sequence", the times, the text, and "A blank line indicating the start of a new subtitle" ([Matroska subtitles](https://www.matroska.org/technical/subtitles.html)).
- In Matroska only the text and times are kept: "Nothing else is used". "Because there are no general settings for SRT, the `CodecPrivate` is left blank" (same).
- **Ids, styles, versions.** The sequence number is positional, not an id. There are no styles and no version. YouTube accepts SRT with "No style info (markup)" ([YouTube supported formats](https://support.google.com/youtube/answer/2734698?hl=en)).
- **What the app writes today.** `<b>` `<i>` `<u>`, optional `<font color>`, and `{\anN}` ([export.md](../export.md)).

### 2.4 YouTube srv3

- **No public spec.** YouTube's own format list names SRT, SBV, WebVTT, TTML, SCC, EBU-STL and more, but not srv3 or YTT. It links specs only for WebVTT, TTML/DFXP, CEA-608 and EBU-STL ([YouTube supported formats](https://support.google.com/youtube/answer/2734698?hl=en)).
- **What the app writes.** The app's srv3 is a port of YTSubConverter 1.6.5 and writes "byte for byte what YTSubConverter writes" ([export.md](../export.md)).
- **Its shape** (from that port):
  - root `<timedtext format="3">` (`src/core/srv3_ytt.cpp:303-304`);
  - a `<head>` of `<pen id>`, `<wp id>` (window position) and `<ws id>` (window style) definitions (`:709-732`, `:768`);
  - a `<body>` of `<p t d p wp ws>` paragraphs in milliseconds, holding `<s p>` runs that point at pens by id (`:785-819`).
- So styling is by reference to numbered definitions, much like TTML referential styling. There is no metadata slot and no version beyond `format="3"`.

### 2.5 EBU STL (Tech 3264)

- **Binary, from February 1991.** A 1024-byte General Subtitle Information block, then 128-byte Text and Timing Information blocks ([Tech 3264](https://tech.ebu.ch/docs/tech/tech3264.pdf), Table 2).
- **Ids.** "Each set of TTI blocks containing a given subtitle text has a unique Subtitle Number (SN)". A long subtitle spans extension blocks numbered by EBN. TTI blocks "are stored on the disk in order of continuous ascending Subtitle Numbers (SN) and ascending Time Code In (TCI) values" (same). Ids and order are tied together, so inserting a subtitle renumbers everything after it.
- **Groups.** A Subtitle Group Number (SGN) groups subtitles. "The subtitles in the following subtitle group will be continuously numbered, without any gap" (same).
- **Comments.** A Comment Flag (CF) marks "TTI blocks which contain texts such as translator's comments, instead of subtitle data" (same). This is a prior case of review notes living in the subtitle file.
- **Styling.** In-band control codes in the 112-byte text field: `80h`/`81h` italics on/off, `82h`/`83h` underline on/off, and teletext colour codes (same).

### 2.6 Netflix TTAL

- Netflix describes TTAL on its tech blog ([Introducing TTAL](https://netflixtechblog.com/introducing-netflix-timed-text-authoring-lineage-6fb57b72ad41)). The full spec is not public as far as this search found. Netflix's converter says "The current/supported version of TTAL is v1.1 (October, 2022)" (`NF/README.md`).
- **Shape, from Netflix's own sample file** (`NF/tests/grouping_sample.ttal`):
  - JSON, with top-level `meta`, `characters`, `events`, `loops` and `shotChanges`;
  - **`events` is an object keyed by UUID, not an array**, so each event's id is its key;
  - times are integers in frames, with the rate in `meta.fps` (`"FPS_2400"`);
  - each event has `start`, `end`, `txt`, `characterId` (a UUID into `characters`) and an optional `cue` group label.
- The converter's `--sort` flag "sorts events by start times" (`NF/README.md`), which suggests the file's key order carries no meaning.
- This is a secondary reading of a test fixture, not of a spec.

### 2.7 OpenTimelineIO

- "OpenTimelineIO files are serialized as JSON" with the extension `.otio`. "Please do not use `.json`" ([OTIO file format](https://opentimelineio.readthedocs.io/en/latest/tutorials/otio-file-format-specification.html)).
- **Per-type versions.** "Each OTIO object has an `"OTIO_SCHEMA"` key/value pair that identifies the OTIO data type and version of that type", for example `"Clip.5"`. "Each data type has a version instead to allow for more granular versioning" (same).
- **Upgrades and downgrades.**
  - Each upgrade function "is associated with a version number - this is the version number that it upgrades to". Upgrades "need not cover every version number". "Downgrade functions must be called in order with no gaps" ([OTIO versioning](https://opentimelineio.readthedocs.io/en/latest/tutorials/versioning-schemas.html)).
  - Writing an older version uses `schema_version_targets`, or a family map such as `CORE_VERSION_MAP` keyed by release (same).
  - "The parser ignores values that aren't in the schema" (same).
- **Metadata.** Every object has a `metadata` dictionary that "may be deeply nested". "The core of OTIO doesn't do anything with this metadata, it only carries it along". Writers should "group metadata inside namespaces" (file format page).
- OTIO also allows `NaN`, `Inf` and `-Inf` doubles, which plain JSON does not (same).

### 2.8 Comparison

| | Ids | Style inheritance | Extension | Version marker |
|---|---|---|---|---|
| ASS | none; position plus extradata counter ids | style name, then `\r` and override tags on the line | Format line (new fields), unknown sections | `ScriptType: v4.00+` |
| WebVTT | optional cue id, unique per file | CSS `::cue`, classes | `NOTE` only (dropped) | none |
| TTML/IMSC | `xml:id` | referential, chained, nested, content and region inheritance | foreign namespaces, `metadata` | profile URIs |
| SRT | sequence number (positional) | none | none | none |
| srv3 | numbered `pen`/`wp`/`ws` defs | by reference to pen | none known | `format="3"` |
| EBU STL | SN + EBN, tied to order | in-band control codes | user data, Comment Flag | GSI fields |
| TTAL | UUID object keys | n/a (script exchange) | `meta` | v1.1 (out of band) |
| OTIO | none required | n/a | `metadata` dict per object | `Type.N` per object |

---

## 3. Designing text formats for diffs and merges

### 3.1 What Git actually merges (experiment)

- **Git's rule.** "A conflict occurs if both <current> and <other> have changes in a common segment of lines" ([git-merge-file](https://git-scm.com/docs/git-merge-file)).
- **Algorithms.** The default merge strategy `ort` "defaults to `diff-algorithm=histogram`" ([merge-strategies](https://git-scm.com/docs/merge-strategies)). `git merge-file` defaults to myers. Histogram "can help avoid mismerges that occur due to unimportant matching lines (such as braces from distinct functions)" (git-merge-file).
- **The experiment.** Each case below ran `git merge-file` on a base and two edited copies with git 2.56.1. Exit 0 means a clean merge.

| Case | Base → ours / theirs | Result |
|---|---|---|
| Both append a line at the end | `a b` → `a b c` / `a b d` | conflict |
| Edits on adjacent lines | change line 2 / change line 3 | conflict |
| Edits one unchanged line apart | change line 2 / change line 4 | clean |
| Inserts at different places | insert after `a` / insert after `b` | clean |
| Both insert at the same spot | `a1 a3` → `a1 a2a a3` / `a1 a2b a3` | conflict |
| JSON array, both append | `"b"` → `"b", "c"` / `"b", "d"` | conflict (both rewrite the `"b"` line's comma) |
| ASS: same event, different fields | change Start / change Text on one `Dialogue:` line | conflict |
| Blocks: text edit in two different events | blank-line-separated blocks | clean |
| Blocks: both append a new block | `[e1]` → `+[e2]` / `+[e3]` | conflict |
| Blocks: insert in the middle vs append | new block between e1 and e2 / new block at end | clean |
| Block fields, adjacent lines (`end`, `text`) | one event, two people | conflict |
| Block fields, one line apart | `end` and `text` with `style` between | clean |
| Header counter bumped by both | `count=2` → `count=3` / `count=3`, plus different new records | conflict |
| Records sorted by id, inserts far apart | `a1 a3 a5 a7` → `+a2` / `+a6` | clean |
| Extradata, both add id 2 | `Data: 2,k,ex` / `Data: 2,k,ey` | conflict |

What follows from the table (inference):

- Appends at one shared place (the end of a list) always conflict. Inserts spread across a sorted list do not, unless two land between the same neighbours.
- A record split over several lines lets two people change different fields of the same record. That works only if the changed lines are not adjacent.
- Anything shared by all records conflicts as soon as two branches touch it: a trailing comma, a closing bracket, a counter, a "last modified" field.

### 3.2 One record per line vs blocks

- **One record per line** (JSON Lines, ASS):
  - JSON Lines needs UTF-8, "Each Line is a Valid JSON Value", and "Line Terminator is `'\n'`". It "works well with unix-style text processing tools and shell pipelines" ([JSON Lines](https://jsonlines.org/)).
  - The cost is the ASS cost: any two edits to one record conflict (§3.1).
- **Blocks with a header line** (Godot `.tscn`, Unity YAML, INI-like formats):
  - A block per record, with one field per line, lets edits to non-adjacent fields merge.
  - Unity writes "each Object in a Scene as a separate YAML document", each introduced by `--- !u!<class> &<id>` ([Unity format](https://docs.unity.com/en-us/engine/6000.3/manual/working-with-scenes/text-scene-format/format-description)).
  - Unity's "Reduce version control noise" option goes the other way for small values. It writes "references and similar YAML structures on one line, which reduces version control noise", and splits at 80 characters ([Unity editor settings](https://docs.unity.com/en-us/engine/6000.0/manual/unity-editor/editor-settings-reference/comp-manager-group/class-editor-manager)).
- **Nested trees** (JSON pretty-printed, KiCad s-expressions): closing brackets are shared lines, and adding to the end of a list touches the line before (§3.1 "JSON array").

### 3.3 Stable ids vs position

- **Godot.**
  - Each node heading has "a unique ID (used to track nodes even if they are moved or renamed)". `unique_id` is "only present in scenes saved with Godot 4.6 or later".
  - Resources inside the file are referred to by string ids, as in `ExtResource("1_7bt6s")`.
  - Godot 4 replaced "incremental integer IDs" with "string-based UIDs" (`G/engine_details/file_formats/tscn.rst#L26-L37`, `#L97-L105`, `#L265-L280`).
- **Unity.** The object id after `&` is "unique within the file, although the number is assigned to each object arbitrarily". References use `{fileID: N}` ([Unity format](https://docs.unity.com/en-us/engine/6000.3/manual/working-with-scenes/text-scene-format/format-description)).
- **KiCad.** "The UUID attribute is a Version 4 (random) UUID that should be globally unique". Legacy timestamps were "re-encoded in UUID format" on conversion ([KiCad s-expr](https://dev-docs.kicad.org/en/file-formats/sexpr-intro/)).
- **Jupyter (JEP 62).**
  - Cell ids are 1–64 characters of `[A-Za-z0-9-_]`, unique per notebook.
  - On sizing: "128-bit UUIDs are also vast overkill for the level of uniqueness we need within a notebook with <1000 candidates for collisions. They make for opaque URLs, noise in the files". Also: "Human-readable strings are preferable defaults". And: "Uniqueness across notebooks is not a goal".
  - On generation: random ids (8 characters of base64 give about a 10⁻⁹ collision chance over 1000 cells), or a counter that keeps an id on paste when it is free (`J/62-cell-id/cell-id.md#L60-L67`, `#L171-L231`).
- **Netflix TTAL** keys events by UUID (§2.6).
- **HikariSub today.** LineIds exist in memory but "need only survive the open-document/undo lifetime". They "are not row numbers or ASS serialization fields" ([document-model.md](../document-model.md)).
- **The tension (inference).** Random ids merge safely across branches. A counter is short and readable, but two branches pick the same next value: Aegisub extradata (§3.1), and EBU STL SN, which also renumbers on insert (§2.5).

### 3.4 Ordering without renumbering

- **Fractional indexing.**
  - In Figma, "every index is a fraction between 0 and 1 exclusive". A new item takes "the average index of the two objects on either side".
  - Indices are strings in base 95, with "arbitrary-precision fractions instead of 64-bit doubles".
  - "Index length can grow over time", but "normal usage patterns never generate prohibitively-large index lengths".
  - Two clients inserting between the same pair produce the same index. Figma's server fixes that by "assigning a unique position to the second insert" ([Figma, 2017](https://www.figma.com/blog/realtime-editing-of-ordered-sequences/)).
  - A Git merge has no server to break ties, so the file would need its own tiebreak, such as order key then id (inference).
- **File order as the order** (Godot nodes, TOML arrays of tables, ASS). Git merges inserts in different places cleanly (§3.1). Two inserts at the same spot conflict, which may be what a user wants to see.
- **Sorted by a stable key.** If records are written sorted by id or by (order key, id), inserts spread out, and in §3.1 they merged cleanly. A time sort is not enough for ASS, because equal-layer file order is rendering order (§1.1).

### 3.5 Canonical formatting

- **Only write what differs from the default.** Godot: "properties equal to the default value are not stored ... they will be discarded when saving the file" (`G/engine_details/file_formats/tscn.rst#L18-L20`). HikariSub already does this for extradata: "A value is written only when it differs from the default" ([document-model.md](../document-model.md)).
- **Fixed number formats.**
  - KiCad: "Exponential floating point values are not used for readability purposes". Coordinates have a "maximum resolution of six decimal places" on boards and four in schematics ([KiCad s-expr](https://dev-docs.kicad.org/en/file-formats/sexpr-intro/)).
  - Unity's sample writes fixed six-decimal floats (`{x: 0.000000, …}`) ([Unity format](https://docs.unity.com/en-us/engine/6000.3/manual/working-with-scenes/text-scene-format/format-description)).
- **Sorted keys.** RFC 8785: "JSON object properties MUST be sorted recursively" by UTF-16 code units, and "array element order MUST NOT be changed" ([RFC 8785 §3.2.3](https://www.rfc-editor.org/rfc/rfc8785#section-3.2.3)).
- **Line endings.**
  - With the `text` attribute, "line endings are normalized to LF in the index". With `text` set and no `eol` config, the working tree gets "`eol=crlf` on Windows and `eol=lf` on all other platforms" ([gitattributes](https://git-scm.com/docs/gitattributes)).
  - So a byte-stable format must not let the checkout's line endings leak into its meaning. Either pin `eol=lf` or have the reader accept both (inference).
- **Quoting stays the same.** KiCad notes that "Prior to version 6 of KiCad, strings were only quoted when necessary". Re-saving old files therefore quotes strings "even though there is no functional change" ([KiCad board format](https://dev-docs.kicad.org/en/file-formats/sexpr-pcb/)). One canonical writer avoids such one-time churn.

### 3.6 Shared terminators and counters

- Trailing commas: JSON forbids them, so every append changes the previous line (§3.1). TOML 1.0 allows a trailing comma in arrays, and 1.1 allows it in inline tables too (`TL/toml.md#L654-L656`, `#L830-L832`). JSON5 allows "a single trailing comma" ([JSON5](https://spec.json5.org/)).
- Closing brackets at the end of a list sit next to every append.
- **Counters in a header.** Godot's descriptor used to carry `load_steps=<int>`. "scenes saved before Godot 4.6 will also have a `load_steps=<int>` attribute ... This attribute is now deprecated and should be ignored if present" (`G/engine_details/file_formats/tscn.rst#L50-L53`). Its value rose with each resource added, so it changed in every branch that added one (inference). §3.1 shows such a counter conflicting.
- **Generated values.** nbdime auto-resolves "conflicts on generated values such as execution counters" ([nbdime](https://nbdime.readthedocs.io/en/latest/)). It needs a custom driver for that.

### 3.7 Big data out of line

- **Kept inline:** ASS fonts (§1.4); nbformat outputs, including base64 images, which nbdime elides "for terminal output" ([nbdime](https://nbdime.readthedocs.io/en/latest/)).
- **Kept by reference:**
  - Godot external resources carry "a path, a type, a UID (used to map its filesystem location to a unique identifier) and an ID" (`G/engine_details/file_formats/tscn.rst#L284-L290`).
  - Unity references assets by GUID plus file id ([Unity format](https://docs.unity.com/en-us/engine/6000.3/manual/working-with-scenes/text-scene-format/format-description)).
- **Git's own handling of binaries.** `binary` is "equivalent to: `-diff -merge -text`" ([gitattributes](https://git-scm.com/docs/gitattributes)). A font kept as its own file gets that treatment. Uuencoded inside the subtitle text, it gets line diffs (inference).
- **Content addressing.** A name derived from the bytes, such as a SHA-256, makes the same font added on two branches the same file, so it merges as identical. Two different fonts get different names, so they never collide (inference from how Git handles identical additions).

### 3.8 Diff heuristics and block formats

- `--indent-heuristic` "shifts diff hunk boundaries to make patches easier to read. This is the default." ([diff-options](https://git-scm.com/docs/diff-options)). Blank lines and indentation between blocks give it boundaries to snap to (inference from its description).
- Histogram "extends the patience algorithm to 'support low-occurrence common elements'" (same). Unique lines, such as headers carrying ids, act as anchors. Repeated lines, such as `}` or `style=Default`, are weak anchors, which is the mismerge case git-merge-file warns about (§3.1).
- `--anchored=<text>` keeps unique lines that start with `<text>` from showing as moved (diff-options). A per-record header with an id is that kind of line.
- `--color-moved` shows moved blocks differently (diff-options). That helps when records are reordered.

### 3.9 Formats built for version control

- **Godot `.tscn`.**
  - "Unlike binary SCN files, TSCN files have the advantage of being mostly human-readable and easy for version control systems to manage" (`G/engine_details/file_formats/tscn.rst#L6-L8`).
  - It has five ordered sections (descriptor, external resources, internal resources, nodes, connections), a `[heading key=value]` per record, one property per line, default values left out, string ids, and `format=3` (`#L36-L49`).
- **Unity YAML + UnityYAMLMerge.**
  - Text mode exists "To help with version control merges" and has been the default ([Unity editor settings](https://docs.unity.com/en-us/engine/6000.0/manual/unity-editor/editor-settings-reference/comp-manager-group/class-editor-manager)).
  - Text alone was not enough. UnityYAMLMerge merges "in a semantically correct way". It runs as a `git mergetool`, not a gitattributes merge driver. Unresolved cases fall back to the tools in `mergespecfile.txt`.
  - Caveats: with `--fallback none`, "the output file looks like a clean merge even when conflicts remain". Exit code 3 can leave "a component without a component that it requires". It does not merge other YAML types such as `.asset` by default ([Unity smart merge](https://docs.unity.com/en-us/engine/current/manual/get-started/project-configuration/version-control/smart-merge)).
- **KiCad s-expressions.**
  - "Human readability is a design goal". Tokens are lowercase. "All strings are quoted ... and are UTF-8 encoded". UUIDs on objects; fixed decimals with no exponent ([KiCad s-expr](https://dev-docs.kicad.org/en/file-formats/sexpr-intro/)).
  - The header carries `(version YYYYMMDD)` and `(generator …)`. "Third party scripts should not use `pcbnew` as the generator identifier", so bugs from other writers "are not confused with the board file created by KiCad" ([KiCad board](https://dev-docs.kicad.org/en/file-formats/sexpr-pcb/)).
  - Linguist's own docs use `*.kicad_pcb linguist-detectable` as an example (§8).
- **Fountain.**
  - Plain text where layout is the syntax: "make it look like a screenplay", and "Fountain takes every carriage return as intent".
  - Forced elements use one-character prefixes (`!` action, `@` character, `.` scene heading, `>` transition). Notes are `[[ … ]]`, the boneyard is `/* … */`, and a `key: value` title page comes first.
  - It says nothing about version control ([Fountain syntax](https://fountain.io/syntax/)). It shows a "custom line format" can stay hand-editable without quoting.
- **LilyPond.** "The `convert-ly` command uses the `\version` number in the input file to detect older versions". It rewrites the version after upgrading, and only "up to the latest syntax change it has" ([convert-ly](https://lilypond.org/doc/v2.24/Documentation/usage/invoking-convert_002dly)). The version names the syntax, not the program release.
- **Jupyter nbformat + nbdime.**
  - Notebooks are "rich media documents stored in a plain text JSON format", and "primitive line-based diff and merge tools do not handle well the logical structure of notebook documents" ([nbdime](https://nbdime.readthedocs.io/en/latest/)).
  - nbformat allows multi-line strings "as a list of strings", one per line, which makes a text edit a one-line JSON diff ([nbformat](https://nbformat.readthedocs.io/en/latest/format_description.html)).
  - nbdime adds `diff=jupyternotebook` and `merge=jupyternotebook` drivers ([nbdime VCS](https://nbdime.readthedocs.io/en/latest/vcs.html)). Its merge driver "will ensure that the conflicted notebook is a valid notebook".
- **JSON Lines.** One value per line, no shared commas or brackets, so appends from two branches still conflict only at the end (§3.1). It has no multi-line text without `\n` escapes ([JSON Lines](https://jsonlines.org/)).

---

## 4. Candidate syntaxes

Test string used below: an ASS event text with leading spaces, a tag block, `\N`, an RLM and Japanese, for example `  {\i1}Hi\N‏こんにちは{\i0}`.

### 4.1 TOML (1.0 / 1.1)

- **Status.** TOML 1.1.0 was released on 2025-12-24 (GitHub release). It "aims to be a minimal configuration file format that's easy to read due to obvious semantics" and "is designed to map unambiguously to a hash table" (`TL/toml.md#L9-L13`).
- **Records.** `[[event]]` arrays of tables: "each subsequent instance creates and defines a new table element in that array. The tables are inserted into the array in the order encountered" (`TL/toml.md#L892-L898`). That gives Godot-like blocks: a header line, then one `key = value` per line.
- **Inline tables.** In 1.1 they may span lines and take a trailing comma (`#L825-L832`). In 1.0 they had to be one line.
- **Key order.** "Key/value pairs within tables are not guaranteed to be in any specific order" (`#L682`). So a canonical key order must come from the writer.
- **Strings.**
  - Basic strings support escapes. "All other escape sequences not listed above are reserved; if they are used, TOML should produce an error" (`#L300-L301`). So `"{\i1}Hi\N"` is an error, and every `\` must be written `\\`.
  - Literal strings `'…'` and `'''…'''` have "no escaping whatsoever" (`#L374-L401`). They cannot hold their own delimiter or control characters other than tab.
  - Multi-line strings trim "A newline immediately following the opening delimiter". Also, "TOML parsers should feel free to normalize newline to whatever makes sense for their platform" (`#L306-L318`). Byte-stable text should therefore not rely on literal newlines inside strings (inference).
  - Leading spaces inside quotes are kept. Bidi marks and other Unicode are allowed literally.
- **Versioning.** The file has no version marker. A format would need its own `version = …` key.
- **Diffs.** One key per line inside `[[event]]` blocks diffs like §3.1 "blocks". Appending at the end conflicts, as in every list format.
- **C++.**
  - toml++ is MIT, C++17, and "Supports TOML v1.1.0" and "Passes all TOML v1.1.0 tests" (`TP/README.md#L20-L26`). Parse errors carry a `source_region` with line and column (`TP/include/toml++/impl/source_region.hpp#L166`).
  - It builds a whole-file DOM. Node types are table, array, string, integer, float, boolean and date/time, with no comment node (`TP/include/toml++/impl/forward_declarations.hpp#L240-L252`), so comments are lost on a round trip.
  - Tables are `std::map<toml::key, …>` (`TP/include/toml++/impl/table.hpp#L214`), so its writer emits keys in sorted order, not in the order read.
  - The app pins toml++ **3.4.0** through its vcpkg baseline ([vcpkg port at the app's baseline](https://github.com/microsoft/vcpkg/blob/ee6a47dac031930715bea2e6dfb9ad60caaa5d83/ports/tomlplusplus/vcpkg.json); `cmake/HikariDependencies.cmake:96-99`). TOML 1.1 syntax needs 3.5.x.

### 4.2 YAML 1.2

- **Versions.** Processors "must accept documents with an explicit '%YAML 1.2' directive", warn on a higher minor version and reject a higher major one, and "process version 1.1 documents as if they were version 1.2" ([YAML 1.2.2 §6.8.1](https://yaml.org/spec/1.2.2/)).
- **The Norway problem.**
  - YAML 1.1's bool type matches `y|Y|yes|Yes|YES|n|N|no|No|NO|true|…|on|On|ON|off|Off|OFF` ([YAML 1.1 bool](https://yaml.org/type/bool.html)), so a plain `NO` (the country code) is false.
  - The 1.2 core schema matches only `true|True|TRUE|false|False|FALSE` (YAML 1.2.2 §10.3.2). A tool that still applies 1.1 rules, or a document without `%YAML 1.2` read by one, brings it back (inference).
- **Indentation and whitespace.**
  - "tab characters must not be used in indentation" (§6.1).
  - In flow scalars, "spaces preceding or following the text in a line are a presentation detail" (§6.5). A subtitle's leading spaces need quoting or a block scalar.
  - Block scalars `|` keep line breaks, with STRIP/CLIP/KEEP chomping (§2.3, §4.2).
- **`\N` is an escape.** In double-quoted YAML, `\N` is "Escaped Unicode next line (x85)" (§5.7). `\_` is U+00A0, and `\L` and `\P` are U+2028 and U+2029. So `"{\i1}Hi\N…"` silently loads as U+0085, not ASS `\N`.
- **Anchors.** Repeated nodes are written once with `&anchor` and then as `*alias`. "anchors need not be unique within a serialization" (§3.2.2.2). Aliases let one edit change many places, which is hard to see in a diff (inference).
- **Comments.** "Comments are a presentation detail and must not have any effect on the serialization tree or representation graph" (§3.2.3.3).
- **C++.**
  - yaml-cpp is MIT and "matching the YAML 1.2 spec" (`YC/README.md#L3`). Errors carry a `Mark` with pos, line and column (`YC/include/yaml-cpp/mark.h#L22-L30`).
  - Its emitter can write comments (`YC/include/yaml-cpp/emitter.h#L94`), but parsed nodes do not keep them.
  - It writes doubles at `max_digits10` (17) precision by default, not shortest (`YC/src/emitterstate.cpp#L25-L26`).
  - rapidyaml (MIT, v0.16.0) is the fast alternative. Both are in vcpkg.

### 4.3 JSON, JSON5, JSON Lines

- **JSON (RFC 8259).** "The names within an object SHOULD be unique" ([RFC 8259 §4](https://www.rfc-editor.org/rfc/rfc8259#section-4)). There are no comments, no trailing commas and no multi-line strings. Text needs `\\` for every backslash: `"  {\\i1}Hi\\N…"`.
- **JSON5 1.0.0 (March 2018).** Comments, "a single trailing comma", unquoted keys, single quotes, and "Strings may span multiple lines by escaping new line characters". Duplicate names: "the behavior of software that receives such an object is unpredictable" ([JSON5](https://spec.json5.org/)).
- **C++.**
  - nlohmann/json is MIT. `parse` takes `ignore_comments` and `ignore_trailing_commas` flags (`NJ/include/nlohmann/json.hpp#L186-L191`), so comments are skipped, not kept.
  - Default objects use `std::less` (sorted keys) (`NJ/include/nlohmann/json.hpp#L449-L456`). `ordered_json` keeps insertion order (`NJ/include/nlohmann/json_fwd.hpp#L70`).
  - Errors report bytes, lines and characters read (`NJ/include/nlohmann/detail/input/position_t.hpp#L20-L27`).
  - Floats print with Zmij for binary64 on `master`, and with Grisu2 for other formats (`NJ/include/nlohmann/detail/conversions/to_chars.hpp#L50-L53`). Release v3.12.0 predates this change.
- **Lessons from users.** Jupyter, OTIO and TTAL all chose JSON. Jupyter then needed nbdime to make Git usable (§3.9).

### 4.4 KDL 2.0

- **Status.** "KDL 2.0.0 has been finalized, and no further changes are expected" ([kdl.dev](https://kdl.dev/)). It is "a small, pleasant document language with XML-like node semantics" (same).
- **Model.** Nodes with arguments, `key=value` properties and `{ }` child blocks. A node is one line unless it has children, which suits "a header line per event plus children" (`K/draft-marchan-kdl2.md#L114-L240`).
- **Properties.** "rightmost properties with identical names overriding earlier properties". "Deserialized representations may iterate over properties in any order" (`#L181-L201`).
- **Version marker.** "`/- kdl-version 2` (or `1`) _MAY_ be added to the beginning of a KDL document". A v1 and a v2 parser either fail or produce the same data (`#L59-L70`).
- **Strings.**
  - Multi-line strings `"""` "automatically 'dedent' the string": the final line's whitespace prefix is stripped from all lines (`#L498-L536`). Literal newlines are normalized to LF during parsing (`#L537-L540`).
  - Raw strings `#"…"#` take no `\` escapes (`#L712-L732`). So `#"  {\i1}Hi\N"#` holds ASS text unchanged, leading spaces included.
- **Disallowed code points (important for subtitles).** "The following code points may not appear literally anywhere in the document". This covers `U+200E-200F, U+202A-202E, and U+2066-2069`, the bidi controls, and U+FEFF except as the first code point. In quoted strings they can be written as `\u{…}`. Raw strings cannot hold them at all (`#L922-L938`). Arabic, Hebrew and Persian subtitles often use RLM, LRM and isolates, so a writer would have to fall back to quoted strings with escapes for those lines (inference).
- **Slashdash.** `/-` comments out a whole node, argument, property or child block (`#L882-L902`). This is a cheap way to disable an event in a hand edit.
- **C++.**
  - ckdl is C11 with a C++20 binding, kdlpp, and MIT. It has "full support for **KDL 2.0.0** and **KDL 1.0.0**" and "a simple 'streaming' API, inspired by SAX" (`CK/README.md#L1-L33`). kdlpp adds a `Document` with `parse` and `to_string` (`CK/bindings/cpp/include/kdlpp.h#L331-L360`). The app builds as C++23 (`CMakeLists.txt:22`).
  - Comments can be emitted as parse events (`KDL_EMIT_COMMENTS`, off by default) (`CK/include/kdl/parser.h#L19-L32`). kdlpp's `Document` has no comment nodes, which is an inference from its API.
  - A parse error is a message string only, with no line or column (`CK/src/parser.c#L150-L155`).
  - Floats go through ckdl's own float-to-string routine (`CK/src/emitter.c#L227`). It is not documented as shortest round-trip.
  - kdl.dev lists ckdl/kdlpp as the only C and C++ implementation. There is **no ckdl port in vcpkg** at master `28e5bf83b` (a 404 for `ports/ckdl` and `ports/kdlpp`).

### 4.5 S-expressions

- KiCad is the large worked example (§3.9). Everything is `(token attr …)`, strings are always quoted, and there are UUIDs and fixed decimals ([KiCad s-expr](https://dev-docs.kicad.org/en/file-formats/sexpr-intro/)).
- There is no common spec. Each project defines its own token set and escaping, so a parser is project-specific (inference). Closing parentheses pile up at the end of nested lists, which are the shared lines of §3.6.

### 4.6 A custom line format

- Prior art in this note:
  - Godot's `[heading key=value]` plus one property per line (§3.9);
  - WebVTT's id line, timing line and free text body ended by a blank line (§2.1);
  - Fountain's prefix characters, `[[notes]]` and `/* */` (§3.9);
  - ASS itself.
- **What it can do that generic syntaxes cannot.** Keep ASS text bytes unescaped. A header line per event (id, times, style, layer) with the text on indented lines below needs only one rule: strip the indent. That avoids TOML's `\\`, YAML's `\N` and KDL's bidi ban (inference).
- **What it costs.** A hand-written parser and writer, its own error locations, its own escaping for text that starts like a header, no off-the-shelf schema tooling, and editors that will not highlight it until someone writes a grammar (inference).

### 4.7 Parser summary

| | Licence | In vcpkg | Model | Error location | Keeps comments on round trip | Float output |
|---|---|---|---|---|---|---|
| toml++ 3.5.1 | MIT | yes (app pins 3.4.0) | DOM, whole file | line + column | no | `to_chars`-based |
| yaml-cpp 0.9.0 | MIT | yes | DOM + emitter | line + column | no (emitter can write new ones) | `max_digits10` |
| rapidyaml 0.16.0 | MIT | yes | in-place tree | yes | not checked | not checked |
| nlohmann/json 3.12.0 | MIT | yes | DOM, SAX | byte, line | no (skips them) | Grisu2 (Zmij on master) |
| ckdl/kdlpp 1.0 | MIT | **no** | SAX events; DOM in kdlpp | **message only** | comment events only | own routine |
| Ryu | Apache-2.0 or BSL-1.0 | n/a | float printing | n/a | n/a | shortest |

- Licence compatibility: Apache 2.0 software "can therefore be included in GPLv3 projects", but Apache 2.0 is not compatible with GPLv2 ([Apache](https://www.apache.org/licenses/GPL-compatibility.html)). The app already ships MIT dependencies (toml++, `vcpkg.json`). The FSF list could not be fetched to cite the MIT/Expat entry (see intro).
- Ryu "may be used freely in accordance with the Apache 2.0 license", and the `ryu/` files alternatively under "the Boost 1.0 license" (`RY/README.md#L35-L38`).

---

## 5. Text inside events

### 5.1 The three models

- **ASS override blocks.**
  - "Override tags must appear within override blocks, which begin with { and end with }". Tags "start with a backslash".
  - Most tags "modify all text after the tag until the end of the line or until the property is re-overridden". `\r` "cancels all style overrides in effect". `\p1` turns the following text into "drawing instructions".
  - "Any unrecognized text within override blocks is silently ignored, so they are also commonly used for inline comments" ([Aegisub ASS tags](https://aegisub.org/docs/latest/ass_tags/)).
  - The model is a flat run of text with state switches, not a tree.
- **WebVTT cue text.** HTML-like tags that must nest (`<i>…</i>`, `<v Name>`, `<c.class>`, `<ruby>`), plus timestamp tags for karaoke (§2.1).
- **TTML spans.** Nested `<span>` elements with style attributes or `style` references, and `<br/>` (§2.2). It is a real tree with inheritance.

### 5.2 Trade-offs for diffs

- **Verbatim ASS text in the source.**
  - A one-word fix is a one-line change in the text field, so `--word-diff` shows just the word. A tag change is a change inside the same string.
  - Lossless by construction, which matters because the app's model says "Preserve raw ASS tags, commas and wraps; parsing caches never replace authored text" ([document-model.md](../document-model.md)).
  - SRT, WebVTT, TTML and srv3 output still has to parse the tags, as the app's exporters do today ([export.md](../export.md)).
- **Structured inline markup** (for example spans with properties):
  - Tag changes become property changes, and a style change that covers a word range becomes a structural edit. A word fix inside a span is still one line if each span sits on one line.
  - ASS cannot always round-trip through it:
    - `\t` animates several properties over time;
    - `\p` drawings are not text;
    - unknown tags and comments in `{}` are kept only as opaque payload;
    - tag order and redundant tags affect byte-stable ASS output.
  - The app's srv3 port shows how much a structured target drops: it "reads tags as `\\(\d?[a-z]+)` and ignores any name it has no handler for" ([export.md](../export.md)).
- **Hybrid.** Verbatim ASS text plus optional derived fields (plain text, word timings) is how the app already treats tags as caches. That is a design option, not a precedent found elsewhere.

---

## 6. Versioning and compatibility

- **One number for the file.**
  - Godot: `format=3` (Godot 4) vs `format=2` (Godot 3) (`G/engine_details/file_formats/tscn.rst#L36-L37`).
  - KiCad: `(version YYYYMMDD)` plus `generator` ([KiCad board](https://dev-docs.kicad.org/en/file-formats/sexpr-pcb/)).
  - LilyPond: `\version` drives `convert-ly` (§3.9).
  - WebVTT: no version at all (§2.1).
- **Major and minor.** nbformat bumps minor "When backward-compatible changes are made" and major "When backward-incompatible changes are made". Compatible changes include "new fields in any dictionary". "New cell or output types will not be rendered in versions that do not recognize them, but they will be preserved" ([nbformat](https://nbformat.readthedocs.io/en/latest/format_description.html)).
- **Per-type versions.** OTIO's `Type.N` with upgrade and downgrade functions and target-version maps (§2.7).
- **Unknown data.**
  - Kept: nbformat preserves unknown types. TTML says processors SHOULD preserve unknown elements. OTIO carries `metadata` untouched.
  - Dropped: SSA discards unknown lines, and OTIO's parser "ignores values that aren't in the schema".
- **Metadata namespaces.**
  - Jupyter: "any custom metadata should use a sufficiently unique namespace", with its own fields under `metadata.jupyter` ([nbformat](https://nbformat.readthedocs.io/en/latest/format_description.html)).
  - OTIO: group "metadata inside namespaces".
  - HikariSub's extradata uses `_aegi_` vs `_hikari_` prefixes (§1.3).
- **Schema tooling.**
  - JSON Schema 2020-12: `$schema` identifies the dialect. "Unknown keywords SHOULD be treated as annotations" ([JSON Schema core §4.3.1, §8.1.1](https://json-schema.org/draft/2020-12/json-schema-core)).
  - For TOML, Taplo validates TOML against JSON Schemas ("All features from the Draft 4 specification are supported") and extends them with `x-taplo` hints ([Taplo](https://taplo.tamasfe.dev/configuration/developing-schemas.html)).
  - KDL has a schema spec in its repo (`K/SCHEMA-SPEC.md`). Its tool support was not researched.
- **This app's rule.** The app keeps its plugin and API protocol versions at 1 until its first stable release, 0.1.0. That is an owner rule given in the brief for this note. A new format's version would sit under the same rule (inference).

---

## 7. Byte-stable compilation

- **The goal, borrowed.** A reproducible build is one where "any party can recreate bit-by-bit identical copies of all specified artifacts" from the same source, environment and instructions ([reproducible-builds.org](https://reproducible-builds.org/docs/definition/)). For a compiler from `.hss` to ASS, that means the same input bytes and the same compiler version give the same output bytes (inference).
- **Floats.**
  - C++17 `std::to_chars(first, last, double)` without a precision gives "the smallest number of characters" such that "parsing the representation using the corresponding from_chars function recovers value exactly". Ties go to the closest value, then round-to-nearest. That holds "only if to_chars and from_chars are executed on the same implementation" ([charconv.to.chars](https://eel.is/c++draft/charconv.to.chars)).
  - Ryu (Adams, PLDI 2018, [doi:10.1145/3192366.3192369](https://dl.acm.org/doi/10.1145/3192366.3192369)) and Grisu (Loitsch, PLDI 2010, [doi:10.1145/1806596.1806623](https://dl.acm.org/doi/10.1145/1806596.1806623)) are the published shortest-output algorithms.
  - Grisu2, which nlohmann/json uses for non-binary64 formats (and for doubles in v3.12.0), does not guarantee the shortest output; Loitsch's paper adds Grisu3 to detect when it is not. Ryu's shortest mode does guarantee it (`RY/README.md#L3-L10`).
  - ASS itself mostly writes fixed decimals: two for times, and tag values as typed. Keeping authored lexemes avoids float formatting for those (inference from the app's "original frame/time lexemes", [document-model.md](../document-model.md)).
- **Keys and order.**
  - RFC 8785 sorts keys and keeps array order. It fixes whitespace ("MUST NOT be emitted") and string escaping, and serializes numbers per ECMA-262 ([RFC 8785 §3.2](https://www.rfc-editor.org/rfc/rfc8785#section-3.2)).
  - A canonical writer needs the same three rules: key order, array order, escaping (inference).
- **Line endings, BOM, trailing data.** These are part of the output bytes. The app's own exporters already fix them per target, for example SRT CRLF and WebVTT LF ([export.md](../export.md)). srv3 output is byte-for-byte YTSubConverter's, "BOM included".
- **Generator stamps.** Aegisub writes its version into every ASS file (§1.2), and KiCad records the generator (§3.9). A version stamp in compiled output is a deliberate source of difference between compiler versions.
- **Same-format saves.** The app's preservation contract already says: "Unchanged same-format save can reuse exact bytes; changed records regenerate only affected spans" ([document-model.md](../document-model.md)). For `.hss` → ASS, the open question is whether the ASS bytes are a pure function of the `.hss`, or also of a prior ASS file.

---

## 8. Git integration

- **`.gitattributes` keys** ([gitattributes](https://git-scm.com/docs/gitattributes)):
  - `diff=<driver>` with `diff.<driver>.xfuncname` sets the hunk header line (for example the event id). `diff.<driver>.wordRegex` sets word splitting.
  - `diff.<driver>.textconv` converts to text for display, but "diffs generated by textconv are _not_ suitable for applying".
  - `merge=<driver>` with `merge.<driver>.driver = prog %O %A %B %L %P`.
  - `conflict-marker-size` sets the marker length.
  - `text` and `eol` control line endings (§3.5). The `binary` macro is `-diff -merge -text`.
- **Drivers do not travel with the repo.** "The definition of a merge driver is done in the `.git/config` file, not in the `gitattributes` file" (same). The same holds for diff drivers.
  - nbdime installs them with `nbdime config-git --enable` ([nbdime](https://nbdime.readthedocs.io/en/latest/)).
  - Unity documents a manual `mergetool` block instead ([Unity smart merge](https://docs.unity.com/en-us/engine/current/manual/get-started/project-configuration/version-control/smart-merge)).
  - [source-control.md](source-control.md) §6 covers how the app could register its own.
- **`merge=union` is unsafe for ordered data.** It takes "lines from both versions", which "tends to leave the added lines in the resulting file in random order". "Do not use this if you do not understand the implications" (gitattributes). For a block format it can also interleave the lines of two blocks, an inference from line-level union.
- **Linguist.**
  - `linguist-language=<name>` sets highlighting. `linguist-generated` marks files that are "suppressed in diffs" on GitHub. `linguist-detectable` counts data formats in stats.
  - Attributes take effect only once `.gitattributes` is committed ([Linguist overrides](https://github.com/github-linguist/linguist/blob/main/docs/overrides.md)).
  - `linguist-language` can only name a language Linguist knows. A new `.hss` grammar would need to be added upstream to get its own highlighting (same: "Made-up languages won't be counted").
- **Merging cleanly without a driver.** From §3.1, a plain `git merge` succeeds when:
  - each record is its own block, separated by at least one unchanged line (a blank line works);
  - the fields most often edited together are not on adjacent lines, or the record is short enough that it does not matter;
  - ids are random or content-derived, not counters;
  - there are no shared terminators (trailing commas, closing brackets) or header counters;
  - records are ordered so that inserts spread out (sorted by a stable key, or kept where the author put them);
  - generated or UI state (scroll position, active line, generator version) lives elsewhere.
- **What still needs a driver or the app.** Both branches appending at the end, two inserts between the same neighbours, the same field edited on both sides, and semantic rules (duplicate ids, a style deleted on one side and used on the other) all remain (§3.1).

---

## What this means for the design

These are open choices for the owner. Each lists the facts above that bear on it.

1. **Syntax family: TOML, YAML, JSON/JSON5, KDL, s-expressions, or a custom line format?**
   - Text escaping: TOML basic strings reject `\N` and need `\\`; TOML literal strings cannot hold their own quote. YAML double-quoted `\N` decodes to U+0085. JSON needs `\\`. KDL raw strings keep ASS text as is, but KDL forbids literal bidi controls. A custom format can keep text bytes as is (§4).
   - Parsers: toml++ is already in the app, but at 3.4.0. ckdl has no vcpkg port and no error positions. Nothing keeps comments on round trip (§4.7).
   - Users: TOML is the app's existing project-file syntax ([project-folders.md](project-folders.md)).
2. **Record layout: one line per event, or a block per event?**
   - One line: any two edits to one event conflict (ASS today).
   - A block: edits to non-adjacent fields merge. The blank line between blocks is what lets edits in neighbouring events merge (§3.1, §3.2).
   - Which fields sit next to each other decides which pairs of edits conflict (§3.1 "block fields").
3. **Id scheme.** Random (UUID like KiCad and TTAL, or short random like JEP 62's 8-character option), content-derived, or a counter. Counters clash across branches (Aegisub extradata, §1.3). Long UUIDs are "noise in the files" (JEP 62). Godot shows ids can be added to an existing format without breaking old files (§3.3). Today's LineIds live only for the session (§3.3).
4. **Ordering.** File order, an explicit sort key (fractional, like Figma), or sorted by id. Equal-layer file order is rendering order in libass (§1.1). Inserts at different places merge. Inserts at the same place, and appends at the end, conflict (§3.1). Fractional keys need a tiebreak with no server to assign one (§3.4).
5. **Text markup.** Verbatim ASS text, structured spans, or both. Verbatim is lossless and keeps word diffs small. Spans map to TTML and WebVTT, but cannot hold everything ASS can (`\t`, `\p`, comments, unknown tags) without an opaque fallback (§5).
6. **Where big data lives.** Fonts and graphics inline (uuencoded, about 36% bigger, line-diffed), in separate files referenced by path, or content-addressed by hash. Godot and Unity reference external files by id or GUID. Git treats a separate font as binary (§1.4, §3.7). The same question covers motion data, node graphs and AI threads if they grow large.
7. **Single file or folder.**
   - A single file is simple to share.
   - A folder can split by kind (events, styles, notes, attachments), so a review note never conflicts with a timing edit. Attachments are then plain files.
   - Precedents: Godot keeps external resources as separate files. Unity keeps one YAML document per object, inside one file (§3.7, §3.9).
8. **Versioning.** A file-level version (Godot, KiCad, LilyPond), major/minor with "new fields are compatible" (nbformat), or per-type versions (OTIO). Also: what happens to unknown keys? Keep them (nbformat, TTML, OTIO `metadata`) or drop them (SSA, the OTIO parser) (§6). The protocol-version-1 rule applies until 0.1.0 (§6).
9. **Compile guarantees.**
   - Same `.hss` bytes and compiler version give the same ASS bytes, or only the same rendering? Floats use shortest round-trip (`std::to_chars`) or keep authored lexemes. Fixed key and record order. Line endings and BOM per target.
   - Is a generator or version stamp written into ASS (§7)?
   - Whether an unchanged ASS import followed by a compile must give back the original bytes. The app's preservation contract does that for same-format saves today ([document-model.md](../document-model.md)).
10. **ASS import mapping.**
    - Where each ASS part lands: Script Info, Project Garbage (including UI-state keys that churn, §1.2), the generator comment, Format lines and field order, unknown sections, `[Aegisub Extradata]` entries (`_aegi_*`, `_hikari_*`, others), the `{=id}` prefix, `[Fonts]`/`[Graphics]`, the `[Hikari]` section, Comment vs Dialogue, duplicate style names, and raw lexemes such as time spellings (§1, [document-model.md](../document-model.md)).
    - Which of these are content, which are view state, and which are kept only so the ASS compiles back byte-for-byte.
11. **Git setup.** Rely on plain merges (layout rules in §8), ship optional `diff=`/`merge=` drivers that the app registers in git config, or merge inside the app. `merge=union` is unsafe for ordered events (§8).
