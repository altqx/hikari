template-editor-template-editor = Template editor

# A time a template took: %1 milliseconds
template-editor-ms = { $arg1 } ms

# A time a template took: %1 seconds
template-editor-s = { $arg1 } s

template-editor-preview-on-the-video = Preview on the video

template-editor-the-karaoke-templater-runs-on = The karaoke templater runs on an open subtitle file once the built-in Karaoke Templater has loaded.

template-editor-new = New

template-editor-delete = Delete template

template-editor-line-baa1bbac = Line { $arg1 }, { $arg2 }

template-editor-apply-templates = Apply templates

template-editor-in-this-file-1-template = In this file, 1 template runs Lua code.

# Details of the Lua trust bar over the Template editor: "In this file, 3 templates run Lua code."
template-editor-in-this-file-templates-run = In this file, { $arg1 } templates run Lua code.

# While the templates are applied: %1 how far the run is, in percent
template-editor-applying-templates-bdfe0949 = Applying templates · { $arg1 } %

template-editor-applying-templates-cd254d64 = Applying templates…

template-editor-stop = Stop

template-editor-show-the-line = Show the line

template-editor-details = Details

template-editor-no-templates-in-this-file = No templates in this file

template-editor-new-template = New template

template-editor-from-a-preset-5e9ce4ba = From a preset…

template-editor-templates-turn-karaoke-lines-into = Templates turn karaoke lines into effect lines when you apply them.

template-editor-templates-make-effect-lines-live = Templates turn karaoke lines into effect lines. The effect lines follow every change.

template-editor-problem = Problem

template-editor-line-bd5a424b = Line { $arg1 }

template-editor-effect = Effect

template-editor-choose-what-the-template-runs = Choose what the template runs for

template-editor-style = Style

template-editor-layer = Layer

template-editor-template-text = Template text

template-editor-in = { $arg1 }, in { $arg2 }: { $arg3 }

template-editor-inserts-a-variable = inserts a variable,

template-editor-starts-a-lua-expression-both = starts a Lua expression. Both open a list of what fits.

template-editor-preview = Preview

template-editor-kept-from-the-last-run = Kept from the last run that worked

template-editor-no-templates-yet-add-one = No templates yet. Add one with New to preview it here.

template-editor-these-templates-made-the-active = These templates made the active line without a karaoke line. Apply them to the whole file to preview it.

# The preview's column: the Line's layer
template-editor-l = L

template-editor-start = Start

template-editor-end = End

template-editor-text-4c8f9839 = Text

template-editor-apply-is-off-while-a = Apply is off while a template has a problem.

# After an Apply with problems: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines")
template-editor-applied-with-problems-lines-from =
    { $count ->
        [one] Applied with problems: { $count } line from { $arg1 }; the log lists the problems. Undo removes it in one step.
       *[other] Applied with problems: { $count } lines from { $arg1 }; the log lists the problems. Undo removes them in one step.
    }

# After Apply: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines"), %2 the run's time
template-editor-applied-lines-from-in-s =
    { $count ->
        [one] Applied: { $count } line from { $arg1 } in { $arg2 } s. Undo removes it in one step.
       *[other] Applied: { $count } lines from { $arg1 } in { $arg2 } s. Undo removes them in one step.
    }

template-editor-changes-not-applied = Changes not applied

template-editor-template-for-each-syllable = Template for each syllable

template-editor-template-for-each-character = Template for each character

template-editor-template-for-each-furigana-syllable = Template for each furigana syllable

template-editor-code-run-once = Code run once

template-editor-code-for-each-syllable = Code for each syllable

template-editor-code-for-each-furigana-syllable = Code for each furigana syllable

template-editor-from-a-preset-078db356 = From a preset

template-editor-1-line = 1 line

template-editor-lines =
    { $count ->
        [one] { $count } line
       *[other] { $count } lines
    }

template-editor-loop-the-line = Loop the line

# The Template editor's counts: "2 template lines · 1 code line · 18 karaoke lines"
template-editor-1-template-line = 1 template line

template-editor-template-lines =
    { $count ->
        [one] { $count } template line
       *[other] { $count } template lines
    }

template-editor-1-code-line = 1 code line

template-editor-code-lines =
    { $count ->
        [one] { $count } code line
       *[other] { $count } code lines
    }

template-editor-1-karaoke-line = 1 karaoke line

template-editor-karaoke-lines =
    { $count ->
        [one] { $count } karaoke line
       *[other] { $count } karaoke lines
    }

template-editor-code-line = Code line: { $arg1 }

template-editor-template-line = Template line: { $arg1 }

template-editor-preview-on-line = Preview on line { $arg1 }

template-editor-select-a-karaoke-line-to = Select a karaoke line to preview the templates on it.

template-editor-running-the-templates-on-line = Running the templates on line { $arg1 }…

template-editor-no-preview-of-line-the = No preview of line { $arg1 }: the templates stopped with a problem.

template-editor-line-changed-since-the-last = Line { $arg1 } changed since the last Apply; the generated lines are older.

template-editor-template-lines-changed-since-the =
    { $count ->
        [one] { $count } template line changed since the last Apply; the generated lines are older.
       *[other] { $count } template lines changed since the last Apply; the generated lines are older.
    }

template-editor-apply-to-every-karaoke-line = Apply to every karaoke line

template-editor-apply-to-the-selected-lines = Apply to the selected lines

template-editor-template-for-each-line = Template for each line

template-editor-template-before-each-line = Template before each line

template-editor-code-for-each-line = Code for each line

template-editor-uses-karaok-template-syntax-switch = Uses karaOK template syntax. Switch Template language to karaOK to use it.

template-editor-nothing-runs-until-you-trust = Nothing runs until you trust the file’s Lua: choose Preview in the bar above.

template-editor-the-new-line-goes-above = The new line goes above the first karaoke line, with that line’s style.

template-editor-the-new-template-goes-last = The new template goes after the others, with the style of the first karaoke line.

template-editor-once = Once

template-editor-line-15bb50bf = Line

template-editor-syllable = Syllable

template-editor-furigana-syllable = Furigana syllable

template-editor-line-before-its-syllables = Line, before its syllables

template-editor-character = Character

template-editor-skip-blank-syllables = Skip blank syllables

template-editor-every-style-not-only = Every Style, not only { $arg1 }

template-editor-repeat = Repeat

template-editor-keep-the-line-s-override = Keep the line’s override tags

template-editor-the-effect-text-keeps-the = The Effect text keeps the standard template syntax; this picker only writes it for you.

# The variables list's title: their values on the current Line's first syllable
template-editor-syllable-variables-values-for-line = Syllable variables · values for line { $arg1 }, syllable 1

template-editor-only-syllables-marked-with-an = Only syllables marked with an effect

template-editor-no-text-tags-only = No text, tags only

template-editor-runs-for-each = Runs for each

template-editor-modifiers = Modifiers

template-editor-template-functions = Template functions

template-editor-syllable-variables = Syllable variables

template-editor-choose = choose ·

template-editor-enter = Enter

template-editor-insert = insert ·

template-editor-esc = Esc

template-editor-close = close

# Over the video: the Template editor's preview of Line %1, %2 "not applied" or "last run that worked"
template-editor-preview-line = Preview · line { $arg1 } · { $arg2 }

template-editor-last-run-that-worked = last run that worked

template-editor-not-applied = not applied

template-editor-classic-fill = Classic fill

template-editor-staggered-fade = Staggered fade

template-editor-syllables-fade-in-one-after = Syllables fade in one after another, light up as they are sung and fade out together.

template-editor-colour-sweep = Colour sweep

template-editor-a-second-colour-wipes-across = A second colour wipes across each syllable from left to right while it is sung.

template-editor-scale-pop = Scale pop

template-editor-each-syllable-swells-as-it = Each syllable swells as it is sung and settles back to its style’s size in the sung colour.

template-editor-bounce = Bounce

template-editor-each-syllable-hops-up-and = Each syllable hops up and lands again while it is sung.

template-editor-glow = Glow

template-editor-a-soft-halo-flares-behind = A soft halo flares behind each syllable as it is sung, then fades.

template-editor-sparkles = Sparkles

template-editor-small-sparks-scatter-from-each = Small sparks scatter from each syllable as it is sung.

template-editor-echo = Echo

template-editor-a-copy-of-each-syllable = A copy of each syllable grows and fades away as it is sung.

template-editor-falling-letters = Falling letters

template-editor-letters-drop-into-place-one = Letters drop into place one by one, then light up syllable by syllable.

template-editor-colour-per-line = Colour per line

# Template variables' descriptions in the template editor's list (karaoke templater docs)
template-editor-syllable-start-from-the-line = syllable start, from the line’s start (ms)

template-editor-syllable-end-from-the-line = syllable end, from the line’s start (ms)

template-editor-middle-of-the-syllable-from = middle of the syllable, from the line’s start (ms)

template-editor-number-of-the-syllable-in = number of the syllable in the line, from 1 (0: the text before the first \k)

template-editor-the-line-s-layer = the line’s layer

template-editor-middle-of-the-line-from = middle of the line, from the video’s start (ms)

template-editor-the-line-s-style = the line’s style

template-editor-the-line-s-actor = the line’s actor

template-editor-number-of-syllables-in-the = number of syllables in the line

template-editor-index-of-the-line-in = index of the line in the file, the Script Info and Style entries before it counted

template-editor-x-of-the-line-s-f443a2eb = x of the line’s left edge (px)

template-editor-x-of-the-line-s-f59bd641 = x of the line’s centre (px)

template-editor-x-of-the-line-s-007b8aff = x of the line’s right edge (px)

template-editor-width-of-the-line-px = width of the line (px)

template-editor-y-of-the-line-s-0ad5f982 = y of the line’s top (px)

template-editor-y-of-the-line-s-efa9ac1c = y of the line’s middle (px)

template-editor-y-of-the-line-s-3fc78a24 = y of the line’s bottom (px)

template-editor-height-of-the-line-px = height of the line (px)

template-editor-skdur-the-line-s-duration = skdur; the line’s duration in centiseconds in a pre-line template

template-editor-smid-from-the-line-s = smid, from the line’s start; lmid, from the video’s start, in a pre-line template (ms)

template-editor-sets-the-generated-line-s-d90394db = sets the generated line’s time, by mode

template-editor-sets-the-generated-line-s-86620c25 = sets the generated line’s layer

template-editor-sets-the-generated-line-s-601924ce = sets the generated line’s style

template-editor-the-line-being-generated = the line being generated

template-editor-the-karaoke-line = the karaoke line

template-editor-lines-take-turns-through-a = Lines take turns through a short palette of fill colours, by their place in the file.

template-editor-the-karaoke-fills-from-left = The karaoke fills from left to right, fading in with the line and out after it.

template-editor-word-pop = Word pop

template-editor-each-word-swells-as-it = Each word swells as it starts and settles back while it is sung.

template-editor-word-wipe = Word wipe

template-editor-the-line-shows-whole-and = The line shows whole, and a second colour wipes across each word while it is sung.

template-editor-letter-cascade = Letter cascade

template-editor-letters-appear-one-after-another = Letters appear one after another along the line before it is sung.

template-editor-letter-shimmer = Letter shimmer

template-editor-each-letter-tilts-and-brightens = Each letter tilts and brightens as it is sung, then straightens.

template-editor-furigana-rise = Furigana rise

template-editor-furigana-rises-into-place-over = Furigana rises into place over each syllable as it is sung.

template-editor-early-lead-in = Early lead-in

template-editor-each-syllable-lights-up-a = Each syllable lights up a moment before it is sung.

template-editor-wave-bounce = Wave bounce

template-editor-each-syllable-bobs-up-and = Each syllable bobs up and down on a sine wave while it is sung (ln.kara).

template-editor-shape-burst = Shape burst

template-editor-six-stars-burst-out-of = Six stars burst out of each syllable as it is sung (ln.kara).

template-editor-line-gradient = Line gradient

template-editor-the-line-s-letters-run = The line’s letters run through a band of colours from left to right (ln.kara).

template-editor-thai-fade = Thai fade

template-editor-each-character-cluster-fades-in = Each character cluster fades in as it is sung, so Thai vowels and tone marks stay on their letters.

template-editor-syllable-duration-ms = syllable duration (ms)

template-editor-syllable-duration-in-centiseconds = syllable duration in centiseconds

template-editor-x-of-the-syllable-s-a4e9491a = x of the syllable’s left edge (px)

template-editor-x-of-the-syllable-s-18d7f58a = x of the syllable’s centre (px)

template-editor-x-of-the-syllable-s-9e853d22 = x of the syllable’s right edge (px)

template-editor-width-of-the-syllable-px = width of the syllable (px)

template-editor-y-of-the-syllable-s-aa9af98c = y of the syllable’s top (px)

template-editor-y-of-the-syllable-s-35aeb1c4 = y of the syllable’s middle (px)

template-editor-y-of-the-syllable-s-88535f24 = y of the syllable’s bottom (px)

template-editor-height-of-the-syllable-px = height of the syllable (px)

template-editor-syllable-position-for-pos-by = syllable position for \pos, by alignment

template-editor-line-start-from-the-video = Line start, from the video’s start (ms)

template-editor-line-end-from-the-video = Line end, from the video’s start (ms)

template-editor-line-duration-ms = Line duration (ms)

template-editor-left-margin = left margin

template-editor-right-margin = right margin

template-editor-vertical-margin = vertical margin

template-editor-top-margin = top margin

template-editor-bottom-margin = bottom margin

template-editor-line-position-for-pos-by = Line position for \pos, by alignment

template-editor-sstart-lstart-in-a-pre = sstart; lstart in a pre-line template

template-editor-send-lend-in-a-pre = send; lend in a pre-line template

template-editor-sdur-ldur-in-a-pre = sdur; ldur in a pre-line template (ms)

template-editor-si-li-in-a-pre = si; li in a pre-line template

template-editor-sleft-lleft-in-a-pre = sleft; lleft in a pre-line template

template-editor-scenter-lcenter-in-a-pre = scenter; lcenter in a pre-line template

template-editor-sright-lright-in-a-pre = sright; lright in a pre-line template

template-editor-swidth-lwidth-in-a-pre = swidth; lwidth in a pre-line template

template-editor-stop-ltop-in-a-pre = stop; ltop in a pre-line template

template-editor-smiddle-lmiddle-in-a-pre = smiddle; lmiddle in a pre-line template

template-editor-sbottom-lbottom-in-a-pre = sbottom; lbottom in a pre-line template

template-editor-sheight-lheight-in-a-pre = sheight; lheight in a pre-line template

template-editor-sx-lx-in-a-pre = sx; lx in a pre-line template

template-editor-sy-ly-in-a-pre = sy; ly in a pre-line template

template-editor-runs-the-template-this-many = runs the template this many times

template-editor-sets-the-loop-s-counter = sets the loop’s counter and count

template-editor-keeps-a-value-for-recall = keeps a value for recall, and gives it

template-editor-keeps-a-value-when-the = keeps a value when the condition holds

template-editor-a-value-kept-by-remember = a value kept by remember

template-editor-the-loop-s-counter-from = the loop’s counter, from 1

template-editor-the-loop-s-count = the loop’s count

template-editor-the-syllable = the syllable

template-editor-the-syllable-a-furigana-part = the syllable a furigana part is on

template-editor-the-script-s-resolution-and = the script’s resolution and properties

template-editor-lua-s-math-library = Lua’s math library

template-editor-lua-s-string-library = Lua’s string library

template-editor-every-global-karaskel-s-included = every global, karaskel’s included

template-editor-line-45925605 = { $arg1 }, line { $arg2 }: { $arg3 }

# Where a template stopped: %1 the template's Effect, %2 Lua's message
template-editor-text-ead9191f = { $arg1 }: { $arg2 }

template-editor-templates-applied-with-problems-and =
    { $count ->
        [one] Templates applied with problems: { $arg1 } (and { $count } more).
       *[other] Templates applied with problems: { $arg1 } (and { $count } more).
    }

template-editor-templates-applied-with-problems = Templates applied with problems: { $arg1 }.

template-editor-templates-not-applied = Templates not applied: { $arg1 }.

template-editor-the-templater-stopped-before-it-352a06ff = the templater stopped before it finished

# A plugin's karaoke preset in the Template editor: the preset's title, then the plugin's name.
template-editor-text-ff6a670c = { $arg1 } ({ $arg2 })

template-editor-the-templater-stopped-before-it-c41eae36 = The templater stopped before it finished.

template-editor-template-language = Template language

template-editor-binds-ln-kara-to-the = binds ln.kara to the template environment and adds its shorthands

template-editor-the-unit-s-start-plus = the unit’s start plus this share of its duration (ms)

template-editor-this-share-of-the-unit = this share of the unit’s duration, all of it with no argument (ms)

template-editor-sets-a-template-variable-to = sets a template variable to a random whole number, once

template-editor-tags-and-sizes-of-the-939b118b = tags and sizes of the karaoke line

template-editor-tags-and-sizes-of-the-509d0ab0 = tags and sizes of the current unit

template-editor-builds-pos-move-and-t = builds \pos, \move and \t tags

template-editor-periodic-animation-as-t-steps = periodic animation as \t steps

template-editor-colours-from-rgb-or-hsl = colours from RGB or HSL

template-editor-rounding-ranges-and-interpolation = rounding, ranges and interpolation

template-editor-drawings-for-p1 = drawings for \p1

template-editor-the-progress-bar = the progress bar

template-editor-the-first-of-each-named-c6c9ee3b = the first of each named tag in the karaoke line

template-editor-every-one-of-each-named-695d9445 = every one of each named tag in the karaoke line

template-editor-the-karaoke-line-s-colour = the karaoke line’s colour N, or its style’s

template-editor-the-karaoke-line-s-alpha = the karaoke line’s alpha N, or its style’s

template-editor-the-style-s-colour-n = the style’s colour N

template-editor-the-style-s-alpha-n = the style’s alpha N

template-editor-lead-in-and-lead-out = lead-in and lead-out, from \fad or empty end syllables (ms)

template-editor-characters-in-the-karaoke-line-acae9030 = characters in the karaoke line without tags

template-editor-characters-in-the-karaoke-line-730714aa = characters in the karaoke line’s text

template-editor-characters-in-the-karaoke-line-c3f827cb = characters in the karaoke line as written

template-editor-the-first-of-each-named-f8218a89 = the first of each named tag in the unit

template-editor-every-one-of-each-named-cc2e791b = every one of each named tag in the unit

template-editor-the-unit-s-colour-n = the unit’s colour N, or its style’s

template-editor-the-unit-s-alpha-n = the unit’s alpha N, or its style’s

template-editor-characters-in-the-unit-without = characters in the unit without tags

template-editor-characters-in-the-unit-s = characters in the unit’s text

template-editor-an-and-pos-at-the = \an and \pos at the unit’s anchor

template-editor-an-and-move-from-offsets = \an and \move from offsets to the unit’s anchor

template-editor-vertical-placement-for-kanji-in = vertical placement for kanji, in karaOK mode

template-editor-t-with-whole-millisecond-times = \t with whole-millisecond times

template-editor-reads-a-t-into-a = reads a \t into a table

template-editor-changes-a-t-s-times = changes a \t’s times or tags

template-editor-reads-a-move-into-a = reads a \move into a table

template-editor-a-wave-sine-square-triangle = a wave: sine, square, triangle, sawtooth or noise

template-editor-t-steps-that-follow-a = \t steps that follow a wave

template-editor-a-colour-from-red-green = a colour from red, green and blue (0–255)

template-editor-a-colour-from-hue-saturation-4d6a7e23 = a colour from hue, saturation and lightness (0–255)

template-editor-a-colour-from-hue-saturation-35e601dd = a colour from hue, saturation and luma (0–255)

template-editor-reads-or-adds-to-a-b573b3bd = reads or adds to a colour’s red, green and blue

template-editor-reads-or-adds-to-a-9d4bc40f = reads or adds to a colour’s hue, saturation and lightness

template-editor-n-kept-between-min-and = n kept between min and max

template-editor-n-wrapped-into-a-range = n wrapped into a range

template-editor-n-bounced-back-and-forth = n bounced back and forth in a range

template-editor-the-logarithm-of-n-to = the logarithm of n to a base

template-editor-1-for-a-negative-n = -1 for a negative n, else 1

template-editor-n-rounded-to-this-many = n rounded to this many decimals

template-editor-n-rounded-to-a-whole = n rounded to a whole number

template-editor-a-random-number-to-4 = a random number, to 4 decimals

template-editor-between-two-numbers-colours-or = between two numbers, colours or alphas

template-editor-between-two-values-with-acceleration = between two values, with acceleration

template-editor-a-drawing-moved-by-x = a drawing moved by x and y

template-editor-a-rectangle-drawing = a rectangle drawing

template-editor-a-rectangle-drawing-with-round = a rectangle drawing with round corners

template-editor-a-circle-drawing = a circle drawing

template-editor-an-equilateral-triangle-drawing = an equilateral triangle drawing

template-editor-a-regular-polygon-drawing = a regular polygon drawing

template-editor-a-gear-drawing = a gear drawing

template-editor-a-ready-made-drawing = a ready-made drawing

template-editor-sets-the-progress-bar-0 = sets the progress bar (0–1)

template-editor-sets-a-template-variable = sets a template variable

template-editor-n-rounded-down = n rounded down

template-editor-karaok-s-ln-kara-library = karaOK’s ln.kara library
