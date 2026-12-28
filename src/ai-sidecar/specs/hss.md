# HikariSub Source File (`.hss`) Reference Specification (v1)

`.hss` is HikariSub's plain-text native source format (UTF-8 without BOM, LF line endings, no Unicode normalization). It stores styles, Lines, karaoke, notes, groups, templates, node graphs, effects, motion tracks, chapters, editions, and MKV mux recipes. Generated Lines are build output and are never stored; manual overrides on generated Lines live in `[change]` blocks.

## Structure & Header

Line 1 is always `HikariSub Source 1`. Header fields follow (`key: value`), omitted when at default except `seed:`:

| Field | Value / Meaning | Default |
|---|---|---|
| `seed:` | 8–16 char lowercase base32 master seed (`[a-z2-7]`), always written | — |
| `requires:` | Required feature name (repeatable) | none |
| `engine:` | Generation rules version | `1` |
| `title:`, `episode:`, `language:`, `source-language:` | Script title, episode id, BCP 47 language tags | none |
| `original-script:`, `original-translation:`, `original-editing:`, `original-timing:`, `synch-point:`, `updated-by:`, `update-details:` | Standard ASS Script Info credits | none |
| `playres:`, `layoutres:` | `W H` script/layout resolution | none |
| `wrap:` | `0`–`3` (`WrapStyle`) | `0` |
| `scaled-border:`, `kerning:` | `yes` or `no` | `yes` / none |
| `ycbcr:`, `collisions:`, `timer:` | Colour matrix, `normal`\|`reverse`, timer number | `normal` |
| `cps:`, `line-length:`, `max-lines:` | Warning/error CPS limits, line length, max rows | app defaults |
| `video:`, `audio:`, `keyframes:`, `timecodes:`, `honya:` | Relative `/`-separated paths (never absolute) | none |
| `video-check:` | `<frames> <fps-or-ratio> <duration>` drift check | none |
| `video-aspect:` | Display aspect ratio (`width / height`) | video's own |
| `automation:`, `export-step:` | Repeatable relative script paths / export filter names | none |
| `font-file:`, `graphic-file:` | `<relative-path> <sha256-hex>` (repeatable) | none |
| `include:` | `<relative-path> [time-offset]` (repeatable, in order) | none |

## IDs, Times, Numbers & Comments

- **IDs:** 8–16 lowercase base32 chars (`a`–`z`, `2`–`7`), unique across all block kinds in one file. Within one file, a duplicate ID emits a `duplicate_id` warning (`exit=1`) and reassigns the later block; across `include:` files, a duplicate ID is a compile error (`include_duplicate_id`, `exit=2`).
- **Times:** Shortest form `[H:][MM:]S[.fraction]` (written to ms; read to µs). Only `include:` offsets and `[change]` `start:`/`end:`/`delay:` may be negative.
- **Colours:** `&HAABBGGRR` (8 uppercase hex digits).
- **Comments:** Whole lines starting with `#` in column 1. Comments directly above a block attach to it; blank-separated comments stand alone; indented `#` inside a multi-line body is body text.
- **Bodies:** Indented by two spaces after `key:` (no value on the key line). Blank lines inside a body belong to it if followed by an indented line.
- **Plugin keys:** Any key starting with `x-` is preserved verbatim for plugins/tools.

## Includes

- `include: path [offset]` merges another `.hss` in order; `offset` shifts all its times.
- Included Lines draw before the root file's Lines; styles override by name (root wins over later include over earlier include).
- Chapters in included files are dropped (with a Problem).
- `[mux]` and `[mux-track]` blocks in included files act as a series recipe overridden field-by-field by track key in the episode file. Cycles or duplicate IDs across includes are compile errors.

## Blocks (Canonical Order)

Blocks are separated by at least one empty line.

### 1. `[style Name]`
`font: <size> <family>` (required), `colours: <primary> <secondary> <outline> <back>`, `face: [bold] [italic] [underline] [strikeout]`, `weight: <n>`, `scale: <x> <y>`, `spacing: <px>`, `angle: <deg>`, `border: <style> <outline> <shadow>`, `align: <1-9>`, `margins: <l> <r> <v>`, `encoding: <n>`, `direction: auto|ltr|rtl`, `vertical` (flag), `srv3: <shadow> <karaoke|-> <c1> <c2> <c3>`.

### 2. `[group id] Name`
Optional `parent: <group-id>`. Members reference `group: <id>` and stay contiguous in Line order.

### 3. Lines (`@id start end`)
Fields: `style:` (required), `layer:`, `actor:`, `speaker:`, `effect:`, `margins:`, `group:`, flags (`comment`, `bookmark`, `hidden`, `forced`, `sound`), `status:` (`draft`\|`translated`\|`edited`\|`checked`\|`final`), `origin:` (`ai-transcribed`\|`ai-translated`\|`imported`), `source:`, `run-order:`, `plane:`, `motion-set:`, `motion-original:`, and last item `> <ASS text with inline override tags verbatim>` (or `>` for empty).

### 4. `[karaoke id] start end`
Fields: `style:`, `layer:`, `actor:`, `effect:`, `margins:`, `group:`, `comment`, `tag: k|kf|ko`, syllables `~ <cs-offset> <text>[|furigana]`, highlight sub-items `  + <cs-offset> [|reading]`, inline-fx `  fx: <name>`, word break `/`, optional `kanji-style:`, `kanji:` body (`<syl-count> <text>`), `kanji-skip`, `translation-style:`, `translation:`.

### 5. `[note id] [time]`
`line: <id>`, `kind: note|qc|review`, `section:`, `author:`, `done` (flag), `> <note lines>`.

### 6. `[edition id]` and `[chapter id] start`
- `[edition id]`: `name:`, `name.<bcp47>:`, flags `default`, `hidden`, `ordered`.
- `[chapter id] start`: `name:`, `name.<bcp47>:`, `end:`, `parent: <edition-or-chapter-id>`, flags `hidden`, `disabled`.

### 7. Generators: `[template id]`, `[graph id] Name`, `[effect id] kind`, `[motion id]`
- **`[template id]`**: `kind: template|code|mixin`, `class: once|pre-line|line|syl|furi|char|word|lword|lsyl|lchar|furichar`, `name:`, `templater: aegisub|karaok|hikari|0x539`, `style:` (repeatable), `all`, `actor:`, `fx:`, `fxgroup:`, `if:`, `unless:`, flags (`keeptags`, `notext`, `noblank`, `multi`, `char`, `nok0`, `keepspace`, `nomerge`, `prefix`), `loop:`, `layer:`, `seed:`, `body:`. (`aegisub` and `karaok` support Lua `!expr!`/`code`; `hikari` is Lua-free `$variables` only and runs without Lua trust; `0x539` is parsed/round-tripped but not yet supported for line generation.)
- **`[graph id] Name`**: `style:`, `seed:`, `body:` (2-space indented node-effect JSON; `textures.image` stores `file` as `<relative-path> <sha256>`).
- **`[effect id] gradient|layers|frames`**: `source: <line-id>` (repeatable for multi-line gradients), `seed:`, plus mode-specific fields (`mode:`, `tag:`, `from:`, `to:`, `glow:`, `border`, `shadow`, `animations:`, etc.).
- **`[motion id]`**: `source:`, `fps:`, `size:`, `frames:`, `reference:`, `frame-times:`, `playres:`, `follow:`, flags (`absolute`, `origin`, `clips-only`, `linear`, `keep-transforms`), `scale-tags:`, `blur-scale:`, `generator:`, `track:` body (`x y sx sy rot` per frame), optional `clip-track:`.
- **Rule:** One generator per Line (`effect` > `motion` > `graph`); duplicates are reported in diagnostics.

### 8. `[change id]`
Stores user edits to a generated Line: `source:`, `by:`, `node:`, `at:` (e.g. `syl 3 loop 2`, `along 0.5`, `frame 12`, `time 0.4`), `unit:`, plus `removed` or delta/old+new pairs (`start:`, `end:`, `was-style:`/`style:`, `was-layer:`/`layer:`, `was-text:`/`>`).

### 9. Muxing & Misc: `[mux]`, `[mux-track key]`, `[mux-attachment name]`, `[plugin id]`, `[ass]`
- `[mux]`: `source:`, `append:`, `output:`, `title:`, `chapters: hss|video|none`, `legacy-font-types`, `subset-fonts`, `global-tags:`, `segment-info:`, `split:` (mkvmerge `--split` syntax: `size:4G`, `duration:00:05:00`, `timestamps:00:05:00,00:21:30`, `parts:00:00:00-00:01:30.000`, `parts-frames:1-28800`, `frames:14400`, `chapters:all`; empty clears an inherited series split; note `mkvmerge --split` cannot split FLAC BD MKV audio tracks directly — single-part `parts:<start>-<end>` uses the FLAC-safe cut path, other modes require dropping or transcoding FLAC), `options:`.
- `[mux-track key]`: key is `this`, `source <video|audio|subtitles> [<lang>] [<n>]`, or `<relative-path>[#<n>]`. Fields: `drop`, `name:`, `language:`, 8 flags (`default:`, `forced:`, `enabled:`, `hearing-impaired:`, `visual-impaired:`, `text-descriptions:`, `original:`, `commentary:`), `delay:`, `stretch:`, `default-duration:`, `timestamps:`, `character-set:`, `cues:`, `compression:`, `tags:`, `options:`.
- `[mux-attachment name]`: `file: <relative-path> <sha256>`, `mime:`, `description:`, `drop`.
- `[plugin reverse-dns-id]`: plugin-owned fields.
- `[ass]`: unmapped ASS `info:`, `data:`, `section:` preserved for round-trip.

## Live Inspection

Read `hikari://document/hss` (active document) or `hikari://documents/{id}/hss`, `/blocks`, and `/diagnostics` for live serialized `.hss`, parsed blocks, and `hikari-hss-compile` + node-graph diagnostics.
