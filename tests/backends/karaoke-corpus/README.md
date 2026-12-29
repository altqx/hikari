# Karaoke template corpus (KE1)

`karaoke_templater_tests` templates each `*.ass` here with the built-in
Karaoke Templater and compares the saved Document byte for byte with
`<name>.out.ass`. The same run with `kara-templater-aegisub-3.2.2.lua`, and
with `kara-templater-hikari.lua`, must give the same bytes.
`kara-templater-hikari.lua` is the Lua script HikariSub bundled before the
templater was built in (TH5b-builtin-templater), kept here as the oracle.

## The behaviour matched

`kara-templater-aegisub-3.2.2.lua` is the script HikariSub shipped before KE1,
unchanged. It is Karaoke Templater 2.1.7 exactly as Aegisub v3.2.2 released it
(`TypesettingTools/Aegisub` tag `v3.2.2`, `automation/autoload/kara-templater.lua`;
it differs only in CRLF line ends, a BOM and trailing whitespace).

Later Aegisub releases (3.3 onwards, upstream commit `7a8fda007d`, 2015-03-01)
cancel the whole run at the first template error. 3.2.2, and HikariSub, log
the error and carry on, leaving the failed `!expression!` in the output. The
`errors` Document locks that.

## Documents

| Document | Templates from |
|---|---|
| `stock-tutorials` | Aegisub's karaoke templater tutorials 1 and 2 |
| `stock-modifiers` | Aegisub's template modifiers reference: `line`/`pre-line` (named), `syl`, `furi`, `all`, `char`, `fx`, `fxgroup`, `keeptags`, `multi`, `notext`, `noblank`, `loop` |
| `stock-environment` | Aegisub's code execution environment and code lines pages: every `retime` mode, `relayer`, `restyle`, `maxloop`, `remember`/`recall`, `fxgroup`, every inline variable |
| `stock-furigana` | Aegisub's furigana karaoke page, with `<` and `!` breaks and full-width markers |
| `stock-inline-fx` | Aegisub's karaoke inline-fx page |
| `km-minimal` | Karaoke Mugen's minimal template; `\kf`, `\K`, `\ko`, zero-length syllables, a full-width space, existing `fx` and `karaoke` Lines |
| `ke4` | Kara Effector 3.6's `ke4` library (`Include/effector-auto4.lua`), as its own usage comments call it. `R()` is left out: it mixes `os.time()` into its result |
| `errors` | Parse and runtime errors in code and expressions, unknown variables and modifiers, and TT#141's 3.2-era template |
| `late-template` | A template after the first 50 Lines |

The templates are verbatim from those pages; the karaoke text is authored
for these tests (romaji and kana phrases, not lyrics), apart from the
modifiers page's own short examples.

Text extents come from a deterministic fake (0.55 em per character, 1 em for
CJK), so the goldens do not depend on installed fonts. The tests only read the
goldens. After adding a Document, save the 3.2.2 script's output for it as
`<name>.out.ass` by hand.

## Departures

`departures/` holds Documents whose output is meant to differ from 3.2.2,
each for a named entry in the compatibility ledger. They are compared with
their own golden only. `thai` locks TH1-template-char-graphemes: `template
char` over Thai clusters, a combining accent, an emoji ZWJ sequence and a
flag. `named-line-templates` locks TH5b-line-template-order: the unnamed
line templates in file order, then the named ones in the order their names
first appear.

## karaOK

`karaok/` holds Documents in karaOK mode (their `[Script Info]` says
`Karaoke Templater: karaOK`). `kara-templater-karaok.lua` is upstream
karaOK's templater unchanged: `lost-logarithm/karaOK` commit `f749c4fa64e7`,
`autoload/ln.kara-templater-mod.lua`, under its BSD-3 header ("Karaoke
Templater mod by logarithm"). It is the oracle, run with its "Apply karaoke
template (modded with furigana)" macro.
`include/ln/kara.lua` is upstream's `ln.kara` at the same commit, unchanged
(by logarithm with petzku; upstream states no licence, and owner decision
Q165 lets HikariSub bundle it). Upstream's runs load it in place of the
fixed copy HikariSub ships.

| Document | Covers |
|---|---|
| `classes` | `line`, `lsyl`, `lword`, `lchar`, `word`, `syl`, `char`, `furi`, `notext` on a line template, `$ci`/`$slen`/`$llen`/`$len` |
| `code-units` | `code word`/`char`, `word`/`syll`/`char` in the template environment, the unit tables, `subs`, `table`, `pairs`, `ipairs`, `tonumber`, `tostring`, `type` |
| `environment` | `maxloop` gating every Line, `k_retime`, places to 0.1 px, zero-length syllables, no syllable 0 |
| `style` | The `style` modifier over Style names without pattern characters |
| `furigana` | `furi`, `furichar` and `code furichar` |
| `leading-text` | Text before the first karaoke tag, which belongs to syllable 1 |
| `ln-kara` | `ln.kara` where the shipped copy and upstream's agree: `st`, `sd(p)`, the colour builders, `ln.line.tag`, `ln.tag.pos`/`move`/`t`/`kanjipos`, `ln.math`, `ln.wave`, `ln.line.buffers` |

The built-in and upstream karaOK must both give the golden. The tests only
read it, so save upstream's output by hand when a Document is added or changed.

`karaok/departures/` holds one Document for each place where the built-in
fixes upstream karaOK, named after its ledger entry. Its golden comes from the
built-in, and upstream must give different bytes.
