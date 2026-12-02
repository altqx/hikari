# Karaoke data, generator inputs and a Grid for `.hss`

Researched 2026-12-01 for [#859](https://github.com/altqx/hikari/issues/859), the third note on `.hss`. The first is [hss-format.md](hss-format.md). This note follows from three of the owner's decisions:

- Karaoke is its own kind of data in `.hss`, not a normal Line with `{\k}` tags.
- Every tag or feature that exists only to drive generated Lines is its own kind of data. Line text keeps only the tags that render as they are.
- Exported ASS holds only dialogue Lines, generated Lines and the comment Lines the user added. Karaoke sources and templates are not exported.
- The app gets a UI made for `.hss`, the Grid above all, for every kind of data.

The note covers:

- karaoke data models: ASS, Aegisub, the app, and six other syllable or word timing formats (§1);
- every generator input in the app and in Aegisub-compatible automation, with what it carries and where it lives today (§2);
- karaoke editing UIs (§3);
- grids and lists that hold mixed record kinds, the app's Grid included (§4);
- how editors show generated output (§5).

It ends with the open choices. It does not make them. App paths are at `origin/main` `b00ccb32e`, read with `git show`.

Sources. Source links pin these commits. Each prefix stands for the URL after it.

- `A/` Aegisub v3.5.1, commit `088ca6caa`: `https://github.com/TypesettingTools/Aegisub/blob/088ca6caa878209e279871f8897273f49342372b/`
  - [hss-format.md](hss-format.md) pins `b7b3ffa4f`. That is the annotated tag object of v3.5.1, not its commit, so its `blob/` links do not resolve. `088ca6caa` is the commit the tag points to.
- `U/` UltraStar format repository at `7328e4df4`: `https://github.com/UltraStar-Deluxe/format/blob/7328e4df4ad9b88cb7120d4c9d8177a87945a57c/`
- `SE/` Subtitle Edit v5.4.0, commit `57273b24c`: `https://github.com/SubtitleEdit/subtitleedit/blob/57273b24c6a107eef8d2ec995bb6ea01f351434f/`
- `VS/` VS Code tag `1.148.0`: `https://github.com/microsoft/vscode/blob/1.148.0/`
- Specs and vendor docs (w3.org, aegisub.org, usdx.eu, help.apple.com, midi.org, doc.qt.io, support.microsoft.com, support.google.com, nbformat.readthedocs.io, rust-analyzer.github.io, learn.microsoft.com, fountain.io, kb.finaldraft.com, ultrastar-play.com, doubledee73.github.io) were fetched on 2026-12-01.

Gaps:

- Enhanced LRC has no primary spec. The A2 Media Player pages that defined it are gone (§1.7).
- Apple's own TTML guide does not define `itunes:timing`. Only community docs do (§1.8).
- The MIDI lyric rules (RP-017) are in a members-only PDF. Only the public summary page is cited (§1.11).
- Adobe's Premiere help pages returned HTTP 403, and DaVinci Resolve documents subtitles only in its full manual PDF, so neither is covered (§4).
- Aegisub's own docs for karaoke mode in the audio display are stubs ("TODO"), so §3.1 relies on source code and the 3.0.0 changelog.

No binaries were run.

---

## 0. Summary

- **ASS karaoke is a run of tags.** Each syllable is `{\k<cs>}text`, with times in centiseconds. The start time is the sum of the earlier durations, unless `\kt` sets it (§1.1).
- **Aegisub and the templater layer a second syntax inside syllable text.** `#` joins a syllable to the one before as a second highlight. `base|reading` adds furigana, with `!` and `<` as layout prefixes. `{\-name}` sets an inline-fx that lasts until the next one. None of these render in ASS. Only karaskel and the templater read them (§1.3).
- **Other formats split timing, text and pitch differently.** UltraStar stores one note per line with beat, length, pitch and text. MusicXML stores syllables with begin/middle/end hyphenation and one `<lyric>` per verse. TTML2 and WebVTT put timestamps and ruby inline in the text (§1.6–1.12).
- **No format surveyed links a romaji line, a kanji line and a translation line syllable by syllable.** UltraStar has voices, MusicXML has numbered verses, and Apple puts translations in a sidecar keyed by line. Aegisub's kanji timer pairs two styles' Lines by order and copies timing; the link is not stored (§1.12, §3.1).
- **Today the app stores almost every generator's input as Lines or tags.** Karaoke is `\k` text. Templates are Comment Lines. Node graphs are Comment Lines holding JSON. a-mo keeps only an `originalText` and a `uuid` in extradata, and the motion track is not kept. Gradients, glow layers and frame splits keep no input at all once applied (§2).
- **Generated Lines are found by their Effect field.** `fx` is the templater's, `fx <graph>` a node graph's, and `Effector [fx]` Kara Effector's. The app folds runs of them into one Grid row ("▸ 52 generated lines") (§2, §4.6).
- **Mixed-kind lists use the same small set of cues.** These are a kind flag per row (Jupyter `cell_type`, VS Code `NotebookCellKind`, Final Draft elements), indentation by depth (Qt trees, Excel outlines), a collapse toggle with a summary row, and a background colour for kinds that do not render (Aegisub's and the app's comment rows) (§4).
- **Tools that show generated output keep it read-only and tied to its source.** Visual Studio lists generated files under the generator. rust-analyzer expands one macro at the caret on request. The app's templater preview stands in for a karaoke Line's generated Lines on the video, badged "not applied" (§5).

---

## 1. Karaoke data models

### 1.1 ASS karaoke tags

- **Units.** "The duration is given in centiseconds, ie. a duration of 100 is equivalent to 1 second." Each syllable gets its own tag in front of it ([Aegisub ASS tags](https://aegisub.org/docs/latest/ass_tags/)).
- **`\k`.** "Before highlight, the syllable is filled with the secondary color and alpha." When it starts, "the fill is instantly changed to use primary color and alpha" (same).
- **`\K` and `\kf`.** "These two are identical." The fill sweeps from secondary to primary, left to right, over the syllable's time (same).
- **`\ko`.** Like `\k`, but "the border/outline of the syllable is removed, and appears instantly when the syllable starts" (same).
- **`\kt`.** It "sets the start time of the next karaoke syllable relative to the event's start". Without it, a syllable starts at the sum of the earlier durations. "The `\kt` tag is not yet supported by all Aegisub-internal tools" (same).
- **Rounding.** Aegisub keeps syllable times in milliseconds and writes `(duration + 5) / 10` centiseconds (`A/libaegisub/ass/karaoke.cpp#L25-L29`). Durations read from a tag are `cs × 10` (`A/src/ass_karaoke.cpp#L74`).
- **The app.** Its parser reads `kf`, `ko`, `k` and `K` (`src/application/karaoke_syllables.cpp:81`). The syllable editor says "`\kt` is no syllable" (`src/application/include/hikari/application/audio_karaoke.h:42`).

### 1.2 Aegisub's syllable model

- **One syllable** is `start_time` (ms, "relative to time zero (not line start)"), `duration` (ms), `text` (stripped), `tag_type` (`\k`, `\kf` or `\ko`), and `ovr_tags`, a map from a character index to the other override tags that go before it (`A/libaegisub/include/libaegisub/ass/karaoke.h#L28-L41`).
  - So Aegisub's model already keeps the syllable apart from the rendering tags inside it.
- **Parsing.** `ParseKaraokeSyllables` walks the Line's blocks:
  - plain text joins the current syllable;
  - comments and drawings go into `ovr_tags` so they stay out of the stripped text;
  - any valid tag whose name starts with `\k` closes the syllable and starts the next one;
  - `\K` is renamed `\kf` ("Dealing with both `\K` and `\kf` is mildly annoying so just convert them both to `\kf`");
  - a syllable with zero duration and no text is dropped (`A/src/ass_karaoke.cpp#L29-L96`).
- **Line-level operations** (`A/libaegisub/ass/karaoke.cpp`):
  - `Normalize` makes the durations add up to the Line: a short total extends the last syllable, and a long one truncates the syllables past the end (`#L57-L77`).
  - `AutoSplit` splits at every space when the Line has a single syllable (`#L79-L83`).
  - `DoAddSplit` shares the time by text length, rounded to 10 ms, and moves the override tags after the split into the new syllable (`#L104-L143`).
  - `SetTagType` sets one tag type for every syllable in the Line (`#L99-L102`). The model has one tag type per Line in practice (`GetTagType` returns the first syllable's, `#L95-L97`).
- **Writing back.** `GetText` writes `{<tag><cs>}` then the text with the override tags put back at their indices (`A/libaegisub/ass/karaoke.cpp#L25-L40`, `#L85-L93`).

### 1.3 Templater markup inside syllable text

karaskel's `preproc_line_text` reads three kinds of markup that ASS renderers ignore or show as text (`A/automation/include/karaskel-auto4.lua#L125-L250`).

- **Multi-highlight `#`.**
  - If a syllable's text is "a number sign (#, ASCII 35, Unicode U+0023) that syllable will 'join' with the previous one". "The number sign is removed and the timing of the two syllables are added together, producing just one syllable." Each part's timing stays in `syl.highlights` ([Furigana karaoke](https://aegisub.org/docs/latest/furigana_karaoke/)).
  - Example from that page: `{\k5}明日{\k10}#{\k5}#{\k10}ま{\k7}た{\k10}会{\k4}う{\k6}時{\k14}#`.
  - In code, a syllable whose first character is `#` or `＃` does not start a new "worksyl"; its time becomes another highlight of the previous one (`A/automation/include/karaskel-auto4.lua#L148-L164`).
  - The `multi` template modifier makes a template "apply per-highlight in multi-highlight timed karaoke" ([Template modifiers](https://aegisub.org/docs/latest/automation/karaoke_templater/template_modifiers/)).
- **Furigana `base|reading`.**
  - "add a pipe character (|, ASCII 124, Unicode U+007C) after the main syllable text". `#` syllables can carry furigana too, so one base can span several readings. Adjacent readings are "collected together and centered above the string of main syllables they belong to" ([Furigana karaoke](https://aegisub.org/docs/latest/furigana_karaoke/)).
  - Example: `{\k5}明日|あ{\k10}#|し{\k5}#|た{\k10}ま{\k7}た{\k10}会|あ{\k4}う{\k6}時|と{\k14}#|き` (same).
  - Prefixes after the pipe: `!` "marks a 'sequence break'"; `<` "marks a 'sequence break with float-left'". Full-width `＃ ｜ ！ ＜` are accepted too (same; code at `A/automation/include/karaskel-auto4.lua#L166-L192`).
  - Furigana parts are stored apart from syllables in `line.furi`, each with its own times, highlight and `isbreak`/`spillback` flags (`#L198-L218`).
  - Layout needs a Style named `<style>-furigana`. With `generate_furigana`, karaskel makes one with the font size, outline and shadow scaled by `furigana_scale` (0.5) (`#L50-L75`). The templater always asks for them ([Execution order](https://aegisub.org/docs/latest/automation/karaoke_templater/template_execution_rules_and_order/)).
- **Inline-fx `{\-name}`.**
  - Inline-fx tags are "(otherwise invalid) ASS override tags of the form `\-effectname`", usually next to the `\k` tag, as in `{\k32\-paint}`. On their own they do nothing ([Inline-fx](https://aegisub.org/docs/latest/karaoke_inline-fx/)).
  - Scope: a tag "affects the syllable it is placed in and every following syllable", "until the next syllable with an inline-fx tag in it". "At the start of each line the inline-fx is reset to nothing" (same). Code: `A/automation/include/karaskel-auto4.lua#L139-L143`.
  - Templates select on it with the `fx` modifier. "It isn't possible (directly) to match only syllables with blank inline-fx" (same).

### 1.4 How the templater marks its output

- It deletes every Dialogue Line whose Effect is `fx` at the start of a run: "this is a previously generated effect line, remove it" (`A/automation/autoload/kara-templater.lua#L62-L66`).
- Each generated Line gets Effect `fx` (`#L602`, `#L812`).
- A Line is a karaoke Line when it is a non-comment Line with an empty Effect, or any Line whose Effect matches `[Kk]araoke`. After templates apply to it, it becomes a Comment with Effect `karaoke` (`#L432-L441`).
- Template and code Lines are Comments whose Effect starts with `template` or `code` (`#L53-L61`).
- The docs disagree with each other on whether a blank-Effect Comment counts ([Execution order](https://aegisub.org/docs/latest/automation/karaoke_templater/template_execution_rules_and_order/)). The code above is the behaviour.

### 1.5 The app's karaoke code

- **Three syllable models live side by side.**
  - `KaraokeSyllable`: `duration`, `start`, `end` in ms from the Line's start, `tag`, `text` with override blocks and `stripped` without. It matches `aegisub.parse_karaoke_data`; index 0 is an empty syllable (`src/application/include/hikari/application/karaoke_syllables.h:9-20`).
  - `AudioKaraoke`, the syllable editor: parallel vectors of syllable text, tag and end time in ms. Each also keeps a `Place` holding the authored centisecond number, so "Each tag goes back where it was read, its number as written while its time is the same" (`src/application/include/hikari/application/audio_karaoke.h:51-54`, `:101-117`).
  - `karaoke_layout::KaraSyllable` and `KaraFuri`, karaskel's `line.kara` and `line.furi` built in C++, with `inlineFx`, `highlights` and furigana links (`src/application/include/hikari/application/karaoke_layout.h:66-87`). karaOK words and characters are `KaraUnit` (`:100-112`).
- **Editing operations** on `AudioKaraoke`: `join`, `splitSyllable`, `splitAt`, `moveStart` (syllables keep their audio times when the Line's start moves), `switchLongToKf`, `moveSyllableEnd` (`audio_karaoke.h:55-76`). Auto-split rules cover `everyN`, double consonants, hyphenation dictionaries and Thai clusters (`src/application/include/hikari/application/karaoke_split.h:31-45`).
- **Furigana helpers** read and write the Aegisub syntax: `FuriganaSyllable{base, reading, sequenceBreak}`, `syllableText` writes `base|reading` or `base|!reading`, and `parseSyllable` accepts full-width forms (`src/application/include/hikari/application/furigana.h:53-70`). Readings come from a dictionary analyser or are typed (`:14-48`).
- **Kanji timer.**
  - It pairs the romaji style's Lines with the kanji style's in Document order (`src/application/include/hikari/application/kanji_timer.h:138-141`).
  - Groups are counts: `KanjiGroup{syllables, characters}` from where the previous group stopped (`:35-40`).
  - The output is the kanji Line's text with `\k` tags per group, optional `#` syllables (`multi`) and optional `base|reading` furigana (`:108-115`).
  - The pairing itself is not saved. Only a skipped Line is marked, with `_hikari_kanji_skip` = `1` (`:117-119`; [document-model.md](../document-model.md)).
  - The dialog offers "Suggest groupings", "Multi-highlight (#)" and "Furigana" (`src/ui/KanjiTimerDialog.qml:110-128`).
- **Templater.** The app's templater is Karaoke Templater 2.1.7 (Aegisub 3.2.2) or karaOK's 2.1.7c, chosen by a `Karaoke Templater` key in Script Info (`src/application/include/hikari/application/karaoke_templates.h:19-30`). Templates are grouped by class: `once`, `line`, `syl`, `furi`, `word`, `chr`, `furichar` (`:84-86`).
- **Source links.** A karaoke Line and the Lines generated from it share a token: `_hikari_kara_source` on the source, `_hikari_kara_from` on each generated Line, `1;` plus eight base32 letters (`src/core/include/hikari/core/extradata.h:40-49`). In memory this is `LineRecord::generatedFrom` (`src/core/include/hikari/core/document.h:107-108`). On load, each `_from` Line links to the first Line holding its token as `_source` (`src/core/extradata.cpp:269-279`).

### 1.6 UltraStar `.txt`

- **Status.** "Version 1.0.0 of the UltraStar file format has been officially published in 2023". "For historical reasons version 1.1.0 is equivalent to version 1.0.0" (`U/The UltraStar File Format (v1).md#L5-L14`). A v2.0.0 document exists and says it describes "an unpublished version of the file format" (`U/The UltraStar File Format (v2).md#L7-L11`).
- **Design aim.** It "is designed to be edited by machines and humans alike" (v1 `#L18-L24`).
- **Notes.** One line per note: `type start-beat duration pitch text` (v1 `#L290-L310`).
  - Types: `:` regular, `*` golden ("game implementations SHOULD award more points"), `R` rap ("Implementations MUST ignore pitch information"), `G` golden rap, `F` freestyle (no points) (v1 `#L348-L378`).
  - Pitch "is encoded as the number of half-steps relative to `C4`" (v1 `#L322-L323`).
  - Text is "usually a single syllable". Spaces may sit at the start or end of a note's text. A trailing space on one note and a leading space on the next are "semantically equivalent" (v1 `#L329-L346`). So word breaks are spaces inside syllable text, as in ASS karaoke.
- **Time.** Beats, quantized by `#BPM` ("implicitly quadrupled") and offset by `#GAP` in milliseconds (v1 `#L188-L199`, `#L228-L237`).
- **Lines.** `- <beat>` is an end-of-phrase marker that "carries no musical information" and "is usually interpreted as a line break in the lyrics" (v1 `#L380-L397`).
- **Voices.** `P1` … `P9` lines switch the voice for the notes that follow; `#P1` … `#P9` headers name them (v1 `#L260-L271`, `#L399-L427`). There is no per-note styling, ruby or translation line.

### 1.7 Enhanced LRC

- There is no first-party spec. "Enhanced LRC" was the A2 Media Player's extension: word time tags "identical to the standard line time tags, but use angle brackets instead of square ones", as `<mm:ss.xx>` ([Wikipedia, LRC](https://en.wikipedia.org/wiki/LRC_(file_format)), a secondary source; the A2 pages it cites are gone).
- Shape: `[mm:ss.xx] <mm:ss.xx> word <mm:ss.xx> word … <mm:ss.xx>`. The timestamp after the last word marks its end (same).
- It models line and word times only. There is no pitch, ruby, styling or second language.

### 1.8 TTML2 ruby and Apple's lyrics TTML

- **TTML2 ruby.** `tts:ruby` takes `none`, `container`, `base`, `baseContainer`, `text`, `textContainer` or `delimiter`, and applies to `span`. They map to HTML `ruby`/`rb`/`rt`/`rbc`/`rtc`/`rp` ([TTML2 §10.2.35](https://www.w3.org/TR/ttml2/#style-attribute-ruby)). `tts:rubyPosition` places the ruby text and is inherited (§10.2.37).
- **TTML2 timing.** `begin`, `dur` and `end` apply to any timed element, `span` included; a missing `begin` defaults from the nearest time container (§12.2.1–12.2.3). Anonymous spans in a `seq` container get zero duration (§12.4.1). So a span per syllable with its own `begin`/`end` is valid TTML2.
- **Apple Music lyrics.** Apple's guide calls its format "a restricted dialect of TTML Version 1.0" with Apple extensions ([Apple Video and Audio Asset Guide, TTML File Format](https://help.apple.com/itc/videoaudioassetguide/en.lproj/static.html)).
  - "Add timing to the `<p>` tag for line-by-line timing." "Add timing to the `<span>` tag for beat-by-beat timing of words or phases." "There's no requirement to use `<span>` elements on word breaks."
  - `ttm:agent` on `<p>` or `<span>` names the performer; "Timing intervals for a single agent must not overlap", but different agents may.
  - `itunes:song-part` on `<div>` marks Verse, Chorus and so on; "Currently, song parts are not displayed to the users".
  - "Time codes of sub-elements must be within the time codes of the parent element."
  - The guide does not mention `itunes:timing`, translations, transliteration or ruby. Community documentation describes `itunes:timing="Word"` and a translation sidecar keyed by line id ([AMLL TTML spec](https://github.com/amll-dev/amll-ttml-db/blob/main/instructions/ttml-specification-en.md)). That is not a primary source.
- Multi-language delivery is by file: `<lyrics_set>` holds one `<lyrics_file>` per language, whose locale "must match the locale in xml:lang in the TTML file" ([Apple Music Specification](https://help.apple.com/itc/musicspec/en.lproj/static.html)).

### 1.9 WebVTT

- **Cue timestamps.** `<00:00:01.000>` inside cue text marks "the time that the given point in the cue becomes active". Each must be later than the previous one and the cue's start, and earlier than its end ([WebVTT](https://www.w3.org/TR/webvtt1/) §4.2.2).
- **`:past` and `:future`.** A node is in the past if a timestamp "whose value is less than the current playback position" lies entirely after it, and in the future if one greater than the playback position lies entirely before it (§8.2.2). Karaoke styling is CSS on those pseudo-classes. There is no per-syllable tag type like `\kf`.
- **Ruby.** `<ruby>base<rt>text</rt></ruby>`. "Ruby in WebVTT is a subset of the ruby features in HTML" (§4.2.2).
- **Voices and languages.** `<v Name>` and `<lang tag>` spans (§4.2.2; see [hss-format.md §2.1](hss-format.md#21-webvtt)).

### 1.10 MusicXML `<lyric>`

- `<lyric>` sits on a `<note>` and "represents text underlays for lyrics". `number` "Specifies the lyric line when multiple lines are present"; `name` labels it ("verse and chorus"); `time-only` says which passes of a repeat sing it ([MusicXML 4.0 `<lyric>`](https://www.w3.org/2021/06/musicxml40/musicxml-reference/elements/lyric/)).
- `<syllabic>` "indicates lyric hyphenation" with `single`, `begin`, `middle` and `end` ([`<syllabic>`](https://www.w3.org/2021/06/musicxml40/musicxml-reference/elements/syllabic/)).
- `<extend>` "represents lyric word extension / melisma lines", with `type` start, stop or continue ([`<extend>`](https://www.w3.org/2021/06/musicxml40/musicxml-reference/elements/extend/)).
- `<elision>` joins two `<text>` elements into one syllable; "Two `<text>` elements that are not separated by an `<elision>` element are part of the same syllable" (`<lyric>` page).
- So MusicXML marks word structure explicitly instead of with spaces, and timing comes from the note, not the lyric.

### 1.11 MIDI karaoke (`.kar`)

- Lyrics are Lyric Meta Events in a Standard MIDI File. The MIDI Association's RP-017 exists because SMF 1.0 "does not clearly define how to place text within the Lyric Meta Events", and "several companies have implemented lyric events in incompatible ways". It limits them to ASCII and defines "the use and meaning of certain characters" for "Notation" and "Karaoke" uses ([RP-017](https://midi.org/smf-lyric-meta-event-definition)).
- The rules themselves are in a members-only PDF and are not cited here.

### 1.12 What each format models

| | Unit | Timing | Pitch | Word breaks | Ruby / furigana | Several lyric lines in sync | Per-syllable styling |
|---|---|---|---|---|---|---|---|
| ASS `\k` | syllable | cs durations (or `\kt` start) | no | spaces in text | no (karaskel `\|`) | no (separate Lines) | any ASS tag in the syllable; `\k`/`\kf`/`\ko` per syllable |
| Aegisub karaskel | syllable + highlights + furi | ms | no | spaces | `base\|reading`, `!`, `<` | no | `ovr_tags`, inline-fx name |
| UltraStar | note | beats from BPM + GAP | semitones from C4 | spaces | no | voices P1–P9 (duets) | note type only (golden, rap, freestyle) |
| Enhanced LRC | word | absolute cs | no | one tag per word | no | no | no |
| TTML2 / Apple | span | `begin`/`end` | no | whitespace between spans | `tts:ruby` | agents; languages by file | any TTML style per span |
| WebVTT | text between timestamps | absolute ms | no | spaces | `<ruby>` | `<v>` voices | CSS with `:past`/`:future` |
| MusicXML | lyric on a note | from the note | from the note | `<syllabic>` | no | `number` per line, `name`, `time-only` | position, colour |
| MIDI `.kar` | lyric event | event time | from note events | per RP-017 | no | no | no |

---

## 2. Generator inputs

The owner's rule: anything that exists only to drive generated Lines becomes its own kind of data, and Line text keeps only tags that render as they are. This section lists every such input found in the app and in the Aegisub-compatible automation it ships. For each it says what the input carries, where it lives today, and whether the input survives once the generator has run.

### 2.1 Inputs written inside Line text

| Input | What it carries | Where it lives today | Read by |
|---|---|---|---|
| `\k`, `\K`, `\kf`, `\ko`, `\kt` | syllable boundaries, durations in cs, highlight kind | karaoke Line text | renderer (it does render), karaskel, templater, node graphs, kanji timer (§1.1, §1.5) |
| `#` syllable | extra highlight joined to the previous syllable | karaoke Line text | karaskel (`A/automation/include/karaskel-auto4.lua#L148-L164`); app `karaoke_layout` (`src/application/include/hikari/application/karaoke_layout.h:66-76`) |
| `base\|reading`, `\|!`, `\|<` | furigana reading, sequence break, float-left | karaoke Line text | karaskel (`#L166-L218`); app `furigana.h:53-70`, kanji timer output (`kanji_timer.h:108-115`) |
| `{\-name}` | inline-fx name, until the next one in the Line | an override block in karaoke Line text | karaskel (`#L139-L143`); app `KaraSyllable::inlineFx` (`karaoke_layout.h:69`) |

- `\k` tags differ from the other three: libass renders them. A karaoke Line shown without templates is a plain karaoke effect. `#`, `|` and `\-name` show as literal text or are ignored by a renderer. That is an inference from §1.1 and §1.3, which list them as templater-only markup.
- After a templater run the karaoke Line becomes a Comment with Effect `karaoke`, so it no longer renders (§1.4).

### 2.2 Inputs written as their own Lines

| Input | What it carries | Where it lives today |
|---|---|---|
| Template Lines | template text with `$variables` and `!expr!`, class and modifiers in Effect, Style selecting the karaoke Lines | Comment Lines, Effect `template …` (`A/automation/autoload/kara-templater.lua#L53-L61`; app `karaoke_templates.h:65-78`) |
| Code Lines | Lua run per `once`, `line`, `syl`, `furi` | Comment Lines, Effect `code …` (same) |
| Templater mode | Stock 3.2.2 or karaOK rules | Script Info key `Karaoke Templater` (`karaoke_templates.h:27-30`) |
| Node graphs | the whole graph as JSON; the Line's Style picks the karaoke Lines | "a Comment whose Effect is `graph <name>` and whose text is its JSON" (`src/application/include/hikari/application/node_graph.h:80-81`) |

- Inline variables start with `$` and "only work in template lines, not in code lines". They are substituted "before anything else runs" ([Inline variables](https://aegisub.org/docs/latest/automation/karaoke_templater/inline_variables/)). Text between `!` marks is a Lua expression ([Tutorial 2](https://aegisub.org/docs/latest/automation/karaoke_templater/tutorial_2/)). Both live only in template text, never in karaoke Lines.
- A karaoke Line's Style, Actor and Effect also act as inputs: the templater substitutes `$style` and `$actor`, and the Effect decides whether the Line is a karaoke Line ([karaoke-templater.md](../karaoke-templater.md), "The template editor").

### 2.3 Inputs kept in `[Aegisub Extradata]` or nowhere

| Generator | Input | Kept after the run | Where |
|---|---|---|---|
| Templater and node graphs | which karaoke Line a generated Line came from | yes, a token pair | `_hikari_kara_source` / `_hikari_kara_from` (`src/core/include/hikari/core/extradata.h:40-49`) |
| a-mo (shipped `a-mo.Aegisub-Motion.moon`) and the app's native motion | the original text and a uuid; the motion track itself | text + uuid only; the track is not kept | extradata key `a-mo`, JSON `{originalText, uuid}` (`Automation/automation/Autoload/a-mo.Aegisub-Motion.moon:322-326`; `src/application/motion_data.cpp:112-130`, `:308-311`). The app's `applyMotion` turns each Line into "one Line a frame (or one Line with `\move` and `\t` when linear)" and Revert puts back the one original (`src/application/include/hikari/application/motion_data.h:57-66`) |
| Gradient tool | mode, tag stops, drag points, strip width, mask shape | no; the original is commented above the strips | `gradient::Spec` in memory (`src/application/include/hikari/application/gradient.h:16-39`, `:62-63`) |
| Gradient Factory, Skew gradient (shipped Lua) | dialog settings | no; Gradient Factory comments the original | `Automation/automation/Autoload/gradient-factory.lua:296-298`; `skew gradient.lua:29-30` |
| Blur and glow layers | glow, border and shadow layer options | no; built Lines go above the source, which keeps its id | `LayerOptions` in memory (`src/application/include/hikari/application/layer_builders.h:27-46`, `:93-94`) |
| Split into frames | timebase, Keep or Bake animations | no | `splitIntoFrames` (`src/application/include/hikari/application/grid_split.h:42-49`) |
| Automatic karaoke lead-in (shipped Lua) | none; edits `\k` in place | n/a | "Join up the ends of selected lines and add `\k` tags to shift karaoke" (`Automation/automation/Autoload/karaoke-auto-leadin.lua:32-33`) |
| Kanji timer | romaji/kanji pairing and groups | no; only skipped Lines | `_hikari_kanji_skip` (`kanji_timer.h:117-119`) |

### 2.4 Candidates that are not generator inputs

- **`_hikari_tm_order`.** It keeps the order of a translation's tag runs in TLMode, as `1;<hash>;<run>,<run>…`. It is read only while the hash matches the translation (`src/core/include/hikari/core/tag_transfer.h:128-134`; [document-model.md](../document-model.md)). It drives the translation editor, not generated Lines.
- **`_aegi_perspective_ambient_plane`.** arch1t3cht's key for the perspective tool's outer quad, `x;y|x;y|x;y|x;y` at two decimals (`src/application/include/hikari/application/visual_perspective.h:62-68`). It is tool state for later edits of the same Line. The Line's own `\frx`/`\fry`/`\org` tags are the output and render as they are.
- **`_aegi_folddata`.** Fold state (`src/core/include/hikari/core/aegisub_folds.h:11`). View state, not a generator input.

### 2.5 How generated Lines are recognised today

- `isFoldableGeneratedLine`: not a Comment, and Effect `fx`, `Effector [fx]`, or `fx <graph name>` (`src/application/generated_runs.cpp:7-14`). Runs of consecutive such Lines are what the Grid folds (`:16-28`).
- Gradient strips, glow layers, motion frames and frame splits carry no such Effect. They look like ordinary Lines to the Grid (inference from `generated_runs.cpp:7-14`).

---

## 3. Karaoke editing UIs

### 3.1 Aegisub

- **The split/join bar.** `AudioKaraoke` is the "Syllable split and join UI for karaoke". It shows the Line "with spaces and lines at each syllable split point. Clicking on a line removes that `\k` tag; clicking anywhere else inserts a new `\k` tag with interpolated duration." Splits "are not autocommitted and must be explicitly accepted or rejected", because a stray click could go unnoticed and because auto-split on an untimed Line must not change the file (`A/src/audio_karaoke.h#L41-L71`).
  - Code: a click near a split line removes it, elsewhere adds one (`A/src/audio_karaoke.cpp#L293-L306`). Accept writes `kara->GetText()` into the Line as one commit, "karaoke split" (`#L411-L419`).
  - The 3.0.0 redesign: "Click in a place with no splits to add a split, or on a split to remove it. The sum of the syllable durations must now equal the line duration." "Splitting and joining karaoke syllables preserves override tags and comments" ([Aegisub 3.0.0 changelog](https://aegisub.org/changelog/3.0.0/)).
- **Timing.** Karaoke mode replaces the dialogue timing controller, and the previous/next buttons step by syllable ([Timing](https://aegisub.org/docs/latest/timing/)).
- **Furigana.** Neither the bar nor the audio view shows readings as their own row. They are part of the syllable text (inference from §1.3: readings live after `|` in the text the bar shows).
- **Grid commands.** "Split (by karaoke)" makes one Line per syllable; "Join (as karaoke)" does the inverse ([Editing subtitles](https://aegisub.org/docs/latest/editing_subtitles/)).
- **Kanji timer.** It copies "timed karaoke from one set of already karaoke timed lines to another set of yet untimed lines". The user picks a source and a destination style, and the Lines must be "in the same order in the grid". Each source syllable is grouped "with one or more kanji". "Any ASS override tags appearing before each `\k` will be copied directly", but "tags after each `\k` is currently not copied at all" ([Kanji timer](https://aegisub.org/docs/latest/kanji_timer/)). The dialog has Start, Link, Unlink, Skip Source Line, Skip Dest Line, Go Back a Line and Accept Line (`A/src/dialog_kara_timing_copy.cpp#L386-L425`).

### 3.2 UltraStar editors

- **Yass Reloaded.** The editor "combines metadata editing, lyric editing, pitch-aware note editing, waveform display, and playback controls in one place". The sheet shows "note rectangles", a "timing grid", a "waveform", "pitch lines" and "page structure", in "relative pitch view" or "absolute pitch view". The lyrics panel is for "lyric editing", "note row selection" and "navigating to phrases and pages" ([Song editor overview](https://doubledee73.github.io/Yass-Reloaded/editor/overview.html)).
  - Notes split and join with `-` / `+`. Notes are marked "golden, freestyle, rap, or plain". "Page breaks control phrase boundaries and visible page structure", toggled with Enter. Word spaces are trailing spaces, added with Ctrl-Alt-Space ([Note and lyrics editing](https://doubledee73.github.io/Yass-Reloaded/editor/note-editing.html)).
- **UltraStar Play.** "Double click a note or phrase to open its lyrics dialog". In the lyrics area's edit mode, "A `semicolon` can be used to separate syllables", "A `space` is shown as circle and can be used to separate words", and "A `line break` is shown as arrow-left and can be used to separate phrases". "Only notes that have been assigned to a player (P1 or P2) are shown in the lyrics area" ([Song editor](https://ultrastar-play.com/learn/song-editor)).
  - So a whole song's lyrics are edited as one text with visible separators, and the separators map back to note boundaries.

### 3.3 The app

- **Syllable bar (#1547).** "A 26-unit row over the waveform, one box per syllable, each as wide as its time with a 1-unit gap on each side." Played syllables are `muted`; the current one has the `select` fill and an `accent` edge. A click on the current syllable's letters splits it there "in one Undo step" ([karaoke-layout.md](../ux/karaoke-layout.md), "The syllable bar", lines 23–27). Unlike Aegisub, there is no Accept step.
  - Code: `karaokeShapes` draws boxes, labels and the split marker (`src/application/audio_karaoke.cpp:844-924`); `kKaraokeRowHeight = 26` (`audio_karaoke.h:143`).
  - Furigana is not drawn as its own row. The label is the syllable's stripped text (`audio_karaoke.cpp:890-903`).
- **Template editor.** A list of the file's template and code Lines (Effect in semibold, Style and Actor under it) beside an editor of the chosen one, with **Apply templates** in the header ([karaoke-layout.md](../ux/karaoke-layout.md), lines 16–21).
- **Kanji timer.** A dialog listing romaji/kanji pairs with a status each: Suggested, Check, ToDo, Done, Applied, Changed, NoKanji, NoRomaji (`kanji_timer.h:129`; `src/ui/KanjiTimerDialog.qml`).

---

## 4. Grids and lists with mixed record kinds

### 4.1 Subtitle grids

- **Aegisub.**
  - Columns: `#`, `L`, Start, End, Style, Effect, Actor, Left, Right, Vert, CPS, Text (`A/src/grid_column.cpp#L104-L365`). Layer, Actor, Effect and the margins show "if any line in the script uses them"; right-clicking the header picks columns ([Editing subtitles](https://aegisub.org/docs/latest/editing_subtitles/)).
  - Row colour: selected comment, then selection, then comment, then default; "in frame" replaces only the default (`A/src/base_grid.cpp#L358-L373`). The colours are options `Background/Comment`, `Selected Comment`, `Selection`, `Inframe` and `Collision` (`#L99-L107`).
  - So a Comment is shown by background only. Template, code, karaoke and `fx` Lines look like any other Comment or Dialogue; only the Effect column tells them apart.
- **Subtitle Edit 5.** Columns are built in code: `#` (with a bookmark icon), Show, Hide, Duration, Text, Original text, Style, Gap, Shot in/out, Actor, Voice, CPS, WPM, Pixel width, Layer. Error cells get their own background per column (`SE/src/ui/Features/Main/Layout/InitListViewAndEditBox.cs#L231-L732`). The line model has an `IsComment` flag (`SE/src/ui/Features/Main/SubtitleLineViewModel.cs#L154`), but this note found no comment-specific styling in the grid code above. "List view … is column based and has customizable columns. It looks the same for every subtitle format" ([Subtitle Edit help](https://www.nikse.dk/subtitleedit/help)).

### 4.2 Notebooks

- **Jupyter.** "There are a few basic cell types for encapsulating code and text": markdown, code and raw. Code cells hold "a list of outputs associated with executing that code", which "correspond to messages produced as a result of executing the cell". "The notebook authoring environment does not render raw cells", and a raw cell goes into nbconvert output unmodified ([nbformat](https://nbformat.readthedocs.io/en/latest/format_description.html)).
- **VS Code.** `NotebookCellKind` has `Markup` ("formatted source that is used for display") and `Code` ("source that can be executed and that produces output") (`VS/src/vscode-dts/vscode.d.ts#L15670-L15685`). "Notebook cell output represents a result of executing a cell" (`#L16115-L16119`).
- So a notebook is one ordered list of records, each with a kind, and outputs hang off the record that produced them. They are not records of their own.

### 4.3 Spreadsheet outlines

- **Excel.** An outline goes up to eight levels. Each inner level, with a higher number in the outline symbols, holds detail for the level before. Plus and minus symbols expand and collapse, and clicking a level number hides deeper levels. Summary rows default to below their detail ([Outline (group) data](https://support.microsoft.com/en-us/office/outline-group-data-in-a-worksheet-08ce98c4-0063-4d42-8ac7-8278c49e9aff)).
- **Google Sheets.** View › Group › Group rows; "click Plus (+) or Minus (-)" to expand or collapse; Alt+Shift+Arrow shortcuts. Groups can nest ("If there's a group within a group") ([Freeze, group, hide or merge](https://support.google.com/docs/answer/9060449)).

### 4.4 Tree grids in Qt

- **QTreeView.** "A QTreeView implements a tree representation of items from a model." `indentation` is per level. `setFirstColumnSpanned` makes "the item in the first column … span all columns", which suits a header row. `rootIsDecorated = false` makes "a single level tree structure appear like a simple list" ([QTreeView](https://doc.qt.io/qt-6/qtreeview.html)).
- **QML TreeView** (since Qt 6.3) shows a `QAbstractItemModel` tree through an internal flattening proxy. Delegates get `depth`, `isTreeNode`, `hasChildren` and `expanded`. "Only one column in the view will be used to draw the tree" ([TreeView](https://doc.qt.io/qt-6/qml-qtquick-treeview.html)).
- The app does not use either (§4.6, ADR 0003).

### 4.5 Screenplay element types

- **Final Draft.** "Scripts are made up of different kinds of paragraphs", each with its own indents, alignment, spacing and casing, called "Elements": Scene Heading, Action, Character, Dialogue, Parenthetical, Transition, Shot, General and others. Enter and Tab move to the expected next element ([What are script elements?](https://kb.finaldraft.com/hc/en-us/articles/27646947570196-What-are-script-elements)).
- **Fountain.** Elements are recognised by layout or a forcing prefix. Sections (`#`) and synopses (`=`) "are ignored completely in formatted output"; notes are `[[ ]]` and the boneyard `/* */` ([Fountain syntax](https://fountain.io/syntax/)). This is the closest precedent for kinds that are in the source but not in the output.
- In both, kind is shown by layout (indent, case, alignment), not by an icon.

### 4.6 The app's Grid today

- **What is C++ and what is QML.** The Grid is `LineGrid`, a `QQuickPaintedItem` registered as `HikariGrid` (`src/ui/line_grid.h:39-41`), over `LineTableModel`, a `QAbstractTableModel` (`src/ui/line_table_model.h:27`). QML places it (`src/ui/Main.qml:8458`, `src/ui/ReferenceTray.qml:79`). All painting is in C++ (`src/ui/line_grid.cpp`). A painted grid was the owner's choice over TableView ([ADR 0003](../adr/0003-painted-subtitle-grid.md); [subtitle-grid.md](../ux/subtitle-grid.md)).
- **Columns.** Number, Layer, Start, End, Style, Actor, MarginLeft, MarginRight, MarginVertical, Effect, CPS, Wraps, Text, Translation (`line_table_model.h:30-46`).
- **Rows are Lines only.** There is one row per `LineRecord`; Styles, Script Info and attachments are not rows. A row's kinds come from flags on the Line: `comment`, `group`, `visibility`, `generatedFrom` (`src/core/include/hikari/core/document.h:72-113`).
- **Comment rows.** A comment row gets the `gridComment` background (selected: blended with the selection colour) and `commentInk` text, which is `muted` when it has 4.5:1 contrast and `text` otherwise (`line_grid.cpp:1246-1247`, `:1279`, `:980-983`). Template, code, graph and karaoke Lines are comment rows like any other.
- **Groups.** A group is "a `[tree_description]` Line followed by a contiguous run of Lines with one more `[tree_opened]` / `[tree_closed]` marker than the description", stored in the Actor field (`src/core/include/hikari/core/line_groups.h:3-5`; `document.h:55-57`, `:84-86`). The description row draws a 9-unit box with `−` or `+` in the # column (`line_grid.cpp:1301-1308`). Member rows' Text is indented 12 units per depth (`:158-159`, `:1312-1315`). Clicking the box toggles the group (`:653-654`).
- **Folded generated runs.** With Fold generated on, each run of generated Lines (§2.5) collapses to one row: the # column shows the range ("47–98"), Start and End the run's earliest and latest, Style and Effect up to eight names each, and Text "%n generated lines" in semibold, between dashed rules (`src/ui/line_table_model.cpp:817-829`, `line_grid.cpp:1280-1287`; [karaoke-layout.md](../ux/karaoke-layout.md), lines 29–31). A fold arrow in Text toggles it (`line_grid.cpp:699-715`). Fold state is per run, keyed by its first Line, and is not saved (`line_table_model.cpp:831-852`).
- **Other row marks.** The # column carries the change label (changed, saved, unconfirmed, bookmarked), the QC flag and plugin mark colours; a 3-unit stripe shows an AI review; untranslated Text is italic and muted (`line_grid.cpp:1262-1278`, `:1316-1327`). Hidden-block marks sit in an 11-unit strip when a filter is on (`:264`).
- **Debt.** Several roles are magic ints, each flagged `MUST KILL` (`line_table_model.h:50-99`).

---

## 5. Showing generated output in an editor

- **Aegisub.** Generated Lines are ordinary Dialogue Lines with Effect `fx`, placed after the source Lines (`A/automation/autoload/kara-templater.lua#L602`, `#L812`). The source turns into a Comment with Effect `karaoke`. Nothing in the grid marks them as generated except the Effect, and nothing stops an edit to them; the next run deletes them (§1.4).
- **The app.**
  - Fold generated collapses runs into one row (§4.6).
  - A generated Line knows its karaoke Line through `generatedFrom` (§1.5). "Apply karaoke template to selected lines" replaces only the selected karaoke Lines' generated Lines ([karaoke-templater.md](../karaoke-templater.md), "Regenerating the selected Lines").
  - The Template editor's preview shows on the video in place of the Line's generated Lines, with a badge "Preview · Line N · not applied". It is not shown in the Grid ([karaoke-templater.md](../karaoke-templater.md), "The template editor").
  - Visual tools preview their output as `previewLines` and hide the Lines they will replace as `hiddenLines` until Apply (`src/application/include/hikari/application/visual_gradient.h:23-24`, `:42-43`).
- **Visual Studio source generators.** Generated files are listed under the project's Dependencies › Analyzers › generator › `*.g.cs`, and Go To Definition opens them. "The source that's emitted is part of your project, which means it's also easily viewable and debuggable" ([Regex source generators](https://learn.microsoft.com/en-us/dotnet/standard/base-types/regular-expression-source-generators)). The output sits under its generator, not next to the declaration that asked for it.
- **rust-analyzer.** "Expand Macro Recursively" "Shows the full macro expansion of the macro at the current caret position", on demand. Inlay hints are rendered as "read-only virtual text snippets interspersed with code" ([rust-analyzer features](https://rust-analyzer.github.io/book/features.html)).
- **Notebooks.** Outputs belong to the cell that produced them and come from execution (§4.2). Editors show them under the cell; the user does not edit them.

---

## What this means for the design

These are open choices for the owner. Each lists the facts above that bear on it.

1. **The karaoke block's unit and fields.**
   - Every model has a syllable with text and time. They differ in whether highlights (`#`), furigana and inline-fx are fields of the syllable (Aegisub's karaskel model, the app's `KaraSyllable`) or text conventions (ASS, karaskel input) (§1.2, §1.3, §1.5).
   - Time as duration (ASS `\k`), start (ASS `\kt`, WebVTT), start+duration (UltraStar), or start+end (TTML, Apple). Durations make one boundary move a one-number change, but the next syllable's start is implied. Starts make inserts local, but a Line move shifts every value (§1.1, §1.6, §1.8).
   - Units: centiseconds (ASS, and what export writes), milliseconds (Aegisub's model), or the app's kept authored lexeme (`AudioKaraoke::Place`) (§1.1, §1.5).
   - The tag kind: per syllable (ASS allows it) or per Line (Aegisub's `SetTagType` sets all) (§1.2).
   - Word breaks: spaces inside syllable text (ASS, UltraStar), a separator character (UltraStar Play's `;` and space), or an explicit `syllabic` field (MusicXML) (§1.6, §1.10, §3.2).
   - Rendering tags inside a syllable (`\c`, `\fs`, comments): Aegisub keeps them as `ovr_tags` by index, and the owner's rule keeps rendered tags in text (§1.2).
2. **Syllable layout for clean diffs.** One syllable per line merges like the block experiment in [hss-format.md §3.1](hss-format.md#31-what-git-actually-merges-experiment): retiming two syllables one line apart merges cleanly, and adjacent ones conflict. A one-line syllable list keeps a Line's karaoke in one hunk, so any two edits conflict. UltraStar is one note per line by design for human editing (§1.6).
3. **Furigana and multi-language lines.**
   - Readings attached to syllables (karaskel `line.furi`, TTML `tts:ruby`, WebVTT `<ruby>`), or a second lyric line linked by groups (the kanji timer's romaji → kanji groups) (§1.3, §1.8, §1.9, §1.5).
   - Today the romaji–kanji pairing is not saved, only recomputed by order (§1.5, §3.1). A karaoke block could hold both scripts and the groups, or keep them as separate blocks with links.
   - Translation lines: no surveyed format syncs them syllable by syllable. Apple keys them by line; MusicXML numbers verses; UltraStar has voices (§1.12).
4. **How karaoke relates to Lines and templates.**
   - Today a karaoke Line is a Dialogue Line that turns into a Comment with Effect `karaoke` after a run; a node graph does the same (§1.4, §2.2). In `.hss` the karaoke block could be the source with no Line form at all, or render as a plain `\k` effect when no template applies to it. `\k` does render in libass; `#`, `|` and `\-name` do not (§2.1).
   - Templates select karaoke by Style, and also read Actor, Effect and `$style`/`$actor`. Whether a karaoke block keeps those fields decides what templates and graphs can select on (§2.2).
   - Inline-fx scope is "until the next one" in ASS. As a field it could be per syllable, or a run (§1.3).
5. **Which generator inputs become data** (§2):
   - Already in their own Lines: templates, code, graphs. They map to `[template]` and graph blocks.
   - Inside text: `\k`, `#`, `|`, `\-name`. These move into the karaoke block.
   - Not kept today: the motion track, gradient spec, glow options, frame-split settings, kanji groups. Keeping them is what lets `.hss` regenerate those Lines instead of storing them. Each needs a block kind, or stays a one-shot command whose output is stored as ordinary Lines.
   - Kept only as a link: `a-mo` `{originalText, uuid}` and the `_hikari_kara_*` tokens. In `.hss` the link could be the block id.
   - Not inputs: `_hikari_tm_order`, `_aegi_perspective_ambient_plane`, `_aegi_folddata` (§2.4).
6. **Comment Lines in export.** The owner's rule exports dialogue Lines, generated Lines and the user's comment Lines. Facts: Aegisub's own output has no way to tell a user comment from a template, code, graph or karaoke Comment except the Effect (§1.4, §4.1). `.hss` knows the kind, so export can filter by kind. A user comment that happens to have Effect `template …` would be read as a template by any later templater run in Aegisub (§1.4).
7. **Grid row kinds and their look.**
   - Prior art: a kind field per row (Jupyter, VS Code, Final Draft); indentation per depth (Qt, Excel, the app's groups); a summary row that folds a run (Excel subtotals, the app's folded runs); a background for kinds that do not render (Aegisub and app comments); layout alone (Fountain, Final Draft) (§4).
   - The app's Grid is one row per Line, painted in C++, with comment, group, fold, QC and review cues already in the # and Text columns (§4.6). New kinds (karaoke, template, note, graph, motion) either become rows with a kind cue or live elsewhere (a side list, as the Template editor's list does).
   - Columns: karaoke, notes and graphs do not have margins, CPS or wraps. Aegisub hides unused columns per file; the app has auto-hide (§4.1; `line_table_model.h:135-137`).
   - Several model roles are magic ints flagged `MUST KILL`; new kinds would add to them unless they get a typed role (§4.6).
8. **How generated rows are previewed in the Grid.**
   - Folded by default with a count (the app today), listed under their source (Visual Studio, notebook outputs), expanded on demand (rust-analyzer), or not shown in the Grid at all (the templater preview is video-only today) (§5).
   - Read-only or editable: Aegisub lets the user edit `fx` Lines and deletes the edits on the next run. Visual Studio and notebook outputs are not edited (§5).
   - Placement: Aegisub appends; the app's regenerate-selected puts new Lines where the old ones were; typesetting graphs put each source's Lines right after it (§1.4, §5; `node_effects.h:153-159`).
   - Generated Lines that are not marked today (gradients, glow layers, motion frames, frame splits) do not fold (§2.5).
9. **Per-kind editors.** The app already has three: the Line editor, the Template editor (list plus editor), and the node graph editor. Karaoke has the syllable bar in the audio view and the kanji timer dialog. UltraStar editors pair a note sheet with a whole-song lyrics text that maps separators to notes (§3). A karaoke block could be edited in the syllable bar, as text with separators, or both.
10. **`.ass` documents: the same Grid or the classic one.**
    - In an `.ass` file, kinds come only from Comment and Effect (§1.4, §2.5). A kind-aware Grid would have to infer them, as `isFoldableGeneratedLine` does today.
    - The classic Grid is what Aegisub users know: comment colour only, Effect column (§4.1).
    - An `.ass` import into `.hss` has to decide each Line's kind once. The same inference could drive the Grid for `.ass` without converting.
