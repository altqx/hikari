# HikariSub Karaoke Templates Reference Specification

HikariSub supports both native `.hss` `[karaoke]`/`[template]` blocks and classic ASS karaoke template Comment Lines across three executable templaters (`aegisub`, `karaok`, and Lua-free `hikari`; `0x539` is parsed and preserved in `.hss` but not yet supported for line generation), plus node-effect graphs (`hikari://spec/node-editor`).

## Timed Karaoke & Inline Markup

- **Duration tags (centiseconds):**
  - `\k<cs>` — instant highlight at syllable start
  - `\kf<cs>` (or `\K<cs>`) — left-to-right fill sweep
  - `\ko<cs>` — outline highlight
- **Highlights (`#` / `＃`):** A syllable whose text begins with `#` appends a secondary highlight window to the preceding syllable (`{\k20}空{\k20}#`), iterated by the `multi` modifier (`syl.highlights`).
- **Furigana (`|` / `｜`):** `kanji|reading` attaches furigana to a syllable; prefixes `!` and `<` follow karaskel alignment rules (`line.furi`).
- **Inline FX (`{\-name}`):** Tags a syllable and subsequent syllables with `syl.inline_fx == "name"` until another `{\-other}` or `{\-}` clears it.

### `.hss` `[karaoke id]` Block

```hss
[karaoke r6m2q4za] 1:20 1:23.5
style: Romaji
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

- `~ <cs-offset> <text>`: syllable offset from block start (must be non-decreasing and within block end).
- `  + <cs-offset> [|reading]`: joined highlight (`#`).
- `  fx: <name>`: inline-fx change (`fx:` alone clears).
- `/`: word break (syllable text never ends with a trailing space).
- When no template or graph selects the block, it compiles to plain `\k` Dialogue Lines; once selected, only generated output is emitted.

## Templates: Classes, Modifiers & Templaters

In ASS, templates are Comment Lines whose Effect starts with `template`, `code`, or `mixin` (e.g. `template syl noblank loop 2`, `code once`). In `.hss`, they are `[template id]` blocks with structured fields (`kind:`, `class:`, `templater:`, `style:`, `loop:`, flags, and indented `body:`).

- **Templaters:**
  - `aegisub` (Karaoke Templater 2.1.7): integer pixel rounding, 0-duration syllables treated as blank, supports Lua `!expr!` and `code` blocks.
  - `karaok`: 0.1 px rounding, 0-duration syllables kept, classes `lsyl`/`lword`/`lchar`/`char` (`syll.i`), supports Lua `!expr!` and `code` blocks.
  - `hikari`: Lua-free declarative templater using `karaok` layout rules (`$variables` only; rejects `!expr!` and `kind: code`, so it runs without Lua trust).
  - `0x539`: syntax fields (multi-style sets, named loops `loop: name count`, `if:`/`unless:`) are parsed and preserved in `.hss`, but `0x539` is not yet supported for line generation.
- **Classes:** `once`, `pre-line`, `line`, `syl`, `furi`, `char`, `word`, `lsyl`, `lword`, `lchar`, `furichar`.
- **Key modifiers:** `all`, `noblank`, `notext`, `keeptags`, `multi`, `char`, `nok0`, `keepspace`, `nomerge`, `prefix`, `loop <N>`, `fx <name>`, `fxgroup <name>`.

## Variables & Expressions

- **`$variables` (substituted in template text):**
  - Position/size: `$left`, `$center`, `$right`, `$top`, `$middle`, `$bottom`, `$x`, `$y`, `$width`, `$height`, `$lleft`, `$lcenter`, `$lright`, `$ltop`, `$lmiddle`, `$lbottom`, `$lwidth`, `$lheight`
  - Time: `$start`, `$end`, `$mid`, `$dur`, `$kdur`, `$lstart`, `$lend`, `$lmid`, `$ldur`
  - Indices & text: `$i`, `$si`, `$ci`, `$li`, `$j`, `$maxj`, `$style`, `$actor`, `$layer`
- **`!expressions!` & `code` environment:** `line`, `syl`, `orgline`, `meta`, `string`, `math`, plus helpers:
  - `retime(mode, startOff, endOff)` — modes: `syl`, `presyl`, `postsyl`, `line`, `preline`, `postline`, `start2syl`, `syl2end`, `set`/`abs`, `sylpct`.
  - `relayer(n)`, `restyle(name)`, `maxloop(n)`, `loopctl(newJ, newMaxJ)`, `remember(k, v)`, `recall(k, default)`.
- **Relative tag timing:** `\t(t1, t2, ...)` and `\move(..., t1, t2)` are relative to the **generated** Line's start (after `retime`).
- **Execution safety & limits:** Templates run Lua only after the user trusts the document's Lua (`lua_not_trusted` asks the user to preview/trust first; `templater: hikari` is Lua-free and needs no trust). Hard ceiling: 500,000 loop iterations / 64 MB output text / 10-second Lua execution timeout (configurable via `--timeout` in `hikarisub compile`). Never use `io`, `os`, or `require`.

## `.hss` Generators vs Node Effects

- In `.hss`, `[template]` and `[graph]` blocks auto-compile in file order.
- Prefer a `[graph]` (Node Editor, `hikari://spec/node-editor`) when you want deterministic seeded randomness, procedural textures, audio-peak reactivity, live preview without Lua trust, or visual debugging. Use `[template]` with `aegisub`/`karaok` for Lua templates or `hikari` for Lua-free `$variable` templates (`0x539` is not yet supported for line generation).

## HA1 Karaoke Tool Workflow

Activate the `karaoke` group via `search_tools`:
1. Inspect & check: `karaoke_syllables`, `karaoke_check`.
2. Split & time: `karaoke_split`, `karaoke_onsets`, `karaoke_snap`, `karaoke_time`, `karaoke_kanji`, `karaoke_furigana` (and `karaoke_align` only when the user asks).
3. Preview & apply templates: `karaoke_template_preview` -> fix any reported `Template Line: N` / `Code Line: N` -> `karaoke_apply_template` -> verify with `video_frame`.
