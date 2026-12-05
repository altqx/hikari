---
status: accepted
amends: 0013, 0023
---

# `.hss` is the native source format; generated Lines are build output

On 2026-12-01 altqx decided, in nine grilling rounds on [#859](https://github.com/altqx/hikari/issues/859) (Q859–Q916), with the spec's follow-ups Q917 and Q918, that HikariSub gets its own source format in 0.1.0-beta.7. That format is the HikariSub Source File, `.hss`. The prior art is in three research notes: [the format](../research/hss-format.md), [generated output, seeds and comments](../research/hss-generation-and-comments.md), and [karaoke and the Grid](../research/hss-karaoke-and-grid.md). The format is specified in [hss.md](../formats/hss.md). Where this record and that page differ, the page wins on detail and this record on intent.

## Why a format of our own

- **ASS can't be shared in Git.** One Line is one text line, ids are counters, and view state changes on every save, so two people's edits conflict ([research §1.5](../research/hss-format.md#15-why-ass-diffs-and-merges-badly)).
- **ASS hides the app's data.** It hides templates, graphs and karaoke in Comment lines and tags, and keeps no motion track, gradient or glow settings at all. The Lines generated from them are stored as if someone had written them.
- **Source control comes first.** #1562 builds its per-Line diff, merge, history and review for `.hss` first (Q863).

## What was decided

- **New documents save as `.hss`** (Q859). An `.ass` that is opened keeps saving as `.ass`, with a Convert to .hss bar, and a setting can make `.ass` the default again.
- **One text file holds one track and everything about how it is made** (Q860, Q861, Q870). That covers styles, Lines, comment Lines, karaoke, notes, groups, templates, graphs, effects and motion. View state never goes in it. Fonts and graphics sit beside it, by path and hash.
- **A small syntax of our own,** with a formal grammar and a fuzz-tested parser (Q879). It isn't TOML, YAML, JSON or KDL. Each Line is a block, and values are kept verbatim, ASS override tags included (Q880, Q883, Q888).
- **Ids, not counters** (Q881). Each block has 8 random base32 characters, so a Line keeps its identity across commits and branches. Persistent ids amend [ADR 0013](0013-source-preserving-document-model.md), whose `LineId` lives only for the session.
- **File order is Line order** (Q882), with no sort keys.
- **Generated Lines are build output** (Q869, Q892, Q899, the owner's round 5 addition). Templates, graphs, effects and motion are stored as sources. Their Lines are previewed live, produced by a compile, cached, and never written to the `.hss`. **Bake** turns them into ordinary Lines.
- **Every input to a generator is data** (Q895). This covers karaoke syllables, furigana, highlights, inline-fx, the kanji pairing, motion tracks and effect settings. Line text keeps only the tags that render as they are.
- **Compiling to ASS is byte-stable** (Q864, Q886, Q905, Q907). The same `.hss` with the same HikariSub gives the same bytes on every OS. That rests on per-Line seeds and a bundled, correctly rounded maths library. A `HikariSub Source:` stamp lets the app read generated Lines back from the last compiled `.ass`.
- **Plain `git merge` must work** for edits to different Lines or styles and inserts in different places (Q863). The `hikarisub` merge and diff drivers handle the rest.
- **The version is 1 until 0.1.0** (Q865). Unknown keys and block kinds are kept.

## What it costs

- **Aegisub can't open a `.hss`.** Sharing with Aegisub users goes through a compiled `.ass`, with "Include sources for Aegisub" for templaters. An imported `.ass` keeps its Lines, styles and rendering, not its bytes (Q886).
- **Lua templates won't match Aegisub's random numbers** (Q906). `math.random` is reseeded for each Line.
- **Generators must be deterministic.** Lua's `math.*` and the node engine move to the bundled maths library, and LuaJIT is patched to use it.
- **The Grid changes for every file** (Q900, Q902). It gets typed row kinds, and `.ass` files use the same Grid with kinds inferred. There's no classic mode.

## What changes

- [ADR 0013](0013-source-preserving-document-model.md): the Document keeps a persistent id beside each `LineId`, and `.hss` blocks the model has no field for are kept as data.
- [ADR 0023](0023-node-effects.md): in a `.hss`, a graph is a `[graph]` block, the file's own copy (Q914), not a `graph <name>` Comment Line. Its output is generated at compile, not applied into the Document. `.ass` keeps today's form.
- [The karaoke templater](../karaoke-templater.md) reads karaoke blocks and `[template]` blocks in a `.hss`, and its `.ass` behaviour stays.
- [Source control](../ux/source-control.md) matches `.hss` Lines by id, and its drivers are named `hikarisub`.
- `CONTEXT.md` gains HikariSub Source File, Block, Karaoke block, Effect block, Generated Line, Bake and Compile.

## Addendum — version 1 is built to last, 2026-12-02

In Q976–Q987 altqx made version 1 hold later files: `requires:` for features a reader must know, `x-` keys and `[plugin]` blocks for plugins, an `engine:` rules level, reader headroom for longer ids and finer times, and fields for text format, status, origin, forced and SDH Lines, speakers, text direction and a video check. Q986 widens Q865: additions stay version 1 for good, keys are never renamed or repurposed, and version 2 is only for a grammar break. The spec has the [details](../formats/hss.md#versions-and-unknown-data) and the [conformance set](../formats/hss.md#conformance).
