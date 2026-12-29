# HikariSub Source File (`.hss`), version 1

A HikariSub Source File holds one subtitle track and everything about how it is made: script properties, styles, Lines, comment Lines, karaoke, notes, groups, templates, node graphs, effects, motion, chapters and the mux recipe. It is plain text, so it can be read and written by hand and diffed and merged in Git. HikariSub compiles it to ASS and the other formats. The Lines that templates, graphs, effects and motion generate are build output, and the file never stores them ([ADR 0036](../adr/0036-hss-is-the-native-source-format.md)). What the user changed in one of them is stored, as a [`[change]`](#change-id) block.

The owner decided the format on [#859](https://github.com/altqx/hikari/issues/859), in Q859–Q918, what keeps version 1 working for later files in Q976–Q987, and its chapters and mux recipe on [#1572](https://github.com/altqx/hikari/issues/1572), in Q919–Q949 ([Muxing to MKV](../ux/mkv-mux.md)). The prior art is in three research notes: [the format](../research/hss-format.md), [generated output, seeds and comments](../research/hss-generation-and-comments.md), and [karaoke data and the Grid](../research/hss-karaoke-and-grid.md). How the app shows `.hss` data is in [the `.hss` Grid](../ux/hss-grid.md).

This page is the public specification. A reader written from it should load every file HikariSub writes, and HikariSub loads every file that follows it.

## A first look

```
HikariSub Source 1
seed: q4m7d2xa
title: Episode 4
playres: 1920 1080
video: ep04.mkv
include: ../shared/styles.hss
include: songs/op.hss 1:30.2

[style Default]
font: 72 Gandhi Sans
colours: &H00FFFFFF &H000000FF &H00201010 &H80000000
margins: 120 120 60

[group g4h2k7ma] Cold open

@k3m5x2qa 1:02.35 1:04.8
style: Default
group: g4h2k7ma
> Where are you going?

# Hana's line is timed to the door slam.
@p7d4n2ce 1:05.1 1:07.92
style: Default
actor: Hana
group: g4h2k7ma
source: どこへ行くの？
> To the shrine.

@x2b6t7mq 1:08.2 1:10.5
style: Default
comment
> TODO: check this against the script

[note n7c4k2pd]
line: p7d4n2ce
kind: review
> "Shrine" or "temple"? The kanji is 神社.
```

## Encoding and lines

- **Bytes.** UTF-8 with no byte order mark, LF line ends, and a newline after the last line (Q871). A reader also accepts CRLF and a leading byte order mark, and the next save writes LF with no mark.
- **Lines of the file.** "Line" with a capital L always means a subtitle Line. A line of the file is called a *text line* here.
- **Whitespace.** Values are taken exactly as written, so trailing spaces are part of a value. HikariSub never writes a trailing space, except where a Line's own text ends in one.
- **No Unicode normalisation** (Q987). Values are compared and written as their exact code points. Two style names, actors or speakers that differ only in normal form (NFC and NFD) are different, and Problems warns that they look the same.

## Grammar

The grammar is in [ISO 14977 EBNF](https://www.iso.org/standard/26153.html), over Unicode scalar values after the line ends are made LF. `LF` is U+000A, `SP` is U+0020. `char` is any scalar value except `LF`. `{ x }` is zero or more, `[ x ]` is optional, and `- ` is an exception.

```ebnf
file          = header , { header-item } , { gap , block } , { empty } ;
header        = "HikariSub Source " , version , LF ;
version       = digit , { digit } ;

header-item   = field | comment | empty ;
gap           = empty , { empty | comment } ;
empty         = LF ;
comment       = "#" , { char } , LF ;

block         = { comment } , block-head , { block-item } ;
block-head    = line-head | karaoke-head | named-head ;
line-head     = "@" , id , SP , time , SP , time , LF ;
karaoke-head  = "[karaoke " , id , "]" , SP , time , SP , time , LF ;
named-head    = "[" , kind , [ SP , label ] , "]" , [ SP , title ] , LF ;
kind          = lower , { lower | digit | "-" } ;
label         = id | style-name | plugin-id ;
plugin-id     = lower , { lower | digit | "-" } , "." , lower , { lower | digit | "-" | "." } ;  (* reverse-DNS, as in a plugin's manifest *)
style-name    = char-no-bracket , { char-no-bracket } ;
char-no-bracket = char - "]" ;
title         = { char } ;

block-item    = field | flag | text-line | syllable | word-break | comment ;
field         = key , ":" , ( SP , value | "" ) , LF , { body-line } ;
flag          = key , LF ;
key           = lower , { lower | digit | "-" } , [ "." , lang-tag ] ;  (* keys starting "x-" are for plugins and tools *)
lang-tag      = alnum , { alnum | "-" } ;         (* a BCP 47 tag, as in name.pt-BR *)
value         = { char } ;
body-line     = ( "  " , { char } | "" ) , LF ;   (* an empty body line counts only when an indented line follows *)
text-line     = ">" , [ SP , { char } ] , LF ;

syllable      = "~ " , offset , SP , syllable-text , LF , { syllable-field } ;
offset        = digit , { digit } ;                (* centiseconds from the block's start *)
syllable-text = { char } ;
syllable-field = "  " , ( key , ":" , SP , value | "+ " , offset , [ SP , "|" , value ] ) , LF ;
word-break    = "/" , LF ;

id            = 8 * base32 , { base32 } ;        (* 8 to 16 characters *)
base32        = "a" | "b" | "c" | "d" | "e" | "f" | "g" | "h" | "i" | "j" | "k" | "l" | "m"
              | "n" | "o" | "p" | "q" | "r" | "s" | "t" | "u" | "v" | "w" | "x" | "y" | "z"
              | "2" | "3" | "4" | "5" | "6" | "7" ;
time          = [ "-" ] , [ [ hours , ":" ] , minutes , ":" ] , seconds , [ "." , fraction ] ;
hours         = digit , { digit } ;
minutes       = digit , [ digit ] ;
seconds       = digit , [ digit ] ;
fraction      = digit , { digit } ;              (* 1 to 6 digits *)
lower         = "a" | "b" | ... | "z" ;
alnum         = lower | "A" | "B" | ... | "Z" | digit ;
digit         = "0" | "1" | ... | "9" ;
```

Rules the grammar can't say:

- **The header ends** at the first block head. Its fields can't be flags or bodies.
- **A block ends** at an empty text line that isn't followed by a body line, or at the end of the file. Blocks are separated by at least one empty text line.
- **A body** is the indented text lines after a field with no value (`key:` then LF). Each body line loses its first two spaces. Empty text lines inside a body belong to it when an indented line follows them. A body can't end in an empty line.
- **The text line** `> ` holds the rest of the text line verbatim. `>` alone is empty text. A Line has exactly one text line, and it is the block's last item.
- **Times.** Hours have no limit. Minutes and seconds are below 60 when a larger unit is written. A reader takes a fraction of up to six digits, a microsecond (Q979). The writer writes milliseconds, so a changed block rounds its times to the millisecond. Only include offsets can be negative.
- **Repeated keys.** A key may appear more than once only where this page says so (for example `include:`, `requires:`, `source:` on motion, and `tag:` on a gradient). A key repeated anywhere else keeps its first value, and the reader reports it.
- **Keys starting `x-`** are for plugins and tools, on any block (Q977). HikariSub never uses the prefix for its own keys. It keeps them on save, after the block's known fields, and plugins read and write them through the Hikari API, as in [Plugin and tool data](#plugin-and-tool-data).
- **Comments** are whole text lines starting with `#` in the first column (Q908). There are no trailing comments, because values are verbatim and ASS text holds `#`. An indented `#` inside a body is body text.
- **Unknown keys, flags and block kinds** follow [Versions and unknown data](#versions-and-unknown-data).

## Ids

- **Shape.** Eight characters from the lowercase base32 alphabet `a`–`z` and `2`–`7` (RFC 4648 letters, written in lowercase), picked at random. They are never counters (Q881). This is the same alphabet as the app's `_hikari_kara_source` tokens. A reader accepts 8 to 16 characters, so a later writer can make longer ids (Q979). HikariSub writes 8.
- **Who has one.** Lines, karaoke blocks, notes, groups, templates, graphs, effects, motion blocks, changes, editions and chapters. Styles are known by their unique name, `[mux-track]` blocks by their track key and `[mux-attachment]` blocks by their name. The header, the `[mux]` block and the `[ass]` block have none.
- **Scope.** An id is unique within its file. One namespace covers every block kind. References (`group:`, `line:`, `source:` and `parent:`) name an id in the same file. Only a change's `by:` may name a block of an included file, since a shared file often holds the templates.
- **Duplicates.** Within one file, a duplicate found on load keeps the first and gives the later block a new id, which marks the Document as changed (Q881) and emits a `duplicate_id` warning (`exit=1` in `hikarisub compile`). Across `include:` files, a duplicate id is a compile error (`include_duplicate_id`, `exit=2`) that names both files and writes nothing.
- **Copy and paste** always makes new ids. Moving a Line keeps its id.
- **A dangling reference** (a `group:` naming no group, for example) is kept as written and listed in Problems.
- **In the app,** a Line's id is its persistent identity. `LineId` stays the in-memory handle ([document-model.md](../document-model.md)), and the `.hss` id is stored beside it.

## Times and numbers

- **Times** are written in the shortest form that keeps their value (Q888). Leading zero units are left out, minutes and seconds take two digits after a larger unit, and the fraction loses its trailing zeros: `5.2`, `1:02.35`, `1:00:00`. A reader accepts any form the grammar allows, such as `0:01:02.350`.
- **Precision** is a millisecond in what HikariSub writes, and a microsecond in what it reads (Q979). ASS import gives centiseconds. Compiling to ASS rounds as the app's ASS writer does.
- **Numbers** are decimal, in the shortest form that reads back as the same double (`std::to_chars`), with no `+`, no exponent and no trailing `.0`. `-0` is written `0`.
- **Colours** are ASS colours, `&HAABBGGRR`, in eight uppercase hex digits.

## The header

The first text line is `HikariSub Source 1`. The script properties follow as fields, one per text line, in this order. Every one but `seed:` is left out when it has its default.

| Field | Value | ASS form | Default |
| --- | --- | --- | --- |
| `requires:` | A feature the file can't be read correctly without. Repeated, one feature each ([Versions and unknown data](#versions-and-unknown-data), Q976) | — | none |
| `seed:` | An id-shaped master seed, chosen when the file is made (Q906). Always written | — | — |
| `engine:` | The level of the generation rules, set when the file is made ([Versions and unknown data](#versions-and-unknown-data), Q978) | — | `1` |
| `title:` | Text | `Title` | none |
| `original-script:`, `original-translation:`, `original-editing:`, `original-timing:`, `synch-point:`, `updated-by:`, `update-details:` | Text | the `Original Script` … `Update Details` keys | none |
| `episode:` | The episode, as text. Filled from the file name when the file is made: `S01E04` gives `04`, or else the last run of digits not followed by `p` or `i` (Q927) | — | none |
| `language:` | The track's BCP 47 language tag. It is the muxed track's language too (Q936) | — | none |
| `source-language:` | The language of the Lines' `source:` text | — | none |
| `playres:` | Width and height | `PlayResX`, `PlayResY` | none |
| `layoutres:` | Width and height | `LayoutResX`, `LayoutResY` | none |
| `wrap:` | `0`–`3` | `WrapStyle` | `0` |
| `scaled-border:` | `yes` or `no` | `ScaledBorderAndShadow` | `yes` |
| `ycbcr:` | The matrix, as ASS writes it | `YCbCr Matrix` | none |
| `collisions:` | `normal` or `reverse` | `Collisions` | `normal` |
| `kerning:` | `yes` or `no` | `Kerning` | none |
| `timer:` | A number | `Timer` | none |
| `cps:` | The warning and error limits | `Hikari CPS Warning`, `Hikari CPS Error` | the app's |
| `line-length:`, `max-lines:` | A number | `Hikari Line Length`, `Hikari Max Lines` | the app's |
| `video:`, `audio:`, `keyframes:`, `timecodes:` | A path relative to this file, with `/` (Q873) | `Video File` … `Keyframes File` | none |
| `video-check:` | The video the file was timed to: its frame count, frame rate (a number, or a ratio such as `24000/1001`) and duration (Q984). No hash | — | none |
| `video-aspect:` | The shown aspect, width / height | `Video AR Mode` 4 and `Video AR Value` | the video's own |
| `honya:` | The Honya project folder, relative to this file | `Honya Project` | none |
| `automation:` | A script path, relative to this file, with `/`. Repeated, in load order. `$name.lua` is a script in Aegisub's automation folder: it is kept as written, and HikariSub doesn't load it | `Automation Scripts` | none |
| `export-step:` | An export filter's name. Repeated, in order | `Export Filters` | none |
| `font-file:`, `graphic-file:` | A relative path and the file's SHA-256 in lowercase hex. Repeated (Q861) | `[Fonts]`, `[Graphics]` | none |
| `include:` | A relative path to another `.hss`, and an optional time offset. Repeated, in order (Q870, Q872) | — | — |

- **Paths** are never absolute (Q873). A file outside the Project folder is "link only on this machine": its absolute path is kept in the User folder, keyed by this file's path, and the field is left out.
- **The video check** is written when a video is first opened with the file. When the opened video's frame count, frame rate or duration differs from it, a bar says which, so timing made for one encode isn't shifted onto another unnoticed. Accepting the new video rewrites the check.
- **View state** never goes in the file: scroll, selection, zoom, video position, the active Line, panels and layout (Q860).
- **Hikari srv3 options** are style fields (`srv3:`), and **QC notes** are `[note]` blocks.

## Includes

- **`include: path [offset]`** merges another `.hss` into this one when it compiles and when the app shows it. The offset is a time added to every time in the included file. It defaults to 0 and may be negative (Q870).
- **Order.** Included Lines come before this file's own Lines, in `include:` order, and each included file's Lines keep their own order. Within a layer, file order is draw order (Q882), so an include draws under the file's own Lines.
- **Styles** apply by name. A style in this file overrides an included one with the same name. Between two includes, the later one wins (Q872).
- **Header fields** of an included file are ignored, except its own `include:` lines. A `playres:` that differs from this file's is listed in Problems.
- **Nesting** is allowed. A cycle is an error that names the files.
- **Ids** stay scoped to their own file. If two files in one compile share an id, the compile fails (`include_duplicate_id`, `exit=2`) and names both (unlike a duplicate within one file, which warns with `duplicate_id` and reassigns the later block).
- **Editing.** Included Lines show in the Grid as read-only rows with the file's name. **Open *file*** (for example **Open op.hss**) in the context menu opens that file in its own tab. Editing an included style asks: **Change shared file** or **Override here** (Q872).
- **A styles-only file** is a `.hss` with styles and no Lines. It is the way to share styles across episodes.
- **Chapters** in an included file are dropped, with a note in Problems (Q931).
- **Mux blocks** in an included file are the series recipe, the usual one being `series.hss`. This file's `[mux]` and `[mux-track]` blocks override them field by field, by track key (Q926), and a `[mux-attachment]` block takes the place of theirs with the same name. The include's offset doesn't apply to them.

## Blocks

After the header, the blocks come in this order. Within each kind, file order is kept, and the app adds a new block after the last one of its kind, or where the user inserts it (Q882, Q884, Q885).

1. `[style]` blocks
2. `[group]` blocks
3. Lines (`@`), comment Lines and `[karaoke]` blocks, mixed, in Line order
4. `[note]` blocks
5. `[edition]` blocks
6. `[chapter]` blocks, in chapter order
7. `[template]` blocks
8. `[graph]` blocks
9. `[effect]` blocks
10. `[motion]` blocks
11. `[change]` blocks
12. the `[mux]` block, then `[mux-track]` blocks in track order, then `[mux-attachment]` blocks
13. `[plugin]` blocks
14. the `[ass]` block

A reader accepts the kinds in any order. The writer puts a block it re-lays out back in its kind's place.

### `[style Name]`

```
[style Sign]
font: 64 Noto Serif JP
colours: &H00F0F0F0 &H000000FF &H00303030 &H00000000
face: bold
border: 1 3 0
align: 8
margins: 40 40 80
srv3: glow+hard karaoke #FFE45C #7A2BD8 -
```

The name is case-sensitive, unique in the file, and can't hold `]`. Fields that belong together share a text line (Q888):

| Field | Value | Default |
| --- | --- | --- |
| `font:` | Size, then the family name. Always written | — |
| `colours:` | Primary, secondary, outline and back | `&H00FFFFFF &H000000FF &H00000000 &H00000000` |
| `face:` | Any of `bold`, `italic`, `underline`, `strikeout`, in that order | none |
| `weight:` | A numeric ASS Bold other than 0 and -1 | none |
| `scale:` | X and Y percent | `100 100` |
| `spacing:` | Pixels | `0` |
| `angle:` | Degrees | `0` |
| `border:` | Border style, outline and shadow | `1 2 2` |
| `align:` | Numpad alignment | `2` |
| `margins:` | Left, right and vertical | `10 10 10` |
| `encoding:` | The ASS encoding number | `1` |
| `srv3:` | Shadow types joined with `+` (or `none`), `karaoke` or `-`, then three colours (`#RRGGBB`, or `-` for none), as [srv3's options](../export.md#youtube-timed-text-srv3) | none |
| `direction:` | `auto`, `ltr` or `rtl`: the text's base direction (Q983) | `auto` |
| `vertical` | Flag: vertical text (Q983) | off |

- **Direction and vertical text compile** to ASS as a direction mark at the start of each of the style's Lines and after each `\N` (U+200E for `ltr`, U+200F for `rtl`, none for `auto`), and as an `@` before the font name for `vertical`. TTML gets `tts:direction` and `tts:writingMode`, and WebVTT the cue's `vertical:rl` setting and the same direction marks.

### `[group id] Name`

```
[group g4h2k7ma] Cold open
parent: f2k6m3qa
```

- A group has a name (the title) and an optional `parent:` (Q912). Groups nest through `parent:`.
- **Members** carry `group: id` (Lines and karaoke blocks), naming their innermost group. A group's members and its child groups' members stay next to each other in Line order, so groups can't cross.
- **Folded state isn't stored** (Q890).
- **Members that aren't next to each other** (after a hand edit or a merge) load as they are. The Grid shows the group once for each run, and Problems lists "“Cold open” is split", with **Move together**. Once an edit brings two parts next to each other, they are one group with one header, as the saved file will read.

### Lines

```
@p7d4n2ce 1:05.1 1:07.92
style: Default
layer: 1
actor: Hana
effect: Banner;20
margins: 0 0 40
group: g4h2k7ma
bookmark
source: どこへ行くの？
> {\an8}To the shrine.
```

The head holds the id, the start and the end (Q888). The fields follow in this order, and every one but `style:` is left out at its default:

| Field | Value | Default |
| --- | --- | --- |
| `style:` | A style name. Always written | — |
| `layer:` | A number | `0` |
| `actor:` | Text: the ASS Actor field | empty |
| `speaker:` | Text: who speaks the Line, kept apart from `actor:`, which styling and templates use (Q982) | none |
| `effect:` | The ASS Effect field, as text | empty |
| `margins:` | Left, right and vertical | `0 0 0` |
| `group:` | A group id | none |
| `comment` | Flag: a comment Line (Q894) | off |
| `bookmark` | Flag (Q890) | off |
| `hidden` | Flag: hidden in the Grid (Q890) | off |
| `forced` | Flag: a forced subtitle, shown even with subtitles off (Q982) | off |
| `sound` | Flag: a sound description for deaf and hard-of-hearing viewers (SDH) (Q982) | off |
| `status:` | `draft`, `translated`, `edited`, `checked` or `final` (Q981) | none |
| `origin:` | `ai-transcribed`, `ai-translated` or `imported`: where the text came from (Q981) | none, for typed text |
| `source:` | The source-language text this Line translates, verbatim (Q870, Q884) | none |
| `run-order:` | TLMode's run order: the translation's hash and the runs, as `_hikari_tm_order` without its `1;` | none |
| `plane:` | The perspective tool's outer quad, as `_aegi_perspective_ambient_plane` | none |
| `motion-set:`, `motion-original:` | An imported Aegisub-Motion set's uuid and original text, so Revert works | none |
| `text-format:` | How the text line is written. Version 1 has only `ass` (Q980) | `ass`, never written |
| `>` | The text, with its ASS override tags verbatim (Q883). Always last | — |

- **A comment Line** has the `comment` flag. It shows in the Grid in its place, isn't rendered, and compiles to an ASS `Comment:` (Q894).
- **Text** keeps only tags that render as they are. Tags that drive generated Lines, such as `\k`, `|` furigana, `#` highlights and `\-` inline-fx, belong in a `[karaoke]` block (Q895's rule).
- **ASS's comma rule** doesn't apply: style names, actors and effects may hold commas. Compiling to ASS writes a comma as `;`, as Aegisub does.
- **Status and origin** (Q981). `status:` has no default: a Line without one has no status. `origin:` is left out for text someone typed. A hand edit of the text removes `origin:`, since the text is no longer what the AI or the import gave.
- **Forced and SDH versions** (Q982). Export can write a forced-only version (only `forced` Lines) and a version without sound descriptions (no `sound` Lines), beside the full one.
- **A `text-format:` this version doesn't know** opens the file read-only. A writer that uses a later text format also adds its `requires:`.
- **Not in ASS.** `speaker:`, `forced`, `sound`, `status:` and `origin:` have no ASS form and aren't compiled, as `bookmark` and `hidden` aren't. So a trip from `.hss` to `.ass` and back loses them, and ASS import fills none of them.

### `[karaoke id] start end`

One block for each sung line (Q896, Q897):

```
[karaoke r6m2q4za] 1:20 1:23.5
style: Romaji
actor: Lead
tag: kf
~ 0 ki
~ 32 mi
  fx: paint
~ 51 no
/
~ 70 a|あ
  + 85 |し
~ 95 ta|た
kanji-style: Kanji
kanji:
  2 明日
  1 た
translation-style: Translation
translation: Tomorrow, again
```

| Item | Value | Default |
| --- | --- | --- |
| `style:` | The style templates select on. Always written | — |
| `layer:`, `actor:`, `effect:`, `margins:`, `group:` | As on a Line | as on a Line |
| `comment` | Flag: not compiled and not selected by templates. Bake sets it | off |
| `tag:` | The tag kind for every syllable: `k`, `kf` or `ko`. ASS `\K` reads as `kf` | `k` |
| `~ offset text` | A syllable. The offset is in centiseconds from the block's start, and the syllable lasts until the next offset or the block's end | — |
| `\|reading` | Furigana: the part of the syllable text after its first `\|` (or `｜`), with karaskel's `!` and `<` prefixes | none |
| `  + offset \|reading` | A highlight joined to the syllable above (ASS `#`), with its own start and optional reading | none |
| `  fx: name` | Inline-fx, from this syllable until the next `fx:` in the block. `fx:` with no name ends it | none |
| `/` | A word break after the syllable above. Syllable text never ends in a space (Q896) | — |
| `kanji-style:`, `kanji:` | The kanji timer's pairing, now kept (Q897, Q901): the style of the kanji line and its groups, one per body line, as the number of syllables the group spans and its text | none |
| `kanji-skip` | Flag: the kanji timer skips this block (`_hikari_kanji_skip`) | off |
| `translation-style:`, `translation:` | A translation of the whole sung line | none |

- **Syllable text** keeps the tags that render, such as `{\c&H0000FF&}`. Offsets must not decrease, and a syllable past the block's end is listed in Problems.
- **A last syllable that ends early.** When the sung text ends before the block does, an empty syllable (`~ offset` with no text) follows the last one.
- **Kanji groups** are written as the kanji timer writes the kanji line: a group's text can have a reading (`2 明日|あした`), and `#` or `#|reading` is a highlight of the group before it. A group over 0 syllables is text without timing.
- **No template selects it:** the block compiles to one Dialogue with `\k` tags, of the `tag:` kind, from the syllables. Highlights fold into their syllable, readings and inline-fx are left out (they don't render), and each word break becomes a space at the end of its syllable. The kanji line compiles the same way, one `\k` for each group, and the translation compiles to a plain Dialogue (Q898).
- **Once a template selects it,** only the templates' output is written for that line (Q898). Templates see the main line, the kanji line and the translation as karaoke Lines in their own styles, so `$style`, `$actor`, `line.furi`, `syl.highlights` and `syl.inline_fx` work as in Aegisub.

### `[note id]`

```
[note k6d3m2qa] 12:40.5
kind: qc
section: Timing
done
> Flash frame at the cut.
> Check against the keyframes.
```

| Item | Value | Default |
| --- | --- | --- |
| title | An optional time, for a note on a moment (QC) | none |
| `line:` | The Line id it belongs to (Q884) | none |
| `kind:` | `note`, `qc` or `review` | `note` |
| `section:` | The QC section | none |
| `author:` | Who wrote it, for a pinned AI review note the agent's name | none |
| `done` | Flag | off |
| `>` | The note's text, one text line per line of the note | — |

Notes come after the Lines. A note is a mark on its Line in the Grid. **Turn into a note** makes a note from a comment Line (Q889). Only pinned review notes go in the file, never whole AI chats (Q860).

### `[template id]`

```
[template t5k2m7qa]
class: syl
style: Romaji
loop: 3
noblank
layer: 2
body:
  {\an5\pos($scenter,$smiddle)\t(0,$sdur,\fscx120)}
```

One field for each Aegisub modifier (Q891, Q910):

| Field | Value | Default |
| --- | --- | --- |
| `kind:` | `template`, `code` or `mixin` | `template` |
| `class:` | `once`, `pre-line`, `line`, `syl`, `furi`, `char`, `word`, `lword`, `lsyl`, `lchar` or `furichar` | `syl` |
| `name:` | A named `line` or `pre-line` template's name | none |
| `templater:` | `aegisub` (Karaoke Templater 2.1.7), `karaok`, `hikari` (Lua-free native templater), or `0x539` (parsed and round-tripped; not yet supported for line generation) | `aegisub` |
| `style:` | The style it selects. Repeated for 0x's sets | none |
| `all` | Flag: any style | off |
| `actor:` | An actor it selects. Repeated | none |
| `fx:`, `fxgroup:` | Inline-fx and fx group selection | none |
| `if:`, `unless:` | Conditions | none |
| `keeptags`, `notext`, `noblank`, `multi`, `char`, `nok0`, `keepspace`, `nomerge`, `prefix` | Flags | off |
| `loop:` | A count, or a name and a count for 0x's named loops (repeated) | none |
| `layer:` | The output's first layer | `0` |
| `seed:` | This template's seed (Q906) | the header's |
| `extra:` | Modifiers this version doesn't know, verbatim (reported) | none |
| `body:` | The template text or code, with `$vars` and `!expr!` verbatim | — |

- **File order** is run order, as in Aegisub: it matters for named templates and code. In a file with several templaters, each runs once with all of its blocks, in the order of their first blocks.
- **Templater flavours.** `aegisub` and `karaok` run Lua `!expr!` expressions and `kind: code` blocks (requiring folder trust or `--trust`). `hikari` uses `karaok` layout rules (0.1 px precision, keeps 0-duration syllables, `char`/`word`/`lchar`/`lword`/`lsyl`/`furichar` classes) with `$variables` only and forbids `!expr!` and `kind: code`, so it runs without Lua trust. `0x539` blocks are preserved on load/save but currently fail line generation with an unsupported-block error.
- **A limit** stops a file whose loops would never end: all templates together may run 500,000 times, loops counted, write 64 MB of text, and complete within the Lua execution timeout (default 10 seconds; configurable via `--timeout` in `hikarisub compile`). The block where it stops gets the error, and nothing is made.
- **A code body** may be several text lines. "Include sources for Aegisub" writes it as one Comment line, joined with spaces, and warns when a `--` comment would swallow the code after it.

### `[graph id] Name`

```
[graph h3m6k2qa] Sparkles
style: Romaji
seed: b7d2m4qa
body:
  {
    "nodes": [
  ...
```

- **The graph is the file's own copy** (Q914). The `.hikari/node-effects/` and User folder libraries are presets: **Save to library** and **Insert from library** copy, with no live link.
- `style:` selects karaoke as the `graph <name>` Comment line's Style does today ([node-effects.md](../node-effects.md)). `seed:` overrides the header's.
- **The body** is the graph's JSON as the node engine writes it, pretty-printed: two-space indent, one member per text line, nodes and links in the engine's order. So two edits to different nodes merge.
- **Chosen Lines.** An entry of the graph's `sources` or `skip` also has the Line's or karaoke block's `id`, and then only the id counts: the Line stays chosen when its text or times change. An entry without one, as an imported graph has it, finds the Line by its times, style and text. Convert to .hss writes the ids.
- **What a source shows.** A karaoke block that a graph made at least one Line from doesn't show its own `\k` Line. A kanji or translation Line goes too when the graph takes its style. An ordinary Line that a graph made Lines from is written as a Comment. A source with the `comment` flag makes nothing.
- **A `.hss` has no Apply.** The Node effects mode edits the block, and the graph's Lines follow each edit.

### `[effect id] kind`

A Line-making tool's settings and its source Line, generated at compile (Q899). The tools write a block in a `.hss` instead of Lines. Their settings are the fields below, named after the tools' options and left out at their defaults. Every effect has `source:` (a Line id; a gradient between picked Lines repeats it, in Grid order) and an optional `seed:`.

| Kind | Fields | Output |
| --- | --- | --- |
| `gradient` | `mode:` (`rect`, `rotated`, `skew`, `clip-edge`, `wedge`, `by-char`, `by-line`); `tag: key from to`, repeated; `from:` and `to:` points; `skew:`; `strip:`, `overlap:`, `accel:`; `blend:` (`rgb` or `hsl`); `merge`; `shape:` (`wedge`, `box`, `ring`, `star`, `vignette`), `mask:`, `spacing:`, `thickness:`, `centre:`, `hole:`, `spikes:`; `measured` | Strips in place of the source Line |
| `layers` | `glow: blur border colour alpha`, repeated; `border`, `under:`, `border-blur:`, `fade-fix:`, `second-border: width colour`; `shadow`, `steps:`, `near: colour alpha`, `far: colour alpha`; `default-blur:` | The built Lines, then the source Line as the tool leaves it: on a layer above them, without what now has its own Line. Together they take the source Line's place |
| `frames` | `animations:` (`keep` or `bake`) | One Line for each frame, in place of the source Line. A source with more than 20,000 frames is an error in the block |

- **Edits keep it whole,** in the same undo step. A copy, a pasted Line and each part of a split Line have the effect of the original: an effect gets its own copy when all its Lines were copied, and `[motion]` lists the new Line too. A deleted, cut or joined Line leaves its block, and a block with no Line left goes.
- **A gradient's settings.** `tag:` is a tag's name and its first and last value, `tag: 1c &H000000FF &H00FF0000`: a colour as elsewhere in the file, an alpha as `&HFF`, any other tag a number. Points are `x y` in script pixels, and `mask:` is the mask's two or three points in a row. The tool writes at most three decimals and only what its mode uses. The two flags are on when they are there: `merge` joins equal strips, `measured` spaces characters by their width instead of their count. A value the tool wouldn't take is an error in the block.
- **A gradient with more than one `source:`** blends from Line to Line in the strip modes, with no `tag:`: all its strips come at the last Line and the others give none. When the last is a comment Line, or isn't in a forced-only or no-SDH version, they come at the last one that shows, and the values of the hidden Lines still count. A Line that is missing, or named twice, is an error in the block. In `by-line` each Line gets one step of the `tag:` values. In the other modes each Line gets the whole gradient, and the tool writes one block for each Line. A Line that moves (`\move`) is measured where it starts.
- **A comment Line makes nothing.** Its effect or motion block stays, and runs again once the Line isn't a comment.
- **One generator for each Line** (Q918). A Line is the source of at most one effect or motion block, and a graph makes nothing from such a Line, whether it names the Line or takes its style. A second block for a Line leaves it alone: an effect goes before motion, and both before a graph. Problems lists it, except for a graph that only takes the style of a Line without karaoke timing. The effect tools refuse a Line that a graph names. To chain (motion over gradient strips, say), Bake the first.
- **`layers` values.** A colour is `&H00BBGGRR`, or `-` for the Line's own. An alpha is `&HAA`. No `glow:`, `border`, `second-border:` or `shadow` means that part is off. `under:` is `border` or `transparent`, and `fade-fix:` is milliseconds or `off`. Without `border-blur:` and `steps:` the tool works them out from the Line.
- Lua macros that add Lines, Gradient Factory among them, still make real Lines (Q892).

### `[motion id]`

```
[motion m2k7d4qa]
source: p7d4n2ce
fps: 23.976
size: 1920 1080
frames: 1520 1598
reference: 1
frame-times: video
playres: 1920 1080
follow: x y scale rotation rect-clips vector-clips
generator: 1
track:
  812.5 640.25 100 100 0
  813.75 640.5 100.2 100.2 -0.1
  ...
```

Motion data and its options, generated at compile (Q892, Q911):

| Field | Value | Default |
| --- | --- | --- |
| `source:` | A Line id. Repeated for several Lines | — |
| `fps:`, `size:` | The track's Units Per Second and source size | — |
| `frames:` | The first and last video frame it covers | — |
| `reference:` | The reference frame, relative (a-mo's start frame; -1 is the last) | `1` |
| `frame-times:` | `video`, `timecodes`, or `fps` and a number | `video` |
| `playres:` | The script's PlayRes when it was applied | — |
| `follow:` | Any of `x`, `y`, `scale`, `rotation`, `rect-clips`, `vector-clips`, `rect-to-vector` | `x y scale rect-clips vector-clips` |
| `absolute`, `origin`, `clips-only`, `linear` | Flags | off |
| `keep-transforms` | Flag: a-mo's Interpolate transforms off | off |
| `scale-tags:` | Any of `border`, `shadow`, `blur` | all three |
| `blur-scale:` | A number | `1` |
| `clip-follow:` | As `follow:`, for the clip track | as `follow:` |
| `generator:` | The motion generator's version | — |
| `track:` | One frame for each body line: x, y, scale x, scale y and rotation (Q885) | — |
| `clip-track:` | The separate clip track, the same way | none |

A source Line with a frame outside `frames:` can't follow the track: the block is listed in Problems and nothing is compiled. A comment Line stays as it is.

In an included file with an offset, `frames:` counts from the times in that file, and the offset moves the Lines that come out.

### `[change id]`

```
[change c3p6m2qa]
source: r6m2q4za
by: t5k2m7qa
at: syl 3 loop 2
unit: no
start: -0.12
was-layer: 2
layer: 4
was-text: {\an5\pos(640,360)\t(0,190,\fscx120)}no
> {\an5\pos(640,350)\t(0,190,\fscx120)}no
```

What the user changed in one generated Line. The Line itself isn't stored: its block makes it again, and the change is laid over it ([Changes to generated Lines](#changes-to-generated-lines)). The first fields say which Line:

| Field | Value | Default |
| --- | --- | --- |
| `source:` | The id of the Line or karaoke block it is made from. Always written | — |
| `by:` | The id of the template, graph, effect or motion block that makes it. Always written | — |
| `node:` | In a graph's output, the id of the Emit node | none |
| `at:` | Its place in what that block makes from the source, as in [Places](#places) | none: it is the only one |
| `unit:` | The text of the first unit that `at:` counts (a syllable, word or character), as it was | none |
| `source-times:` | The source's start and end when the change was made. Only with `at: time` | — |

The others say what is different. Only what the user changed is written, after the value it replaced:

| Field | Value |
| --- | --- |
| `removed` | Flag: the Line is left out. No field below is read with it |
| `start:`, `end:` | How much later the Line starts or ends than it is made, as a time that may be negative. So it needs no old value, and it stays right when the source moves |
| `was-style:`, `style:` | The style |
| `was-layer:`, `layer:` | The layer |
| `was-actor:`, `actor:` | The Actor field |
| `was-effect:`, `effect:` | The Effect field |
| `was-margins:`, `margins:` | Left, right and vertical |
| `comment:` | `yes` or `no`: whether it is a comment Line. The old value is the other one |
| `was-text:`, `>` | The whole text, as made and as changed |

- **An empty old or new value** is the key with nothing after it: `was-actor:`.
- **One of a pair without the other** is an error.
- **The text line** is the block's last item, as in a Line.

#### Places

`at:` is a list of parts, each a word, with a name after a colon where the table says so, and a number: `syl 3 loop:spark 2`. Every maker counts from 1. A space in a name is written `%20`, and a `%` is `%25`.

| Block | Parts |
| --- | --- |
| `[template]` | `kanji` or `translation` when it is made from that line of the karaoke block. Then `syl`, `word`, `furi` or `highlight` and its number in the karaoke line, and `char` and its number in that unit, or in the line when there is none. Then `loop` for each loop, the outer one first; a named loop is `loop:name` |
| `[graph]` | `kanji` or `translation`, `syl` or `furi`, and `char`, as for a template. Then `loop:` with the node's id for each node that makes several of one, the outer one first: `loop:petals 3`. So a node added between them doesn't move a change to another Line |
| `[effect]` `gradient` | `along` and a point from 0 to 1 on the gradient's way: the strip that covers it. None when there is one Line, as with `mode: by-char` |
| `[effect]` `layers` | `glow` and its number in the block, `second-border`, `border`, `shadow` and its step, the nearest first, or `text` for the source as the effect leaves it |
| `[effect]` `frames` | `time` and a number of seconds from the source's start: the Line shown at that moment |
| `[motion]` | `frame` and its number in the track, as `reference:` counts: the first one the Line shows. A change goes to the Line that shows that frame. None when the motion is linear |

- **`nth`** and a number is the last part, for Lines that are the same in all of this: `nth 2` is the second of them. The first has no `nth`.
- **Points.** `along` and `time` name a point inside the Line, not its number. So a change stays where it is in the picture when strips get wider or a Line is trimmed. HikariSub writes the middle of the Line.
- **A word a reader doesn't know** is kept, and the change finds no Line.

### `[edition id]`

```
[edition e4t7k2qa]
name: Main
name.ja: 本編
default
```

A Matroska edition (Q932). Chapters without an edition don't need one: a file with chapters and no `[edition]` block has one implicit edition, which is the default.

| Field | Value | Default |
| --- | --- | --- |
| `name:`, `name.<bcp47>:` | The edition's name. `name:` is in the header's `language:`, or `und` without one, and each `name.<tag>:` adds a language | none |
| `default`, `hidden`, `ordered` | Flags | off |

- **One default edition.** When none has `default`, the first is the default. A second `default` is listed in Problems.
- **Ordered editions** need an `end:` on each of their chapters. One without it is listed in Problems, and the mux refuses these chapters. Linked segments are a Future card.

### `[chapter id] start`

```
[chapter c7m2p4xa] 1:30.197
name: Opening
name.ja: オープニング
end: 3:00.013

[chapter c3k5d2ma] 3:00.013
name: Part A
```

A chapter, its start time as the title (Q924, Q932, Q933).

| Field | Value | Default |
| --- | --- | --- |
| `name:`, `name.<bcp47>:` | As on an edition | none |
| `end:` | A time | none |
| `parent:` | An edition id, or a chapter id to nest under that chapter | the default edition |
| `hidden` | Flag | off |
| `disabled` | Flag: Matroska's enabled flag set to 0 | off |

- **Times** are milliseconds. With a video loaded, the app snaps them to frame starts and stores the millisecond-rounded time mkvmerge writes for that frame, through the timecodes for variable frame rate. There is no early shift (Q933).
- **Chapter order** is file order within each parent, and the app keeps it by start time. In an `ordered` edition it is the order of playback, so the app keeps it as it is there.
- **Nesting** has no limit. A cycle, or a `parent:` naming a Line, is listed in Problems and the chapter goes to the default edition.
- **Compiling to ASS** leaves chapters out. The [mux](../ux/mkv-mux.md#chapters) writes them, and the app shows them on the seek bar and in the Chapters panel.

### `[mux]`

```
[mux]
source: ../raws/ep04.mkv
output: mux/{video}.mkv
title: {title} – {episode}
chapters: hss
```

The recipe for muxing this track into a video ([Muxing to MKV](../ux/mkv-mux.md)) (Q926, Q937). It holds concrete picks, which override the Project's preset rules. A file with only mux blocks is a series recipe for episodes to include.

| Field | Value | Default |
| --- | --- | --- |
| `source:` | The source video, a relative path | the header's `video:` |
| `append:` | A file that goes on where the source video ends, a relative path. Repeated, in order. Each kept track of the video goes on with the track of the same number. Empty turns off the files of the series | none |
| `output:` | The output name pattern, with [the tokens](../ux/mkv-mux.md#output-names) | the preset's, or `mux/{video}.mkv` |
| `title:` | The segment title, with the tokens | none |
| `chapters:` | `hss`, `video` or `none` (Q931) | `hss` when this file has chapters, else `video` when the video has some, else `none` |
| `legacy-font-types` | Flag (Q935) | the preset's |
| `subset-fonts` | Flag (Q934) | the preset's |
| `global-tags:`, `segment-info:` | A relative path | none |
| `split:` | mkvmerge's `--split` value (`size:`, `duration:`, `timestamps:`, `parts:`, `parts-frames:`, `frames:`, `chapters:`). Empty turns off the split of the series | none |
| `options:` | Additional mkvmerge options, as one shell-quoted line (Q947) | none |

- **`split:` syntax and FLAC BD MKVs.** `split:` accepts mkvmerge's `--split` modes verbatim:
  - `size:<size>` (e.g. `size:4G`, `size:700M`)
  - `duration:<duration>` (e.g. `duration:00:05:00`, `duration:00:20:00`)
  - `timestamps:<t1>,<t2>,…` (e.g. `timestamps:00:05:00,00:21:30`)
  - `parts:<start>-<end>[,[+]<start>-<end>…]` (e.g. `parts:00:00:00-00:01:30.000`; prefixing later parts with `+` joins them into one file)
  - `parts-frames:<start>-<end>[,[+]<start>-<end>…]` (e.g. `parts-frames:1-28800`)
  - `frames:<n>[,<n>…]` (e.g. `frames:14400`)
  - `chapters:all` or `chapters:<n>[,<n>…]`
  - **FLAC audio on Blu-ray MKVs:** `mkvmerge --split` refuses to split tracks encoded with FLAC. HikariSub detects unsplittable FLAC tracks before muxing: single-part `parts:<start>-<end>` ranges can be cut via HikariSub's FLAC-safe ffmpeg cut path, while other split modes require dropping or transcoding the FLAC track first.

### `[mux-track key]`

```
[mux-track source audio ja]
name: Japanese
default: yes

[mux-track this]
name: English (Signs & Songs)
default: yes

[mux-track source subtitles en]
drop
```

One track of the mux, by its key, with what differs from the preset's rules. It is kept unless it has `drop`, even when a rule leaves it out. File order is track order. Tracks that no block names follow in the source's order.

- **Keys.**
  - `this`: this file, compiled to ASS;
  - `source <type> [<lang>] [<n>]`: a track of the source video, where type is `video`, `audio` or `subtitles`, the language is a BCP 47 prefix, and `n` counts from 1 among the matching tracks (`source audio ja 2`);
  - a relative path: another `.hss` (compiled to ASS), `.ass` or media file, with `#<n>` for its nth track (`../signs.hss`, `extra/commentary.mka#1`).
- **Only compiled ASS is muxed.** `this` and every `.hss` key go into the MKV as their compiled ASS, never as `.hss`, and a `[mux-attachment]` can't name a `.hss`.
- **Fields:**

  | Field | Value | Default |
  | --- | --- | --- |
  | `drop` | Flag: leave the track out | off |
  | `name:` | Text | the track's own |
  | `language:` | A BCP 47 tag | the track's own; `this` takes the header's `language:` |
  | `default:`, `forced:`, `enabled:`, `hearing-impaired:`, `visual-impaired:`, `text-descriptions:`, `original:`, `commentary:` | `yes` or `no` | the rules', else the track's own |
  | `delay:` | A time, which may be negative. A `0` in the file is kept, because it overrides a series file's delay | `0` |
  | `stretch:` | A ratio, as mkvmerge's `--sync` takes it | none |
  | `default-duration:` | mkvmerge's `--default-duration` value | none |
  | `timestamps:` | A relative path | none |
  | `character-set:`, `cues:`, `compression:` | mkvmerge's values | none |
  | `tags:` | A relative path | none |
  | `options:` | Additional options for this track | none |

- **Video and audio properties** (display size, cropping, colour and the rest) use mkvmerge's option names without the `--`, as fields (`display-dimensions: 1920x1080`).
- **A key that matches no track** is listed in the Mux window and in Problems. A mux with one fails its check before running.

### `[mux-attachment name]`

```
[mux-attachment cover.jpg]
file: art/cover.jpg 3a9c…e01f
mime: image/jpeg
description: Episode 4 cover
```

An attachment besides the collected fonts, by its name in the MKV. It replaces the source's attachment of the same name. Collected fonts aren't written: the font check finds them again (Q920). A block without `file:` and `drop` keeps the source's attachment or font of this name, whatever the font check says. A `file:` that is missing or has another hash is left out, and the Mux window says so.

| Field | Value | Default |
| --- | --- | --- |
| `file:` | A relative path and the file's SHA-256 in lowercase hex | none: the source's attachment of this name |
| `mime:` | A MIME type | from the file |
| `description:` | Text | none |
| `drop` | Flag: leave out the source's attachment of this name, or a collected font | off |

### `[plugin plugin-id]`

```
[plugin com.example.line-tools]
glossary: shows/hana.toml
x-last-run: 2026-12-02
```

One plugin's data for the whole file, under the plugin's id from its manifest (Q977). Its fields are the plugin's own, with any keys the grammar allows, and HikariSub keeps the block as written. One block per plugin id; a second is listed in Problems. See [Plugin and tool data](#plugin-and-tool-data).

### `[ass]`

ASS data with no `.hss` field, kept so a compile writes it back (Q887, Q893):

```
[ass]
info: Some Key: its value
data: p7d4n2ce _aegi_something e#3Avalue
section:
  [Some Section]
  Data: anything
```

- `info:` is an unknown `[Script Info]` line. `data:` is an unknown extradata entry: the Line id, the key and the value, encoded as Aegisub writes it. `section:` is an unknown section, verbatim. Each is repeated, in order.

## Comments in the file

Whole-line `#` comments are kept on every save (Q908):

- **A comment directly above a block** belongs to it. It moves and is deleted with the block.
- **A comment followed by an empty text line** stands alone, and stays where it is among the blocks around it.
- **A comment between fields** belongs to the field after it. It stays when the app rewrites the block, and goes when that field is removed.
- **A comment at the end of the file** stays at the end.

## Versions and unknown data

- **The version is 1, and stays 1** (Q986, which widens Q865). New keys, flags, block kinds and values are added to version 1. Version 2 is only for a change to the grammar that a version 1 reader can't parse, and HikariSub always reads version 1.
- **Stability** (Q986). A key or block kind is never renamed or given a new meaning. A retired key is still read, and the next save of its block writes what replaced it.
- **Required features** (Q976). `requires:` names a feature that a reader must know to read the file correctly. A writer adds one only when the file uses that feature, and each feature that needs one names its `requires:` value on this page; version 1 has none yet. A file that requires a feature this version doesn't know opens read-only, with a bar naming the feature, and doesn't compile. Data a reader doesn't know and that no `requires:` names is optional: it is kept, and the file still compiles.
- **The rules level** (Q978). `engine:` is the level of the rules that make Generated Lines (templates, graphs, effects, motion, seeds and the maths library) that the file was made under. A new file takes the app's level, which is 1 until a later HikariSub changes those rules. A newer HikariSub compiles a file under its level's rules, as `templater:` keeps the `aegisub` and `karaok` templaters apart, or, where it can't, warns before writing output that differs. **Update rules** raises the file's `engine:` to the app's level as one undo step, and the next compile may change Generated Lines. A level above the app's opens read-only, as a higher version does.
- **Unknown fields and flags** are kept in their block, after the known ones, in the order read.
- **Unknown block kinds** are kept verbatim, in their place among the blocks.
- **A higher version** opens read-only, with a bar: "Made by a newer HikariSub".
- **Errors.** A text line that fits no rule is an error with its line and column. The file opens read-only and Problems lists each error. A file with Git conflict markers opens the [Merge tab](../ux/source-control.md#the-merge-tab) instead.

## Writing a file

The app writes one canonical layout, so saving an unchanged Document writes the same bytes (Q862):

- **Only the blocks that changed are laid out again.** Every other block is written as it was read, comments and spacing included, with LF line ends.
- **A changed block** is written in canonical form:
  - fields in the order of their kind's table, unknown ones after them, defaults left out, `style:` always written (Q888);
  - shortest times and numbers;
  - one space after `:`, flags as a bare key, bodies indented two spaces;
  - its comments kept in place, by the rules above.
- **Between blocks:** one empty text line. The header ends with one empty text line.
- **New blocks** go after the last block of their kind, or where the user inserts them.

## Compiling

To compile is to make a target file from a `.hss` and its includes, with the generated Lines, without changing the `.hss`. Export, `hikarisub compile` and the opt-in **Also write ASS on save** compile (Q864, Q866).

### To ASS

- **Byte-stable.** The same `.hss`, its includes and inputs, with the same HikariSub, give the same ASS bytes on every OS (Q864, Q886, Q907).
- **What goes in** (Q895):
  - every Line, with comment Lines as `Comment:`;
  - each karaoke block's `\k` Lines, or its templates' output;
  - the Lines that every graph, effect and motion block generates;
  - the `[change]` blocks, laid over those Lines.
- **What doesn't:** karaoke sources, templates, graphs, effects, motion, notes, groups, bookmarks, the hidden flag, speakers, the forced and sound flags, status and origin, chapters, mux blocks, the video check, `x-` keys and `[plugin]` blocks.
- **A file that requires an unknown feature** doesn't compile ([Versions and unknown data](#versions-and-unknown-data)).
- **Include sources for Aegisub** (Export, off by default) also writes:
  - karaoke blocks as karaoke Comment lines, with `\k`, `#`, `|` and `\-` built from them;
  - templates as `template …` and `code …` Comment lines, and the `Karaoke Templater` key for `karaok`;
  - graphs as `graph <name>` Comment lines;
  - motion's `a-mo` extradata on its Lines, so Aegisub-Motion's Revert works.
- **The layout:**
  - `[Script Info]` has `ScriptType: v4.00+`, then the header's keys in the header's order, then the `[ass]` block's `info:` lines, then the stamp. There's no generator comment.
  - `[Aegisub Project Garbage]` has the media, automation and export fields, as paths relative to the output file. So is `Honya Project` in `[Script Info]`. Dummy video and audio names (`?dummy:…`, `dummy-audio:…`) stay as they are.
  - `Automation Scripts` marks each `automation:` path with `~`, which means beside the subtitle file; HikariSub and Aegisub read a relative path only with it. A `$` path stays as written. The format has no way to escape `|`, `~` and `$`, so a script whose path contains one of them (after a leading `$`) is left out, with a warning.
  - `[V4+ Styles]` and `[Events]` use the standard Format lines. Styles are written in include order, then the file's own. An override takes the place of the style it overrides.
  - `[Aegisub Extradata]` holds the Lines' `data:` entries and the generated-Line links, with ids counted from 1 in event order.
  - Then the `[ass]` block's sections, and `[Fonts]` and `[Graphics]` when **Embed fonts** is on (Q861).
  - Line ends and the byte order mark are as the app's ASS writer writes a new file.
- **Event order** is Line order. Each karaoke block's output sits in the block's place. Effect and motion output takes its source Line's place. A graph's output follows its source ([what the source shows](#graph-id-name)).
- **Generated Lines are linked** to their source by Hikari's existing extradata (Q917). Template and graph output carries `_hikari_kara_from` with `1;` and the karaoke block's id. Effect and motion output carries `_hikari_from` with `1;` and the source Line's id. So HikariSub's `.ass` Grid folds them under their source, and the read-back below can split them.
- **The stamp** is the last `[Script Info]` key (Q905):

  ```
  HikariSub Source: <input hash> <output hash>
  ```

  - The input hash covers what [the cache's keys](#the-cache) cover, for the whole file, and the `[change]` blocks, as 64 lowercase hex digits. It covers the app's version, the `engine:` level and the `requires:` features without writing them (Q886). **Embed fonts** and the forced-only and no-SDH versions don't change it.
  - The output hash is the SHA-256 of the generated Lines' event lines, with their changes, in order, each ending in LF. When templates or graphs add styles (a furigana style, say), those `Style:` lines follow, written the same way. They are the last ones in `[V4+ Styles]`.
  - An export whose steps or choice of Lines changed the generated Lines has no stamp.

### To other formats

- SRT, WebVTT, TTML, srv3 and the other [Export as](../export.md) formats compile to the ASS Document in memory, then run the existing exporter on it (Q864).
- **Comment Lines** are left out of SRT and TTML, and become `NOTE` blocks in WebVTT (Q909).
- **srv3** takes its options from the styles' `srv3:` fields.
- **Forced-only and no-SDH versions** leave out every Line without `forced`, or every `sound` Line (Q982). TTML and WebVTT take the styles' direction and vertical text as in [`[style Name]`](#style-name).

### `hikarisub compile`

```
hikarisub compile <in.hss> -o <out> [--format ass|srt|vtt|ttml|srv3] [--include-sources] [--embed-fonts] [--trust] [--timeout <seconds>] [--json] [--english]
```

- It runs without a window or a display (Q864), and writes the bytes that Export writes with its own options as they are at first. `--include-sources` and `--embed-fonts` are for ASS only, and both are off unless they are given.
- Without `--format`, the ending of `<out>` says the format.
- An `<out>` that exists is replaced, in one step, so a failed write leaves the earlier file. The `.hss`, a file it includes, and its fonts and graphics are never replaced, and neither is any other `.hss`.
- **Exit codes** are those of [`hikarisub mux`](../ux/mkv-mux.md#the-cli): 0 done, 1 done with warnings, 2 failed, with nothing written.
- **Messages** are `path:line:column: message`, one per line, or `path: message` when they are about the whole file. A problem in an included file names that file.
- **Templates, graphs, effects and motion** make their Lines as in Export. When one can't, the command fails with a message at each such block, and writes nothing. A block that needs frame times gets them from the header's `video:`, with its `timecodes:`, when those are relative paths. The video is only opened for such a block. When it can't be read, or none is named, the command fails and says so.
- **Text is measured** with the fonts the picture uses, in its order: the file's own (`font-file:`), the ones attached to the header's `video:` when that is an MKV, the Project's font folders and the external font folder, then the installed ones. The video has to have a relative path. An included file's `font-file:` is ignored, as its other header fields are. A `font-file:` that is missing or has another hash is a warning. So is a style's font that isn't found anywhere, in a file whose blocks make Lines, and then also a video that can't be read.
- **A Lua template is refused** unless the file is in a Trusted folder or `--trust` is given ([ADR 0030](../adr/0030-open-a-folder-as-a-project.md)). Lua execution is bounded by `--timeout <seconds>` (default `10`).

## Generated Lines

- **Never stored** in the `.hss` (Q869). The app previews them live, folded under their source in the Grid. Export and the CLI produce them.
- **Bake** turns a source's generated Lines into ordinary Lines, in the source's place, cut loose from it:
  - a karaoke block gets the `comment` flag, so it stays as data and isn't compiled again. Its kanji and translation Lines that no template or graph took the place of are baked too;
  - an effect or motion block is removed, and its source Line becomes a comment Line right before the baked Lines, as the tools do in `.ass` today. An effect with several `source:` Lines is baked with all of them; a `[motion]` block keeps the Lines that weren't baked;
  - a graph's block stays, for its other sources;
  - the Lines are baked with their changes, and those `[change]` blocks are removed. A change that has no Line stays, and stays in Problems.
- **Baking changes nothing that shows.** The file compiles to the same Lines before and after. If one source's Lines aren't made yet or failed, Bake changes nothing; **Bake all** leaves such a source, and one in an included file, as it is.

### Changes to generated Lines

**Change only this line** makes one generated Line different from what its block makes, and keeps the block. The difference is a [`[change]`](#change-id) block. It is laid over the made Lines each time they are made, before direction marks and links are added, and it runs no generator.

**Finding the Line.** The made Lines of the change's `source:` whose block, `node:` and place are the change's. Each part must be the same, with these rules:

- **A unit's number** (`syl`, `word`, `char`, `furi` or `highlight`) counts only with the same `unit:` text. If the unit with that number has another text, the change goes to the nearest unit with the same text, the earlier one of two as near. That is only for the first unit in `at:`.
- **`along` and `time`** find the Line that covers the point.
- **`time` after the source's times changed:** when its length or its start is as in `source-times:`, the point is counted from the start. When only its end is, it is counted from the end. Otherwise the place is gone.
- **A Line takes one change.** One with the same number goes first, then the others in file order.

**Laying it over:**

- **A made value that is as it was** takes the changed value.
- **A made value that is different now** (the template was edited, the source moved, a seed was rerolled):
  - `start:` and `end:` move with the new times;
  - `style:`, `layer:`, `actor:`, `effect:`, `margins:` and `comment:` keep the user's value;
  - text is joined piece by piece. The pieces are the override tags, the notes in braces, and the text between them. What the user changed, added or took out stays so, and every other piece is as it is made now. Neighbouring braces may be joined. Inside a `\t`, its times and each of its tags are pieces of their own. When both changed the same piece, the user's stays. The old and the new text are matched in order, with as many equal pieces as can be, and then as many of the same tag. For a text of more than 4,000 pieces the user's whole text stays.
- **So the user's change is never dropped to make room for a made one.** `was-…` is only for finding out what the user changed.

**A change whose Line is gone** isn't applied and isn't removed. Problems lists it with the source it belongs to and what it changed, with **Remove** and **Go to line**. It applies again when its place comes back, after an undo for example. Export and `hikarisub compile` write the file and warn. A change also has no Line when another one took it.

**What the app does with changes when the source or the block is edited.** Each is part of the same undo step:

| Edit | The changes |
| --- | --- |
| The same Line is changed again | The same block, with `was-…` as it is made now. When nothing is different any more, or with **Undo this change**, the block is removed |
| The block's settings, a template or a graph, Reroll, Update rules | Stay, and find their Lines by the rules above |
| The source's text or times | Stay. `at:`, `unit:` and `source-times:` follow a syllable or character that was moved, renamed or retimed in the app |
| The source is deleted or cut | Go with it, and come back with undo |
| Its effect is removed with **Remove effect** | Go with it, and the notice says how many |
| A template or graph is deleted, or a tool takes its block away | Stay without a Line, so Problems lists them |
| Duplicate, copy and paste | Copied with new ids. `source:` and `by:` name the pasted blocks, or the same template or graph as before. When that block isn't in the file pasted into, they are left out and the notice says how many |
| Split | A change goes to the part that has its unit, or its moment for `time`. Any other is copied to both parts |
| Join | The first Line's stay. The second's come along, counted on from the first's, when the same block makes the joined Line's output, their place is a unit or a `time`, and the first has no change there. The others go, and the notice says how many |
| Bake | Baked into the Lines, as above |

A change of an included file's Line is made in that file, as any other edit of it.

### The cache

- **Keys** (Q903):
  - one key for each source Line of an effect or motion block, so an edit of one Line keeps the others;
  - one key for each graph, which runs once for the whole file;
  - one key for each file's templates together, since they share `math` and `line.i`.
- **A key covers:**
  - the block's source and settings;
  - the Lines and styles it reads;
  - Script Info;
  - the video's frame times, if the file has `frames`, motion that follows the video, or template Lua that can ask for them;
  - the video's size, if that Lua can ask for it, or the file has templates or graphs and the video isn't the shape of `playres:`;
  - the sound, if a graph reads it. So a file that reads none of these has the same stamp from the app with a video open and from `hikarisub compile`;
  - each font it uses, by content;
  - each image a graph reads, by content;
  - the seed;
  - the file's `engine:` level and `requires:` features;
  - the app version and LuaJIT's version.
- **The hash** is SHA-256.
- **The cache lives in the user cache folder** (Q904), not the User folder: `~/.cache/hikarisub/generated` (`$XDG_CACHE_HOME`), or `%LOCALAPPDATA%\HikariSub\cache\generated`. It is capped at 2 GB, least recently used first, and has a `CACHEDIR.TAG`.
- **An entry** is the generated Lines as ASS event lines, each with its [place](#places), with the styles they add and a hash of them. An entry that is damaged, cut off or over 256 MB is made again. They are the Lines as made: changes are laid over them afterwards, and are in no key.

### Reading back from the last compiled ASS

With no cache entry, the app looks for the ASS that **Also write ASS on save** or the last Export wrote, whose path it remembers in the User folder (Q905):

- **The input hash matches, and the output hash matches its generated Lines:** the app takes those Lines, split by their extradata links, and fills the cache with them. Only this file finds them there, so an `.ass` that came with a file can't change what another one shows. They have their changes in them, and no places. So a source that has a change doesn't fill the cache, its Lines are taken only while its `[change]` blocks are the same, and no change is laid over them again. A source's Lines are made again before one of them can be changed.
- **The input hash differs:** it regenerates.
- **The output hash differs** (someone edited the compiled Lines): a bar says so. Regenerating asks first, and **Bake the edits** is offered first. It leaves out the Lines of included files, and says so, because those edits belong in the other file. Until one of them is chosen, **Also write ASS on save** leaves that `.ass` as it is. If the `.hss` has changed since, the edits belong to an older version of it, and the bar only offers to make the Lines again.
- **Settings › General › Saving › Generated lines:** **Use the finished lines again** (default) or **Always make them again**.

### Seeds

- **The master seed** is the header's `seed:`, picked when the file is made (Q906). Template, graph and effect blocks can set their own `seed:`, and **Reroll** picks a new one.
- **Each Line's seed** is the first 8 bytes, little-endian, of the SHA-256 of three things: the block's seed, its id and the source Line's id, joined by NUL bytes. A `once` template uses an empty Line id. A template that runs for each syllable, word or character joins the number of the run as well, from the second one on (`1`, `2`, …), so that they don't all get the same numbers.
- **Lua.** Before a template runs for a Line, `math.random` is reseeded with that seed's low 53 bits. So output is the same every run, but it won't match Aegisub's (Q906).
- **The node engine.** "The graph's seed" uses the graph block's seed (the master `seed:`, plus the block's own `seed:` and id), never the per-Line seed. "Each line", "Each unit" and "Each piece" mix the per-Line seed in. The `seed` inside the graph's JSON is added to the graph's seed.

### The maths library

Lua's `math.*` and the node engine use a bundled, correctly rounded maths library, so generated Lines are the same bytes on every OS (Q907). It is [CORE-MATH](https://core-math.gitlabpages.inria.fr/), in `ports/hikari-cmath`. Its `binary64` functions cover LuaJIT's transcendental `math` functions, including `^` through `pow`; `sqrt`, `floor`, `fmod`, `ldexp` and `frexp` are exact already. It is under the MIT licence, which is compatible with GPL-3. On Windows it builds with clang-cl, because MSVC lacks `__int128` and the GCC builtins. LuaJIT also places string keys by their text alone, so `pairs()` over them has one order everywhere. A table with tables or functions as keys still has no fixed order.

## ASS import

**Convert to .hss** and opening an `.ass` as `.hss` keep every Line, style and rendering, not the original bytes (Q886, Q887). Convert writes `x.hss` beside `x.ass`, opens it, and offers to delete `x.ass`. In a Repository, the delete and the add go in one commit, and Line history stops there with "converted from x.ass" (Q867).

| ASS | `.hss` |
| --- | --- |
| Known `[Script Info]` keys, `Hikari CPS …`, `Hikari Line Length`, `Hikari Max Lines`, `Honya Project` | Header fields |
| `Hikari QC <n>` | `[note]` with `kind: qc`, a time, `section:` and `done` |
| `Hikari srv3 <n>` | The style's `srv3:` |
| `Karaoke Templater` | Each template's `templater:` |
| Other `[Script Info]` keys | `[ass]` `info:` |
| The `; Script generated by …` comment, other `;` lines | Dropped |
| `[Aegisub Project Garbage]` media files | `video:`, `audio:`, `timecodes:`, `keyframes:`, made relative (Q873) |
| `Automation Scripts` | `automation:`, without the `~`. A relative path without a mark is taken as beside the file, so its script can load from then on; Convert to .hss names it. A `$` path stays as written |
| `Export Filters` | `export-step:` |
| `Video AR Mode` 4 and `Video AR Value` | `video-aspect:` |
| Zoom, scroll, video position, active Line, `Last Style Storage`, `Export Encoding`, the `[Hikari]` section | Dropped, as view state (Q860) |
| `[V4+ Styles]` | `[style]` blocks. Of styles with the same name, the last one stays, as players use that one, and the others are listed in Problems |
| Dialogue | A Line with a new id |
| Comment, Effect empty or ordinary | A comment Line (Q889) |
| Comment, Effect `template …` or `code …` | `[template]` with its modifiers as fields; unknown ones in `extra:` |
| Comment, Effect `graph <name>` | `[graph]` |
| Karaoke Lines (Dialogue with `\k`, Effect empty or `karaoke`, or Comment with Effect `karaoke`) | `[karaoke]` blocks, the Comment ones only when a template or graph selects their style. A block has one tag kind, so a Dialogue that mixes `\k`, `\kf` and `\ko` stays a Line, unless a template or graph selects its style |
| Lines with `_hikari_kara_from`, or Effect `fx` or `fx <graph>` | Dropped if regenerating gives the same Lines, otherwise kept as Lines (Q887). Then the karaoke blocks of the Comment Lines have the `comment` flag, as after Bake |
| TLMode pairs (an original as a Comment above its translation) | The translation Line's `source:` |
| Group markers in Actor (`[tree_description]` …), `_aegi_folddata` folds | `[group]` blocks and `group:` (Q887) |
| `_hikari_tm_order`, `_aegi_perspective_ambient_plane`, `_hikari_kanji_skip` | `run-order:`, `plane:`, `kanji-skip` |
| `a-mo` sets (the track isn't in the file) | Their frame Lines with `motion-set:` and `motion-original:` |
| Other extradata | `[ass]` `data:` |
| `{=id}` prefixes | Dropped |
| `[Fonts]`, `[Graphics]` | Decoded to files in `fonts/` and `graphics/` beside the `.hss`, with `font-file:` and `graphic-file:` |
| Unknown sections | `[ass]` `section:` |

## Automation and the Hikari API

- **`subs` is unchanged** (Q868), so Aegisub-style scripts run on a `.hss` Document:
  - Script Info entries are the header's fields under their ASS names;
  - styles are the file's own and the included ones. Changing an included style from a script overrides it in this file without asking;
  - each Line is a Dialogue, and a comment Line has `comment = true`. Extradata (`extra`) reads and writes the Line's `[ass]` `data:` entries and the fields with an extradata form.
- **A karaoke block** is a Dialogue whose text is built from it, with `\k` tags, `|` furigana, `#` highlights and `\-` inline-fx. Its kanji line and translation follow it as Dialogues in their styles. Writing one back parses it into the block again (Q913).
- **Generated Lines aren't in `subs`.** Scripts work on them after Bake (Q913). Templates, graphs, notes, groups, effects, motion and changes aren't in `subs` either.
- **A Line inserted through `subs`** gets a new id. Moving one keeps its id.
- **`.hss`-only data** (ids, groups, notes, karaoke, templates, graphs, effects, motion, changes) is reached through new Hikari API operations, open to every plugin at API version 1, with `since` 1 (Q868). They read and write blocks by id and kind, with fields as in this page, with the same access as the existing `document.*` and `lines.*` operations. The names land in [api.md](../api.md) with the part that implements each one.

### Plugin and tool data

- **Two places** (Q977): `x-` keys on any block, for data about that block (a Line, a style, a note), and a `[plugin plugin-id]` block for data about the whole file.
- **Through the Hikari API, version 1.** Plugins read and write both with the same operations and access as other block fields. An `x-` key's name should start with something of the plugin's own (`x-line-tools-mark:`), since every plugin shares the prefix.
- **Kept on save,** whether or not the plugin is installed: `x-` keys after the block's known fields, and `[plugin]` blocks in their place. They aren't compiled, and a merge treats them as any other field.
- **External tools** that edit `.hss` by hand use `x-` keys the same way.

## Git

- **`.gitattributes`.** HikariSub's suggested `.gitattributes` has:

  ```
  *.hss text eol=lf linguist-language=HikariSub-Source
  ```

  It goes with `*.ass -text`, which keeps Git from converting the line endings of `.ass` files ([source control](../ux/source-control.md#line-endings)). Merge subtitles with HikariSub adds `merge=hikarisub diff=hikarisub` for both ([source control](../ux/source-control.md#merge-and-diff-drivers)) (Q871, Q915).
- **`.gitignore`.** With **Also write ASS on save** on, the suggested `.gitignore` leaves the compiled `.ass` out (Q866).
- **The `hikarisub` drivers**, which the opt-in defines in `.git/config`:

  ```
  [merge "hikarisub"]
      name = HikariSub per-Line merge
      driver = "<HikariSub>" --git-merge-driver %O %A %B %L %X %Y
  [diff "hikarisub"]
      command = "<HikariSub>" --git-diff-driver
  ```

  - The merge driver matches Lines by id. It merges as the Merge tab does, and keeps both of two Lines inserted at the same place, ordered by start (Q882). It leaves Git's markers around conflicting blocks only.
  - The diff driver prints changes per Line.
  - `[change]` blocks merge by id and field by field, as other blocks do, with these rules:
    - An old value and its new one (`was-layer:` and `layer:`, `was-text:` and `>`) come from the same side. They conflict when the sides give different new values.
    - `at:` and `source-times:` come from the same side too, and never conflict: a moment is right with the times beside it.
    - `removed` on one side and another change on the other conflict.
    - When both sides started to change the same generated Line (the same `source:`, `by:`, `node:`, `at:`, `unit:` and `source-times:`), their two blocks merge as one, with our id. So two people who changed different values of it both keep them.
    - Two blocks that name the same Line in other words, after a syllable was added on one side for example, are both kept. The first one applies, and Problems lists the other.

### Merging in Git

Without the driver, plain `git merge` merges the edits that the format was laid out for (Q863). Each case below was run with Git 2.56.1 on 2026-12-01:

| Edit on one branch | Edit on the other | Plain `git merge` |
| --- | --- | --- |
| A Line's text | Another Line's times, even the next one | Merges |
| A Line's times | The same Line's text | Merges: `style:` sits between them |
| A Line's `style:` | The same Line's text, with no field between them | Conflicts |
| A Line inserted in one place | A Line inserted in another | Merges |
| A Line inserted in one place | A Line inserted in the same place | Conflicts. The driver keeps both, ordered by start |
| A Line added at the end | Another Line added at the end | Conflicts. The driver keeps both |
| A Line removed | The next Line's text | Merges |
| A style's `font:` | The same style's `margins:` | Merges |
| `group:` added to one Line | `group:` added to another | Merges |
| One syllable's offset | A syllable two text lines away | Merges |
| One syllable's offset | The next syllable's offset | Conflicts |

Git needs one unchanged text line between two edits, and the empty text line between blocks is that line. Within a block, an edit to the head and an edit to the text merge because `style:` is always written between them.

## The TextMate grammar and file association

- **Grammar.** [`hss.tmLanguage.json`](hss.tmLanguage.json) is the TextMate grammar for editors. Its scopes are the head, keys, flags, the text line (with ASS override blocks inside it), syllables, bodies and comments (Q915). A Tree-sitter grammar comes later.
- **File association.** The MIME type is `text/x-hikarisub-source`, with a glob of `*.hss`, a shared-mime-info entry, a `.desktop` association, and the Windows installer's ProgID.

## Conformance

- **The conformance set** is `tests/fixtures/hss/` (Q985), for HikariSub and any other reader or writer:
  - valid files, one or more for each block kind and rule on this page;
  - invalid files, each with its expected errors (line, column and message);
  - round trips: files that must save back to the same bytes, and hand-written files with the canonical bytes they save as;
  - exact compiles: `.hss` files with the ASS they compile to.
- **Every change to this page** adds the fixtures that show it.
- **The reader and writer are their own library,** depending on no other part of HikariSub, so other tools can use them and they can become a Rust crate later ([#1311](https://github.com/altqx/hikari/issues/1311)).

## Parts

Eight parts in beta.7, after beta.6, in Q916's order. The `[edition]`, `[chapter]` and mux blocks land with [#1572's parts](../ux/mkv-mux.md#implementing) 2 and 3, after part 1. Each one interleaves with [#1562's parts](../ux/source-control.md#implementing) where they meet. Every part with operations adds them to the API reference with additions only, and new strings follow [the translations rule](../localisation.md).

| Part | What | Needs | #1562 | Done when |
| --- | --- | --- | --- | --- |
| 1. Reader and writer | The `.hss` reader and writer as their own library ([Conformance](#conformance)), with the grammar, comments, unknown data, `requires:`, `engine:`, `x-` keys and `[plugin]` blocks, canonical layout and writing only the changed blocks. Persistent ids beside `LineId`. The Document gains groups by id, notes, karaoke, template, graph, effect, motion and `[ass]` data, kept and round-tripped, with no new editing UI. Open and Save as `.hss`; new documents save as `.hss`; the **New documents save as** setting in Settings › General › Saving (Q859). Includes, read-only included rows, and styles overriding by name. A libFuzzer target over the reader, run in Linux CI. `subs` over Lines. The Hikari API reads | none | Unblocks part 3's `.hss` half (matching by id) and part 9's comment mapping | The conformance set in `tests/fixtures/hss/` passes. Fixture files of every block kind round-trip byte for byte. Saving an unchanged Document writes the same bytes. Hand-written variants (fields out of order, defaults written, long times, CRLF, a BOM) load, and only the edited block is laid out again. Duplicate ids, dangling references, unknown keys and kinds, an unknown `requires:` feature, a higher `engine:`, a version 2 file and conflict markers behave as this page says. The fuzzer runs 10 minutes in CI with no crash, hang or leak, and its corpus is checked in |
| 2. ASS import, compile and the CLI | The [import table](#ass-import); Convert to .hss with its bar and one commit (Q867); compile to ASS with the layout, event order, links and stamp; **Include sources for Aegisub** and **Embed fonts**; the other formats through the compiled Document, with comment Lines per Q909; direction and vertical styles; forced-only and no-SDH versions (Q982, Q983); `hikarisub compile`; **Also write ASS on save**. Generators run live, with no cache yet | 1 | Part 4 stops Line history at the convert commit | Import goldens: each fixture `.ass` (Aegisub, arch1t3cht's, HikariSub legacy, TLMode, folds, a-mo, karaoke with templates, unknown sections) gives the expected `.hss`. Compiling it back renders the same frames as the original (libass frame hashes) for fixtures without Lua maths. Two compiles give the same bytes on Linux and on the Winix VM. The CLI runs with no display. The exact-compile fixtures in the conformance set pass |
| 3. Cache, seeds and the maths library | The cache and its keys, the read-back and its bar, the setting, seeds and Reroll, and per-Line reseeding of `math.random`. The maths library: CORE-MATH vendored, built with contraction off; LuaJIT's `math.*` and `^` routed to it (a vcpkg overlay patch of `lib_math.c` and the JIT's call table); the node engine's calls too | 2 | none | Tests: a hit, a miss after each key input changes, LRU pruning at the cap, `CACHEDIR.TAG`. A read-back with matching hashes, one with an edited Line (the bar, and Bake offered first), and Always regenerate. The same seed gives the same Lines, and Reroll changes them. A template using `math.sin` and `^` compiles to the same bytes on Linux and the Winix VM. CORE-MATH builds in the Windows package: with clang-cl if MSVC can't build its `__int128` and `__builtin_*` code, or else LLVM libc's maths (Apache-2.0 with LLVM exception) is used instead, and the PR says which |
| 4. The `.hss` Grid | [The `.hss` Grid](../ux/hss-grid.md): row kinds with typed roles in place of the magic ints, karaoke rows with their syllable strip, group headers by id, note marks, generated output folded under its source, read-only and dimmed, typing offering Bake. The same Grid for `.ass`, with kinds inferred (Q902) | 1; 3 for generated rows | Part 3's row marks go on these rows | `hikari_ui` tests drive each row kind, fold and expand generated output, Bake from typing, and an `.ass` with inferred kinds. RF has shots in four themes against the gate board |
| 5. Karaoke | The syllable bar edits the block; the Line editor's `hi\|ka\|ri\|no_` text, whose timings follow edits; the kanji timer writes `kanji:`; `subs` for karaoke blocks (Q901, Q913); templates and graphs selecting blocks; Bake | 4 | none | Tests: syllable edits in the bar and in text give the expected block, the kanji timer's pairing survives save and load, `subs` builds and parses a block back to the same block, and a compile without a template gives the expected `\k` Line |
| 6. Effects and motion | The gradient, layers and frames tools and Apply motion data write `[effect]` and `[motion]` blocks in a `.hss`, generated at compile; one generator for each Line; Bake; Revert | 3, 4 | none | Tests: each tool's block compiles to the Lines the tool makes on an `.ass` today, Bake gives those Lines, a second generator on one Line is a Problem, and motion from the a-mo fixtures matches a-mo |
| 7. Git drivers | The `hikarisub` merge and diff drivers, merging by id with Q882's rule for same-place inserts; the `.gitattributes` and `.gitignore` suggestions | 1 | It is part 5's driver for `.hss`, and lands with or after it | The [merge table](#merging-in-git)'s conflicting cases merge with the driver in a terminal `git merge`, and `git diff` shows changes per Line |
| 8. File association and grammar | The MIME type, shared-mime-info, the `.desktop` association and the Windows ProgID; `docs/formats/hss.tmLanguage.json`; the linguist line | 1 | none | On Linux and the Winix VM, double-clicking a `.hss` opens it in HikariSub. The grammar colours every block kind in this page's examples |
