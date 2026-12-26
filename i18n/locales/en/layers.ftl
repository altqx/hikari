layers-turn-on-glow-border-or = Turn on glow, border or shadow.

layers-select-the-lines-to-build = Select the lines to build layers under.

layers-at-most-glow-layer-s =
    { $count ->
        [one] You can build at most { $count } glow layer at once.
       *[other] You can build at most { $count } glow layers at once.
    }

layers-a-shadow-can-have-at =
    { $count ->
        [one] Shadows support at most { $count } step. Choose fewer steps.
       *[other] Shadows support at most { $count } steps. Choose fewer steps.
    }

layers-that-builds-more-than-line =
    { $count ->
        [one] That creates more than { $count } line. Select fewer lines.
       *[other] That creates more than { $count } lines. Select fewer lines.
    }

layers-nothing-to-build-for-the = Nothing to build for the selected lines.

layers-builds-line-s-under-line =
    { $count ->
        [one] Builds { $count } line under line { $arg1 }.
       *[other] Builds { $count } lines under line { $arg1 }.
    }

layers-it-moves-up-from-layer = It moves up from layer { $arg1 } to layer { $arg2 }.

layers-builds-line-s-under-the =
    { $count ->
        [one] Builds { $count } line under the selected lines.
       *[other] Builds { $count } lines under the selected lines.
    }

layers-each-moves-up-by-the = Each shifts up by the number of layers built under it.

layers-line-s-have-no-border =
    { $count ->
        [one] { $count } line has no border and skips Border.
       *[other] { $count } lines have no border and skip Border.
    }

layers-line-s-have-a-shadow =
    { $count ->
        [one] { $count } line has a shadow under 1 px and skips Shadow.
       *[other] { $count } lines have a shadow under 1 px and skip Shadow.
    }

layers-line-layer-is-shown-with = Line { $arg1 } (layer { $arg2 }) overlaps line { $arg3 } and was above it. Building layers under line { $arg3 } will cover it.

layers-the-layers-can-t-be = Can’t build layers here.

layers-build-layers-once-from-blur = Run Blur and glow layers… once first to set the values.

layers-built-layer-line-s =
    { $count ->
        [one] Built { $count } layer line
       *[other] Built { $count } layer lines
    }

layers-blur-and-glow-layers = Blur and glow layers

layers-line = Line

layers-glow = Glow

layers-blurred-copies-under-each-line = Blurred copies under each line

layers-blur = Blur

layers-border = Border

layers-colour = Colour

layers-alpha = Alpha

layers-glow-blur = Glow { $arg1 } blur

layers-glow-border-added-to-the = Glow { $arg1 } border (added to line’s border)

layers-glow-colour-the-line-s = Glow { $arg1 } colour (uses line’s border colour)

layers-glow-colour = Glow { $arg1 } colour

layers-glow-alpha-hex = Glow { $arg1 } alpha (hex)

layers-remove-glow = Remove glow { $arg1 }

layers-add-a-glow-layer = Add a glow layer

layers-the-border-on-its-own = Separate border layer, blurred independently of the fill

layers-under-the-border = Under the border

layers-border-colour = Border colour

layers-transparent = Transparent

layers-a-thin-fill-coloured-border = Thin fill-coloured border to close the gap under the blur

layers-border-blur = Border blur

layers-line-s = Line’s

layers-the-fill-keeps-the-line = The fill keeps the line’s blur.

layers-hide-the-fill-under-the = Hide the fill under the border during fades

layers-fade-transition-ms = Fade transition (ms)

layers-ms = ms

layers-second-border = Second border

layers-second-border-width = Second border width

layers-second-border-colour-the-line = Second border colour (uses line’s fill colour)

layers-second-border-colour = Second border colour

layers-shadow = Shadow

layers-a-3d-shadow-of-stacked = A 3D shadow of stacked copies

layers-steps = Steps

layers-auto = Auto

layers-auto-one-a-pixel-of = Auto: one step per pixel of each line’s shadow offset

layers-nearest-copy-the-line-s = Nearest copy colour (uses line’s shadow colour)

layers-nearest-copy-colour = Nearest copy colour

layers-farthest-copy-the-line-s = Farthest copy colour (uses line’s shadow colour)

layers-farthest-copy-colour = Farthest copy colour

layers-nearest-copy-alpha-hex = Nearest copy alpha (hex)

layers-farthest-copy-alpha-hex = Farthest copy alpha (hex)

layers-blur-where-a-line-has = Default blur for lines without one

layers-preview-on-video = Preview on video

layers-build-layers = Build layers

layers-cancel = Cancel
