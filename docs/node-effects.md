# Node effects

A node effect is a graph that turns karaoke Lines, or the ordinary Lines a [typesetting graph](#typesetting-graphs) runs on, into generated Lines. The decision is [ADR 0023](adr/0023-node-effects.md). This page is the contract for the engine, the node catalogue and the graph format (NE1, [#423](https://github.com/altqx/hikari/issues/423)). The canvas and its editor mode (NE2, [#424](https://github.com/altqx/hikari/issues/424)) and the ten [karaoke presets](karaoke-presets.md) as graphs (NE3) build on it.

The engine is `hikari::application` code with no Qt: `node_catalogue.h`, `node_graph.h`, `node_graph_library.h` and `node_effects.h`.

## Graphs in a Document

A graph lives in its Document as a Comment Line:

- its Effect is `graph <name>`;
- its Style is the Style of the karaoke Lines it applies to;
- its text is the graph as compact JSON.

`documentGraphs` finds them, and `graphLine` makes one.

A `.hss` keeps its graphs in [`[graph]` blocks](formats/hss.md#graph-id-name) instead, and the file itself makes their Lines on every edit.

A graph name is not empty and has no space at either end, no dot at the end, and no comma, control character or `/ \ : * ? " < > |`. It also has no `karaoke` or `Karaoke`, because the stock templater would take a Line with such an Effect for a karaoke Line.

The Lines a graph generates carry the Effect `fx <name>`, and the Grid folds them as it folds the templater's (`isFoldableGeneratedLine`, [workspaces](ux/workspaces.md)).

## The graph format

```json
{"format": 1, "seed": 0, "allStyles": false,
 "nodes": [{"id": "syl", "type": "units.for_each", "fields": {"unit": "syl"}, "at": [120, 40]},
           {"id": "emit", "type": "output.emit"}],
 "wires": [{"from": "syl.units", "to": "emit.units"}]}
```

- `format` is the graph format, now 1. HikariSub refuses a graph whose format is newer than its own.
- `seed` seeds every Random node.
- `allStyles` runs the graph on karaoke Lines of every Style, not only the graph Line's.
- `target` is `karaoke`, the default, or `lines` for a [typesetting graph](#typesetting-graphs).
- A node has:
  - an `id` (letters, digits, `_` and `-`, unique in its graph);
  - a `type` from the catalogue;
  - `fields`, which may be left out;
  - an optional canvas position `at`;
  - `bypass: true` when it doesn't run. Each of its outputs then passes on its first input of the same type; an output with no such input is unwired for the nodes it feeds. Export as template lines exports the pass-through;
  - `collapsed: true` when the canvas draws only its title row;
  - `shown`, the inputs the card edits, such as `["scale"]`.
- A field holds a typed constant only. A computed value reaches a node only through a wire.
- An input that is wired ignores the field of the same name.
- A wire runs from `node.output` to `node.input`. An input takes one wire. Its optional `via` lists the reroute points it bends through, `[[x, y], …]`, from the output.
- `sources` (a `lines` graph) lists the Lines it runs on; `skip` (a `karaoke` graph) lists the karaoke Lines it leaves out. Each is a list of Line references, `{"start": "0:01:02.34", "end": "0:01:04.10", "style": "Sign", "text": "<hash>"}`: the Line's times as the file writes them, its Style, and the 16-hex-digit FNV-1a hash of its text. Every part of a reference is optional, so later formats can name a Line in other ways. In a `.hss` a reference also has the Line's `id`, and then only the id counts. Both are written only when they hold a Line.
- `frames` (optional) are the canvas's titled boxes, `[{"title": "Intro", "at": [x, y], "size": [w, h]}, …]`. A group's graph may hold its own.
- `bypass`, `collapsed`, `shown`, `via` and `frames` are written only when used; the engine ignores all of them but `bypass`.

Unknown keys are refused, so a later format can add keys safely.

## Port types

Number, Text, Colour, Alpha, Time, Point, Tags, Drawing, Bool, Units and Texture ([Procedural textures](#procedural-textures)).

- Number, Time and Alpha connect to one another.
- Every other type connects only to itself.
- Colours are written `#RRGGBB`. Alpha runs from 0 (opaque) to 255.
- Tags are override tags without braces.

## The nodes

| Category | Nodes |
|---|---|
| units | `for_each` (the Line, its syllables, their characters or the furigana), `repeat` (each unit `count` times, with `j`), `frames` (one element per frame step across a span), `clip_gradient` (one element per `\clip` strip, with its colour), `array` (one element per copy on a grid, a circle or a path), `particles` (one element per seeded random particle), `highlights` (one element per highlight, as the templater's `multi`), `inline_fx` (only the units with one inline-fx, as the templater's `fx`), `info` (the templater's variables for the current unit, its Line and its Style) |
| values | `number`, `text`, `colour`, `point`, `choose` (the index-th of a list of values, wrapping) |
| math | `calculate`, `compare`, `progress` (with easing), `random` (seeded) |
| time | `retime` (the templater's ten modes), `stagger` |
| tags | `tag` (one override tag), `move`, `fade`, `transform` |
| colours | `gradient` |
| audio | `peaks` (the audio's level over a unit's span) |
| drawings | `shape`, `text` (a unit's text as a drawing in its Style's font), `combine` (two drawings united, subtracted, intersected or excluded) |
| text | `join` (one piece per unit, e.g. `{\kf$kdur}` and the syllable) |
| output | `emit` (writes one Line per element) |
| groups | `group`, `input`, `output` |
| lua | `code` |

`nodeCatalogue()` lists every node with its ports and fields, and `nodeFieldsSchema` gives each node's fields as a JSON Schema. A node's `since` is the catalogue version that added it. The catalogue only grows: a later version adds nodes, ports and fields, and keeps the ones it has.

**Units.** A `for_each` starts a chain of units. `repeat` and `frames` take units and give units.

- A unit-bound value is read inside its own chain. Examples are `info` read from a unit, a `repeat`'s `j`, and anything computed from them.
- An Emit writes one Line per element of the units wired into it.

**Strips, copies and particles.** Like `repeat`, each takes units and gives every unit once per strip, copy or particle, with that one's `index` and `count`.

- `clip_gradient` cuts the unit's box, grown by `padding` on every side, into `strips` strips side by side (`across`) or stacked (`down`). Each strip gives its `\clip` rectangle as `clip` (and its corners `from` and `to`), and the colour of the `colours` gradient at its `progress`, 0 for the first strip and 1 for the last. Edges are whole pixels, and neighbouring strips share theirs, so the strips leave no gap and don't overlap. Strips are rectangles only. To clip a strip to a drawing, intersect a drawing of its rectangle with the shape in `combine` and wire the result into a `\clip` tag.
- `array` places copies around the unit's position and gives each one's `offset`, its `position` (the unit's `x` and `y` plus the offset) and an `angle` in degrees, counter-clockwise as `\frz` takes it:
  - `grid`: `columns` × `rows` copies, `spacing` apart, centred on the unit, row by row; angle 0.
  - `circle`: `count` copies `radius` away, the first at `start_angle` (0 is to the right, 90 above), evenly round; the angle is the copy's own.
  - `path`: `count` copies evenly by length along the drawing wired into `path`, from its start to its end, its origin at the unit's position; the angle is the path's direction there. A path takes `m`, `n`, `l` and `b` commands and honours the drawing's `\p` scale.
- `particles` spreads `count` particles at random over a `rectangle` or an `ellipse` `width` × `height` centred on the unit. Each gives its `offset`, its `position` and `random`, a number from 0 to 1 of its own. The particles draw from the graph's seed as Random does, with the node's `seed` and the particle's place, so the same graph, seed and Line give the same particles.

Offsets and angles are rounded to thousandths, so Linux and Windows write the same numbers.

**Audio peaks.** `audio.peaks` gives the level of the Document's audio over the unit's span, or from `start` to `end` (absolute ms). It reads the audio as the Hikari API's `audio.peaks` does, through `application::audioPeaks` with one bucket: from the peak table once the audio has loaded, sample by sample before. `level` is the loudest sample from 0 to 1; `low` and `high` are the lowest and highest from -1 to 1.

- With no audio open, or while it opens, it gives 0 and the run has a problem at the node ("has no audio to read, so it gives 0").
- As with any run that has a problem, Apply refuses it and the preview keeps the last run that worked.
- The cache keys a graph with this node on the audio too, so other audio runs it again.

**Highlights and inline-fx** (NE5c, [#908](https://github.com/altqx/hikari/issues/908)). Both follow karaskel's parse of the karaoke Line, as the templater does.

- `highlights` gives a syllable once per highlight, with that highlight's `index` and `count`. A syllable whose text starts with `#` (or `＃`) is a further highlight of the one before it, as in `{\k20}空{\k20}#`. For each highlight, Unit info and Retime see the highlight's start, end and duration (and `kdur`, a tenth of it), as the templater's `multi` modifier sets them. A character has its syllable's highlights. A furigana unit and a Line unit have one highlight each, their own. With `skip_blank` (the default), highlights with no duration are left out, as `multi noblank` leaves them out.
- `inline_fx` keeps only the units whose inline-fx is `fx`, as the templater's `fx` modifier does. An inline-fx is set with `{\-name}` and holds until the next one. Characters have their syllable's inline-fx, and a furigana unit has the one of the syllable it is in. An empty `fx` keeps the units with no inline-fx. A Line unit has none.
- `KaraokePresets.NodeExamplesGiveTheLinesOfTheirStockTemplates` runs the two examples below and their stock templates (`template syl noblank multi`; `fx paint`, `fx cloud`, and an `fxgroup` for the rest) on Lines with highlights and inline-fx. The graph, and the template Lines it exports, give the same Lines as the unchanged 3.2.2 templater and the built-in templater.

**Text to drawing and combine** (NE5a, [#906](https://github.com/altqx/hikari/issues/906)). Both run on AU6's shape kernel ([`shape_kernel.h`](../src/application/include/hikari/application/shape_kernel.h)), the code behind Yutils' `text_to_shape` and the Drawing tool's Pathfinder, so there is one copy of the maths.

- `text` draws its `text` (unwired, the unit's text without tags) in the font of the unit's Line's Style: its font name, size, bold, italic, underline, strike-out, scale and spacing. The drawing is at `\p1`, its origin at the text's top left, as Yutils' `text_to_shape` gives it, so `\an7\pos($left,$top)` puts it over the unit. `width` and `height` are the text's. Glyphs come from FreeType, sized as libass sizes them, and from the same fonts the renderer finds. When a font can't be found or read, the node gives an empty drawing and the run has a problem at the node.
- `combine` takes `a` and `b` and gives `unite` (what either covers), `subtract` (`a` without `b`), `intersect` (what both cover) or `exclude` (what only one covers). Each drawing is filled nonzero, as libass fills it, and Béziers and splines are flattened first. Each input keeps its own `\p` scale; the result is at `\p1`, with numbers to two places. Nothing left gives an empty drawing.
- Both block Export as template lines.

**Groups.** A group holds a graph of its own.

- Its `input` and `output` nodes declare its ports.
- The engine inlines groups before it runs, so a group gives exactly what its nodes would give ungrouped.

## More for the graph

Part 6 of [#1436](https://github.com/altqx/hikari/issues/1436) (the owner's additions of 2026-11-30). The catalogue only grows and the graph format stays 1: every node, port, field and choice below is new or added to an existing node, and an existing graph gives the same Lines as before. Every new node has `since` 1, as versions stay 1 until the first release. Each item says whether it has a template form for [Export as template lines](#export-as-template-lines); [Exporting part 6](#exporting-part-6) says how Build and moving pieces compile. The owner's answers are Q822–Q827 (2026-12-01).

### One Line from many pieces

`output.build` (new, output) gathers pieces into one Line, so a heavy effect writes far fewer Lines.

- **Inputs.** `units` (the pieces), `tags` (each piece's own tags), `text` and `drawing` (each piece's content; unwired, the unit's text as Emit's `unit_text` gives it). Each piece keeps its `index`, its `count` and its own random values (see [Build's scope](#builds-scope)).
- **`per`**: what one built Line holds: `line`, every piece from one source Line (the default), or `unit`, the pieces of one unit of the chain's For each.
- **Output.** `units`, one per built Line, for an Emit. The Emit writes the pieces in order, each as `{tags}text`, after the Emit's own `tags`. A drawing piece opens with `\p` at its scale and closes with `\p0`.
- **Times.** A built Line spans its pieces: the earliest start to the latest end. A piece that needs its own timing inside the Line uses `\t` in its tags, measured from the built Line's start (`piece_start` and `piece_end` outputs give the offsets).
- **`scope` and `seed`**: see [Build's scope](#builds-scope).
- **Template form:** yes, as templater code that builds the string (Q822; see [Exporting part 6](#exporting-part-6)).

### Pieces that move inside one Line

`tags.move` gets `mode`: `line` (today's `\move`) or `pieces`, for a built Line.

- In `pieces` mode each piece is placed and moved on its own through its shadow: the body and the border are hidden (`\1a&HFF&\3a&HFF&\bord0`), the shadow takes the piece's colour (`\4c`, `\4a`), and `\xshad`/`\yshad` carry it. The engine subtracts the piece's place in the Line's layout, measured as karaskel measures text (the Style's font through `aegisub.text_extents`; a drawing piece by its bounding box at its `\p` scale), so the offsets are where the piece really is and the exported template can measure the same. This is how the engine places pieces, not only how the export does. It applies only inside a Build: graphs without one keep today's output, and the preset goldens with `NodeEffects.GraphsWithoutBuildKeepTheirOutput` pin that.
- A piece's path is a list of points, `x1, y1, x2, y2, …` (the `path` field, at least two points), or a Lua expression (`path_expression`, Q823).
- **The Lua expression** gives `x, y`, two values (`u.x + 120 * t, u.y - 40 * math.sin(t * math.pi)`). It reads `t` (0 to 1 through the piece's time), `index` and `count` (the piece's), and `u`, a table of the unit's values under Unit info's names (`u.x`, `u.y`, `u.left`, `u.width`, `u.start`, `u.duration`, `u.i`, `u.text` and the rest), with Lua's `math` library. It is Lua 5.1 with the libraries the node Lua state opens: base, `string` (without `dump`), `table`, `math` and `bit`. That is all both the engine and the exported template can count on. A Move with an expression is a Lua node: it runs only once the file's Lua is trusted, under the Lua trust bar of part 1d ([#1532](https://github.com/altqx/hikari/pull/1532)), and shows the trust prompt as `lua.code` does. The Node panel checks only that it compiles; an error while it runs, or a result that isn't two numbers, is a problem at the node. The exported template uses the same text.
- Each step between two points is one `\t`; the steps share the piece's time by their length (`timing` `by_length`, the default) or evenly (`even`).
- A piece that sets a border, a shadow of its own or `\blur` above 0 can't move this way; the run has a problem at the Move node ("moves pieces through their shadow, so a piece can't have its own border or shadow").
- **Template form:** yes, with Build ([Exporting part 6](#exporting-part-6)).

### The math set

`math.calculate` keeps its 15 operations and adds:

| Group | Operations | Inputs |
| --- | --- | --- |
| Ranges | `clamp`, `lerp`, `map_range`, `snap`, `sign`, `fraction` | value, low, high; a, b, t; value, from low, from high, to low, to high; value, step; a; a |
| Powers | `square_root`, `log`, `exp` | a |
| Angles | `tangent`, `atan2`, `distance`, `angle` | a (degrees); y, x; two points; two points |
| Waves | `wave_sine`, `wave_triangle`, `wave_square`, `wave_saw` | phase (0 to 1, wrapping), low, high |
| Easing | `ease` | t (0 to 1) and `ease`, the curves `math.progress` has |

- New ports `c`, `d` and `e` (Number) and `p` and `q` (Point) carry the extra inputs. The Node panel shows only the inputs an operation uses, labelled as in the table with the port name after the label when the two differ ("From low  b"), and one sentence under the operation on what it does, naming inputs by those labels ("Moves Value from one range to the same place in another."). The node's description is one sentence: "Works out a number from its inputs. Op picks how."
- The node's card lists only the inputs its operation uses, plus any input with a wire, so changing the operation never drops a wire. The two points are labelled from and to.
- Angles are in degrees, as `sine` and `cosine` take them; `atan2` and `angle` give degrees counter-clockwise from the right, as `\frz` takes them. `atan2` takes y and x as numbers; `angle` measures on the screen, where y grows downwards, so a point up and to the right of `p` is at 45. Results of `tangent`, `atan2`, `angle`, `log` and `exp` round to millionths, as `sine` does. `square_root` of a negative number and `log` of 0 or less give 0 and a problem at the node. `distance` doesn't round.
- Numbers are doubles, as in Lua. `modulo` is a − floor(a / b) · b, and `round` is floor(a + 0.5), so halves go up.
- Every wave starts at low when the phase is 0. `wave_sine` is (1 − cos 2π·phase) / 2 rounded to millionths, so it reaches high at 0.5; `wave_triangle` also peaks at 0.5; `wave_square` is low for the first half and high for the second; `wave_saw` rises from low to high and drops back at 1.
- **Template form:** yes, every operation, as a Lua expression (`math.sqrt`, `math.log`, `math.exp`, `math.atan2`, `math.tan` and the rest written out).

### Audio level controls

`audio.peaks` gets two fields:

- **`smoothing`**: the level is averaged over a window this long, centred on the reading, in milliseconds (Q824). 0, the default, is today's reading. With a video open the Node panel shows the length in frames beside it (“≈ 2 frames”).
- **`anchor`**: `span` (the whole span, today's reading and the default), `start`, `middle` or `end`. A point anchor reads a window of `smoothing` ms around that moment, at least 10 ms.
- **Template form:** none, as today.

### Relative placement

`units.array` and `tags.move` get `relative` (Bool, off by default) with two new inputs, `rotation` (degrees) and `scale` (%, 100 by default).

- **Array.** The copies' offsets are rotated by `rotation` and scaled by `scale` around the unit's position, and `position` is computed from them; `angle` adds `rotation`. Nothing writes `\org`, so a copy that rotates with `\frz` keeps its place.
- **Move.** `from` and `to` are offsets from the unit's position, rotated and scaled the same way, and the written `\move` holds the computed points.
- **Template form:** Move, yes, when `rotation` and `scale` are constants or template values (`$x`, `$y` and the offsets written out with `math.cos` and `math.sin`); Array, none, as today.

### Every override tag

- **`tags.tag`** lists every override tag libass renders: today's set plus `kt`, `fe`, `pbo`, `a` (legacy alignment), `fr` (as `frz`), `c` (as `1c`) and `fade` (the seven-value form). Each tag has its own editor in the Node panel by its kind (a number with its unit and range, a point, two points or a drawing in the monospace drawing field, a colour, an alpha, a font name, a Style), instead of every field at once.
- **`tags.tags`** (new) writes several tags from one node: a list of rows, each a tag and its value. Each row's value is a constant, and any row can be shown as an input port named after the tag (`frz`, `1c`), which a wire then feeds (Q825).
- **Template form:** yes for both, as `tag` has today.

### Keep the source Line's tags

`units.for_each` gets `keep_tags` (Bool, off by default).

- **On.** Every unit carries the source Line's first override block, and a unit also carries the inline tags that fall inside it. The Emit writes them before the graph's tags.
- **The graph wins.** When the graph sets the same thing, the source's tag is dropped: the same tag name; `\pos` and `\move` as one (a graph `\move` replaces the source's `\pos`); `\clip` and `\iclip` of the same kind; `\fad` and `\fade`. A source `\t` loses the tags the graph sets, and an empty `\t` is dropped.
- **Reading them.** `units.source_tags` (new) gives the unit's source values: `position` (the source's `\pos`, or `\move`'s start), `origin`, the four colours and alphas, `size`, `scale_x`, `scale_y`, `rotation`, `alignment` and `has_position`. A value the source doesn't set is the Style's.
- **Template form:** none; both block the export.

### Tidier output

- **Rectangle clips.** A vector `\clip` or `\iclip` whose drawing is one axis-aligned rectangle with whole-number corners (after its `\p` scale) is written in the rectangle form, `\clip(x1,y1,x2,y2)`. The export writes the same.
- **Times.** Every generated time is worked out in milliseconds and rounded once, to centiseconds by truncation towards zero (like the stock templater), at the Emit or Build (Q997). Times inside tags (`\t`, `\move`, `\fad`) are measured from that rounded start. The pieces of one unit that share a span therefore start and end on the same frame. `NodeEffects.PiecesOfOneUnitShareTheirFrames` pins it. The export is unchanged: the templater rounds as it does.

### Scoped randomness

`math.random`'s `scope` adds `graph`: one value for the whole run, the same on every Line. Its choices read, in the Node panel, **The graph's seed** (`graph`), **Each Line** (`line`), **Each unit** (`unit`) and **Each piece** (`element`, the default as today).

- `units.particles` gets the same `scope`, `element` by default (today's particles).
- Two Random nodes never share a value by accident: the node's id is part of its seed, as today.
- Repeated runs give the same output: a value depends only on the graph's seed, the node, the scope's place and the source Line.
- **Template form:** yes, through the export runtime's seeded generator ([Exporting part 6](#exporting-part-6)). Random and Particles no longer block the export.

### Build's scope

Q827. `output.build` has `scope`, with Random's four values (**The graph's seed**, **Each Line**, **Each unit**, **Each piece**; `element` by default), and `seed`, added to the graph's seed for everything under it. `scope` says what “Each piece” means for the random values its pieces read:

| Random's scope | Build's scope | One value per |
| --- | --- | --- |
| Each piece (`element`) | Each piece | piece (as outside a Build) |
| Each piece | Each unit | unit: the pieces of one unit share it |
| Each piece | Each Line | built Line |
| Each piece | The graph's seed | the whole run |
| Each unit, Each Line or The graph's seed | any | as Random's own scope says; Build's scope doesn't change it |

Build's `seed` is mixed into every Random and Particles under it, whatever their scope, so two Builds fed by the same Random give different values unless their seeds match. Particles under a Build follow the same table.

### Exporting part 6

Q822. Build and moving pieces compile into templater code that builds each Line's text, so they export like the rest of the graph. Graphs exported this way run in both formats (karaOK and Aegisub 3.2.2).

- **Which Lua.** HikariSub's built-in templater and 3.2.2's `kara-templater.lua` both run on LuaJIT; the engine's Lua nodes run in the node Lua state, also LuaJIT, with base, `string`, `table`, `math` and `bit` only. The runtime uses only those: no `ffi`, no 64-bit literals.

- **The runtime.** The export writes one `code once` Line first, holding the functions the compiled code calls, each named `hk_…` so they can't clash with a file's own code:
  - rounding: times to centiseconds by truncation towards zero (Q997), places as the Document's mode rounds them;
  - the seeded generator: the engine's 64-bit seed mixing done in two 32-bit halves with `bit`, so Random, Particles and Build's seed give the engine's numbers;
  - text width: `aegisub.text_extents` with the Line's Style, as karaskel measures;
  - a drawing's bounding box at its `\p` scale;
  - the math set's operations;
  - the shadow-piece writer: hide the body, colour the shadow, and turn a path into `\t` steps.
- **Each Build** becomes a `code once` function `hk_build_<graph>_<node>(line, syl)` that walks the chain between the For each and the Build: karaskel's units (`line.kara`, characters, furigana), Repeat and Particles as loops, and every value as Lua. It returns the built Line's text and its span. One template calls it: `template line notext` for `per` `line`, `template syl notext` for `per` `unit`, with the text `!hk_build_…(line, syl)!` and `!retime("abs", …)!` for the span.
- **What it reads and what it works out.**
  - Read from karaskel and the Line: each unit's place and size (`left`, `center`, `right`, `top`, `middle`, `bottom`, `width`, `height`), its times, its text, and `line.styleref`.
  - Worked out in the runtime: each piece's place in the built Line (the widths of the pieces before it), drawing boxes, the shadow offsets, the `\t` steps and their times, random values, and rounding.
- **A Lua path** is written once as `local function hk_path_<node>(t, index, count, u) return <expression> end`, with the expression's own text, and `u` is filled from karaskel's unit.
- **Still blocked.** A Build or Move refuses the export when a piece reads a node with no template form. The popup row gives the reason:
  - Text to drawing: “Text to drawing has no template form: the templater can't draw a font's outlines.”
  - Combine drawings: “Combine drawings has no template form: the templater can't combine shapes.”
  - Audio peaks: “Audio peaks has no template form: the templater can't read the audio.”
  - Source tags, or For each with `keep_tags`: “Keeping the source Line's tags has no template form: the templater doesn't read them back.”
  - Array, Frames, Clip gradient, Gradient, Lua and plugin nodes, as the list below says.
- **The equality test.** `KaraokePresets.BuildExportsGiveTheEngineLines` runs fixture graphs (`tests/data/node-export/`) through Apply and through the export. The fixtures cover:
  - Build per Line and per unit, with text and drawing pieces;
  - pieces moving along a point list and along a Lua path;
  - Random under each Build scope, and Particles;
  - a Random graph and a Particles graph outside any Build, each with a seed other than 0;
  - the new math operations and Several tags.

  The export runs through the unchanged 3.2.2 `kara-templater.lua` and the built-in templater, in a 3.2.2 Document and in a karaOK Document. The Lines must match the engine's byte for byte. Both sides measure text with HikariSub's own `aegisub.text_extents`.
- **In Aegisub itself.** Aegisub measures text with its own font backend, so in Aegisub 3.2.2 a built Line's pieces may sit a little differently. The export popup says so under its list when the graph has a Build: “Text is measured with HikariSub's fonts. In Aegisub, pieces may sit slightly differently.”

## Validation

`validateGraph` returns a list of problems. Each one names its node (`group/inner` inside a group), its port or field, and what is wrong. The validator catches:

- unknown types and fields;
- values of the wrong kind or out of range;
- duplicate ids;
- wires to ports that don't exist, between types that don't connect, or doubled on one input;
- loops;
- unit-bound values read outside their units;
- groups that don't resolve;
- an `array` on a path with no drawing wired in;
- a graph with no Emit or Build;
- a Move in `pieces` mode on units that aren't built, or on a piece with its own border or shadow;
- a `square_root` of a negative number or a `log` of 0 or less (at run time).

The engine runs only a graph without problems.

## Running a graph

`runNodeEffect` (or `runDocumentGraph` for a graph Line) gives the generated Lines, the furigana Styles they need and the problems. `applyNodeEffect` writes them as one undo step, "Apply node effect":

- It removes the graph's earlier Lines and puts the new ones where the first of them stood, or at the end.
- Lines of other graphs and of the templater stay as they are. Regenerating one graph never touches another's Lines.
- A run limited to some karaoke Lines (`sources`) replaces only those Lines' output.
- Each source that got Lines becomes a Comment with Effect `karaoke`, as the templater leaves it.
- A file read back has no record of which Line came from which source. A complete run passed as `owners` matches its Lines up again, so a partial run after a reload still replaces the right Lines.

**Exactly the templater's layout.** Units, positions and times are worked out as karaskel and the stock templater (Aegisub 3.2.2) work them out. This makes a graph that does what a template does give the same bytes. Graphs of five KE3 presets are checked against the presets' goldens:

- Furigana Styles are added for every Style.
- The script/video aspect correction applies.
- `$li` counts the Script Info and Style lines first. It leaves out the graph's own `fx` Lines, so it doesn't change between runs.
- Numbers are written as LuaJIT's `%.14g`, whatever the locale.
- Variables are rounded as `floor(x + 0.5)`.
- Times are truncated to centiseconds once, at the Emit or Build.
- Line Emits come first, then syllables and characters, then furigana. Within each, units go in order, then Emits in their `order`, then characters, then repeats.

**Deterministic.** The same graph, seed and Lines give byte-identical Lines on every run, with any number of threads.

- Each karaoke Line is evaluated on its own, in parallel.
- A Random node draws from the graph's seed, its own seed and id, the karaoke Line's start and text, and its scope (the element, the unit or the Line), never from a clock.
- The engine's sources are built without floating-point contraction (`-ffp-contract=off`, `/fp:precise`), so Linux and Windows agree.

**Cached.** A `NodeEffectCache` keeps each Emit's Lines for each karaoke Line, keyed on:

- the graph's name and seed;
- everything upstream of that Emit;
- the karaoke Line and its Style.

A change to one branch therefore re-runs only the Emits that read it, and only for the Lines that changed.

## Typesetting graphs

A graph whose `target` is `lines` runs on the ordinary Lines it is given (AU9, [#844](https://github.com/altqx/hikari/issues/844); [ADR 0023](adr/0023-node-effects.md#typesetting-graphs)).

- **Its sources.** A run takes them from the options' `sources`, and Lines of any Style count, karaoke or not, Dialogue or Comment. Graph Lines, template and code Lines, and generated Lines (Effect `fx` or `fx <name>`) never count. A run with no `sources` writes nothing: "targets the Lines you choose, and none were chosen".
- **Its layout.** A Line is laid out as karaskel lays out a karaoke Line, with three changes (`placeTypesettingLine`, `typesetting_line.h`):
  - the first `\pos`, or else the first `\move`'s start, places the units, by the first `\an`, or else the Style's alignment. The Line unit's position is that point, and every syllable and character moves with it. A Line with neither keeps karaskel's place by its Style;
  - the Line unit's raw text has every `\pos` and `\move` taken out, so an Emit with `unit_text` raw and a `pos` tag gives `{\pos(x,y)}{\an7\fs20}text`;
  - a Line with no karaoke tags is one syllable that spans the Line, and its characters (grapheme clusters, as TH4 cuts them) span it too. `\N`, `\n` and `\h` are one character each, and `\N` and `\n` have no width. A unit is blank only when it holds nothing but spaces and those escapes.

  Widths still come from the Style, as karaskel measures them; tags inside the text don't change them.
- **Apply** puts each source's Lines right after it, in the engine's order, and turns the source into a Comment that keeps its Effect, so running again (on the Comment) replaces them. A file read back has no record of which source made which Line, so a source's earlier Lines are the graph's `fx <name>` Lines that follow it. Lines of other sources, graphs and the templater stay. It is one undo step, "Apply node effect".

### The library

"From a preset" lists these under "For selected lines" (`typesettingGraphs`, `typesetting_graphs.h`), and Subtitles › "Typesetting graph…" (`GLOBAL_TYPESETTING_GRAPH`, also on the Grid menu) opens the mode with the Grid's selected lines as the sources. Each graph's knobs are value nodes named by their ids; the Node panel edits them. The scripts they stand in for keep shipping (D1); what each script does is in [the AU9 survey](research/au9-script-parameters.md).

| Graph | One Line per | Knobs | Stands in for |
|---|---|---|---|
| Shake | frame step | `step` 42 ms, `amplitude` 6 px | l0.ShakeIt, petzku.Shake, ua.Relocator's shake |
| Typewriter | character | `delay` 60 ms | petzku.Typewriter |
| Fade by letter | character | `delay` 40 ms, `fade` 200 ms | ua.FadeWorks by letter |
| Wobble | character and frame step | `step`, `period` 1000 ms, `phase` 30°, `amplitude` 6 px | phos.wave |
| Bounce | character and frame step | `step`, `delay` 100 ms, `duration` 200 ms, `max_offset` 100 px, `final_offset` 30 px (myaa.Bounce's cap on the sine, so it settles part of the way down) | myaa.Bounce |
| Focus lines | spike and frame step | `step`, `count` 40, `min_blur` 5, `max_blur` 10, `length_change` 10 %, `colour` | arch.FocusLines |
| Grain | character and copy | `intensity` 1, `colour1`, `colour2` (needs the Grain font) | phos.AddGrain |
| Chromatic aberration | colour copy | `x_offset` 2, `y_offset` 2, `colour1`, `colour2` | phos.ChromaticAbberation |
| Random move | Line | `distance_x` 20, `distance_y` 20 | ua.Relocator's randomove |
| Karaoke to alpha | syllable | none | karaoke2alpha |

- Randomness comes from Random nodes, so the graph's Seed gives the same Lines on every run. The scripts drew from an unseeded `math.random`.
- A one-character or one-Line source works; FadeWorks, FocusLines and phos.wobble divide by zero there.
- Chromatic aberration offsets whole copies; phos's pathfinder regions wait for the clipper nodes (NE5a). A colour tag in the Line's own first block wins over the copies' colours.
- Karaoke to alpha keeps each syllable's place and its \k time, and keeps the leading block's `\pos` and `\an`, which karaoke2alpha dropped with syllable 0.
- `LibraryGraphsGiveTheirGoldens` (`hikari_application_node_effects_tests`) runs each graph on one sign Line and compares the output with `tests/application/typesetting-graphs/<id>.txt`; `HIKARI_WRITE_GOLDENS=1` writes them again.

`math.calculate` has `sine` and `cosine` for these graphs. They take degrees and round to millionths, so Linux and Windows write the same numbers.

## Lua

The `lua.code` node is the only place Lua runs (NE1b, [#753](https://github.com/altqx/hikari/issues/753)).

**Trust.** A graph that holds a Lua node writes nothing until the user trusts the Document's Lua. Until then the run's problem is "runs only once you trust this Document's Lua".

- Templates and graphs share one choice per open Document, made in the Template editor or the node-effects mode.
- The choice covers each Lua node's code and ports as they were when the user chose:
  - edits made in the node-effects mode keep it (`TemplateEditorController::editKeepingTrust`), and so does an Undo of them;
  - a Lua node added, or its code or ports changed any other way (a paste, an import, the Line editor), asks again;
  - graph edits that don't touch Lua never ask, and a graph without a Lua node never asks;
  - a reload from the file asks again.

**Batches.** The engine calls a `LuaNodeExecutor` once per karaoke Line, with every row the node needs. A run with a Lua node uses one thread. `LuaNodeHelper` is the executor: it runs the batch in a `hikari-lua-helper` of its own, with the automation helper's `RunNodes` command.

**Ports.** Inputs and outputs are Number, Text, Colour, Alpha, Time, Point, Bool or Tags. In Lua:

- Number, Time and Alpha are numbers;
- Text and Tags are strings, tags without braces;
- Bool is a boolean;
- Colour is a string `#RRGGBB`;
- Point is a table `{x = …, y = …}`.

An output that is unset, or of another type, fails the batch and names the output.

**The environment.** The same graph and Lines always give the same output, so the code gets only:

- the base functions `assert`, `error`, `ipairs`, `next`, `pairs`, `pcall`, `rawequal`, `rawget`, `rawset`, `select`, `tonumber`, `tostring`, `type`, `unpack`, `getmetatable`, `setmetatable` and `xpcall`, with `_G` and `_VERSION`;
- `string` without `dump`;
- `table` and `bit`;
- `math` without `random` and `randomseed`.

It has no `io`, `os`, `require`, `load`, `loadstring`, `dofile`, `debug`, `ffi`, `jit`, `coroutine` or `aegisub`. Randomness comes only from the seeded Random node. Code is loaded as text; precompiled bytecode is refused.

**Fresh globals per row.** Each row runs in new globals that hold only that environment and the row's inputs. Nothing a row sets, not even a change to `string`, reaches the next row or Line. A counter across units comes from `stagger` or unit info, not from Lua.

**Limits.** A Line's batch may take 10 seconds. Past that, or when the helper crashes:

- the helper is ended;
- the node's problem says it "took longer than 10 seconds and was stopped", or "the Lua helper stopped";
- the rest of the run stops and it writes nothing;
- the next run starts a new helper.

A Lua error fails only its batch, with Lua's message (`code:3: …`), and the helper stays.

**The sandbox.** The helper starts under `hikari_sandbox` ([ADR 0029](adr/0029-the-ai-sidecar-runs-in-an-os-sandbox.md)) with the profile `HikariSub.Lua.Nodes`: the helper's folder to read and execute, nothing else, and network `none`. Where the sandbox can't apply, Lua nodes still run, and the host logs what is missing under `hikari.nodes.sandbox`.

**Protocol.** `RunNodes` is command 5 of the Lua helper protocol ([`lua_protocol.h`](../src/backends/include/hikari/backends/lua_protocol.h)). It needs no `Load`. A helper with another protocol version is refused at the handshake, so an application and a helper from different releases never run a script together.

## Plugin nodes

A plugin adds Lua nodes in its manifest's `contributes.nodes` (NE5e, [#910](https://github.com/altqx/hikari/issues/910); [the manifest](plugins.md#the-manifest)). Each one names its ports, its Lua file and optional defaults for its inputs. [Zigzag](examples/zigzag/) is a sample plugin with one node.

- **The catalogue.** A plugin's nodes are listed under the plugin's name, with the title and summary from the manifest. A node's type is `plugin:<plugin id>/<node id>`, for example `plugin:com.example.zigzag/zigzag`. An input with a `default` gets a field of its type; an unwired input without one is the type's zero.
- **Trust.** Installing and turning on the plugin is the trust for its nodes. They never ask for the Document's Lua trust, which stays for the Document's own `lua.code` nodes.
- **The code comes only from the plugin.** A graph stores only the node's type and its field values. Code text in a graph for a plugin node is ignored, and so are fields its manifest doesn't name, so a crafted file can't run its own code under the plugin's trust. A changed plugin file runs again on the next run, past the cache.
- **The same sandbox.** Plugin nodes run like `lua.code` nodes: the same `HikariSub.Lua.Nodes` helper, environment, fresh globals per row and 10 s batch limit. The plugin's tier doesn't widen it.
- **A missing plugin.** When the plugin isn't installed, is turned off, is revoked, or its files are no longer signed by the key pinned at install, the graph keeps the node, shows a problem naming the plugin, for example "comes from the plugin "Zigzag", which is turned off or not trusted", and writes nothing. A node id the plugin no longer has is "not a node of the plugin".
- **Export.** A plugin node blocks Export as template lines, with the reason "runs in HikariSub's Lua helper, not in the templater".

## The graph library

`NodeGraphLibrary` keeps the user's graphs for reuse across files: the mode's Save to the library writes one, and From the library adds one to the Document. Each graph is a file `<name>.json` in the user folder's `node-effects` folder ([distribution](distribution.md)), in the same format, written to a `.partial` file and then renamed into place.

## The node effects mode

NE2 ([#424](https://github.com/altqx/hikari/issues/424)) edits a Document's graphs on a canvas. The approved design is the [#424 gate](https://github.com/altqx/hikari/issues/424#issuecomment-6619660089). `NodeEffectsController` (`src/ui`) holds the mode's state; `node_graph_editing.h` holds the edits it makes, with no Qt.

- **Switching.** View › "Node effects" (`GLOBAL_NODE_EFFECTS`, no default key) or the title bar's node-effects button turns the mode on and off, and the mode bar's "Leave node effects" turns it off. Entering keeps the tab's arrangement and shows the mode's own layout; leaving brings the tab's arrangement back and never asks.
- **Layout.** Ordinary docks: Video and **Source lines** on the left, **Graph** in the middle, **Node** on the right, 340 wide and full height (panel registry 15, 16, 17). The Grid, the Line editor and the audio close. The side bars close too, and come back as they were when the mode is left; they open as usual meanwhile. The user may rearrange the docks; the arrangement is kept in `<layout file>-node-effects.json` beside the layout file, and View › Layout › "Reset this layout" builds the default again.
- **The mode bar** picks the graph (the Document's `graph <name>` Lines) and has its ⋯ menu ("More options"): New graph, From a preset (headed "For karaoke lines" and "For selected lines"), From the library, Rename…, Duplicate, Save to the library, Export as template lines and Delete graph. Style sets the graph Line's Style or "All styles"; Seed sets the graph's `seed`; "Sources: N chosen lines" opens Source lines. It shows the problems pill, whose list selects and centres a node, and Apply, which runs on the chosen Lines, with ▾ ("Apply to every karaoke line", "Apply to the selected lines", "Apply to the line at the playhead"). Apply runs in the background: the Graph says how far it is ("Applying node effect · 212 of 412 karaoke lines") with **Stop**, which applies nothing. A file changed while it runs keeps its Lines, and the mode bar says so. In a `.hss` the bar says "applied as you edit" in place of Apply, and Export as template lines is off.
- **Source lines** lists every Line the graph can run on (a karaoke graph: the karaoke Lines of its Style; a typesetting graph: every Line that can be a source), each with a tick box, its number and start, its Style and its text. A karaoke graph's Lines are ticked until the user unticks them; a typesetting graph's are ticked by Typesetting graph…, "Use the Grid's selection" (the Lines selected when the mode opened), "Choose all <Style>" or the tick boxes. Space ticks the selected rows. A Style combo, a "Text, actor or time" field and All | Chosen filter the list. The choice goes into the next "Edit graph" step as the graph's `sources` or `skip`. While the file is open it follows each Line however it is edited; when the graph Line changes otherwise (an Undo, a reload) it is read again from the references, by the first Line with the same start, end, Style and text, then by the first with the same start and Style. References that match nothing are dropped, and Source lines says "2 chosen lines weren't found" until the choice changes.
- **Undo.** Each canvas edit goes into one "Edit graph" step on the graph Line; edits within 800 ms of each other, or one drag, make one step. Undo, Redo and a History jump save a waiting edit first, so one Undo takes back the last graph edit; a change to the graph Line made while an edit waits (by a plugin, an AI agent or the Grid) wins, and the waiting edit is dropped ([#1437](https://github.com/altqx/hikari/issues/1437)). New graph, Rename graph, Duplicate graph and Delete graph are their own steps, and Delete removes the Lines the graph wrote. Apply is one "Apply node effect" step.
- **Canvas.** A node shows its title and id, its fields, its inputs on the left and its outputs on the right. A port's shape and colour give its type: Units a diamond, Tags a square, every other type a circle; Number, Time and Alpha share a colour, and high contrast keeps the shapes and drops the colours (`Theme.ports`). An input that reads its field has a hollow port with the constant written in. Unit info shows only its wired outputs and folds the rest. A node the catalogue doesn't know is a dashed placeholder that keeps its fields and wires; a graph whose `format` is newer opens read-only.
- **Wiring.** Dragging from an output dims the inputs it can't feed. A drop on one is refused with the reason, a drop on a wired input replaces its wire, a wire that would make a loop is refused, and a drop in empty space opens Add node filtered to nodes that take the output. Dragging a wire off an input moves it or, dropped in empty space, removes it.
- **Add node** opens from the Graph header, a double-click on the canvas or a typed letter. It lists the catalogue by category with "Recently added", searches names and summaries, and lists Lua last.
- **Keyboard.** The arrows move the selection to the nearest node, Ctrl+arrow moves the node, Delete deletes it, Ctrl+G groups the selection, Enter goes into a group (the Graph header shows the path) and Backspace comes out. Each node is announced as "Choose, palette: 1 of 1 inputs wired", and the Node panel lists every wire.
- **Node panel.** The node's summary, its id (renamable), typed field editors, "From node › port" with Disconnect for each wired input, its values on the current source Line from the last run (`NodeValueTrace`), its timing and its problems.
- **Preview.** While the mode is shown, the graph runs on the current source Line on every edit, with NE1's cache. The current source Line is the Grid's line when it is a source, otherwise the first source. A typesetting graph's sources are its chosen Lines (a graph from before `sources` starts with the Lines it was applied to); with none, it previews on the Grid's line, the badge says "Preview · no source line here", and Apply waits for a choice. The video draws that Line as Apply leaves it, commented, with its output in place of its generated Lines, and the badge "Preview · line N · not applied"; Source lines has the eye and Loop the line. A graph with problems keeps the last run that worked, dimmed. While the file's Lua isn't trusted, Source lines lists no preview Lines. When there is nothing to show, the badge says why: "Preview · no source line here", "Preview · fix the problems to see it" or "Preview off until you trust this file" ([#1440](https://github.com/altqx/hikari/issues/1440)).
- **Lua trust** is the Template editor's choice for the open Document: trusting the file's Lua in either one covers both. In a `.hss` it is the choice for the Lines the file makes: allowing the file's Lua anywhere covers all three, and Lua written here is allowed when all of the file's Lua was.
- **Presets.** "From a preset" lists all ten KE3 presets ([karaoke presets](karaoke-presets.md)) as graphs, under their Template-editor names. Each graph writes the same Lines as its template, byte for byte (`hikari_application_node_effects_tests`), and uses only catalogue nodes, without Lua. Colour sweep, Glow and Echo have two emits, one per template Layer.
- **Examples.** After the presets, "From a preset" lists one example per newer node: "Gradient strips" (`clip_gradient`), "Ring of copies" (`array` on a circle), "Particle burst" (`particles`), "Audio pulse" (`audio.peaks`, which needs audio open), "Highlight flashes" (`highlights`), "Paint and cloud" (`inline_fx`), "Text outlines" (`text`), "Striped letters" (`combine`, each syllable's letters intersected with horizontal bars), "Noise fill" (`textures.noise`) and "Striped text" (`textures.pattern`), which fill each Line's text through Texture levels. Each validates and gives the same Lines on every run. "Highlight flashes" and "Paint and cloud" also export as template lines.

## Export as template lines

NE4 ([#426](https://github.com/altqx/hikari/issues/426)). The mode bar menu's "Export as template lines" inserts after the graph Line the `template` Comment Lines that give the same Lines through the karaoke templater. It is one undo step, "Export as template lines"; the graph Line stays. `exportTemplateLines` (`node_effects.h`) is the compiler.

- **Two formats** (TH5d1, owner decisions Q154 and Q155). "karaOK templates" writes karaOK syntax and sets the Document's mode line to `Karaoke Templater: karaOK`; in Aegisub it needs the karaOK templater. "Aegisub 3.2.2 templates" writes the stock 2.1.7 syntax that Aegisub's own templater runs. Both rows are plain actions with the export icon (CX7 #810); no format is remembered between exports, and the `nodeEffects.exportFormat` setting has no effect on them. In karaOK the classes below become `line` for `pre-line`, `lsyl` for a joined `line`, `char` for `syl char` and `code char` for `code syl` on characters, and a character's index is its syllable's (`syll.i`).
- **The Document's mode** (Q162). In a karaOK-mode Document, places round to 0.1 px and a syllable with no duration isn't blank, as in karaOK; in 3.2.2 mode places round to whole pixels and such a syllable is blank.

- **One template per Emit,** in the engine's order. Its class comes from the Emit's units: `syl`, `syl char`, `furi` or `pre-line`, with `noblank` when blank units are left out and `loop N` for a Repeat with a constant count (`j` and `maxj` read its place and count). Highlights becomes `multi`, when it leaves out blank highlights exactly when its For each leaves out blank units, and comes before any Repeat. Inline-fx becomes `fx name`. An empty name becomes a `code syl` (or `code furi`) Line that sets an `fxgroup` for units without an inline-fx, and the template takes `fxgroup`. An Emit on Line units that takes its text from a Join of the Line's syllables becomes a `pre-line <id>` and `line <id>` pair; the id is the graph name and the Emit's id. The Emit's constant Layer is the template's Layer; "All styles" adds `all`.
- **Times** come from one Retime node as `!retime(mode, start, end)!`, or are the Line's when unwired.
- **Values** become constants, the templater's `$variables` (Unit info), `orgline.styleref` fields (Style values) or Lua expressions (`math.*`, a table for Choose).
- **What blocks it.** A node with no template form refuses the export, and a popup lists each one with the reason; choosing one selects it. Lua nodes, plugin nodes, Frames, Clip gradient, Array, Audio peaks, Gradient, Compare, Style colours, a unit's place from For each, a condition on an Emit, a Layer or Repeat count that is not constant, times from anything but one Retime node, Text to drawing, Combine drawings, a Line timed by a syllable, and text with `!` or `$` all block it, as does every node the compiler does not know yet.
- **Part 6 nodes.** Build, Move in `pieces` mode, Random and Particles export through the runtime ([Exporting part 6](#exporting-part-6)), as do the new math operations, Move's relative mode with template values, Tag's new tags, Several tags and rectangle clips. Source tags, `keep_tags` and Array still block it.
- **Tests.** `KaraokePresets.ExportedPresetGraphsGiveTheGoldensThroughTheStockTemplater` exports the ten preset graphs and runs them through the unchanged 3.2.2 `kara-templater.lua` and the built-in templater; the generated Lines equal the goldens.
- **Tests, karaOK.** `KaraokePresets.KaraOKExportsGiveTheNodeEngineLinesOfAKaraOKFile` exports every graph that has a template form in karaOK syntax and runs it through the built-in templater in a karaOK Document; the Lines equal the node engine's on the same Document.

## On the Hikari API

- `nodes.catalogue` lists the engine's nodes with their ports and field schemas.
- `nodes.validate` checks a graph and returns `{valid, problems}`. Each problem has its `node`, `port` and `message`.

Both are read operations of API version 1 ([Hikari API](api.md)).

The `effects.*` operations ([#444](https://github.com/altqx/hikari/issues/444)) let an AI agent build a graph and run it. `effects.edit` changes a graph it is given, step by step, and `effects.preview` runs one without writing. `effects.save` and `effects.apply` write the graph Line and its Lines, each as one undo step. Like Apply, `effects.apply` runs on the graph's chosen Lines unless it is given `sources`. They run with the editor's text measurement and plugin nodes but never trust the Document's Lua, so a graph with a `lua.code` node previews and applies only from the editor. A `.hss` makes its graphs' Lines itself, so there `effects.apply` is refused with reason `applies_itself`, and `effects.save` is all it takes.

## Procedural textures

[#1623](https://github.com/altqx/hikari/issues/1623), beta.7. Seeded patterns (noise, cells, stripes, checkers, rings and gradients) that fill text, shapes and backgrounds. The owner's answers are Q988–Q996 (2026-12-02), and the prior art is in [the research note](research/procedural-textures.md). The catalogue only grows and the graph format stays 1: every node and port below is new, with `since` 1, and an existing graph gives the same Lines as before.

A texture becomes vector drawings. libass and xy-VSFilter have no image fill, so a texture is traced into one drawing per colour level, and those drawings fill a shape or clip a Line's text ([research §1](research/procedural-textures.md#1-what-a-texture-can-become-in-ass-output)).

### The Texture port

A new port type, **Texture** (Q988). It carries a recipe (the node, its fields and its inputs), not pixels, and connects only to itself. Only the texture nodes below read it, and each one works the texture out where it is used: at a point, or over a region at a cell size.

### The nodes

**First batch** (Q989):

| Node | Inputs | Fields (default) | Gives |
| --- | --- | --- | --- |
| `textures.noise` | `time` (Time), `offset` (Point) | `kind`: `gradient` (improved gradient noise) or `value`; `size`, px per feature (120); `octaves`, 1 to 8 (3), where more than 1 sums octaves as fBm; `roughness`, each octave's strength against the last (0.5); `detail`, each octave's frequency against the last (2); `period`, the ms one unit of `time` moves the noise through (1000); `seed` (0); `scope` (The graph's seed); `space`: `screen` or `unit` | `texture` |
| `textures.pattern` | `offset` (Point) | `shape`: `stripes`, `checkers`, `rings`, `linear` or `radial`; `size`, px per repeat (40); `angle`, degrees counter-clockwise (0); `ratio`, the share of each repeat that is 1, for stripes, checkers and rings (0.5); `from` and `to`, the points where a linear or radial gradient is 0 and 1; `space` | `texture` |
| `textures.sample` | `texture`, `point` (Point) | none | `value`, 0 to 1 |
| `units.texture_levels` | `units`, `texture`, `padding` (Number) | `levels`, 2 to 16 (4); `colours`, a gradient as Clip gradient's (`#FFFFFF`, `#000000`); `region`: `line`, `unit` or `frame`; `padding`, px (0); `cell`, px (4); `tolerance`, px (1); `mode`: `smooth` or `blocky`; `layers`: `stacked` or `banded`; `scale`, the `\p` scale (1) | each unit once per level: `index`, `count`, `progress`, `drawing` (Drawing), `clip` (Tags) and `colour` (Colour) |

**Second batch** (Q989):

| Node | Inputs | Fields (default) | Gives |
| --- | --- | --- | --- |
| `textures.cells` | `offset` (Point) | `size`, px per cell (80); `jitter`, 0 to 1 (1); `output`: `distance` (to the nearest point), `edge` (the second-nearest minus the nearest) or `cell` (one flat value per cell, a mosaic); `seed`; `scope`; `space` | `texture` |
| `textures.mix` | `a`, `b` (Texture), `amount` (Number) | `op`: `mix`, `add`, `multiply`, `minimum` or `maximum`; `amount`, 0 to 1 (0.5), for `mix` | `texture`, clamped to 0 to 1 |
| `textures.adjust` | `texture` | `low` (0) and `high` (1), mapped to 0 and 1 and clamped; `invert` (off) | `texture` |
| `textures.image` | `offset` (Point) | `file`, relative path to an image beside the script (in `.hss`, path and SHA-256); `scale`, % of pixel size (100); `channel`: `luma`, `alpha`, `red`, `green` or `blue` (`luma`); `repeat`: `none` or `tile` (`none`); `space` | `texture` |
| `drawings.trace` | `units`, `texture`, `threshold` (Number) | `threshold`, 0 to 1 (0.5), and Texture levels' `region`, `padding`, `cell`, `tolerance`, `mode` and `scale` | `drawing`: where the texture is at or above the threshold, for Combine drawings, Array's `path` or a `\clip` tag |

- **Values** run from 0 to 1. Noise and cells are scaled into that range, and every texture node clamps its output to it.
- **`space`.** `screen` (the default) samples at script pixels, so the pattern stays put while text moves over it. `unit` samples from the unit's top left, so the pattern travels with the unit.
- **`offset`** moves the pattern by that many pixels before sampling.

### Seeds and scope

- **A texture's seed** mixes the graph's seed, the node's `seed` and its id, as Random's does, so two texture nodes never match by accident. Under a Build, Build's `seed` is mixed in too ([Build's scope](#builds-scope)).
- **`scope`** has Random's four choices. The default is **The graph's seed** (Q990), not Random's **Each piece**: a texture lives in screen space, and one pattern for the whole run keeps it continuous from Line to Line. **Each Line** and **Each unit** give each one a pattern of its own; **Each piece** gives each element one.
- **The pattern's table** (a 256-entry permutation) is built once from the seed and the scope's place, and kept for the run.

### Regions

`region` says what area Texture levels and Trace cover (Q991):

- **`line`** (the default): the unit's Line's box, grown by `padding`. Every unit of one karaoke Line gets the same drawings, so their clips have the same text, and libass parses and draws that clip once per frame for all of them.
- **`unit`**: the unit's own box, grown by `padding`. The smallest output.
- **`frame`**: the whole script resolution, for backgrounds.

Drawings are in script pixels, so an Emit places them with `\an7\pos(0,0)`.

### From texture to drawings

- **Sampling.** The texture is sampled on a grid of `cell` px over the region, with one ring of samples outside it so every outline closes at the region's edge.
- **Levels.** The values are cut into `levels` levels at evenly spaced thresholds. With `layers` **stacked** (the default, Q992), level k is everything at or above its threshold: level 1 covers the whole region and each level sits on the one below, so there are no seams, even with `\blur`. With **banded**, level k is only what lies between its threshold and the next, so each pixel has one level and alpha is exact, but a blurred edge shows a thin seam.
- **Tracing.** `smooth` traces each level with marching squares and resolves its two ambiguous cases by the average of the cell's four corners. It then simplifies each loop with Ramer–Douglas–Peucker at `tolerance` px. `blocky` writes each row's run of same-level cells as one rectangle, for a pixelated look.
- **Exact patterns** skip sampling: stripes and checkers are written as polygons, and rings and radial gradients as 64-sided polygons.
- **Coordinates** are whole numbers at the `scale` `\p` scale, because libass and xy-VSFilter round fractional ones differently. A loop's inside is always on its left, so it fills the same under nonzero and even-odd.
- **`clip`** is `\clip(<scale>,<drawing>)`, or the rectangle form when the level is one rectangle ([Tidier output](#tidier-output)).
- **A level with no area** gives no element.

Two ways to use it:

- **Fill a shape or a background:** For each → Texture levels → Emit with `\p` at the level's scale, its `drawing` and its `colour`. One Line for each level of each unit.
- **Fill text:** For each → Texture levels → Emit with the unit's text, `\1c` from `colour` and the level's `clip`. The text is written once for each level. A clip has hard edges (`\blur` doesn't soften a vector clip), and a Line takes only one vector clip, so a Line that already has one can't take a texture clip too.

### Byte-identical everywhere

Every texture works with `+ − × ÷`, `floor`, comparisons and table lookups only, in the same order in C++ and in the exported Lua, so both compute the same numbers ([research §2.2](research/procedural-textures.md#22-staying-byte-identical)):

- lattice points are hashed through the seeded permutation, never by multiplying;
- gradients come from a table with components 0 and ±1, never from `sin` or `cos`;
- cells compare squared distances;
- constants are written as literals;
- positions round once, with `floor(v + 0.5)`.

### Moving textures

Q994. Both come in beta.7:

- **Scrolling a drawing texture:** a constant `offset` with the Emit moving the level drawings with `\move`. The drawing is the same on every frame, so libass parses it once. A clip can't scroll this way, as a vector clip can't be animated: a texture clip whose `offset` changes over a Line's span is a problem at the node.
- **Evolving noise:** a Time into `textures.noise`'s `time`, usually from Frames' `start`, moves the noise along its third axis. Each frame step is a new set of drawings, so it costs one Line for each level of each step. A coarser Frames `step` and the `unit` region keep it small.

### Size

- **Readout.** The Node panel shows, under `levels`, the size of the drawings for the current source Line: “4 levels · 5.3 KB per Line”.
- **Limit.** A generated Line larger than 256 KB is a problem at the node that made it (Q995), and the run writes nothing, as with any problem. Cropping to `line` or `unit`, fewer levels, a larger `cell` or `tolerance`, or `blocky` makes it smaller.

### Tracing image files

[#1626](https://github.com/altqx/hikari/issues/1626), beta.9. `textures.image` (catalogue `since` 1, format stays 1) loads a raster image file (PNG, JPEG, WebP, GIF or BMP) beside the script and exposes it as a `Texture` so `units.texture_levels`, `drawings.trace`, `textures.sample`, `textures.mix` and `textures.adjust` trace it into portable ASS vector drawings under the same per-Line 256 KB limit.

- **Where the image lives.** In a `.hss`, `file` holds a relative path and the file's lowercase hex SHA-256 (`art/logo.png <sha256>`), matching `font-file:` and `graphic-file:` ([hss.md](formats/hss.md#the-header)). In an `.ass`, the graph's Comment Line holds only the relative path. Paths are confined to the Project folder (or the document's folder outside a Project); absolute paths, traversals outside the root, files over 64 MB, and images past 8192 px per side or 16 million pixels are refused.
- **Cache.** Both the in-memory `NodeEffectCache` and the disk-backed `.hss` `GeneratedCache` key `textures.image` on the image file's actual content SHA-256 on disk, so editing the image invalidates the cache immediately.
- **Source control and mux.** Image files are binary in Source control (no diff) and images over 50 MB trigger the [large-file question](ux/source-control.md#large-files-and-media). They are not attached by the MKV mux (`hss-mux`).
- **Export.** `textures.image` cannot export to template lines (`reads an image file, which the templater can't`), and the Node panel explains why.

### Exporting textures

Every procedural texture node exports to template lines, and its Lines match the engine's byte for byte (Q993):

- The export runtime gains a texture part (`hk_tx_*`): the seeded permutation from the runtime's seeded generator, noise, patterns, sampling, the tracer with its Ramer–Douglas–Peucker pass, and the polygon clip, in the engine's operations and order. The 64 corners of the circle polygons are written as literals from the engine's own values. Each texture node and each Texture levels compiles to a Lua table of its recipe, written once in the `code once` Line.
- Texture levels becomes a `loop N` template with `j` as the level, as Repeat does, or a step in the Build function. The runtime keeps each traced region for the karaoke Line, so a `line` region is traced once per karaoke Line, not once per syllable.
- **Levels with no area.** The template's first expression moves `j` to the next level with area (`loopctl`) and ends the loop after the last one. A unit whose levels all have no area is one whose region is empty: karaOK leaves it out with `maxloop`, and a stock template with a `code` Line that clears its `fxgroup`, which needs a constant `padding` outside the `frame` region. Code Lines run per syllable, not per character or highlight, so a stock export refuses a Texture levels over each character's or highlight's own box (`region` `unit`) unless `padding` is a constant above 0.
- **Tests:** `texture_exports_give_the_engine_lines_through_every_templater` in `src/lua-helper/tests/karaoke_presets.rs` runs the engine and the exported template on the KE3 fixtures through the unchanged 3.2.2 templater and the built-in one, in 3.2.2 and karaOK Documents: noise, the five patterns and a mixed texture, at the `line`, `unit` and `frame` regions, stacked and banded, smooth and blocky, per syllable, character, furigana, Line and highlight, under a Build, a scrolling drawing and evolving noise. Frames itself doesn't export yet, so evolving noise there takes its time from Info's `start`.
- **Still blocked:** Combine drawings (so a Trace intersected with text through it), Text to drawing, and `textures.image`.

### Not in this card

- **No image fills** (Q996). `\1img` renders only in VSFilterMod and its forks; libass, which most players and HikariSub's preview use, has none.
- **Simplex noise and domain warp** wait for users to ask.

### Parts

Each part adds its nodes to the catalogue, the API reference and [the Node panel](ux/node-editor.md#procedural-textures-in-the-node-panel) with additions only. It needs #1436 part 6 on main, for The graph's seed scope and the export runtime.

| Part | What | Needs | Done when |
| --- | --- | --- | --- |
| 1. Texture and the first batch | The Texture port; `textures.noise` (with `time` and `offset`), `textures.pattern`, `textures.sample` and `units.texture_levels`; seeds and scope, regions, levels, the tracer; the size limit | #1436 part 6 | `hikari_application_node_effects_tests`: each node's goldens for every region, `layers` and `mode`; the same graph and seed give the same bytes on every run and thread count; a Line past 256 KB is a problem; Linux and the Winix VM give the same bytes |
| 2. Exporting the first batch | The runtime's texture functions and the node compilers | 1 | `BuildExportsGiveTheEngineLines` passes with the first batch's fixtures, through the unchanged 3.2.2 templater and the built-in one, in 3.2.2 and karaOK Documents |
| 3. The Node panel and canvas | The Texture port's look, the swatch, the size readout, the fields' controls; “Noise fill” and “Striped text” in From a preset | 1 | `hikari_ui` tests drive each field and the readout; RF has shots in four themes |
| 4. The second batch | `textures.cells`, `textures.mix`, `textures.adjust` and `drawings.trace`, with their export and fixtures | 2, 3 | As parts 1 and 2 for the new nodes; Trace into Combine drawings refuses the export with Combine's reason |
