nodes-for-each = For each

nodes-repeat = Repeat

nodes-each-unit-count-times-j = Each unit `count` times; j runs from 1 to count.

nodes-frames = Frames

nodes-unit-info = Unit info

nodes-each-unit-of-every-karaoke = Each unit of every karaoke line the graph applies to: the line itself, its syllables, their characters or the furigana. Blank units (no duration or only spaces) can be skipped.

nodes-each-unit-once-per-step = Each unit once per step of time from `start` to `end` (absolute ms); without them, the unit’s own span.

nodes-number = Number

nodes-a-number = A number.

nodes-text = Text

nodes-a-text = A text.

nodes-colour = Colour

nodes-a-colour = A colour.

nodes-point = Point

nodes-a-point-from-its-coordinates = A point from its coordinates.

nodes-choose = Choose

nodes-one-of-a-list-of = One of a list of values by its place (from 1); places past the end wrap around.

nodes-calculate = Calculate

nodes-compare = Compare

nodes-whether-a-stands-in-that = Whether a stands in that relation to b.

nodes-progress = Progress

nodes-how-far-index-is-through = How far index is through count, from 0 at the first to 1 at the last, eased.

nodes-random = Random

nodes-a-seeded-random-number-from = A seeded random number from min to max, in multiples of step from min when step is above 0. The same graph seed, node and scope give the same number on every run and platform.

nodes-retime = Retime

nodes-a-line-s-start-and = A line’s start and end as the templater’s retime(mode, start_offset, end_offset) sets them.

nodes-several-tags = Several tags

nodes-move-after-before-with-its = \move after `before`, with its times when timed; or move pieces through their shadow inside a Build.

nodes-how-loud-the-audio-is = How loud the audio is over the unit, or from Start to End in ms. Level is the loudest sample, from 0 to 1; Low and High are the lowest and highest, from −1 to 1. With no audio they are 0.

nodes-the-units-of-the-current = The units of the current line joined: each one’s tags as an override block, then its text (unwired, the unit’s own).

nodes-one-line-per-unit-the = One line per unit: the source line with these times, Layer, tags and text (or drawing), Effect “fx <graph name>”. Unwired times are the source line’s. Lines come in the templater’s order: Line units first, then by syllable, then by `order`.

nodes-a-graph-inside-a-node = A graph inside a node. Its inputs are its Group input’s ports, its outputs its Group output’s.

nodes-lua-code-run-in-the = Lua code run in the automation helper once per line for all its units, only once the user trusts the document’s Lua. Its inputs are globals and it sets its outputs as globals; it gets no random numbers.

nodes-the-first-step-s-start = The first step’s start; null: the unit’s start.

nodes-the-last-step-s-end = The last step’s end; null: the unit’s end.

nodes-the-values-type = The values’ type.

nodes-added-to-the-graph-s-51f1fea7 = Added to the graph’s seed.

nodes-the-templater-s-retime-mode = The templater’s retime mode.

nodes-when-it-starts-from-the = When it starts, from the line’s start.

nodes-the-unit-s-text-while-6ff94710 = The unit’s text while no text is wired: without tags, with them, or none.

nodes-write-the-line = Write the line.

nodes-its-layer = Its layer.

nodes-the-unit-s-text-while-6fd78121 = The unit’s text while no text or drawing is wired: without tags, with them, or none.

nodes-stagger = Stagger

nodes-clip-gradient = Clip gradient

nodes-each-unit-once-per-strip = Each unit once per strip of its box, side by side across or stacked down: the strip’s \clip rectangle (whole pixels, the edges shared) and its colour along the gradient.

nodes-array = Array

nodes-each-unit-once-per-copy = Each unit once per copy: on a grid centred on it, on a circle around it, or spread evenly along a path drawn from its position. angle is in degrees, as \frz takes it.

nodes-particles = Particles

nodes-each-unit-once-per-particle = Each unit once per particle, spread at random over a rectangle or an ellipse centred on it. The same graph seed, node seed and line give the same particles on every run and platform.

nodes-highlights = Highlights

nodes-each-syllable-or-character-once = Each syllable or character once per highlight, as the templater’s multi gives it: the highlight’s start, end and duration. A furigana or line unit has one, its own.

nodes-inline-fx = Inline-fx

nodes-only-the-units-whose-inline = Only the units whose inline-fx ({"{"}\-name{"}"}, kept until the next one) is `fx`, as the templater’s fx modifier keeps them. Characters have their syllable’s; a line unit has none.

nodes-what-the-karaoke-templater-s = What the karaoke templater’s $variables give for the current unit and its line, rounded as the templater rounds them. Times of a syllable are from its line’s start. line_alignment is the line’s first \an, or its Style’s alignment.

nodes-source-tags = Source tags

nodes-the-unit-s-values-from = The unit’s values from the source line’s override tags, falling back to its Style.

nodes-works-out-a-number-from = Works out a number from its inputs. Op picks how.

nodes-step-times-the-place-index = step times the place: index - 1 from the start, count - index from the end, or the distance from the middle.

nodes-tag = Tag

nodes-one-override-tag-after-before = One override tag after Before. Pick a tag; its value fields follow.

nodes-several-override-tags-after-before = Several override tags after Before, in order. Each row holds a tag and its constant value, and any row can be shown as an input port named after the tag.

nodes-move = Move

nodes-fade = Fade

nodes-fad-after-before = \fad after `before`.

nodes-transform = Transform

nodes-t-over-tags-after-before = \t over `tags` after `before`; t1 and t2 when timed, accel when it is not 1.

nodes-gradient = Gradient

nodes-the-colour-at-progress-0 = The colour at progress (0 to 1) along evenly spaced stops.

nodes-audio-peaks = Audio peaks

nodes-shape = Shape

nodes-a-vector-drawing = A vector drawing.

nodes-join = Join

nodes-build = Build

nodes-gathers-pieces-into-one-line = Gathers pieces into one line, spanning from the earliest piece start to the latest piece end. Unwired piece text uses the Emit’s unit text.

nodes-emit = Emit

nodes-group = Group

nodes-group-input = Group input

nodes-inside-a-group-its-inputs = Inside a group: its inputs, as outputs.

nodes-group-output = Group output

nodes-inside-a-group-its-outputs = Inside a group: its outputs, as inputs.

nodes-lua = Lua

nodes-what-one-unit-is = What one unit is.

nodes-leave-out-units-with-no = Leave out units with no duration or only spaces.

nodes-keep-the-source-line-s = Keep the source line’s first override block and inline tags on each unit; the graph’s tags win on conflicts.

nodes-how-many-times = How many times.

nodes-one-step-in-ms = One step, in ms.

nodes-how-many-strips = How many strips.

nodes-strips-side-by-side-from = Strips side by side from left to right, or stacked from top to bottom.

nodes-the-gradient-s-stops-as = The gradient’s stops, as #RRGGBB, at least one.

nodes-added-to-the-box-on = Added to the box on every side, in pixels.

nodes-where-the-copies-go = Where the copies go.

nodes-grid-copies-in-a-row = Grid: copies in a row.

nodes-grid-rows = Grid: rows.

nodes-grid-from-one-copy-to = Grid: from one copy to the next, as [across, down].

nodes-circle-and-path-how-many = Circle and path: how many copies.

nodes-circle-its-radius = Circle: its radius.

nodes-circle-the-first-copy-s = Circle: the first copy’s angle, in degrees counter-clockwise from the right.

nodes-rotate-and-scale-the-copies = Rotate and scale the copies’ offsets around the unit’s position.

nodes-degrees-counter-clockwise-to-rotate-2453e857 = Degrees counter-clockwise to rotate the offsets and add to angle.

nodes-scale-the-offsets-in-percent = Scale the offsets, in percent.

nodes-how-many-particles = How many particles.

nodes-the-area-they-spread-over = The area they spread over.

nodes-the-area-s-width = The area’s width.

nodes-the-area-s-height = The area’s height.

nodes-one-layout-for-the-whole = One layout for the whole run, per line, per unit (the same across repeats and frames) or per piece.

nodes-the-span-s-start-null = The span’s start; null: the unit’s start.

nodes-the-span-s-end-null = The span’s end; null: the unit’s end.

nodes-the-window-in-ms-the = The window, in ms, the level is averaged over; 0: no smoothing.

nodes-whether-to-read-the-whole = Whether to read the whole span or a moment in it.

nodes-leave-out-highlights-with-no = Leave out highlights with no duration.

nodes-the-inline-fx-name-empty = The inline-fx name; empty: units without one.

nodes-the-number = The number.

nodes-the-text = The text.

nodes-the-colour-as-rrggbb = The colour, as #RRGGBB.

nodes-across = Across.

nodes-down = Down.

nodes-the-values-at-least-one = The values, at least one.

nodes-the-place = The place.

nodes-the-operation = The operation.

nodes-the-first-operand = The first operand.

nodes-the-second-operand = The second operand.

nodes-the-third-operand = The third operand.

nodes-the-fourth-operand = The fourth operand.

nodes-the-fifth-operand = The fifth operand.

nodes-the-first-point = The first point.

nodes-the-second-point = The second point.

nodes-the-easing-quadratic-for-ease = The easing (quadratic), for ease.

nodes-the-relation = The relation.

nodes-the-easing-quadratic = The easing (quadratic).

nodes-the-place-from-1 = The place, from 1.

nodes-how-many-places = How many places.

nodes-the-smallest-value = The smallest value.

nodes-the-largest-value = The largest value.

nodes-0-any-value = 0: any value.

nodes-one-number-for-the-whole = One number for the whole run, per line, per unit (the same across repeats and frames) or per piece.

nodes-added-to-the-start-sylpct = Added to the start (sylpct: a percentage).

nodes-added-to-the-end-sylpct = Added to the end (sylpct: a percentage).

nodes-where-the-first-unit-is = Where the first unit is.

nodes-the-time-between-places = The time between places.

nodes-the-tag-without-its-backslash = The tag, without its backslash.

nodes-its-number = Its number.

nodes-its-point-as-x-y = Its point, as [x, y].

nodes-its-second-point = Its second point.

nodes-its-colour-as-rrggbb = Its colour, as #RRGGBB.

nodes-its-alpha-0-opaque-to = Its alpha, 0 (opaque) to 255.

nodes-its-text = Its text.

nodes-vector-drawing-commands-for-clip = Vector drawing commands for clip or iclip.

nodes-seven-fade-values-a1-a2 = Seven fade values: a1, a2, a3 (0 to 255) and t1, t2, t3, t4 (ms).

nodes-the-tag-rows-each-a = The tag rows, each a tag, its value and an optional input flag.

nodes-where-it-starts-as-x = Where it starts, as [x, y].

nodes-where-it-ends = Where it ends.

nodes-write-t1-and-t2 = Write t1 and t2.

nodes-when-it-ends = When it ends.

nodes-read-from-and-to-as = Read from and to as offsets from the unit’s position, rotated and scaled.

nodes-degrees-counter-clockwise-to-rotate-e203cccf = Degrees counter-clockwise to rotate the offsets.

nodes-move-the-whole-line-with = Move the whole line with \move, or each piece inside a Build through its shadow.

nodes-points-along-the-path-as = Points along the path, as x1, y1, x2, y2…

nodes-lua-expression-giving-x-y = Lua expression giving x, y from t (0 to 1), index, count and u.

nodes-how-steps-share-the-piece = How steps share the piece’s time: by distance or evenly.

nodes-the-fade-in-in-ms = The fade in, in ms.

nodes-the-fade-out-in-ms = The fade out, in ms.

nodes-the-acceleration = The acceleration.

nodes-the-stops-as-rrggbb-at = The stops, as #RRGGBB, at least one.

nodes-how-far-along = How far along.

nodes-the-drawing-commands = The drawing commands.

nodes-the-p-scale = The \p scale.

nodes-what-one-built-line-holds = What one built line holds: every piece from the source line, or one unit’s pieces.

nodes-what-each-piece-means-for = What “Each piece” means for Random and Particles under this Build.

nodes-added-to-the-graph-s-3e1738af = Added to the graph’s seed for nodes under this Build.

nodes-its-place-among-the-emits = Its place among the emits for one unit; ties keep graph order.

nodes-the-inner-nodes-and-wires = The inner nodes and wires.

nodes-the-ports-each-a-name = The ports, each a name and a port type.

nodes-its-inputs-each-a-name = Its inputs, each a name and a port type.

# A line under the Calculate node's operation in the Node panel, on what the operation "add" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-plus-b = A plus B.

# A line under the Calculate node's operation in the Node panel, on what the operation "subtract" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-minus-b = A minus B.

# A line under the Calculate node's operation in the Node panel, on what the operation "multiply" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-times-b = A times B.

# A line under the Calculate node's operation in the Node panel, on what the operation "divide" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-divided-by-b = A divided by B.

# A line under the Calculate node's operation in the Node panel, on what the operation "modulo" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-what-is-left-of-a = What is left of A after taking away whole multiples of B.

# A line under the Calculate node's operation in the Node panel, on what the operation "power" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-to-the-power-of = A to the power of B.

# A line under the Calculate node's operation in the Node panel, on what the operation "minimum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-smaller-of-a-and = The smaller of A and B.

# A line under the Calculate node's operation in the Node panel, on what the operation "maximum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-larger-of-a-and = The larger of A and B.

# A line under the Calculate node's operation in the Node panel, on what the operation "floor" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-down-to-a = Rounds A down to a whole number.

# A line under the Calculate node's operation in the Node panel, on what the operation "ceil" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-up-to-a = Rounds A up to a whole number.

# A line under the Calculate node's operation in the Node panel, on what the operation "round" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-to-the-nearest = Rounds A to the nearest whole number; halves go up.

# A line under the Calculate node's operation in the Node panel, on what the operation "absolute" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-without-its-sign = A without its sign.

# A line under the Calculate node's operation in the Node panel, on what the operation "negate" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-with-its-sign-flipped = A with its sign flipped.

# A line under the Calculate node's operation in the Node panel, on what the operation "sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-sine-of-a-degrees = The sine of A degrees, rounded to millionths.

# A line under the Calculate node's operation in the Node panel, on what the operation "cosine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-cosine-of-a-degrees = The cosine of A degrees, rounded to millionths.

# A line under the Calculate node's operation in the Node panel, on what the operation "clamp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-value-between-low-and = Keeps Value between Low and High.

# A line under the Calculate node's operation in the Node panel, on what the operation "lerp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-point-t-of-the = The point T of the way from A to B: 0 gives A, 1 gives B.

# A line under the Calculate node's operation in the Node panel, on what the operation "map_range" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-moves-value-from-one-range = Moves Value from one range to the same place in another.

# A line under the Calculate node's operation in the Node panel, on what the operation "snap" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-value-to-the-nearest = Rounds Value to the nearest multiple of Step.

# A line under the Calculate node's operation in the Node panel, on what the operation "sign" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-1-when-a-is-above = 1 when A is above 0, -1 when it is below, 0 when it is 0.

# A line under the Calculate node's operation in the Node panel, on what the operation "fraction" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-part-of-a-after = The part of A after the decimal point.

# A line under the Calculate node's operation in the Node panel, on what the operation "square_root" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-square-root-of-a = The square root of A. A below 0 gives 0 and a problem.

# A line under the Calculate node's operation in the Node panel, on what the operation "log" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-natural-log-of-a = The natural log of A, rounded to millionths. A of 0 or less gives 0 and a problem.

# A line under the Calculate node's operation in the Node panel, on what the operation "exp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-raises-e-to-the-power = Raises e to the power of A, rounded to millionths.

# A line under the Calculate node's operation in the Node panel, on what the operation "tangent" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-tangent-of-a-degrees = The tangent of A degrees, rounded to millionths.

# A line under the Calculate node's operation in the Node panel, on what the operation "atan2" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-angle-of-the-point = The angle of the point (X, Y) in degrees, counter-clockwise from the right, rounded to millionths.

# A line under the Calculate node's operation in the Node panel, on what the operation "distance" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-how-far-it-is-from = How far it is from From to To.

# A line under the Calculate node's operation in the Node panel, on what the operation "angle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-direction-from-from-to = The direction from From to To in degrees, as \frz turns: up and right is 45.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-smoothly-from-low-to = Rises smoothly from Low to High and back as Phase goes from 0 to 1, then repeats.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_triangle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-e663593c = Rises straight from Low to High and back as Phase goes from 0 to 1, then repeats.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_square" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-low-for-the-first-half = Low for the first half as Phase goes from 0 to 1, High for the second, then repeats.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_saw" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-71f1ecad = Rises straight from Low to High as Phase goes from 0 to 1, then jumps back to Low.

# A line under the Calculate node's operation in the Node panel, on what the operation "ease" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-t-between-0-and = Keeps T between 0 and 1, then eases it by the curve.

# A Random node's scope choice in the Node panel: one value for the whole graph run
# ----------
# A Particles node's scope choice in the Node panel: one layout for the whole graph run
# ----------
# A Build node's scope choice in the Node panel: one value for the whole graph run
nodes-the-graph-s-seed = The graph’s seed

# A Random node's scope choice in the Node panel: one value per subtitle line
# ----------
# A Particles node's scope choice in the Node panel: one layout per subtitle line
# ----------
# A Build node's scope choice in the Node panel: one value per built line
nodes-each-line = Each line

# A Random node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
# ----------
# A Particles node's scope choice in the Node panel: one layout per unit (syllable, character or furigana)
# ----------
# A Build node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
nodes-each-unit = Each unit

# A Random node's scope choice in the Node panel: one value per generated piece
# ----------
# A Particles node's scope choice in the Node panel: one layout per generated piece
# ----------
# A Build node's scope choice in the Node panel: one value per generated piece
nodes-each-piece = Each piece

# An Audio peaks anchor choice in the Node panel: read across the whole span
nodes-span = Span

# An Audio peaks anchor choice in the Node panel: read around the span's start
nodes-start = Start

# An Audio peaks anchor choice in the Node panel: read around the span's midpoint
nodes-middle = Middle

# An Audio peaks anchor choice in the Node panel: read around the span's end
nodes-end = End

nodes-the-code = The code.

nodes-its-outputs = Its outputs.

nodes-units = Units

nodes-values = Values

nodes-math = Math

nodes-time = Time

nodes-tags = Tags

nodes-colours = Colours

nodes-audio = Audio

nodes-drawings = Drawings

nodes-output = Output

nodes-groups = Groups

nodes-text-to-drawing = Text to drawing

nodes-the-text-unwired-the-unit = The text (unwired, the unit’s own) drawn in its line’s Style font, at \p1 from the text’s top left, as Yutils’ text_to_shape draws it. width and height are the text’s.

nodes-combine-drawings = Combine drawings

nodes-a-and-b-combined-each = a and b combined, each filled as libass fills it: unite, subtract (b taken away from a), intersect, or exclude (what only one of them covers). Each one’s \p scale is kept; the result is at \p1.

nodes-how-to-combine-them = How to combine them.

nodes-group-arithmetic = Arithmetic
nodes-group-rounding = Rounding
nodes-group-comparison = Comparison
nodes-group-waves-trig = Waves & trigonometry
nodes-group-curves-mapping = Curves & mapping
nodes-group-points = Points
nodes-group-retime-line = Line
nodes-group-retime-syl = Syllable
nodes-group-retime-absolute = Absolute
nodes-group-tag-position = Position & layout
nodes-group-tag-colour = Colour & alpha
nodes-group-tag-border = Border & shadow
nodes-group-tag-font = Font & scale
nodes-group-tag-transform = Transform & clip
nodes-group-tag-karaoke = Karaoke

nodes-choice-precision-auto = Auto (per tag)
nodes-choice-precision-0 = Whole numbers (0)
nodes-choice-precision-1 = 1 decimal
nodes-choice-precision-2 = 2 decimals
nodes-choice-precision-3 = 3 decimals
nodes-choice-precision-4 = 4 decimals
nodes-choice-precision-5 = 5 decimals
nodes-choice-precision-6 = 6 decimals

nodes-choice-unit-syl = Syllable
nodes-choice-unit-line = Line
nodes-choice-unit-char = Character
nodes-choice-unit-furi = Furigana
nodes-choice-direction-across = Across (left to right)
nodes-choice-direction-down = Down (top to bottom)
nodes-choice-shape-grid = Grid
nodes-choice-shape-circle = Circle
nodes-choice-shape-path = Path
nodes-choice-area-rectangle = Rectangle
nodes-choice-area-ellipse = Ellipse
nodes-choice-noise-gradient = Gradient noise
nodes-choice-noise-value = Value noise
nodes-choice-space-screen = Screen
nodes-choice-space-unit = Unit
nodes-choice-pattern-stripes = Stripes
nodes-choice-pattern-checkers = Checkers
nodes-choice-pattern-rings = Rings
nodes-choice-pattern-linear = Linear gradient
nodes-choice-pattern-radial = Radial gradient
nodes-choice-region-line = Line box
nodes-choice-region-unit = Unit box
nodes-choice-region-frame = Whole frame
nodes-choice-trace-smooth = Smooth
nodes-choice-trace-blocky = Blocky
nodes-choice-layers-stacked = Stacked
nodes-choice-layers-banded = Banded
nodes-choice-cells-distance = Distance to the nearest point
nodes-choice-cells-edge = Edges between cells
nodes-choice-cells-cell = One value per cell
nodes-choice-mix-mix = Mix
nodes-choice-mix-add = Add
nodes-choice-mix-multiply = Multiply
nodes-choice-mix-minimum = Minimum
nodes-choice-mix-maximum = Maximum
nodes-choice-image-luma = Luminance
nodes-choice-image-alpha = Alpha
nodes-choice-image-red = Red
nodes-choice-image-green = Green
nodes-choice-image-blue = Blue
nodes-choice-image-once = Once
nodes-choice-image-tile = Tile
nodes-choice-type-number = Number
nodes-choice-type-text = Text
nodes-choice-type-colour = Colour
nodes-choice-type-alpha = Alpha
nodes-choice-type-time = Time
nodes-choice-ease-linear = Linear
nodes-choice-ease-in = Ease in
nodes-choice-ease-out = Ease out
nodes-choice-ease-in-out = Ease in and out
nodes-choice-cmp-less = Less than (<)
nodes-choice-cmp-less-or-equal = Less than or equal (≤)
nodes-choice-cmp-equal = Equal (=)
nodes-choice-cmp-not-equal = Not equal (≠)
nodes-choice-cmp-greater-or-equal = Greater than or equal (≥)
nodes-choice-cmp-greater = Greater than (>)
nodes-choice-calc-add = Add (+)
nodes-choice-calc-subtract = Subtract (−)
nodes-choice-calc-multiply = Multiply (×)
nodes-choice-calc-divide = Divide (÷)
nodes-choice-calc-modulo = Modulo
nodes-choice-calc-power = Power
nodes-choice-calc-square-root = Square root
nodes-choice-calc-log = Natural logarithm
nodes-choice-calc-exp = Exponential
nodes-choice-calc-absolute = Absolute value
nodes-choice-calc-negate = Negate
nodes-choice-calc-sign = Sign
nodes-choice-calc-floor = Floor
nodes-choice-calc-ceil = Ceiling
nodes-choice-calc-round = Round
nodes-choice-calc-fraction = Fractional part
nodes-choice-calc-snap = Snap to step
nodes-choice-calc-minimum = Minimum
nodes-choice-calc-maximum = Maximum
nodes-choice-calc-clamp = Clamp
nodes-choice-calc-sine = Sine
nodes-choice-calc-cosine = Cosine
nodes-choice-calc-tangent = Tangent
nodes-choice-calc-atan2 = Angle (atan2)
nodes-choice-calc-wave-sine = Sine wave
nodes-choice-calc-wave-triangle = Triangle wave
nodes-choice-calc-wave-square = Square wave
nodes-choice-calc-wave-saw = Sawtooth wave
nodes-choice-calc-lerp = Linear interpolate
nodes-choice-calc-map-range = Map range
nodes-choice-calc-ease = Ease
nodes-choice-calc-distance = Distance between points
nodes-choice-calc-angle = Angle between points
nodes-choice-retime-line = Whole line
nodes-choice-retime-preline = Before line
nodes-choice-retime-postline = After line
nodes-choice-retime-syl = Syllable
nodes-choice-retime-presyl = Before syllable
nodes-choice-retime-postsyl = After syllable
nodes-choice-retime-start2syl = Line start to syllable
nodes-choice-retime-syl2end = Syllable to line end
nodes-choice-retime-sylpct = Syllable percentage
nodes-choice-retime-set = Set start and end
nodes-choice-stagger-centre = Centre
nodes-choice-move-line = Line (\move)
nodes-choice-move-pieces = Pieces (shadow path)
nodes-choice-timing-by-length = By distance
nodes-choice-timing-even = Even steps
nodes-choice-combine-unite = Unite
nodes-choice-combine-subtract = Subtract
nodes-choice-combine-intersect = Intersect
nodes-choice-combine-exclude = Exclude
nodes-choice-unit-text-stripped = Plain text
nodes-choice-unit-text-raw = Original text with tags
nodes-choice-unit-text-none = No text
nodes-choice-tag-an = Alignment (\an)
nodes-choice-tag-a = Legacy alignment (\a)
nodes-choice-tag-pos = Position (\pos)
nodes-choice-tag-org = Origin (\org)
nodes-choice-tag-q = Wrap style (\q)
nodes-choice-tag-pbo = Drawing baseline offset (\pbo)
nodes-choice-tag-c = Primary colour (\c)
nodes-choice-tag-1c = Primary colour (\1c)
nodes-choice-tag-2c = Secondary colour (\2c)
nodes-choice-tag-3c = Outline colour (\3c)
nodes-choice-tag-4c = Shadow colour (\4c)
nodes-choice-tag-alpha = Overall alpha (\alpha)
nodes-choice-tag-1a = Primary alpha (\1a)
nodes-choice-tag-2a = Secondary alpha (\2a)
nodes-choice-tag-3a = Outline alpha (\3a)
nodes-choice-tag-4a = Shadow alpha (\4a)
nodes-choice-tag-fade = Complex fade (\fade)
nodes-choice-tag-bord = Border (\bord)
nodes-choice-tag-xbord = Horizontal border (\xbord)
nodes-choice-tag-ybord = Vertical border (\ybord)
nodes-choice-tag-shad = Shadow depth (\shad)
nodes-choice-tag-xshad = Horizontal shadow (\xshad)
nodes-choice-tag-yshad = Vertical shadow (\yshad)
nodes-choice-tag-be = Blur edges (\be)
nodes-choice-tag-blur = Gaussian blur (\blur)
nodes-choice-tag-fn = Font name (\fn)
nodes-choice-tag-fs = Font size (\fs)
nodes-choice-tag-fscx = Horizontal scale (\fscx)
nodes-choice-tag-fscy = Vertical scale (\fscy)
nodes-choice-tag-fsp = Letter spacing (\fsp)
nodes-choice-tag-b = Bold (\b)
nodes-choice-tag-i = Italic (\i)
nodes-choice-tag-u = Underline (\u)
nodes-choice-tag-s = Strikeout (\s)
nodes-choice-tag-fe = Font encoding (\fe)
nodes-choice-tag-r = Reset style (\r)
nodes-choice-tag-fr = Rotation (\fr)
nodes-choice-tag-frx = X rotation (\frx)
nodes-choice-tag-fry = Y rotation (\fry)
nodes-choice-tag-frz = Z rotation (\frz)
nodes-choice-tag-fax = X shear (\fax)
nodes-choice-tag-fay = Y shear (\fay)
nodes-choice-tag-clip = Clip (\clip)
nodes-choice-tag-iclip = Inverse clip (\iclip)
nodes-choice-tag-p = Drawing scale (\p)
nodes-choice-tag-raw = Raw tags
nodes-choice-tag-k = Karaoke (\k)
nodes-choice-tag-kf = Karaoke fill (\kf)
nodes-choice-tag-ko = Karaoke outline (\ko)
nodes-choice-tag-K = Karaoke fill (\K)
nodes-choice-tag-kt = Karaoke time (\kt)
nodes-choice-search-placeholder = Search choices…
nodes-choice-no-matches = No matching choices
nodes-field-a = A
nodes-field-accel = Acceleration
nodes-field-alpha = Alpha
nodes-field-amount = Amount
nodes-field-anchor = Anchor
nodes-field-angle = Angle
nodes-field-area = Area
nodes-field-b = B
nodes-field-c = C
nodes-field-cell = Cell
nodes-field-code = Code
nodes-field-colour = Colour
nodes-field-colours = Colours
nodes-field-columns = Columns
nodes-field-count = Count
nodes-field-d = D
nodes-field-detail = Detail
nodes-field-direction = Direction
nodes-field-drawing = Drawing
nodes-field-e = E
nodes-field-ease = Ease
nodes-field-end = End
nodes-field-end-offset = End offset
nodes-field-fade = Fade
nodes-field-fade-in = Fade in
nodes-field-fade-out = Fade out
nodes-field-from = From
nodes-field-fx = Effect
nodes-field-height = Height
nodes-field-high = High
nodes-field-index = Index
nodes-field-invert = Invert
nodes-field-jitter = Jitter
nodes-field-keep-tags = Keep tags
nodes-field-kind = Kind
nodes-field-layer = Layer
nodes-field-layers = Layers
nodes-field-levels = Levels
nodes-field-low = Low
nodes-field-max = Max
nodes-field-min = Min
nodes-field-mode = Mode
nodes-field-octaves = Octaves
nodes-field-offset = Offset
nodes-field-op = Op
nodes-field-order = Order
nodes-field-channel = Channel
nodes-field-file = File
nodes-field-repeat = Repeat
nodes-field-output = Output
nodes-field-p = Drawing scale
nodes-field-padding = Padding
nodes-field-path = Path
nodes-field-path-expression = Path expression
nodes-field-per = Per
nodes-field-period = Period
nodes-field-point = Point
nodes-field-point2 = Second point
nodes-field-precision = Precision
nodes-field-progress = Progress
nodes-field-q = Wrap style
nodes-field-radius = Radius
nodes-field-ratio = Ratio
nodes-field-region = Region
nodes-field-relative = Relative
nodes-field-rotation = Rotation
nodes-field-roughness = Roughness
nodes-field-rows = Rows
nodes-field-scale = Scale
nodes-field-scope = Scope
nodes-field-seed = Seed
nodes-field-shape = Shape
nodes-field-size = Size
nodes-field-skip-blank = Skip blank
nodes-field-smoothing = Smoothing
nodes-field-space = Space
nodes-field-spacing = Spacing
nodes-field-start = Start
nodes-field-start-angle = Start angle
nodes-field-start-offset = Start offset
nodes-field-step = Step
nodes-field-strips = Strips
nodes-field-t1 = Start time
nodes-field-t2 = End time
nodes-field-tag = Tag
nodes-field-tags = Tags
nodes-field-text = Text
nodes-field-threshold = Threshold
nodes-field-time = Time
nodes-field-timed = Timed
nodes-field-timing = Timing
nodes-field-to = To
nodes-field-tolerance = Tolerance
nodes-field-type = Type
nodes-field-unit = Unit
nodes-field-unit-text = Unit text
nodes-field-value = Value
nodes-field-values = Values
nodes-field-when = When
nodes-field-width = Width
nodes-field-x = X
nodes-field-y = Y

nodes-decimal-places-for-generated-tag = Decimal places for generated tag numbers (auto uses per-tag defaults).

nodes-texture-levels = Texture levels
nodes-each-unit-once-per-level = Each unit once per level of a texture, traced over a region into drawings: level k covers where the texture is at or above its threshold (stacked) or only up to the next one (banded). A level with no area gives no unit. Drawings are in script pixels, for \an7\pos(0,0).
nodes-how-many-levels = How many levels.
nodes-the-levels-colours-as-a = The levels’ colours as a gradient, as #RRGGBB, at least one.
nodes-what-area-is-traced-the = What area is traced: the unit’s line’s box, the unit’s own box (both grown by padding) or the whole script resolution.
nodes-added-to-a-line-or = Added to a line or unit box on every side, in pixels.
nodes-the-sampling-grid-s-step = The sampling grid’s step, in pixels.
nodes-how-far-a-simplified-outline = How far a simplified outline may stray, in pixels.
nodes-traced-outlines-or-one-rectangle = Traced outlines, or one rectangle per run of same-level cells.
nodes-each-level-on-top-of = Each level on top of the one below, or each pixel in one level only.
nodes-the-drawings-p-scale = The drawings’ \p scale.
nodes-trace = Trace
nodes-where-a-texture-is-at = Where a texture is at or above the threshold, traced over a region into one drawing as Texture levels traces a level: for Combine drawings, Array’s path or a \clip tag. Drawings are in script pixels.
nodes-the-value-from-which-the = The value from which the texture is inside.
nodes-noise = Noise
nodes-seeded-noise-from-0-to = Seeded noise from 0 to 1: improved gradient noise or value noise, summed over octaves. A Time into time moves it along its third axis. The same graph seed, node and scope give the same texture on every run and platform.
nodes-where-the-noise-is-along = Where the noise is along its third axis, in ms.
nodes-moves-the-pattern-by-this = Moves the pattern by this many pixels before sampling.
nodes-improved-gradient-noise-or-value = Improved gradient noise, or value noise.
nodes-pixels-per-feature = Pixels per feature.
nodes-octaves-summed-1-plain-noise = Octaves summed; 1: plain noise.
nodes-each-octave-s-strength-against = Each octave’s strength against the last.
nodes-each-octave-s-frequency-against = Each octave’s frequency against the last.
nodes-the-ms-one-unit-of = The ms one unit of time moves the noise through.
nodes-one-pattern-for-the-whole = One pattern for the whole run, per line, per unit or per piece.
nodes-sample-at-script-pixels-so = Sample at script pixels, so the pattern stays put, or from the unit’s top left, so it travels with the unit.
nodes-pattern = Pattern
nodes-an-exact-pattern-from-0 = An exact pattern from 0 to 1: stripes, checkers or rings, or a linear or radial gradient from `from` (0) to `to` (1).
nodes-the-pattern = The pattern.
nodes-pixels-per-repeat = Pixels per repeat.
nodes-degrees-counter-clockwise = Degrees counter-clockwise.
nodes-the-share-of-each-repeat = The share of each repeat that is 1, for stripes, checkers and rings.
nodes-where-a-linear-or-radial-fc616378 = Where a linear or radial gradient is 0, and the rings’ centre.
nodes-where-a-linear-or-radial-9360ed86 = Where a linear or radial gradient is 1.
nodes-sample = Sample
nodes-a-texture-s-value-at = A texture’s value at a point, from 0 to 1.
nodes-where-to-read-the-texture = Where to read the texture, in script pixels.
nodes-cells = Cells
nodes-seeded-cell-noise-from-0 = Seeded cell noise from 0 to 1: one jittered point per cell, giving the distance to the nearest point, the edges between cells (the second-nearest distance minus the nearest) or one flat value per cell.
nodes-pixels-per-cell = Pixels per cell.
nodes-how-far-each-point-may = How far each point may stray from its cell’s centre; 0: a regular grid.
nodes-the-distance-to-the-nearest = The distance to the nearest point, the edges between cells, or one value per cell.
nodes-mix = Mix
nodes-two-textures-combined-point-by = Two textures combined point by point, clamped to 0 to 1: mixed by amount, added, multiplied, or the smaller or larger of the two.
nodes-how-much-of-b-0 = How much of b: 0 gives a, 1 gives b.
nodes-adjust = Adjust
nodes-a-texture-s-values-with = A texture’s values with low mapped to 0 and high to 1, clamped, and inverted if asked.
nodes-the-value-that-becomes-0 = The value that becomes 0.
nodes-the-value-that-becomes-1 = The value that becomes 1.
nodes-turn-0-into-1-and = Turn 0 into 1 and 1 into 0.
nodes-image = Image
nodes-an-image-file-beside-the = An image file beside the script, sampled from 0 to 1 for tracing into vector drawings. Cannot export to template lines.
nodes-relative-path-to-an-image = Relative path to an image file beside the script.
nodes-image-size-as-a-percentage = Image size as a percentage of its pixels.
nodes-which-channel-of-the-image = Which channel of the image to sample.
nodes-place-the-image-once-or = Place the image once or tile it in both directions.
nodes-textures = Textures
