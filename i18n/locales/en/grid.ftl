grid-grid = Grid

grid-editing = Editing: { $arg1 }

grid-no-document-open = No document open

grid-bake-animations = Bake animations

grid-show-subtitles-preview = Show subtitles preview

grid-filtering = Filtering

grid-filter-after-loading-subtitles = Filter after loading subtitles

grid-reverse-filtering = Reverse filtering

grid-do-not-reset-previous-filtering = Do not reset previous filtering

grid-hide-lines-with-styles = Hide lines with styles

grid-start-time = Start time

grid-style = Style

grid-filter-hides-selected-lines = Filter hides selected lines

grid-hide-comments = Hide comments

grid-show-unconfirmed = Show unconfirmed

grid-show-untranslated = Show untranslated

grid-filter = Filter

grid-turn-off-filtering = Turn off filtering

grid-ignore-filtering-in-some-actions = Ignore filtering in some actions

grid-hide-empty-columns = Hide empty columns

grid-reset-column-widths = Reset column widths

grid-copy-columns = Copy columns

grid-paste-columns = Paste columns

grid-select-a-line-first = Select one or more lines first

grid-the-clipboard-has-no-text = No text on the clipboard to paste

grid-delete-text = Delete text

grid-before = Before

grid-after = After

grid-before-at-video-time = Before, at video time

grid-after-at-video-time = After, at video time

grid-before-at-video-frame-time = Before, at video frame time

grid-after-at-video-frame-time = After, at video frame time

grid-duplicate-line-s =
    { $count ->
        [one] Duplicate line
       *[other] Duplicate { $count } lines
    }

grid-paste-special = Paste special

grid-paste-translation-from-a-file = Paste translation from a file…

grid-join = Join

grid-keep-first = Keep first

grid-keep-last = Keep last

grid-split = Split

grid-at-video-time = At video time

grid-into-frames = Into frames

grid-into-characters = Into characters

grid-into-words = Into words

grid-by-wraps = By wraps

grid-typesetting = Typesetting

grid-interpolate-across-lines = Interpolate across lines…

grid-select-at-least-three-lines = Select at least three lines: the first, the last and the lines between them.

grid-fills-the-lines-between-the = Interpolates tag values across the lines between the first and last selected lines

grid-swap-lines = Swap lines

grid-make-times-continuous = Make times continuous

grid-with-the-previous-line = With the previous line

grid-with-the-next-line = With the next line

grid-convert-aegisub-folds-to-line = Convert Aegisub folds to line groups

grid-select-lines-visible-on-video = Select lines visible on video

grid-translation-matching = Translation matching

grid-delete-line-s =
    { $count ->
        [one] Delete line
       *[other] Delete { $count } lines
    }

grid-no-lines-match-the-filter = No lines match the filter

# %1 is the translated lines; %n all the lines that aren't comments.
grid-of-line-s-translated =
    { $count ->
        [one] { $arg1 } of { $count } line translated
       *[other] { $arg1 } of { $count } lines translated
    }

grid-line-group-description = Line group description

grid-rename = Rename

grid-add-description = Add description

grid-aegisub-folds = Aegisub folds

grid-this-file-has-aegisub-folds =
    { $count ->
        [one] This file has { $count } Aegisub fold.
       *[other] This file has { $count } Aegisub folds.
    }

grid-convert-to-line-groups = Convert to line groups

grid-aegisub-folds-became-line-groups =
    { $count ->
        [one] { $count } Aegisub fold became a line group.
       *[other] { $count } Aegisub folds became line groups.
    }

grid-folds-were-skipped-they-overlap =
    { $count ->
        [one] { $count } fold was skipped because it overlaps a line group or isn’t paired.
       *[other] { $count } folds were skipped because they overlap a line group or aren’t paired.
    }

grid-this-would-leave-lines-outside = This would leave lines outside their line group

grid-nothing-was-changed = Nothing was changed.

grid-this-would-break-the-line = This would break the line group “{ $arg1 }”.

grid-nothing-was-changed-remove-the = Nothing was changed. Removing the group deletes its description line. Remove it and try again, or cancel.

grid-cancel = Cancel

grid-line-group = Line group

grid-columns = Columns

grid-add-selected-line-s =
    { $count ->
        [one] Add selected line
       *[other] Add { $count } selected lines
    }

grid-copy-line-group = Copy line group

grid-select-the-group-s-lines = Select the group’s lines

grid-change-description = Change description…

grid-ungroup = Ungroup

grid-insert = Insert

grid-make-line-group = Make line group

grid-cut = Cut

grid-remove-group = Remove group

grid-subtitle-lines = Subtitle lines

grid-line = Line { $arg1 }

# disambiguation: A plugin's mark on a Grid row: the plugin's name, then what the mark means
grid-text-9c9b054a = { $arg1 }: { $arg2 }

grid-layer = Layer

grid-end-time = End time

grid-actor = Actor

grid-speaker = Speaker

grid-left-margin = Left margin

grid-right-margin = Right margin

grid-vertical-margin = Vertical margin

grid-effect = Effect

# A Line's place in the work, a column of .hss files with the five values below
grid-status = Status

grid-status-draft = Draft

grid-status-translated = Translated

grid-status-edited = Edited

grid-status-checked = Checked

grid-status-final = Final

# The menu with a line's speaker, status, forced and sound description marks, in .hss files
grid-line-details = Line details

grid-set-style = Set style

grid-set-style-ask = Set style…

grid-show-notes = Show notes

grid-speaker-ask = Speaker…

grid-line-speaker = Who speaks the selected lines

grid-new-speaker = New speaker…

grid-uses-the-actor = Uses the actor

# A subtitle that is shown even with subtitles turned off
grid-forced = Forced

# A line that describes a sound, for viewers who can't hear it
grid-sound-description = Sound description

grid-show-only = Show only

grid-show-all-lines = Show all lines

# $values: the statuses that are shown, such as "Draft, Edited"
grid-shown-statuses = Status: { $values }

# $values: the speakers whose lines are shown
grid-shown-speakers = Speaker: { $values }

# $filter: one of the two texts above
grid-stop-showing-only = Turn off “{ $filter }”

# The kanji line of a karaoke block, before its style's name
grid-karaoke-kanji = Kanji

grid-text-de40cea7 = Text

grid-text-without-tags = Text without tags

grid-text-into-original = Text into original

grid-text-into-translation = Text into translation

grid-start-tag-block = Start tag block

grid-clip-clip-or-iclip = Clip (\clip or \iclip)

grid-only-these-tags = Only these tags

grid-changed = changed

grid-changed-saved = changed, saved

grid-unconfirmed = unconfirmed

grid-bookmarked = bookmarked

grid-qc-note-s =
    { $count ->
        [one] { $count } QC note
       *[other] { $count } QC notes
    }

grid-note-s =
    { $count ->
        [one] { $count } note
       *[other] { $count } notes
    }

# Said for a line that belongs to an included file
grid-read-only = read-only

grid-marked-by = marked by { $arg1 }

grid-uncommitted = uncommitted

grid-runs-not-placed = runs not placed

grid-selected-hidden =
    { $count ->
        [one] { $count } selected, { $arg1 } hidden
       *[other] { $count } selected, { $arg1 } hidden
    }

grid-selected =
    { $count ->
        [one] { $count } selected
       *[other] { $count } selected
    }

grid-original-text = Original text

grid-l = L.

grid-start = Start

grid-end = End

grid-left = Left

grid-right = Right

grid-vert = Vert.

grid-cps = CPS

grid-wraps = Wraps

grid-translation = Translation

grid-characters-per-second = Characters per second

grid-line-wraps = Line wraps

grid-fold-generated-lines = Fold generated lines

# A switch in the Grid's header, on while the lines that templates, graphs and effects make are shown
grid-show-generated-lines = Show generated lines

grid-generated-lines =
    { $count ->
        [one] { $count } generated line
       *[other] { $count } generated lines
    }

# In the Text cell of a generated line that has no words
grid-drawing = Drawing

grid-folded = folded

grid-unfolded = unfolded

grid-paste-the-clipboard-into-these-a30b0dbe = Paste into these columns of the selected line

grid-paste-the-clipboard-into-these-bf955ccc = Paste into these columns of the { $arg1 } selected lines

grid-columns-to-copy-from-the-e239d240 = Columns to copy from the selected line

grid-columns-to-copy-from-the-3dde3264 = Columns to copy from the { $arg1 } selected lines

grid-tags = Tags

grid-paste-puts-each-tag-into = Pasting puts each tag into the start block and replaces any existing tag of the same kind.

grid-select-all = Select all

grid-none = None

grid-paste = Paste

grid-copy = Copy

grid-at-tag-blocks = At tag blocks

grid-every-n-frames-or-seconds = Every N frames or seconds…

grid-split-every = Split every

grid-every = Every

grid-piece-length = Piece length

grid-frames = Frames

grid-seconds = Seconds

grid-unit = Unit

grid-frames-need-a-video = Requires an open video.

grid-no-line-is-longer-than-a-piece = No selected line is longer than one piece.

grid-save-audio-of-selected-lines = Save audio of selected lines…

grid-snap-to-the-scene = Snap to the scene

grid-error-s =
    { $count ->
        [one] { $count } error
       *[other] { $count } errors
    }

grid-warning-s =
    { $count ->
        [one] { $count } warning
       *[other] { $count } warnings
    }

grid-info =
    { $count ->
        [one] { $count } info
       *[other] { $count } info
    }

grid-hint-s =
    { $count ->
        [one] { $count } hint
       *[other] { $count } hints
    }

# disambiguation: A Grid row's problems: how many, then of each severity
grid-problem-s-cd0372f4 =
    { $count ->
        [one] { $count } problem: { $arg1 }
       *[other] { $count } problems: { $arg1 }
    }

grid-filter-the-grid = Filter the Grid

grid-move-lines-up = Move lines up

grid-move-lines-down = Move lines down

grid-delete-text-keep-tags = Delete text, keep tags

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-show = Tags in the Grid: Show

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-replace = Tags in the Grid: Replace with symbol

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-hide = Tags in the Grid: Hide

grid-as-karaoke = As karaoke

grid-by-karaoke-syllables = By karaoke syllables

grid-keep-layout = Keep layout

grid-open-a-subtitle-file-to-start = Open a subtitle file to start editing.

grid-clear-or-adjust-the-active-filter = Clear or adjust the active filter to show lines.

# $name is a branch, a tag or a commit
grid-marks-since = Marks: { $name }
grid-stop-marks-since = Mark changes since the last commit instead of { $name }

# At the end of a line in a .hss while its template, graph or effect runs
grid-making-lines = Making…

# At the end of a line in a .hss after the user stopped its template, graph or effect
grid-stopped-making-lines = Stopped

# At the end of a line in a .hss: how many lines were made from it, and what made them, as in “52 · template syl”
grid-made-lines = { $count } · { $by }

# At the end of a line in a .hss when no lines could be made from it. $reason is a short sentence
grid-couldnt-make-lines = ! { $reason }

# Tooltip of a line's generated lines after their eye was closed
grid-hidden-in-the-preview = Hidden in preview; still included in exports

# In the menu of a generated line that was changed by hand
grid-undo-this-change = Undo this change

# What made lines, after their number. $class is a template keyword such as “syl”
grid-made-by-template = template { $class }

grid-made-by-graph = graph { $name }

grid-made-by-gradient = gradient

grid-made-by-layers = layers

grid-made-by-frames = frames

grid-made-by-motion = motion

grid-ask-ai-about-selection = Ask AI about selection…
