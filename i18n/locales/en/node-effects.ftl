node-effects-opens-node-effects-with-the = Opens node effects with the selected lines as the sources of a typesetting graph

node-effects-edits-this-file-s-node = Edits this file’s node effects on a canvas, with a preview on the video

node-effects-bypassed-passes-nothing-through = “{ $arg1 }” bypassed: passes nothing through

node-effects-bypassed-passes-through = “{ $arg1 }” bypassed: passes { $arg2 } through

node-effects-node-effects = Node effects

node-effects-minimap = Minimap

node-effects-graph-8163805a = Graph

node-effects-graph-6df83d14 = Graph: { $arg1 }

node-effects-node = Node

node-effects-source-lines = Source lines

node-effects-undo = Undo

node-effects-select-the-lines-a-typesetting = Select the lines a typesetting graph should run on.

# A node on the canvas for a screen reader: "Choose, palette: 1 of 1 inputs wired"
node-effects-of-inputs-wired = { $arg1 }, { $arg2 }: { $arg3 } of { $arg4 } inputs wired

node-effects-that-node-doesn-t-fit = That node doesn’t fit into this wire.

node-effects-add-node-cfb3ebda = Add node

# The graph's size in the Graph header: "12 nodes · 13 wires"
node-effects-1-node = 1 node

# The node menu's heading when it acts on several nodes: "3 nodes"
node-effects-nodes-c6df613e =
    { $count ->
        [one] { $count } node
       *[other] { $count } nodes
    }

node-effects-1-wire = 1 wire

node-effects-wires =
    { $count ->
        [one] { $count } wire
       *[other] { $count } wires
    }

node-effects-fit-the-graph-in-view = Fit the graph in view

# The canvas zoom: "100 %"
node-effects-text-b4cc66b3 = { $arg1 } %

# The title a new frame on the node graph gets
node-effects-frame = Frame

node-effects-bypassed = Bypassed

node-effects-zoom-out = Zoom out

node-effects-reset-to-100 = Reset to 100 %

node-effects-zoom-in = Zoom in

# Details of the Lua trust bar: the id of the graph's Lua node, e.g. "In this graph, Lua code runs in the node “sweep”."
node-effects-in-this-graph-lua-code-8ac53922 = In this graph, Lua code runs in the node “{ $arg1 }”.

# Details of the Lua trust bar: the ids of the graph's Lua nodes, joined by ”, “ as in "the nodes “sweep”, “glow”."
node-effects-in-this-graph-lua-code-c723fa3c = In this graph, Lua code runs in the nodes “{ $arg1 }”.

node-effects-applying-node-effect = Applying node effect…

# While Apply runs: %1 the Lines done so far, %n all the Lines it runs on
node-effects-applying-node-effect-of-line =
    { $count ->
        [one] Applying node effect · { $arg1 } of { $count } line
       *[other] Applying node effect · { $arg1 } of { $count } lines
    }

# While Apply runs: %1 the karaoke Lines done so far, %n all the karaoke Lines it runs on
node-effects-applying-node-effect-of-karaoke =
    { $count ->
        [one] Applying node effect · { $arg1 } of { $count } karaoke line
       *[other] Applying node effect · { $arg1 } of { $count } karaoke lines
    }

node-effects-stop = Stop

node-effects-has-a-problem = Has a problem

node-effects-node-name = Node name

node-effects-not-trusted = Not trusted

node-effects-1-more-output = 1 more output

node-effects-more-outputs =
    { $count ->
        [one] { $count } more output
       *[other] { $count } more outputs
    }

node-effects-fewer-outputs = Fewer outputs

node-effects-insert-a-node-here-d7b7673c = Insert a node here

node-effects-this-file-has-no-node = This file has no node effects yet

node-effects-this-graph-can-t-be = This graph can’t be read

node-effects-a-graph-turns-karaoke-lines = A graph turns karaoke lines into new lines. It is saved in the file as a Comment line, and the lines it writes are marked fx with its name.

node-effects-a-graph-in-a-hss = A graph turns karaoke lines into new lines. It is saved in the file as a block of its own. The karaoke lines stay as they are, and the new lines follow when you change them.

node-effects-new-graph = New graph

node-effects-from-a-preset = From a preset

node-effects-from-the-library = From the library

node-effects-number = Number

node-effects-text-a933a209 = Text

node-effects-colour = Colour

node-effects-alpha-47ae0306 = Alpha

node-effects-time-64d916b3 = Time

node-effects-point = Point

node-effects-tags = Tags

node-effects-drawing = Drawing

node-effects-yes-or-no = Yes or no

node-effects-units = Units

node-effects-texture = Texture

# Under the levels field of Texture levels: how many levels it makes and how large each generated Line's drawing is
node-effects-texture-size =
    { $count ->
        [one] { $count } level · { $kilobytes } KB per line
       *[other] { $count } levels · { $kilobytes } KB per line
    }

# Over the Add node list after a wire is dropped in empty space: "Nodes with a Tags input, for fade › tags"
node-effects-nodes-with-a-input-for = Nodes with a { $arg1 } input, for { $arg2 } › { $arg3 }

node-effects-recently-added = Recently added

node-effects-all = All

node-effects-maths = Maths

node-effects-snippets-3f1ec35a = Snippets

node-effects-plugins = Plugins

node-effects-this-project = This project

node-effects-yours = Yours

node-effects-snippets-cae914be = Snippets · { $arg1 }

# Over the Add node list when inserting into a wire: "Nodes that fit sweep › colour → pop › colour"
node-effects-nodes-that-fit = Nodes that fit { $arg1 } › { $arg2 } → { $arg3 } › { $arg4 }

# After a snippet's name in the Add node list, under a heading that already names its library
node-effects-snippet-108a97f0 = snippet

# After a snippet's name in the Add node list: "Yours · snippet"
node-effects-snippet-7f2dbff2 = { $arg1 } · snippet

# After a plugin node's name in the Add node list: "Tags · plugin Sparkle"
node-effects-plugin = { $arg1 } · plugin { $arg2 }

# After a node found only by its description in the Add node list: "Units · in its description"
node-effects-in-its-description = { $arg1 } · in its description

node-effects-search-nodes-that-fit = Search nodes that fit

node-effects-search-nodes-snippets-and-plugins = Search nodes, snippets and plugins

node-effects-wired-from = Wired from { $arg1 } › { $arg2 }

node-effects-inserts-between-and = Inserts between { $arg1 } › { $arg2 } and { $arg3 } › { $arg4 }

node-effects-result-s-tab-next-category =
    { $count ->
        [one] { $count } result · Tab: next category
       *[other] { $count } results · Tab: next category
    }

node-effects-adds-at-the-pointer = Adds at the pointer

node-effects-adds-at-the-centre = Adds at the centre

node-effects-nodes-2843924b = Nodes

node-effects-no-node-matches = No node matches.

node-effects-no-node-fits-this-wire = No node fits this wire.

node-effects-move = move

node-effects-add = add

node-effects-add-and-keep-open = add and keep open

node-effects-close-1793b949 = close

# A time a node effect took: %1 milliseconds
# ----------
# The preview's Lines and the run's time: "6 lines · 3.8 ms"
node-effects-ms-128e54c8 = { $arg1 } ms

node-effects-not-wired = Not wired

node-effects-disconnect = Disconnect

node-effects-choose-a-colour = Choose a colour

node-effects-select-a-node-to-see = Select a node to see its fields.

node-effects-nodes-927e4992 =
    { $count ->
        [one] { $count } { $arg1 } node
       *[other] { $count } { $arg1 } nodes
    }

node-effects-is-not-a-node-this = “{ $arg1 }” is not a node this HikariSub knows. It may come from a newer version. Update HikariSub, or delete the node; its fields and wires are kept until then.

node-effects-drag-a-value-to-change = Drag a value to change it · Shift for fine steps

node-effects-wired = Wired

# The Node panel's heading for the values from the last preview run on a line
node-effects-on-line = On line { $arg1 }

node-effects-from-the-last-run-a = from the last run · { $arg1 } a line

# An output's wires in the Node panel: "→ fade › tags, emit › tags"
node-effects-text-8288c105 = → { $arg1 }

node-effects-selection = Selection

# A node's port in a heading: "pop › scale"
node-effects-text-0a130562 = { $arg1 } › { $arg2 }

node-effects-copy-a99274c1 = Copy

node-effects-cut = Cut

node-effects-disconnect-all = Disconnect all

node-effects-bypass = Bypass

node-effects-collapse = Collapse

node-effects-group = Group

node-effects-put-in-a-frame = Put in a frame

# Opens the user guide at the node's page: About “Transform”
node-effects-about = About “{ $arg1 }”

node-effects-delete = Delete

node-effects-add-node-3cc62b1b = Add node…

node-effects-paste = Paste

node-effects-select-all = Select all

node-effects-add-a-frame = Add a frame

node-effects-fit-the-graph = Fit the graph

node-effects-zoom-to-100 = Zoom to 100 %

# A wire's menu heading: "sweep › colour → pop › colour"
node-effects-text-6294ebef = { $arg1 } → { $arg2 }

node-effects-insert-a-node-here-7c43d2c9 = Insert a node here…

node-effects-add-a-reroute-point = Add a reroute point

# A port's menu heading: "pop › scale · Number"
node-effects-text-185ea33c = { $arg1 } · { $arg2 }

node-effects-connect-to = Connect to…

node-effects-connect-from = Connect from…

# Sets an input's field back to its default: "Reset to 100"
node-effects-reset-to = Reset to { $arg1 }

# A check row in an input's menu: edit the input's value on the node's card
node-effects-show-on-the-node = Show on the node

node-effects-search-inputs = Search inputs

node-effects-search-outputs = Search outputs

node-effects-no-input-can-take-this = No input can take this output.

node-effects-no-output-can-feed-this = No output can feed this input.

# Removes the frame but keeps the nodes in it
node-effects-delete-the-frame = Delete the frame

node-effects-values-from-the-last-run = Values from the last run show for one node at a time.

node-effects-problems-266ce18e = Problems

node-effects-name = Name

node-effects-fields = Fields

node-effects-mixed = Mixed

# Read out by screen readers for a Node panel field whose value isn't the node's default
node-effects-changed-from-the-default = Changed from the default

node-effects-reset-to-the-default = Reset to the default

# Under a Random node's seed: its numbers also depend on the graph's seed
node-effects-graph-seed = + graph seed { $arg1 }

# Selects and centres the node a wired input comes from
node-effects-go-to = Go to “{ $arg1 }”

node-effects-default = Default

# The axis after a point's coordinate in the Node panel
node-effects-x = x

node-effects-y = y

node-effects-pick-on-the-video = Pick on the video

node-effects-alpha-103424a1 = Alpha { $arg1 }

node-effects-time-a3f45c76 = Time { $arg1 }

node-effects-lua-code = Lua code

node-effects-value-77936790 = Value { $arg1 }

node-effects-remove-value = Remove value { $arg1 }

node-effects-add-value = Add value

# A field's range in the Node panel, and the refusal of a smaller value: "At least 1"
node-effects-at-least = At least { $arg1 }

# A field's range in the Node panel, and the refusal of a larger value: "At most 400"
node-effects-at-most = At most { $arg1 }

# A refused value in the Node panel: "Between 10 and 400"
node-effects-between-and = Between { $arg1 } and { $arg2 }

# A unit after a number in the Node panel: pixels
node-effects-px = px

# A unit after a karaoke time in the Node panel: centiseconds
node-effects-cs = cs

# The unit after a time in the Node panel: milliseconds
node-effects-ms-22ac97cf = ms

# Placeholder in Move's optional Lua path expression field
node-effects-lua-e-g-u-x = Lua, e.g. u.x + t * 80, u.y

node-effects-enter-a-number = Enter a number

node-effects-enter-a-whole-number = Enter a whole number

node-effects-enter-alpha-values-0-255 = Enter alpha values 0–255 and times in ms

node-effects-enter-x-and-y-as = Enter X and Y as numbers

node-effects-enter-a-colour-as-rrggbb = Enter a colour as #RRGGBB

# A refused path list in the Node panel's Move node
node-effects-enter-at-least-two-points = Enter at least two points as x1, y1, x2, y2…

# Approximate smoothing window in video frames beside Audio peaks' Smoothing field: "≈ 2 frames"
node-effects-frame-s =
    { $count ->
        [one] ≈ { $count } frame
       *[other] ≈ { $count } frames
    }

node-effects-enter-a-name = Enter a name

node-effects-use-only-letters-digits-and = Use only letters, digits, _ and -

# A refused node name: “fade” is the name another node has
node-effects-another-node-is-called = Another node is called “{ $arg1 }”.

node-effects-new-seed = New seed

node-effects-x-position = X position

node-effects-y-position = Y position

node-effects-outputs = Outputs

node-effects-not-run-the-graph-has = Not run: the graph has problems.

node-effects-not-run-the-file-s = Not run: the file’s Lua is not trusted.

node-effects-no-values-this-node-didn = No values: this node didn’t run on the line.

# A node's timing beside "On line 46": "from the last run · 0.3 ms a line"; an Emit says how many lines it wrote
node-effects-wrote-lines-in-on-the =
    { $count ->
        [one] Wrote { $count } line in { $arg1 } on the last run
       *[other] Wrote { $count } lines in { $arg1 } on the last run
    }

node-effects-1-line = 1 line

node-effects-lines =
    { $count ->
        [one] { $count } line
       *[other] { $count } lines
    }

node-effects-preview-on-the-video = Preview on the video

node-effects-loop-the-line = Loop the line

node-effects-preview = Preview

node-effects-preview-on-line = Preview on line { $arg1 }

# Writes the PlayRes the preview uses into a file that has none; %1×%2 is the size
node-effects-set-to = Set to { $arg1 }×{ $arg2 }

node-effects-kept-from-the-last-run = Kept from the last run that worked

node-effects-no-lines-to-preview-on = No lines to preview on. Select lines in the grid, then choose Subtitles › Typesetting graph….

node-effects-no-karaoke-line-of-this = No karaoke line of this graph’s style to preview on.

node-effects-nothing-runs-until-you-trust = Nothing runs until you trust the file’s Lua: choose Preview in the notice above.

node-effects-no-preview-the-graph-has = No preview: the graph has problems.

node-effects-the-graph-writes-no-lines = The graph writes no lines for line { $arg1 }.

# Which karaoke lines the graph applies to: "24 karaoke lines, Default" or "24 karaoke lines, all styles"
node-effects-1-karaoke-line = 1 karaoke line

node-effects-karaoke-lines =
    { $count ->
        [one] { $count } karaoke line
       *[other] { $count } karaoke lines
    }

node-effects-all-styles-3d46a9d8 = all styles

node-effects-chosen-line-s =
    { $count ->
        [one] { $count } chosen line
       *[other] { $count } chosen lines
    }

# References the file keeps to chosen Lines that match no Line any more
node-effects-chosen-line-s-weren-t =
    { $count ->
        [one] { $count } chosen line wasn’t found
       *[other] { $count } chosen lines weren’t found
    }

# Chosen Lines that a gradient, layers, frames or motion of the .hss already makes Lines from
node-effects-chosen-lines-with-an-effect =
    { $count ->
        [one] { $count } chosen line has an effect or motion, so the graph skips it
       *[other] { $count } chosen lines have an effect or motion, so the graph skips them
    }

node-effects-text-actor-or-time = Text, actor or time

node-effects-chosen = Chosen

node-effects-show = Show

# Ticks every Line of the Style the list shows, such as "Choose all Sign"
node-effects-choose-all-766aaa84 = Choose all

node-effects-choose-all-8a2a5b8c = Choose all { $arg1 }

node-effects-clear = Clear

node-effects-use-the-grid-s-selection = Use the Grid’s selection

node-effects-1-selected-line = 1 selected line

node-effects-selected-lines =
    { $count ->
        [one] { $count } selected line
       *[other] { $count } selected lines
    }

node-effects-line-e77fc286 = Line { $arg1 }, { $arg2 }

node-effects-line-1024d166 = Line { $arg1 }

node-effects-pick-or-add-a-graph = Pick or add a graph to see the karaoke lines it applies to.

node-effects-no-graph = No graph

node-effects-style = Style

node-effects-all-styles-47cacef4 = All styles

node-effects-seed = Seed

node-effects-no-problems = No problems

node-effects-1-problem = 1 problem

node-effects-problems-0b2e6b50 =
    { $count ->
        [one] { $count } problem
       *[other] { $count } problems
    }

node-effects-apply-stopped-with-a-problem = Apply stopped with a problem; nothing changed.

# After Apply: %n the Lines written, %1 the karaoke Lines they came from, %2 the run's time
node-effects-applied-lines-from-in =
    { $count ->
        [one] Applied: { $count } line from { $arg1 } in { $arg2 }
       *[other] Applied: { $count } lines from { $arg1 } in { $arg2 }
    }

node-effects-apply = Apply

node-effects-apply-to-every-karaoke-line = Apply to every karaoke line

node-effects-apply-options = Apply options

node-effects-leave-node-effects = Leave node effects

node-effects-this-graph-was-saved-by = This graph was saved by a newer HikariSub, so it opens read-only. Update HikariSub to edit it.

node-effects-rename-194fe08b = Rename…

node-effects-duplicate = Duplicate

node-effects-save-to-the-library = Save to the library

node-effects-replace-in-this-project-s = Replace “{ $arg1 }” in this project’s library?

node-effects-replace-in-your-library = Replace “{ $arg1 }” in your library?

node-effects-replace = Replace

# Opens Source lines; %n is how many Lines the graph runs on
node-effects-sources-chosen-line-s =
    { $count ->
        [one] Sources: { $count } chosen line
       *[other] Sources: { $count } chosen lines
    }

node-effects-the-file-changed-while-applying = The file changed while applying; nothing changed.

node-effects-apply-again = Apply again

node-effects-apply-to-the-chosen-lines = Apply to the chosen lines

node-effects-dismiss = Dismiss

node-effects-keeps-a-copy-of-this = Keeps a copy of this graph in your user folder, to add to other files.

node-effects-keeps-a-copy-in-the = Keeps a copy in the project’s .hikari folder, for everyone who opens the project.

node-effects-export-as-template-lines = Export as template lines

node-effects-adds-template-lines-after-the = Adds template lines after the graph line that make the same lines in Aegisub’s karaoke templater.

node-effects-delete-graph = Delete graph

node-effects-removes-the-graph-line-and = Removes the graph line and the lines it wrote. Undo brings them back.

node-effects-removes-the-graph-and-its-lines = Removes the graph and the lines it makes. Undo brings them back.

node-effects-runs-on-every-karaoke-line = Runs on every karaoke line of the graph’s style, ticked or not.

node-effects-apply-to-the-selected-lines = Apply to the selected lines

# Heads the node effects' problems list; %n is how many problems the graph has
node-effects-problem-s-apply-waits-until =
    { $count ->
        [one] { $count } problem · Apply waits until it’s fixed
       *[other] { $count } problems · Apply waits until they’re fixed
    }

# Heads the node effects' problems list when there are only non-blocking warnings; %n is how many
node-effects-problem-s =
    { $count ->
        [one] { $count } problem
       *[other] { $count } problems
    }

node-effects-more-options = More options

node-effects-only-the-lines-selected-in = Only the lines selected in “Source lines” are regenerated; the others keep their output.

node-effects-select-lines-in-source-lines = Select lines in “Source lines” first.

node-effects-select-karaoke-lines-in-source = Select karaoke lines in “Source lines” first.

node-effects-apply-to-the-line-at = Apply to the line at the playhead

node-effects-these-nodes-have-no-form = These nodes have no form in a karaoke template, so the graph can’t be exported:

node-effects-graph-name = Graph name

node-effects-cancel = Cancel

node-effects-rename-6e69cb43 = Rename

# Tooltip on the video preview badge; %1 is the bound key, such as ""
node-effects-compare-with-the-source-e7ec67de = Compare with the source ({ $arg1 })

node-effects-compare-with-the-source-d5cd1eb2 = Compare with the source

node-effects-source = Source

# Over the video while comparing with the source: %1 is "Source", %2 is the line number
node-effects-line-e6f3ab74 = { $arg1 } · line { $arg2 }

# Over the video: the node effects' preview has no source line chosen, or none at the playhead; %1 is "Preview"
node-effects-no-source-line-here = { $arg1 } · no source line here

# Over the video: the node effects' preview waits until the file's Lua is trusted; %1 is "Preview"
node-effects-off-until-you-trust-this = { $arg1 } off until you trust this file

# Over the video: the graph has problems and no earlier run worked; %1 is "Preview"
node-effects-fix-the-problems-to-see = { $arg1 } · fix the problems to see it

# Over the video: the file has no PlayRes, and Apply writes this size with the lines; %1 is "Preview", %2×%3 the size
node-effects-no-script-resolution-apply-sets = { $arg1 } · no script resolution · Apply sets { $arg2 }×{ $arg3 }

# Over the video: %1 is "Preview", then the node effects' preview of Line %2, %3 "not applied" or "last run that worked"
node-effects-line-570a0075 = { $arg1 } · line { $arg2 } · { $arg3 }

node-effects-last-run-that-worked = last run that worked

node-effects-not-applied = not applied

# In a .hss file, where a graph has no Apply: its lines follow every edit
node-effects-applied-as-you-edit = applied as you edit

node-effects-yes = yes

node-effects-no = no

node-effects-value-e1c81c0d = Value

node-effects-there-is-no-graph-to = There is no graph to wire.

node-effects-a-can-t-connect-to = A { $arg1 } can’t connect to a { $arg2 } input.

node-effects-a-node-can-t-take = A node can’t take its own output.

node-effects-that-port-doesn-t-exist = That port doesn’t exist.

node-effects-that-wire-would-make-a = That wire would make a loop.

node-effects-gradient-strips = Gradient strips

node-effects-each-line-cut-into-eight = Each line cut into eight strips, coloured from pink to blue.

node-effects-ring-of-copies = Ring of copies

node-effects-eight-copies-of-each-syllable = Eight copies of each syllable on a circle around it, each turned to its place, while it is sung.

node-effects-particle-burst = Particle burst

node-effects-twelve-copies-of-each-syllable = Twelve copies of each syllable fly out to random places around it and fade.

node-effects-audio-pulse = Audio pulse

node-effects-each-syllable-grows-with-how = Each syllable grows with how loud the audio is while it is sung. Needs audio open.

node-effects-highlight-flashes = Highlight flashes

node-effects-an-outline-flashes-on-each = An outline flashes on each syllable once for every highlight, as the templater’s multi does.

node-effects-paint-and-cloud = Paint and cloud

node-effects-syllables-marked-paint-fill-from = Syllables marked {"{"}\-paint{"}"} fill from red to white, those marked {"{"}\-cloud{"}"} rise and blur, and the rest stay in place.

node-effects-shake = Shake

node-effects-one-line-per-frame-step = One line per frame step, each moved a random distance up to the amplitude from the line’s position.

node-effects-typewriter = Typewriter

node-effects-each-character-appears-after-the = Each character appears after the one before it, by grapheme cluster, and stays to the line’s end.

node-effects-fade-by-letter = Fade by letter

node-effects-each-character-fades-in-after = Each character fades in after the one before it.

node-effects-wobble = Wobble

node-effects-the-characters-rise-and-fall = The characters rise and fall in a wave, one line per character and frame step.

node-effects-bounce = Bounce

node-effects-each-character-jumps-up-after = Each character jumps up after the one before it and comes part of the way back down, as myaa.Bounce does.

node-effects-focus-lines = Focus lines

node-effects-spikes-at-random-angles-around = Spikes at random angles around the line’s position, drawn again on every frame step.

node-effects-grain = Grain

node-effects-random-characters-in-the-grain = Random characters in the Grain font over each character, in two colours. Needs the Grain font.

node-effects-chromatic-aberration = Chromatic aberration

node-effects-two-coloured-copies-offset-either = Two coloured copies offset either side of the line, under the line itself.

node-effects-random-move = Random move

node-effects-the-line-moves-from-its = The line moves from its position to a random point within the distance.

node-effects-karaoke-to-alpha = Karaoke to alpha

node-effects-each-syllable-appears-at-its = Each syllable appears at its karaoke time and stays to the line’s end.

node-effects-deleted-node-s =
    { $count ->
        [one] Deleted { $count } node
       *[other] Deleted { $count } nodes
    }

node-effects-a-graph-name-can-t = A graph name can’t be empty, start or end with a space, end with a dot, or hold “karaoke”, a comma, a double quote, a control character or any of / \ : * ? < > |.

node-effects-another-graph-in-this-file = Another graph in this file has that name.

node-effects-copy-dbdb9455 = { $arg1 } copy

# Shown in the Node effects mode bar after exporting a graph containing a Build node; %n is the number of template lines added
node-effects-exported-template-line-s-text =
    { $count ->
        [one] Exported { $count } template line. Text is measured with HikariSub’s fonts; in Aegisub, pieces may sit slightly differently.
       *[other] Exported { $count } template lines. Text is measured with HikariSub’s fonts; in Aegisub, pieces may sit slightly differently.
    }

node-effects-deleted = Deleted “{ $arg1 }”

node-effects-deleted-and-its-line-s =
    { $count ->
        [one] Deleted “{ $arg1 }” and its { $count } line
       *[other] Deleted “{ $arg1 }” and its { $count } lines
    }

node-effects-karaok-templates = karaOK templates

node-effects-uses-karaok-template-syntax-runs = Uses karaOK template syntax. Runs in HikariSub; in Aegisub it needs the karaOK templater.

node-effects-aegisub-3-2-2-templates = Aegisub 3.2.2 templates

node-effects-text-outlines = Text outlines

node-effects-each-syllable-is-drawn-as = Each syllable is drawn as a hollow drawing in its style’s font, and its outline thickens while it is sung.

node-effects-striped-letters = Striped letters

node-effects-each-syllable-s-letters-are = Each syllable’s letters are cut into thin horizontal stripes, which fade in as it is sung.

node-effects-noise-fill = Noise fill

node-effects-noise-fill-summary = Each line’s text filled with soft noise in four shades from blue to white, one line for each shade.

node-effects-striped-text = Striped text

node-effects-striped-text-summary = Each line’s text filled with slanted stripes in two colours, one line for each.

node-effects-for-karaoke-lines = For karaoke lines

node-effects-for-selected-lines = For selected lines

node-effects-step-down = Step down

node-effects-step-up = Step up

node-effects-manage-library-db06d733 = Manage library…

node-effects-manage-library-af352ef4 = Manage library

node-effects-delete-from-the-library-83750e71 = Delete from the library

node-effects-delete-from-the-library-691a8b98 = Delete “{ $arg1 }” from the library?

node-effects-files-that-use-it-keep = Files that use it keep their own copy.

node-effects-this-project-already-has-rename = This project already has “{ $arg1 }”. Rename one of them, then move it.

node-effects-yours-already-has-rename-one = Yours already has “{ $arg1 }”. Rename one of them, then move it.

node-effects-saved-graphs = Saved graphs

node-effects-move-to-yours = Move to yours

node-effects-move-to-project = Move to project

node-effects-close-6ea9454a = Close

node-effects-saved-to-this-project-s = Saved to this project’s library

node-effects-saved-to-your-library = Saved to your library

node-effects-couldn-t-save-to-the = Couldn’t save “{ $arg1 }” to the library.

node-effects-couldn-t-move = Couldn’t move “{ $arg1 }”.

node-effects-another-graph-in-this-library = Another graph in this library has that name.

node-effects-saved-in-this-project-s =
    { $count ->
        [one] Saved in this project’s library. Its { $count } node goes in as one group.
       *[other] Saved in this project’s library. Its { $count } nodes go in as one group.
    }

node-effects-saved-in-your-library-its =
    { $count ->
        [one] Saved in your library. Its { $count } node goes in as one group.
       *[other] Saved in your library. Its { $count } nodes go in as one group.
    }

# %1 is the plugin's name
node-effects-from-the-plugin-its-node =
    { $count ->
        [one] From the plugin { $arg1 }. Its { $count } node goes in as one group.
       *[other] From the plugin { $arg1 }. Its { $count } nodes go in as one group.
    }

node-effects-frame-title = Frame title

node-effects-tag = Tag { $arg1 }

node-effects-show-as-input = Show as input

node-effects-remove-tag = Remove tag { $arg1 }

node-effects-left = Left

node-effects-top = Top

node-effects-right = Right

node-effects-bottom = Bottom

node-effects-drawing-commands = Drawing commands

node-effects-add-a-tag = Add a tag

node-effects-lua-nodes-run-without-a-complete = Lua nodes run without a complete sandbox on this system: { $arg1 }

node-effects-image-cannot-export = Cannot export to template lines: the templater can’t read image files.
