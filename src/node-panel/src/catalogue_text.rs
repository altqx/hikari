use hikari_i18n::I18n;
use hikari_node_effects::{FieldSpec, NodeSpec, field_spec, node_spec, plugin_node, plugin_nodes};

struct NodeTextEntry {
    node_type: &'static str,
    source_key: &'static str,
    summary: &'static str,
}

struct FieldTextEntry {
    node_type: &'static str,
    field: &'static str,
    summary: &'static str,
}

struct CategoryTextEntry {
    category: &'static str,
    source_key: &'static str,
}

struct OperationNoteEntry {
    op: &'static str,
    note: &'static str,
}

const NODES_TEXT: &[NodeTextEntry] = &[
    NodeTextEntry {
        node_type: "units.for_each",
        source_key: "For each",
        summary: "Each unit of every karaoke line the graph applies to: the line itself, its syllables, their characters or the furigana. Blank units (no duration or only spaces) can be skipped.",
    },
    NodeTextEntry {
        node_type: "units.repeat",
        source_key: "Repeat",
        summary: "Each unit `count` times; j runs from 1 to count.",
    },
    NodeTextEntry {
        node_type: "units.frames",
        source_key: "Frames",
        summary: "Each unit once per step of time from `start` to `end` (absolute ms); without them, the unit’s own span.",
    },
    NodeTextEntry {
        node_type: "units.clip_gradient",
        source_key: "Clip gradient",
        summary: "Each unit once per strip of its box, side by side across or stacked down: the strip’s \\clip rectangle (whole pixels, the edges shared) and its colour along the gradient.",
    },
    NodeTextEntry {
        node_type: "units.array",
        source_key: "Array",
        summary: "Each unit once per copy: on a grid centred on it, on a circle around it, or spread evenly along a path drawn from its position. angle is in degrees, as \\frz takes it.",
    },
    NodeTextEntry {
        node_type: "units.particles",
        source_key: "Particles",
        summary: "Each unit once per particle, spread at random over a rectangle or an ellipse centred on it. The same graph seed, node seed and line give the same particles on every run and platform.",
    },
    NodeTextEntry {
        node_type: "units.highlights",
        source_key: "Highlights",
        summary: "Each syllable or character once per highlight, as the templater’s multi gives it: the highlight’s start, end and duration. A furigana or line unit has one, its own.",
    },
    NodeTextEntry {
        node_type: "units.inline_fx",
        source_key: "Inline-fx",
        summary: "Only the units whose inline-fx ({\\-name}, kept until the next one) is `fx`, as the templater’s fx modifier keeps them. Characters have their syllable’s; a line unit has none.",
    },
    NodeTextEntry {
        node_type: "units.info",
        source_key: "Unit info",
        summary: "What the karaoke templater’s $variables give for the current unit and its line, rounded as the templater rounds them. Times of a syllable are from its line’s start. line_alignment is the line’s first \\an, or its Style’s alignment.",
    },
    NodeTextEntry {
        node_type: "units.source_tags",
        source_key: "Source tags",
        summary: "The unit’s values from the source line’s override tags, falling back to its Style.",
    },
    NodeTextEntry {
        node_type: "values.number",
        source_key: "Number",
        summary: "A number.",
    },
    NodeTextEntry {
        node_type: "values.text",
        source_key: "Text",
        summary: "A text.",
    },
    NodeTextEntry {
        node_type: "values.colour",
        source_key: "Colour",
        summary: "A colour.",
    },
    NodeTextEntry {
        node_type: "values.point",
        source_key: "Point",
        summary: "A point from its coordinates.",
    },
    NodeTextEntry {
        node_type: "values.choose",
        source_key: "Choose",
        summary: "One of a list of values by its place (from 1); places past the end wrap around.",
    },
    NodeTextEntry {
        node_type: "math.calculate",
        source_key: "Calculate",
        summary: "Works out a number from its inputs. Op picks how.",
    },
    NodeTextEntry {
        node_type: "math.compare",
        source_key: "Compare",
        summary: "Whether a stands in that relation to b.",
    },
    NodeTextEntry {
        node_type: "math.progress",
        source_key: "Progress",
        summary: "How far index is through count, from 0 at the first to 1 at the last, eased.",
    },
    NodeTextEntry {
        node_type: "math.random",
        source_key: "Random",
        summary: "A seeded random number from min to max, in multiples of step from min when step is above 0. The same graph seed, node and scope give the same number on every run and platform.",
    },
    NodeTextEntry {
        node_type: "time.retime",
        source_key: "Retime",
        summary: "A line’s start and end as the templater’s retime(mode, start_offset, end_offset) sets them.",
    },
    NodeTextEntry {
        node_type: "time.stagger",
        source_key: "Stagger",
        summary: "step times the place: index - 1 from the start, count - index from the end, or the distance from the middle.",
    },
    NodeTextEntry {
        node_type: "tags.tag",
        source_key: "Tag",
        summary: "One override tag after Before. Pick a tag; its value fields follow.",
    },
    NodeTextEntry {
        node_type: "tags.tags",
        source_key: "Several tags",
        summary: "Several override tags after Before, in order. Each row holds a tag and its constant value, and any row can be shown as an input port named after the tag.",
    },
    NodeTextEntry {
        node_type: "tags.move",
        source_key: "Move",
        summary: "\\move after `before`, with its times when timed; or move pieces through their shadow inside a Build.",
    },
    NodeTextEntry {
        node_type: "tags.fade",
        source_key: "Fade",
        summary: "\\fad after `before`.",
    },
    NodeTextEntry {
        node_type: "tags.transform",
        source_key: "Transform",
        summary: "\\t over `tags` after `before`; t1 and t2 when timed, accel when it is not 1.",
    },
    NodeTextEntry {
        node_type: "colours.gradient",
        source_key: "Gradient",
        summary: "The colour at progress (0 to 1) along evenly spaced stops.",
    },
    NodeTextEntry {
        node_type: "audio.peaks",
        source_key: "Audio peaks",
        summary: "How loud the audio is over the unit, or from Start to End in ms. Level is the loudest sample, from 0 to 1; Low and High are the lowest and highest, from −1 to 1. With no audio they are 0.",
    },
    NodeTextEntry {
        node_type: "drawings.shape",
        source_key: "Shape",
        summary: "A vector drawing.",
    },
    NodeTextEntry {
        node_type: "drawings.text",
        source_key: "Text to drawing",
        summary: "The text (unwired, the unit’s own) drawn in its line’s Style font, at \\p1 from the text’s top left, as Yutils’ text_to_shape draws it. width and height are the text’s.",
    },
    NodeTextEntry {
        node_type: "drawings.combine",
        source_key: "Combine drawings",
        summary: "a and b combined, each filled as libass fills it: unite, subtract (b taken away from a), intersect, or exclude (what only one of them covers). Each one’s \\p scale is kept; the result is at \\p1.",
    },
    NodeTextEntry {
        node_type: "text.join",
        source_key: "Join",
        summary: "The units of the current line joined: each one’s tags as an override block, then its text (unwired, the unit’s own).",
    },
    NodeTextEntry {
        node_type: "output.build",
        source_key: "Build",
        summary: "Gathers pieces into one line, spanning from the earliest piece start to the latest piece end. Unwired piece text uses the Emit’s unit text.",
    },
    NodeTextEntry {
        node_type: "output.emit",
        source_key: "Emit",
        summary: "One line per unit: the source line with these times, Layer, tags and text (or drawing), Effect “fx <graph name>”. Unwired times are the source line’s. Lines come in the templater’s order: Line units first, then by syllable, then by `order`.",
    },
    NodeTextEntry {
        node_type: "groups.group",
        source_key: "Group",
        summary: "A graph inside a node. Its inputs are its Group input’s ports, its outputs its Group output’s.",
    },
    NodeTextEntry {
        node_type: "groups.input",
        source_key: "Group input",
        summary: "Inside a group: its inputs, as outputs.",
    },
    NodeTextEntry {
        node_type: "groups.output",
        source_key: "Group output",
        summary: "Inside a group: its outputs, as inputs.",
    },
    NodeTextEntry {
        node_type: "lua.code",
        source_key: "Lua",
        summary: "Lua code run in the automation helper once per line for all its units, only once the user trusts the document’s Lua. Its inputs are globals and it sets its outputs as globals; it gets no random numbers.",
    },
    NodeTextEntry {
        node_type: "units.texture_levels",
        source_key: "Texture levels",
        summary: "Each unit once per level of a texture, traced over a region into drawings: level k covers where the texture is at or above its threshold (stacked) or only up to the next one (banded). A level with no area gives no unit. Drawings are in script pixels, for \\an7\\pos(0,0).",
    },
    NodeTextEntry {
        node_type: "drawings.trace",
        source_key: "Trace",
        summary: "Where a texture is at or above the threshold, traced over a region into one drawing as Texture levels traces a level: for Combine drawings, Array’s path or a \\clip tag. Drawings are in script pixels.",
    },
    NodeTextEntry {
        node_type: "textures.noise",
        source_key: "Noise",
        summary: "Seeded noise from 0 to 1: improved gradient noise or value noise, summed over octaves. A Time into time moves it along its third axis. The same graph seed, node and scope give the same texture on every run and platform.",
    },
    NodeTextEntry {
        node_type: "textures.pattern",
        source_key: "Pattern",
        summary: "An exact pattern from 0 to 1: stripes, checkers or rings, or a linear or radial gradient from `from` (0) to `to` (1).",
    },
    NodeTextEntry {
        node_type: "textures.sample",
        source_key: "Sample",
        summary: "A texture’s value at a point, from 0 to 1.",
    },
    NodeTextEntry {
        node_type: "textures.cells",
        source_key: "Cells",
        summary: "Seeded cell noise from 0 to 1: one jittered point per cell, giving the distance to the nearest point, the edges between cells (the second-nearest distance minus the nearest) or one flat value per cell.",
    },
    NodeTextEntry {
        node_type: "textures.mix",
        source_key: "Mix",
        summary: "Two textures combined point by point, clamped to 0 to 1: mixed by amount, added, multiplied, or the smaller or larger of the two.",
    },
    NodeTextEntry {
        node_type: "textures.adjust",
        source_key: "Adjust",
        summary: "A texture’s values with low mapped to 0 and high to 1, clamped, and inverted if asked.",
    },
    NodeTextEntry {
        node_type: "textures.image",
        source_key: "Image",
        summary: "An image file beside the script, sampled from 0 to 1 for tracing into vector drawings. Cannot export to template lines.",
    },
];

const FIELDS_TEXT: &[FieldTextEntry] = &[
    FieldTextEntry {
        node_type: "units.for_each",
        field: "unit",
        summary: "What one unit is.",
    },
    FieldTextEntry {
        node_type: "units.for_each",
        field: "skip_blank",
        summary: "Leave out units with no duration or only spaces.",
    },
    FieldTextEntry {
        node_type: "units.for_each",
        field: "keep_tags",
        summary: "Keep the source line’s first override block and inline tags on each unit; the graph’s tags win on conflicts.",
    },
    FieldTextEntry {
        node_type: "units.repeat",
        field: "count",
        summary: "How many times.",
    },
    FieldTextEntry {
        node_type: "units.frames",
        field: "start",
        summary: "The first step’s start; null: the unit’s start.",
    },
    FieldTextEntry {
        node_type: "units.frames",
        field: "end",
        summary: "The last step’s end; null: the unit’s end.",
    },
    FieldTextEntry {
        node_type: "units.frames",
        field: "step",
        summary: "One step, in ms.",
    },
    FieldTextEntry {
        node_type: "units.clip_gradient",
        field: "strips",
        summary: "How many strips.",
    },
    FieldTextEntry {
        node_type: "units.clip_gradient",
        field: "direction",
        summary: "Strips side by side from left to right, or stacked from top to bottom.",
    },
    FieldTextEntry {
        node_type: "units.clip_gradient",
        field: "colours",
        summary: "The gradient’s stops, as #RRGGBB, at least one.",
    },
    FieldTextEntry {
        node_type: "units.clip_gradient",
        field: "padding",
        summary: "Added to the box on every side, in pixels.",
    },
    FieldTextEntry {
        node_type: "units.clip_gradient",
        field: "precision",
        summary: "Decimal places for generated tag numbers (auto uses per-tag defaults).",
    },
    FieldTextEntry {
        node_type: "units.array",
        field: "shape",
        summary: "Where the copies go.",
    },
    FieldTextEntry {
        node_type: "units.array",
        field: "columns",
        summary: "Grid: copies in a row.",
    },
    FieldTextEntry {
        node_type: "units.array",
        field: "rows",
        summary: "Grid: rows.",
    },
    FieldTextEntry {
        node_type: "units.array",
        field: "spacing",
        summary: "Grid: from one copy to the next, as [across, down].",
    },
    FieldTextEntry {
        node_type: "units.array",
        field: "count",
        summary: "Circle and path: how many copies.",
    },
    FieldTextEntry {
        node_type: "units.array",
        field: "radius",
        summary: "Circle: its radius.",
    },
    FieldTextEntry {
        node_type: "units.array",
        field: "start_angle",
        summary: "Circle: the first copy’s angle, in degrees counter-clockwise from the right.",
    },
    FieldTextEntry {
        node_type: "units.array",
        field: "relative",
        summary: "Rotate and scale the copies’ offsets around the unit’s position.",
    },
    FieldTextEntry {
        node_type: "units.array",
        field: "rotation",
        summary: "Degrees counter-clockwise to rotate the offsets and add to angle.",
    },
    FieldTextEntry {
        node_type: "units.array",
        field: "scale",
        summary: "Scale the offsets, in percent.",
    },
    FieldTextEntry {
        node_type: "units.particles",
        field: "count",
        summary: "How many particles.",
    },
    FieldTextEntry {
        node_type: "units.particles",
        field: "area",
        summary: "The area they spread over.",
    },
    FieldTextEntry {
        node_type: "units.particles",
        field: "width",
        summary: "The area’s width.",
    },
    FieldTextEntry {
        node_type: "units.particles",
        field: "height",
        summary: "The area’s height.",
    },
    FieldTextEntry {
        node_type: "units.particles",
        field: "scope",
        summary: "One layout for the whole run, per line, per unit (the same across repeats and frames) or per piece.",
    },
    FieldTextEntry {
        node_type: "units.particles",
        field: "seed",
        summary: "Added to the graph’s seed.",
    },
    FieldTextEntry {
        node_type: "audio.peaks",
        field: "start",
        summary: "The span’s start; null: the unit’s start.",
    },
    FieldTextEntry {
        node_type: "audio.peaks",
        field: "end",
        summary: "The span’s end; null: the unit’s end.",
    },
    FieldTextEntry {
        node_type: "audio.peaks",
        field: "smoothing",
        summary: "The window, in ms, the level is averaged over; 0: no smoothing.",
    },
    FieldTextEntry {
        node_type: "audio.peaks",
        field: "anchor",
        summary: "Whether to read the whole span or a moment in it.",
    },
    FieldTextEntry {
        node_type: "units.highlights",
        field: "skip_blank",
        summary: "Leave out highlights with no duration.",
    },
    FieldTextEntry {
        node_type: "units.inline_fx",
        field: "fx",
        summary: "The inline-fx name; empty: units without one.",
    },
    FieldTextEntry {
        node_type: "values.number",
        field: "value",
        summary: "The number.",
    },
    FieldTextEntry {
        node_type: "values.text",
        field: "value",
        summary: "The text.",
    },
    FieldTextEntry {
        node_type: "values.colour",
        field: "value",
        summary: "The colour, as #RRGGBB.",
    },
    FieldTextEntry {
        node_type: "values.point",
        field: "x",
        summary: "Across.",
    },
    FieldTextEntry {
        node_type: "values.point",
        field: "y",
        summary: "Down.",
    },
    FieldTextEntry {
        node_type: "values.choose",
        field: "type",
        summary: "The values’ type.",
    },
    FieldTextEntry {
        node_type: "values.choose",
        field: "values",
        summary: "The values, at least one.",
    },
    FieldTextEntry {
        node_type: "values.choose",
        field: "index",
        summary: "The place.",
    },
    FieldTextEntry {
        node_type: "math.calculate",
        field: "op",
        summary: "The operation.",
    },
    FieldTextEntry {
        node_type: "math.calculate",
        field: "a",
        summary: "The first operand.",
    },
    FieldTextEntry {
        node_type: "math.calculate",
        field: "b",
        summary: "The second operand.",
    },
    FieldTextEntry {
        node_type: "math.calculate",
        field: "c",
        summary: "The third operand.",
    },
    FieldTextEntry {
        node_type: "math.calculate",
        field: "d",
        summary: "The fourth operand.",
    },
    FieldTextEntry {
        node_type: "math.calculate",
        field: "e",
        summary: "The fifth operand.",
    },
    FieldTextEntry {
        node_type: "math.calculate",
        field: "p",
        summary: "The first point.",
    },
    FieldTextEntry {
        node_type: "math.calculate",
        field: "q",
        summary: "The second point.",
    },
    FieldTextEntry {
        node_type: "math.calculate",
        field: "ease",
        summary: "The easing (quadratic), for ease.",
    },
    FieldTextEntry {
        node_type: "math.compare",
        field: "op",
        summary: "The relation.",
    },
    FieldTextEntry {
        node_type: "math.compare",
        field: "a",
        summary: "The first operand.",
    },
    FieldTextEntry {
        node_type: "math.compare",
        field: "b",
        summary: "The second operand.",
    },
    FieldTextEntry {
        node_type: "math.progress",
        field: "ease",
        summary: "The easing (quadratic).",
    },
    FieldTextEntry {
        node_type: "math.progress",
        field: "index",
        summary: "The place, from 1.",
    },
    FieldTextEntry {
        node_type: "math.progress",
        field: "count",
        summary: "How many places.",
    },
    FieldTextEntry {
        node_type: "math.random",
        field: "min",
        summary: "The smallest value.",
    },
    FieldTextEntry {
        node_type: "math.random",
        field: "max",
        summary: "The largest value.",
    },
    FieldTextEntry {
        node_type: "math.random",
        field: "step",
        summary: "0: any value.",
    },
    FieldTextEntry {
        node_type: "math.random",
        field: "scope",
        summary: "One number for the whole run, per line, per unit (the same across repeats and frames) or per piece.",
    },
    FieldTextEntry {
        node_type: "math.random",
        field: "seed",
        summary: "Added to the graph’s seed.",
    },
    FieldTextEntry {
        node_type: "time.retime",
        field: "mode",
        summary: "The templater’s retime mode.",
    },
    FieldTextEntry {
        node_type: "time.retime",
        field: "start_offset",
        summary: "Added to the start (sylpct: a percentage).",
    },
    FieldTextEntry {
        node_type: "time.retime",
        field: "end_offset",
        summary: "Added to the end (sylpct: a percentage).",
    },
    FieldTextEntry {
        node_type: "time.stagger",
        field: "from",
        summary: "Where the first unit is.",
    },
    FieldTextEntry {
        node_type: "time.stagger",
        field: "index",
        summary: "The place, from 1.",
    },
    FieldTextEntry {
        node_type: "time.stagger",
        field: "count",
        summary: "How many places.",
    },
    FieldTextEntry {
        node_type: "time.stagger",
        field: "step",
        summary: "The time between places.",
    },
    FieldTextEntry {
        node_type: "tags.tag",
        field: "tag",
        summary: "The tag, without its backslash.",
    },
    FieldTextEntry {
        node_type: "tags.tag",
        field: "value",
        summary: "Its number.",
    },
    FieldTextEntry {
        node_type: "tags.tag",
        field: "point",
        summary: "Its point, as [x, y].",
    },
    FieldTextEntry {
        node_type: "tags.tag",
        field: "point2",
        summary: "Its second point.",
    },
    FieldTextEntry {
        node_type: "tags.tag",
        field: "colour",
        summary: "Its colour, as #RRGGBB.",
    },
    FieldTextEntry {
        node_type: "tags.tag",
        field: "alpha",
        summary: "Its alpha, 0 (opaque) to 255.",
    },
    FieldTextEntry {
        node_type: "tags.tag",
        field: "text",
        summary: "Its text.",
    },
    FieldTextEntry {
        node_type: "tags.tag",
        field: "drawing",
        summary: "Vector drawing commands for clip or iclip.",
    },
    FieldTextEntry {
        node_type: "tags.tag",
        field: "fade",
        summary: "Seven fade values: a1, a2, a3 (0 to 255) and t1, t2, t3, t4 (ms).",
    },
    FieldTextEntry {
        node_type: "tags.tag",
        field: "precision",
        summary: "Decimal places for generated tag numbers (auto uses per-tag defaults).",
    },
    FieldTextEntry {
        node_type: "tags.tags",
        field: "tags",
        summary: "The tag rows, each a tag, its value and an optional input flag.",
    },
    FieldTextEntry {
        node_type: "tags.tags",
        field: "precision",
        summary: "Decimal places for generated tag numbers (auto uses per-tag defaults).",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "from",
        summary: "Where it starts, as [x, y].",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "to",
        summary: "Where it ends.",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "timed",
        summary: "Write t1 and t2.",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "t1",
        summary: "When it starts, from the line’s start.",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "t2",
        summary: "When it ends.",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "relative",
        summary: "Read from and to as offsets from the unit’s position, rotated and scaled.",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "rotation",
        summary: "Degrees counter-clockwise to rotate the offsets.",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "scale",
        summary: "Scale the offsets, in percent.",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "mode",
        summary: "Move the whole line with \\move, or each piece inside a Build through its shadow.",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "path",
        summary: "Points along the path, as x1, y1, x2, y2…",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "path_expression",
        summary: "Lua expression giving x, y from t (0 to 1), index, count and u.",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "timing",
        summary: "How steps share the piece’s time: by distance or evenly.",
    },
    FieldTextEntry {
        node_type: "tags.move",
        field: "precision",
        summary: "Decimal places for generated tag numbers (auto uses per-tag defaults).",
    },
    FieldTextEntry {
        node_type: "tags.fade",
        field: "fade_in",
        summary: "The fade in, in ms.",
    },
    FieldTextEntry {
        node_type: "tags.fade",
        field: "fade_out",
        summary: "The fade out, in ms.",
    },
    FieldTextEntry {
        node_type: "tags.fade",
        field: "precision",
        summary: "Decimal places for generated tag numbers (auto uses per-tag defaults).",
    },
    FieldTextEntry {
        node_type: "tags.transform",
        field: "timed",
        summary: "Write t1 and t2.",
    },
    FieldTextEntry {
        node_type: "tags.transform",
        field: "t1",
        summary: "When it starts, from the line’s start.",
    },
    FieldTextEntry {
        node_type: "tags.transform",
        field: "t2",
        summary: "When it ends.",
    },
    FieldTextEntry {
        node_type: "tags.transform",
        field: "accel",
        summary: "The acceleration.",
    },
    FieldTextEntry {
        node_type: "tags.transform",
        field: "precision",
        summary: "Decimal places for generated tag numbers (auto uses per-tag defaults).",
    },
    FieldTextEntry {
        node_type: "colours.gradient",
        field: "colours",
        summary: "The stops, as #RRGGBB, at least one.",
    },
    FieldTextEntry {
        node_type: "colours.gradient",
        field: "progress",
        summary: "How far along.",
    },
    FieldTextEntry {
        node_type: "drawings.shape",
        field: "shape",
        summary: "The drawing commands.",
    },
    FieldTextEntry {
        node_type: "drawings.shape",
        field: "scale",
        summary: "The \\p scale.",
    },
    FieldTextEntry {
        node_type: "drawings.combine",
        field: "op",
        summary: "How to combine them.",
    },
    FieldTextEntry {
        node_type: "text.join",
        field: "unit_text",
        summary: "The unit’s text while no text is wired: without tags, with them, or none.",
    },
    FieldTextEntry {
        node_type: "output.build",
        field: "per",
        summary: "What one built line holds: every piece from the source line, or one unit’s pieces.",
    },
    FieldTextEntry {
        node_type: "output.build",
        field: "scope",
        summary: "What “Each piece” means for Random and Particles under this Build.",
    },
    FieldTextEntry {
        node_type: "output.build",
        field: "seed",
        summary: "Added to the graph’s seed for nodes under this Build.",
    },
    FieldTextEntry {
        node_type: "output.emit",
        field: "when",
        summary: "Write the line.",
    },
    FieldTextEntry {
        node_type: "output.emit",
        field: "layer",
        summary: "Its layer.",
    },
    FieldTextEntry {
        node_type: "output.emit",
        field: "order",
        summary: "Its place among the emits for one unit; ties keep graph order.",
    },
    FieldTextEntry {
        node_type: "output.emit",
        field: "unit_text",
        summary: "The unit’s text while no text or drawing is wired: without tags, with them, or none.",
    },
    FieldTextEntry {
        node_type: "groups.group",
        field: "graph",
        summary: "The inner nodes and wires.",
    },
    FieldTextEntry {
        node_type: "groups.input",
        field: "ports",
        summary: "The ports, each a name and a port type.",
    },
    FieldTextEntry {
        node_type: "groups.output",
        field: "ports",
        summary: "The ports, each a name and a port type.",
    },
    FieldTextEntry {
        node_type: "lua.code",
        field: "code",
        summary: "The code.",
    },
    FieldTextEntry {
        node_type: "lua.code",
        field: "inputs",
        summary: "Its inputs, each a name and a port type.",
    },
    FieldTextEntry {
        node_type: "lua.code",
        field: "outputs",
        summary: "Its outputs.",
    },
    FieldTextEntry {
        node_type: "units.texture_levels",
        field: "levels",
        summary: "How many levels.",
    },
    FieldTextEntry {
        node_type: "units.texture_levels",
        field: "colours",
        summary: "The levels’ colours as a gradient, as #RRGGBB, at least one.",
    },
    FieldTextEntry {
        node_type: "units.texture_levels",
        field: "region",
        summary: "What area is traced: the unit’s line’s box, the unit’s own box (both grown by padding) or the whole script resolution.",
    },
    FieldTextEntry {
        node_type: "units.texture_levels",
        field: "padding",
        summary: "Added to a line or unit box on every side, in pixels.",
    },
    FieldTextEntry {
        node_type: "units.texture_levels",
        field: "cell",
        summary: "The sampling grid’s step, in pixels.",
    },
    FieldTextEntry {
        node_type: "units.texture_levels",
        field: "tolerance",
        summary: "How far a simplified outline may stray, in pixels.",
    },
    FieldTextEntry {
        node_type: "units.texture_levels",
        field: "mode",
        summary: "Traced outlines, or one rectangle per run of same-level cells.",
    },
    FieldTextEntry {
        node_type: "units.texture_levels",
        field: "layers",
        summary: "Each level on top of the one below, or each pixel in one level only.",
    },
    FieldTextEntry {
        node_type: "units.texture_levels",
        field: "scale",
        summary: "The drawings’ \\p scale.",
    },
    FieldTextEntry {
        node_type: "units.texture_levels",
        field: "precision",
        summary: "Decimal places for generated tag numbers (auto uses per-tag defaults).",
    },
    FieldTextEntry {
        node_type: "drawings.trace",
        field: "threshold",
        summary: "The value from which the texture is inside.",
    },
    FieldTextEntry {
        node_type: "drawings.trace",
        field: "region",
        summary: "What area is traced: the unit’s line’s box, the unit’s own box (both grown by padding) or the whole script resolution.",
    },
    FieldTextEntry {
        node_type: "drawings.trace",
        field: "padding",
        summary: "Added to a line or unit box on every side, in pixels.",
    },
    FieldTextEntry {
        node_type: "drawings.trace",
        field: "cell",
        summary: "The sampling grid’s step, in pixels.",
    },
    FieldTextEntry {
        node_type: "drawings.trace",
        field: "tolerance",
        summary: "How far a simplified outline may stray, in pixels.",
    },
    FieldTextEntry {
        node_type: "drawings.trace",
        field: "mode",
        summary: "Traced outlines, or one rectangle per run of same-level cells.",
    },
    FieldTextEntry {
        node_type: "drawings.trace",
        field: "scale",
        summary: "The drawings’ \\p scale.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "time",
        summary: "Where the noise is along its third axis, in ms.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "offset",
        summary: "Moves the pattern by this many pixels before sampling.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "kind",
        summary: "Improved gradient noise, or value noise.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "size",
        summary: "Pixels per feature.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "octaves",
        summary: "Octaves summed; 1: plain noise.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "roughness",
        summary: "Each octave’s strength against the last.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "detail",
        summary: "Each octave’s frequency against the last.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "period",
        summary: "The ms one unit of time moves the noise through.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "seed",
        summary: "Added to the graph’s seed.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "scope",
        summary: "One pattern for the whole run, per line, per unit or per piece.",
    },
    FieldTextEntry {
        node_type: "textures.noise",
        field: "space",
        summary: "Sample at script pixels, so the pattern stays put, or from the unit’s top left, so it travels with the unit.",
    },
    FieldTextEntry {
        node_type: "textures.pattern",
        field: "offset",
        summary: "Moves the pattern by this many pixels before sampling.",
    },
    FieldTextEntry {
        node_type: "textures.pattern",
        field: "shape",
        summary: "The pattern.",
    },
    FieldTextEntry {
        node_type: "textures.pattern",
        field: "size",
        summary: "Pixels per repeat.",
    },
    FieldTextEntry {
        node_type: "textures.pattern",
        field: "angle",
        summary: "Degrees counter-clockwise.",
    },
    FieldTextEntry {
        node_type: "textures.pattern",
        field: "ratio",
        summary: "The share of each repeat that is 1, for stripes, checkers and rings.",
    },
    FieldTextEntry {
        node_type: "textures.pattern",
        field: "from",
        summary: "Where a linear or radial gradient is 0, and the rings’ centre.",
    },
    FieldTextEntry {
        node_type: "textures.pattern",
        field: "to",
        summary: "Where a linear or radial gradient is 1.",
    },
    FieldTextEntry {
        node_type: "textures.pattern",
        field: "space",
        summary: "Sample at script pixels, so the pattern stays put, or from the unit’s top left, so it travels with the unit.",
    },
    FieldTextEntry {
        node_type: "textures.sample",
        field: "point",
        summary: "Where to read the texture, in script pixels.",
    },
    FieldTextEntry {
        node_type: "textures.cells",
        field: "offset",
        summary: "Moves the pattern by this many pixels before sampling.",
    },
    FieldTextEntry {
        node_type: "textures.cells",
        field: "size",
        summary: "Pixels per cell.",
    },
    FieldTextEntry {
        node_type: "textures.cells",
        field: "jitter",
        summary: "How far each point may stray from its cell’s centre; 0: a regular grid.",
    },
    FieldTextEntry {
        node_type: "textures.cells",
        field: "output",
        summary: "The distance to the nearest point, the edges between cells, or one value per cell.",
    },
    FieldTextEntry {
        node_type: "textures.cells",
        field: "seed",
        summary: "Added to the graph’s seed.",
    },
    FieldTextEntry {
        node_type: "textures.cells",
        field: "scope",
        summary: "One pattern for the whole run, per line, per unit or per piece.",
    },
    FieldTextEntry {
        node_type: "textures.cells",
        field: "space",
        summary: "Sample at script pixels, so the pattern stays put, or from the unit’s top left, so it travels with the unit.",
    },
    FieldTextEntry {
        node_type: "textures.mix",
        field: "op",
        summary: "How to combine them.",
    },
    FieldTextEntry {
        node_type: "textures.mix",
        field: "amount",
        summary: "How much of b: 0 gives a, 1 gives b.",
    },
    FieldTextEntry {
        node_type: "textures.adjust",
        field: "low",
        summary: "The value that becomes 0.",
    },
    FieldTextEntry {
        node_type: "textures.adjust",
        field: "high",
        summary: "The value that becomes 1.",
    },
    FieldTextEntry {
        node_type: "textures.adjust",
        field: "invert",
        summary: "Turn 0 into 1 and 1 into 0.",
    },
    FieldTextEntry {
        node_type: "textures.image",
        field: "file",
        summary: "Relative path to an image file beside the script.",
    },
    FieldTextEntry {
        node_type: "textures.image",
        field: "offset",
        summary: "Moves the pattern by this many pixels before sampling.",
    },
    FieldTextEntry {
        node_type: "textures.image",
        field: "scale",
        summary: "Image size as a percentage of its pixels.",
    },
    FieldTextEntry {
        node_type: "textures.image",
        field: "channel",
        summary: "Which channel of the image to sample.",
    },
    FieldTextEntry {
        node_type: "textures.image",
        field: "repeat",
        summary: "Place the image once or tile it in both directions.",
    },
    FieldTextEntry {
        node_type: "textures.image",
        field: "space",
        summary: "Sample at script pixels, so the pattern stays put, or from the unit’s top left, so it travels with the unit.",
    },
];

const CATEGORIES_TEXT: &[CategoryTextEntry] = &[
    CategoryTextEntry {
        category: "units",
        source_key: "Units",
    },
    CategoryTextEntry {
        category: "values",
        source_key: "Values",
    },
    CategoryTextEntry {
        category: "math",
        source_key: "Math",
    },
    CategoryTextEntry {
        category: "time",
        source_key: "Time",
    },
    CategoryTextEntry {
        category: "tags",
        source_key: "Tags",
    },
    CategoryTextEntry {
        category: "colours",
        source_key: "Colours",
    },
    CategoryTextEntry {
        category: "audio",
        source_key: "Audio",
    },
    CategoryTextEntry {
        category: "drawings",
        source_key: "Drawings",
    },
    CategoryTextEntry {
        category: "textures",
        source_key: "Textures",
    },
    CategoryTextEntry {
        category: "text",
        source_key: "Text",
    },
    CategoryTextEntry {
        category: "output",
        source_key: "Output",
    },
    CategoryTextEntry {
        category: "groups",
        source_key: "Groups",
    },
    CategoryTextEntry {
        category: "lua",
        source_key: "Lua",
    },
];

const CALCULATE_NOTES: &[OperationNoteEntry] = &[
    OperationNoteEntry {
        op: "add",
        note: "A plus B.",
    },
    OperationNoteEntry {
        op: "subtract",
        note: "A minus B.",
    },
    OperationNoteEntry {
        op: "multiply",
        note: "A times B.",
    },
    OperationNoteEntry {
        op: "divide",
        note: "A divided by B.",
    },
    OperationNoteEntry {
        op: "modulo",
        note: "What is left of A after taking away whole multiples of B.",
    },
    OperationNoteEntry {
        op: "power",
        note: "A to the power of B.",
    },
    OperationNoteEntry {
        op: "minimum",
        note: "The smaller of A and B.",
    },
    OperationNoteEntry {
        op: "maximum",
        note: "The larger of A and B.",
    },
    OperationNoteEntry {
        op: "floor",
        note: "Rounds A down to a whole number.",
    },
    OperationNoteEntry {
        op: "ceil",
        note: "Rounds A up to a whole number.",
    },
    OperationNoteEntry {
        op: "round",
        note: "Rounds A to the nearest whole number; halves go up.",
    },
    OperationNoteEntry {
        op: "absolute",
        note: "A without its sign.",
    },
    OperationNoteEntry {
        op: "negate",
        note: "A with its sign flipped.",
    },
    OperationNoteEntry {
        op: "sine",
        note: "The sine of A degrees, rounded to millionths.",
    },
    OperationNoteEntry {
        op: "cosine",
        note: "The cosine of A degrees, rounded to millionths.",
    },
    OperationNoteEntry {
        op: "clamp",
        note: "Keeps Value between Low and High.",
    },
    OperationNoteEntry {
        op: "lerp",
        note: "The point T of the way from A to B: 0 gives A, 1 gives B.",
    },
    OperationNoteEntry {
        op: "map_range",
        note: "Moves Value from one range to the same place in another.",
    },
    OperationNoteEntry {
        op: "snap",
        note: "Rounds Value to the nearest multiple of Step.",
    },
    OperationNoteEntry {
        op: "sign",
        note: "1 when A is above 0, -1 when it is below, 0 when it is 0.",
    },
    OperationNoteEntry {
        op: "fraction",
        note: "The part of A after the decimal point.",
    },
    OperationNoteEntry {
        op: "square_root",
        note: "The square root of A. A below 0 gives 0 and a problem.",
    },
    OperationNoteEntry {
        op: "log",
        note: "The natural log of A, rounded to millionths. A of 0 or less gives 0 and a problem.",
    },
    OperationNoteEntry {
        op: "exp",
        note: "Raises e to the power of A, rounded to millionths.",
    },
    OperationNoteEntry {
        op: "tangent",
        note: "The tangent of A degrees, rounded to millionths.",
    },
    OperationNoteEntry {
        op: "atan2",
        note: "The angle of the point (X, Y) in degrees, counter-clockwise from the right, rounded to millionths.",
    },
    OperationNoteEntry {
        op: "distance",
        note: "How far it is from From to To.",
    },
    OperationNoteEntry {
        op: "angle",
        note: "The direction from From to To in degrees, as \\frz turns: up and right is 45.",
    },
    OperationNoteEntry {
        op: "wave_sine",
        note: "Rises smoothly from Low to High and back as Phase goes from 0 to 1, then repeats.",
    },
    OperationNoteEntry {
        op: "wave_triangle",
        note: "Rises straight from Low to High and back as Phase goes from 0 to 1, then repeats.",
    },
    OperationNoteEntry {
        op: "wave_square",
        note: "Low for the first half as Phase goes from 0 to 1, High for the second, then repeats.",
    },
    OperationNoteEntry {
        op: "wave_saw",
        note: "Rises straight from Low to High as Phase goes from 0 to 1, then jumps back to Low.",
    },
    OperationNoteEntry {
        op: "ease",
        note: "Keeps T between 0 and 1, then eases it by the curve.",
    },
];

/// One text or inline-code run extracted from a backtick-delimited summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedSegment {
    pub text: String,
    pub is_code: bool,
}

/// Splits a summary string on paired backticks so UI renders inline code without literal `` ` ``.
pub fn format_inline_code(summary: &str) -> Vec<FormattedSegment> {
    let mut out = Vec::new();
    let mut rest = summary;
    while let Some(open) = rest.find('`') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('`') else {
            break;
        };
        if open > 0 {
            out.push(FormattedSegment {
                text: rest[..open].to_owned(),
                is_code: false,
            });
        }
        if close > 0 {
            out.push(FormattedSegment {
                text: after[..close].to_owned(),
                is_code: true,
            });
        }
        rest = &after[close + 1..];
    }
    if !rest.is_empty() {
        out.push(FormattedSegment {
            text: rest.to_owned(),
            is_code: false,
        });
    }
    out
}

/// Plain readable summary text with inline-code backticks stripped.
pub fn plain_without_backticks(summary: &str) -> String {
    format_inline_code(summary)
        .into_iter()
        .map(|s| s.text)
        .collect()
}

fn lookup_nodes_ftl<'a>(catalog: &'a I18n, source: &str) -> Option<std::borrow::Cow<'a, str>> {
    let base = format!(
        "{}-{}",
        hikari_i18n::id::context_slug("HikariSub.Nodes"),
        hikari_i18n::id::source_slug(source)
    );
    if let Some(found) = catalog.try_get(&base) {
        return Some(found);
    }
    let hashed = format!(
        "{base}-{}",
        hikari_i18n::id::sha256_hex8("HikariSub.Nodes", source, "")
    );
    catalog.try_get(&hashed)
}

fn translate_nodes_source(i18n: Option<&I18n>, source: &str) -> String {
    if let Some(catalog) = i18n
        && let Some(found) = lookup_nodes_ftl(catalog, source)
    {
        return found.into_owned();
    }
    source.to_owned()
}

pub fn node_title(node_type: &str, i18n: Option<&I18n>) -> String {
    if let Some(plugin) = plugin_node(node_type) {
        return plugin.title.clone();
    }
    if let Some(entry) = NODES_TEXT.iter().find(|n| n.node_type == node_type) {
        return translate_nodes_source(i18n, entry.source_key);
    }
    node_type.to_owned()
}

pub fn node_summary(node_type: &str, i18n: Option<&I18n>) -> String {
    if let Some(plugin) = plugin_node(node_type) {
        return plugin.spec.summary.clone();
    }
    if let Some(entry) = NODES_TEXT.iter().find(|n| n.node_type == node_type) {
        return translate_nodes_source(i18n, entry.summary);
    }
    String::new()
}

pub fn node_field_summary(node_type: &str, field: &str, i18n: Option<&I18n>) -> String {
    if let Some(plugin) = plugin_node(node_type) {
        return field_spec(&plugin.spec, field)
            .map(|f| f.summary.clone())
            .unwrap_or_default();
    }
    if let Some(entry) = FIELDS_TEXT
        .iter()
        .find(|f| f.node_type == node_type && f.field == field)
    {
        return translate_nodes_source(i18n, entry.summary);
    }
    String::new()
}

pub fn node_category_title(category: &str, i18n: Option<&I18n>) -> String {
    for plugin in plugin_nodes() {
        if plugin.spec.category == category {
            return plugin.plugin_name;
        }
    }
    if let Some(entry) = CATEGORIES_TEXT.iter().find(|c| c.category == category) {
        return translate_nodes_source(i18n, entry.source_key);
    }
    category.to_owned()
}

pub fn calculate_note(op: &str, i18n: Option<&I18n>) -> String {
    if let Some(entry) = CALCULATE_NOTES.iter().find(|n| n.op == op) {
        return translate_nodes_source(i18n, entry.note);
    }
    String::new()
}

/// Returns the localized display label for a choice field value (#1621).
pub fn choice_title(node_type: &str, field: &str, value: &str, i18n: Option<&I18n>) -> String {
    if let Some(spec) = node_spec(node_type)
        && let Some(f) = field_spec(&spec, field)
        && let Some(opt) = f.choices_meta.iter().find(|c| c.id == value)
    {
        if let Some(catalog) = i18n {
            if let Some(found) = catalog.try_get(&opt.label_key) {
                return found.into_owned();
            }
        } else if let Some(found) =
            crate::with_bundled_i18n(|b| b.try_get(&opt.label_key).map(|s| s.into_owned()))
        {
            return found;
        }
    }
    String::new()
}

/// Returns the localized group heading for a choice field value when grouped (#1621).
pub fn choice_group_title(
    node_type: &str,
    field: &str,
    value: &str,
    i18n: Option<&I18n>,
) -> Option<String> {
    let spec = node_spec(node_type)?;
    let f = field_spec(&spec, field)?;
    let opt = f.choices_meta.iter().find(|c| c.id == value)?;
    let group_key = opt.group_key.as_deref()?;
    if let Some(catalog) = i18n {
        catalog.try_get(group_key).map(|s| s.into_owned())
    } else {
        crate::with_bundled_i18n(|b| b.try_get(group_key).map(|s| s.into_owned()))
    }
}

/// Returns the localized display label for a node field name on canvas cards and inspector rows (#1621).
pub fn field_display_name(field_name: &str, i18n: Option<&I18n>) -> String {
    let key = format!("nodes-field-{}", field_name.replace('_', "-"));
    let found = match i18n {
        Some(catalog) => catalog.try_get(&key).map(|s| s.into_owned()),
        None => crate::with_bundled_i18n(|b| b.try_get(&key).map(|s| s.into_owned())),
    };
    if let Some(label) = found {
        return label;
    }
    let spaced = field_name.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => {
            let mut out = first.to_uppercase().to_string();
            out.push_str(chars.as_str());
            out
        }
        None => String::new(),
    }
}

fn interface_copy(summary: &str) -> String {
    let mut out = String::with_capacity(summary.len());
    let chars: Vec<char> = summary.chars().collect();
    let mut i = 0;
    let mut opening_quote = true;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' {
            out.push(if opening_quote { '“' } else { '”' });
            opening_quote = !opening_quote;
            i += 1;
            continue;
        }
        if ch == '\'' {
            let prev_word = i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
            let next_word =
                i + 1 < chars.len() && (chars[i + 1].is_alphanumeric() || chars[i + 1] == '_');
            if prev_word || next_word {
                out.push('’');
                i += 1;
                continue;
            }
        }
        let prev_word = i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if !prev_word {
            let tail: String = chars[i..].iter().collect();
            let word = if tail.starts_with("Line") {
                Some("Line")
            } else if tail.starts_with("Document") {
                Some("Document")
            } else {
                None
            };
            if let Some(w) = word {
                let after = i + w.len();
                let next_ok = after >= chars.len()
                    || (!chars[after].is_alphanumeric() && chars[after] != '_');
                if next_ok {
                    let trimmed = out.trim_end();
                    let lower = trimmed
                        .chars()
                        .last()
                        .is_some_and(|c| !matches!(c, '.' | '!' | '?' | ':'));
                    if lower {
                        out.push(w.chars().next().unwrap().to_ascii_lowercase());
                        out.push_str(&w[1..]);
                    } else {
                        out.push_str(w);
                    }
                    i += w.len();
                    continue;
                }
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// Checks that every catalogue node, category, field, choice label, and Calculate op has text.
pub fn untranslated_catalogue_text(catalogue: &[NodeSpec], i18n: Option<&I18n>) -> Vec<String> {
    let mut missing = Vec::new();
    for spec in catalogue {
        let node_ok = NODES_TEXT
            .iter()
            .find(|n| n.node_type == spec.id)
            .is_some_and(|n| n.summary == interface_copy(&spec.summary));
        if !node_ok {
            missing.push(spec.id.clone());
        }
        if !CATEGORIES_TEXT.iter().any(|c| c.category == spec.category) {
            missing.push(spec.category.clone());
        }
        for field in &spec.fields {
            check_field_text(spec, field, i18n, &mut missing);
        }
        if spec.id == "math.calculate"
            && let Some(op_field) = field_spec(spec, "op")
        {
            for op in &op_field.choices {
                if calculate_note(op, i18n).is_empty() {
                    missing.push(format!("{}.op.{op}", spec.id));
                }
            }
        }
    }
    missing
}

fn check_field_text(
    spec: &NodeSpec,
    field: &FieldSpec,
    i18n: Option<&I18n>,
    missing: &mut Vec<String>,
) {
    let field_ok = FIELDS_TEXT
        .iter()
        .find(|f| f.node_type == spec.id && f.field == field.name)
        .is_some_and(|f| f.summary == interface_copy(&field.summary));
    if !field_ok {
        missing.push(format!("{}.{}", spec.id, field.name));
    }
    let any_title = field
        .choices
        .iter()
        .any(|c| !choice_title(&spec.id, &field.name, c, i18n).is_empty());
    if any_title {
        for c in &field.choices {
            if choice_title(&spec.id, &field.name, c, i18n).is_empty() {
                missing.push(format!("{}.{}.{c}", spec.id, field.name));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_node_effects::node_catalogue;

    #[test]
    fn every_node_and_field_in_the_catalogue_has_text() {
        let missing = untranslated_catalogue_text(node_catalogue(), Some(&I18n::bundled()));
        assert_eq!(missing, Vec::<String>::new());
    }

    #[test]
    fn every_catalogue_text_entry_resolves_in_nodes_ftl() {
        let i18n = I18n::bundled();
        for entry in NODES_TEXT {
            assert!(
                lookup_nodes_ftl(&i18n, entry.source_key).is_some(),
                "missing nodes.ftl key for node title {} ({:?})",
                entry.node_type,
                entry.source_key
            );
            assert!(
                lookup_nodes_ftl(&i18n, entry.summary).is_some(),
                "missing nodes.ftl key for node summary {} ({:?})",
                entry.node_type,
                entry.summary
            );
        }
        for entry in FIELDS_TEXT {
            assert!(
                lookup_nodes_ftl(&i18n, entry.summary).is_some(),
                "missing nodes.ftl key for field summary {}.{} ({:?})",
                entry.node_type,
                entry.field,
                entry.summary
            );
        }
        for entry in CATEGORIES_TEXT {
            assert!(
                lookup_nodes_ftl(&i18n, entry.source_key).is_some(),
                "missing nodes.ftl key for category {} ({:?})",
                entry.category,
                entry.source_key
            );
        }
        for entry in CALCULATE_NOTES {
            assert!(
                lookup_nodes_ftl(&i18n, entry.note).is_some(),
                "missing nodes.ftl key for calculate op {} ({:?})",
                entry.op,
                entry.note
            );
        }
    }
}
