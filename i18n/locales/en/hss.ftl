hss-not-saved = Not saved: a .hss can’t hold everything in this file. The file on disk is unchanged.

hss-not-saved-read-only = Not saved: this file is read-only. The file on disk is unchanged.

hss-not-saved-other-format = Not saved: a .hss document saves only as .hss. Use Export for other formats.

hss-not-saved-file = Not saved: { $file } couldn’t be written. The .hss file on disk is unchanged.

hss-not-saved-unreadable = Not saved: HikariSub couldn’t read the new .hss text back. The file on disk is unchanged.

hss-not-saved-no-ids = Not saved: the system gave no random numbers for the ids of the new lines. The file on disk is unchanged.

hss-path-not-in-file = These paths can’t be written in a .hss file, so other people won’t get them:

hss-files-out-of-reach = From its new folder, the .hss file can’t reach these files, so what they hold will be missing when it’s opened again:

hss-lost-included-line = Line { $line } comes from an included file, so it can’t be changed or removed here.

hss-lost-karaoke-line = Line { $line } belongs to a karaoke block, so it can’t be changed here.

hss-lost-group = Line { $line } is in a group in a way a .hss file can’t hold.

hss-lost-line = Line { $line } wouldn’t read back the same.

hss-lost-included-order = Lines from included files were moved.

hss-lost-included-style = The style { $name } comes from an included file, so it can’t be removed here.

hss-lost-style = The style { $name } wouldn’t read back the same.

hss-lost-twin-style = Two styles are named { $name }, and a .hss file can hold only one. Rename or delete one of them.

hss-lost-style-order = The order of the styles can’t be kept.

hss-lost-property = The script property { $name } can’t be kept.

hss-lost-fonts = Attached fonts or graphics can’t be kept.

hss-lost-section = The section { $name } can’t be kept.

hss-lost-record = This text can’t be kept: { $name }

hss-lost-more = { $count ->
    [one] and { $count } more
   *[other] and { $count } more
}

hss-locked-lines = An included file or a karaoke block holds these lines, so they stay as they are:

hss-saved = Saved { $file }

hss-players-cant-open-hss = Players can’t open .hss files.

hss-export-as = Export as…

hss-always-write-an-ass = Always write an .ass too

hss-saved-without-ass = Saved { $file }, but not { $ass }

hss-ass-is-another-file = { $ass } wasn’t made from a .hss file, so it stays as it is. Rename or move it to have an .ass written here.

hss-ass-was-changed = { $ass } was changed in another program, so it stays as it is.

hss-ass-not-written = { $ass } couldn’t be written. If there was one before, it is unchanged.

hss-making-lines = { $count ->
    [one] Making { $count } line…
   *[other] Making { $count } lines…
}

hss-stop-making-lines = Cancel

hss-ass-not-made = The file has a problem in line { $line } of { $file }.

hss-convert-title = Convert to .hss

hss-convert-makes-beside = This makes { $hss } beside { $ass } and opens it.

hss-convert-makes = This makes { $hss } and opens it.

# Follows hss-convert-makes or hss-convert-makes-beside.
hss-convert-looks-same = The subtitles look the same.

# Follows hss-convert-makes or hss-convert-makes-beside. The list under it has hss-convert-readings.
hss-convert-looks-same-otherwise = The subtitles look the same, except for the readings below.

hss-convert-changes = What changes

hss-convert-notes = { $count ->
    [one] { $count } QC note is kept as a note
   *[other] { $count } QC notes are kept as notes
}

hss-convert-groups = { $count ->
    [one] { $count } group gets its own place in the file
   *[other] { $count } groups get their own place in the file
}

# Readings are the small text over karaoke syllables. An .ass file writes them after |, and # for one more highlight.
hss-convert-readings = { $count ->
    [one] { $count } karaoke line no longer shows its readings (|) and highlight marks (#) as text on the video
   *[other] { $count } karaoke lines no longer show their readings (|) and highlight marks (#) as text on the video
}

hss-convert-left-behind = What isn’t carried over

hss-convert-everything = Everything is carried over.

hss-convert-hidden-style = An earlier style with the name { $name }, which a later one replaces

hss-convert-file = Attached file { $name }, which can’t be read

hss-convert-local-path = { $path }, as a .hss file can’t hold a full path

hss-convert-unreachable = { $path }, which can’t be reached from the folder of the .hss

hss-convert-unused-extradata = Aegisub’s extra data that no line uses

hss-convert-section = Section { $name }

hss-convert-project-key = Project setting { $name }

hss-convert-hikari-section = What an older HikariSub kept in its own section

hss-convert-scripts = Scripts that can load when you open the .hss again

hss-convert-scripts-ask = HikariSub asks before it runs one, unless you already allowed it.

hss-convert-delete = Delete { $ass } afterwards

hss-convert-commit = Commit both changes together: “{ $message }”

hss-convert-commit-message = Convert { $ass } to { $hss }

hss-convert-commit-only = Only these two files are committed. Everything else stays as it is.

hss-convert-not-committed = Nothing was committed.

hss-convert-convert = Convert

hss-convert-other-name = Choose another name…

hss-converted = Converted to { $hss }

hss-convert-ass-stays = { $ass } is still in the folder.

hss-convert-ass-changed = { $ass } isn’t the file HikariSub last read, so it wasn’t deleted.

hss-convert-not-confirmed = The disk didn’t confirm that { $hss } is stored, so { $ass } wasn’t deleted.

hss-file-appeared = Another program made this file meanwhile, so nothing was written.

hss-convert-same-file = { $hss } is a link to { $ass }, so nothing was written. Choose another name.

hss-convert-ass-not-deleted = { $ass } couldn’t be moved to the trash, so it is still in the folder.

hss-not-converted = This file couldn’t be converted. Nothing was written.

hss-convert-is-hss = This file is a .hss already

hss-convert-only-ass = Only an .ass file can be converted

hss-offer = A HikariSub Source file (.hss) keeps karaoke, effects, notes and groups as they are, and works well with Git.

hss-offer-convert = Convert to .hss…

hss-offer-not-now = Not now

hss-bar-newer = { $file } was made by a newer HikariSub, so it is open read-only.

hss-bar-feature = { $file } uses “{ $name }”, which this HikariSub doesn’t know. It is open read-only and can’t be exported.

hss-bar-errors = { $count ->
    [one] { $file } has { $count } error, so it is open read-only.
   *[other] { $file } has { $count } errors, so it is open read-only.
}

hss-bar-show-problems = Show problems

hss-bar-save-copy = Save a copy…

hss-bar-templates = { $count ->
    [one] This file has { $count } template that hasn’t run on this computer, so its lines are missing.
   *[other] This file has { $count } templates that haven’t run on this computer, so their lines are missing.
}

# A graph is a node effect
hss-bar-graphs = { $count ->
    [one] This file has { $count } graph with Lua code that hasn’t run on this computer, so its lines are missing.
   *[other] This file has { $count } graphs with Lua code that haven’t run on this computer, so their lines are missing.
}

hss-bar-templates-waiting = { $count ->
    [one] This file has { $count } template that needs your permission to run.
   *[other] This file has { $count } templates that need your permission to run.
}

hss-bar-graphs-waiting = { $count ->
    [one] This file has { $count } graph with Lua code that needs your permission to run.
   *[other] This file has { $count } graphs with Lua code that need your permission to run.
}

hss-bar-templates-and-graphs = This file has templates and graphs with Lua code that haven’t run on this computer, so their lines are missing.

hss-bar-templates-and-graphs-waiting = This file has templates and graphs with Lua code that need your permission to run.

hss-bar-run-templates = Run templates

hss-bar-run-graphs = Run graphs

hss-bar-run-templates-and-graphs = Run templates and graphs

hss-run-lua-title = Run this file’s Lua code?

hss-run-lua-text = Run it only if you trust where the file comes from.

hss-copy-saved = Saved a copy as { $file }

hss-copy-stays-open = This tab still shows { $file }.

hss-copy-over-open = This file is open in a tab, so it wasn’t replaced. Choose another name.

hss-copy-not-written = The copy couldn’t be written. If there was a file with this name before, it is unchanged.

hss-problem-include-cycle = Included files include each other.

hss-problem-not-utf8 = This file isn’t UTF-8 text.

hss-problem-too-large = This is larger than a .hss file can be.

hss-problem-first-line = The first line must be “HikariSub Source 1”.

hss-problem-newer-version = A newer version of HikariSub made this file.

hss-problem-unknown-feature = This file needs “{ $name }”, which this version of HikariSub doesn’t have.

hss-problem-text-format = This version of HikariSub can’t read text of the kind “{ $name }”.

hss-problem-git-conflict = A Git conflict isn’t solved here.

hss-problem-syntax = This line isn’t written as a .hss file needs it.

hss-problem-needs-value = “{ $key }” needs a value.

hss-problem-no-body = “{ $key }” takes its value on the same line.

hss-problem-id = “{ $value }” isn’t an id.

hss-problem-same-id = The id { $id } is used twice.

hss-problem-no-such-id = “{ $key }” names { $id }, which isn’t in the file.

hss-problem-repeated = “{ $key }” is here twice.

hss-problem-time = “{ $value }” isn’t a time.

hss-problem-negative-time = The time { $value } can’t be negative.

hss-problem-value = “{ $value }” isn’t a value for “{ $key }”.

hss-problem-missing = “{ $key }” is missing.

hss-problem-same-style = Two styles are named { $name }.

hss-problem-same-plugin = The plugin { $name } has two blocks.

hss-problem-default-editions = Only one edition can be the default.

hss-problem-two-effects = Another block already makes lines from the line { $id }, so this one doesn’t. Bake that one first to use both.

hss-problem-two-effects-on-line = Another block already makes lines from line { $line }, so this one doesn’t. Bake that one first to use both.

hss-problem-chapter-parent = This chapter can’t be in the chapter that it names.

hss-problem-chapter-end = This chapter needs an end, because its edition is ordered.

hss-problem-syllable-order = This syllable starts before the one above it.

hss-problem-syllable-end = This syllable starts after the end of its karaoke.

hss-problem-empty-end = “{ $key }” ends with an empty line.

hss-problem-no-text = This line has no text.

hss-problem-text-last = The text must be there once, after everything else.

hss-problem-unknown = HikariSub doesn’t know “{ $name }”.

hss-problem-playres = This file has another script resolution than the one that includes it.

hss-problem-chapters-dropped = The chapters of this included file aren’t used.

hss-problem-change-without-line = This change has no generated line any more, so it isn’t used. It is still in the file.

hss-problem-script-path = An ASS file can’t name { $file }, so the script was left out.

hss-problem-script-found = The script { $file } was found beside the file.

# Why a template, graph, effect or motion block made no Lines, after “Couldn’t make lines · ”
hss-failure-lua = Its Lua isn’t allowed to run yet

hss-failure-stopped = Stopped

hss-failure-not-supported = This version of HikariSub can’t make its lines

hss-failure-frame-times = Needs the frame times of a video

hss-failure-too-many-lines = Makes too many lines. Lower its loop, or use it on fewer syllables.

hss-failure-field = “{ $key }” is missing or can’t be used

hss-failure-too-many-frames = Too many frames for one line, or it ends too late

hss-failure-gradient-points = Needs “from” and “to” at two different points

hss-generated-lines = Generated lines

# { $line } is the number of the source line
hss-bake-bar = This line is made from line { $line }.

hss-bake-bar-edit = Edit line { $line }

# Keeps the line generated and stores the change beside its source
hss-bake-bar-change = Change only this line

# In the place of “Change only this line” after Delete: it does so at once
hss-bake-bar-leave-out = Leave only this line out

hss-bake-bar-bake = Bake into ordinary lines

hss-generated-bake = Bake

hss-generated-bake-all = Bake all

hss-generated-reroll = Reroll

hss-generated-reroll-all = Reroll all

hss-reroll-previews = Reroll…

hss-reroll-title = Reroll

hss-reroll-choose = Choose the look you like best. Escape keeps the one you have.

hss-reroll-try = Try { $number }

# In the place of a picture that isn’t there yet
hss-reroll-making = Making…

# Said instead of a small picture of how generated lines will look
hss-picture-not-drawn = The picture of these lines can’t be drawn.

hss-reroll-six-more = Six more

hss-reroll-also-changes = { $count ->
    [one] { $count } other line shares this effect and changes with it.
   *[other] { $count } other lines share this effect and change with it.
}

hss-reroll-all-alike = Every try looks the same: random numbers don’t change this line.

hss-gallery-open = Karaoke templates…

hss-gallery-title = Karaoke templates

hss-gallery-this-file = In this file

hss-gallery-yours = Your templates

hss-gallery-shipped = From HikariSub

hss-gallery-plugins = From plugins

hss-gallery-of-style = Templates of the style { $style }

hss-gallery-in-use = In use

hss-gallery-keeps = { $style } has these templates now.

hss-gallery-changes = { $count ->
    [one] Apply gives them to the style { $style }: { $count } karaoke line changes.
   *[other] Apply gives them to the style { $style }: { $count } karaoke lines change.
}

hss-gallery-replaces = { $count ->
    [one] { $count } template it has now is replaced.
   *[other] { $count } templates it has now are replaced.
}

hss-gallery-removes-graphs = { $count ->
    [one] { $count } graph for this karaoke is removed: { $names }.
   *[other] { $count } graphs for this karaoke are removed: { $names }.
}

hss-gallery-stays = { $count ->
    [one] { $count } template for other styles too, or from an included file, stays.
   *[other] { $count } templates for other styles too, or from an included file, stay.
}

hss-gallery-graphs-stay = { $count ->
    [one] { $count } graph stays and also makes lines from this karaoke.
   *[other] { $count } graphs stay and also make lines from this karaoke.
}

hss-gallery-apply = Apply

hss-gallery-loop = Loop the line

hss-gallery-save-ask = Save to your templates…

hss-gallery-save = Save

hss-gallery-name = Name

hss-gallery-name-empty = Give it a name.

hss-gallery-name-taken = One of your templates has this name already.

hss-gallery-not-saved = It couldn’t be saved in your settings folder.

hss-gallery-delete-ask = Delete…

hss-gallery-delete = Delete

hss-gallery-delete-title = Delete this template?

hss-gallery-delete-text = “{ $title }” is taken out of your templates. Files that use it keep theirs.

hss-gallery-not-deleted = It couldn’t be deleted.

hss-gallery-holds-lua = This one holds Lua code from someone else, so it hasn’t run yet.

hss-gallery-run-ask = Run and show…

hss-gallery-run = Run and show

hss-gallery-run-title = Run this template’s Lua code?

hss-gallery-run-text = Run “{ $title }” only if you trust where it comes from.

hss-gallery-no-karaoke = This file has no karaoke line

# The undo step of applying a template from the gallery
hss-gallery-step = Apply karaoke templates

hss-generated-remove = Remove effect

hss-generated-undo = Undo

hss-change-line = Change only this line

# In the menu of a generated line: opens a window
hss-change-line-menu = Change only this line…

# { $line } is the number of the source line
hss-change-stays = Line { $line } makes this line. Your change stays when its lines are made again.

hss-change-text = Text

hss-change-start = Start

hss-change-end = End

hss-change-layer = Layer

hss-change-style = Style

# The button that applies what was typed
hss-change-apply = Change

hss-change-leave-out = Leave this line out

# Undo step
hss-change-step-leave-out = Leave one generated line out

hss-undo-this-change = Undo this change

# Takes back every change the user made in single lines that this line makes, also the lines left out
hss-undo-its-changes = Undo changes in its generated lines

hss-change-not-ready = Not changed: the lines aren’t made yet. Try again when they are.

hss-change-moved = Not changed: the lines were made again since, and this is a different one now. Try again on the line you mean.

hss-change-stale = Not changed: the line is a different one now. Close this window and open it again.

hss-change-no-place = This line can’t be changed on its own: what makes it doesn’t say what it is for. Bake it instead.

# Changes the user made in single generated lines
hss-changes-left-out =
    { $count ->
        [one] { $count } change of a generated line went away with it. Undo brings it back.
       *[other] { $count } changes of generated lines went away with them. Undo brings them back.
    }

hss-edit-gradient = Edit gradient…

hss-edit-layers = Edit layers…

hss-edit-motion = Edit motion…

hss-edit-graph = Edit node graph…

hss-edit-template = Edit template…

hss-remove-gradient = Remove gradient

hss-remove-layers = Remove layers

hss-remove-frames = Remove frames

hss-remove-motion = Remove motion

hss-bar-ass-was-changed = { $ass } was changed in another program. Making its lines again would lose those changes.

hss-bar-bake-the-edits = Bake the edits

hss-bar-make-them-again = Make them again…

hss-make-the-lines-again = Make the lines again?

hss-changes-in-the-ass-are-lost = The changes in { $ass } are lost.

hss-make-them-again = Make them again

hss-baked-lines = { $count ->
    [one] Baked { $count } line
   *[other] Baked { $count } lines
}

# Shown under “Baked 97 lines”
hss-baked-left = { $count ->
    [one] The lines of { $count } source stay generated: they aren’t made yet, or an included file has the source.
   *[other] The lines of { $count } sources stay generated: they aren’t made yet, or an included file has the source.
}

# Shown under “Baked 97 lines” after “Bake the edits”. { $ass } is the .ass file that was edited
hss-edits-left-in-includes = { $count ->
    [one] The lines of { $count } source weren’t baked, because an included file has it. If you changed them in { $ass }, those changes are lost when { $ass } is written again.
   *[other] The lines of { $count } sources weren’t baked, because included files have them. If you changed them in { $ass }, those changes are lost when { $ass } is written again.
}

hss-hide-in-the-preview = Hide in the preview

hss-update-rules = Update rules

hss-update-rules-title = Update the rules?

hss-update-rules-text = Generated lines may look a little different. You can undo this.

hss-generated-included = Not baked: line { $line } comes from an included file. Bake it in that file.

hss-generated-nothing = Nothing changed: line { $line } has no generated lines.

hss-generated-nothing-to-bake = Nothing changed: this file has no generated lines.

hss-generated-not-ready = Not baked: some of the generated lines aren’t made yet. Nothing was changed.

hss-generated-read-only = This file is read-only.

hss-generated-no-seed = Nothing changed: the system gave no random numbers.

hss-only-in-hss = Only a .hss file has these.

hss-generated-none = This file has nothing that makes lines.

hss-generated-none-selected = The selected lines have nothing to do this with.

hss-rules-are-newest = This file already has this version’s rules.

hss-edits-not-baked = Couldn’t bake the edits

hss-file-and-ass-are-unchanged = The .hss and the .ass are unchanged.
hss-bar-no-include = { $file } can’t be found, so its lines and styles are missing here.

hss-bar-include-unused = { $file } can’t be used, so its lines and styles are missing here. { $why }

hss-bar-find-file = Find file…

hss-bar-remove-include = Remove from this file

hss-include-not-changed = Nothing was changed. { $why }

hss-include-must-be-inside = Included files must be in the project folder.

hss-include-stale = The document changed meanwhile. Try again.

# A line group of a .hss file whose lines aren't all next to each other
hss-problem-group-split = “{ $name }” is split.

# Brings the parts of a split line group together
hss-move-together = Move together

hss-step-find-include = Find an included file

hss-step-remove-include = Remove an included file

hss-problem-unreadable = This file can’t be read.

hss-problem-no-file = There is no file { $file }.

hss-problem-full-path = { $file } is a full path. A .hss names its files from its own folder.

hss-problem-outside = { $file } is outside the project folder, so it isn’t read.

hss-problem-not-a-file = { $file } isn’t a file.

hss-problem-includes-too-large = The included files are too many or too large.

hss-problem-id-in-two-files = { $first } and { $second } both have the id { $id }.

hss-bar-other-frames = This video has { $now } frames. The subtitles were timed to one with { $was }.

hss-bar-other-rate = This video has { $now } frames per second. The subtitles were timed to one with { $was }.

hss-bar-other-length = This video is { $now } long. The subtitles were timed to one of { $was }.

hss-bar-use-this-video = Use this video

hss-bar-open-another-video = Open another video…

hss-bar-local-video = { $file } is outside the project folder. HikariSub remembers it on this computer only, not in the file.

hss-bar-choose-another-video = Choose another video…

hss-compile-warning = Warning: { $text }

hss-compile-no-format = HikariSub can’t tell the format from the name { $file }. Name it with --format.

hss-compile-only-for-ass = { $option } works only for ASS.

hss-compile-over-its-source = The .hss is made of this file, so it wasn’t replaced. Choose another name.

hss-compile-not-written = This file couldn’t be written. If there was one before, it is unchanged.

hss-compile-names-no-video = This block needs the frame times of a video. Name the video in the header of the .hss, as in “video: ep01.mkv”, or export the file from HikariSub.

hss-compile-video-unread = This block needs the frame times of { $video }, which can’t be read. Correct the “video:” in the header of the .hss, or export the file from HikariSub.

hss-problem-cant-make-lines = HikariSub can’t make lines from this block yet.

hss-problem-lua-not-allowed = This block runs Lua that hasn’t been allowed for this file.

hss-problem-lines-stopped = Making the lines of this block was stopped.

hss-problem-no-frame-times = This block needs the frame times of a video. Open the video of this file.

hss-problem-bad-field = The “{ $field }” of this block is missing or can’t be used.

hss-problem-script = This block’s script failed: { $text }

hss-problem-file-changed = { $file } isn’t the file that this .hss was saved with.

hss-problem-font-not-found = The font “{ $name }” isn’t in this file, its video or on this computer, so its text was measured with another font.

hss-problem-video-not-read = { $video } can’t be read, so the fonts attached to it weren’t used. Correct the “video:” in the header of the .hss.

hss-effect-not-split = Not split into frames

hss-effect-other-generator = Another effect or a graph already makes lines from one of these. Bake or remove it first.

hss-effect-not-a-line = Karaoke, included lines and group names can’t have an effect.

hss-effect-not-saved = The effect can’t be added to this file.

hss-slow-to-play = { $count ->
    [one] Slow to play: { $count } line
   *[other] Slow to play: { $count } lines
}

hss-slow-menu = Slow to play

hss-slow-detail = { $ms } ms a frame, { $budget } available

hss-slow-looking = Looking for quicker settings…

hss-slow-nothing-quicker = No setting makes it quicker

hss-slow-ignore = Don’t warn about this line

hss-quicker-way = { $change }: { $ms } ms less a frame

hss-quicker-strips = Strips { $to } wide instead of { $from }

hss-quicker-spacing = Mask lines { $to } apart instead of { $from }

hss-quicker-glows = { $to ->
    [one] { $to } glow instead of { $from }
   *[other] { $to } glows instead of { $from }
}

hss-quicker-shadow = { $to ->
    [one] Shadow in { $to } step instead of { $from }
   *[other] Shadow in { $to } steps instead of { $from }
}

hss-quicker-shadow-steps = { $to ->
    [one] Shadow in { $to } step
   *[other] Shadow in { $to } steps
}

hss-quicker-loop = { $to ->
    [one] The template’s loop runs once instead of { $from } times
   *[other] The template’s loop runs { $to } times instead of { $from }
}

hss-quicker-named-loop = { $to ->
    [one] The loop “{ $name }” runs once instead of { $from } times
   *[other] The loop “{ $name }” runs { $to } times instead of { $from }
}

hss-quicker-copies = { $to ->
    [one] The node “{ $node }” makes { $to } copy instead of { $from }
   *[other] The node “{ $node }” makes { $to } copies instead of { $from }
}

hss-quicker-bar = Preview: { $change }. A frame takes { $ms } ms instead of { $before } ms.

hss-quicker-bar-others = { $count ->
    [one] It also changes { $count } other source line.
   *[other] It also changes { $count } other source lines.
}

hss-quicker-use = Use it

hss-quicker-step = Make lines quicker to play

hss-quicker-stale = The document changed meanwhile. Try again.

hss-problem-row-and-column = Row { $row }, column { $column }

hss-problem-in-line = in line { $line }

hss-problem-before-line = before line { $line }

hss-problem-after-line = after line { $line }

hss-problem-include-has-error = { $file } has an error in row { $row }, column { $column }.

hss-problem-file-unreadable = { $file } can’t be read.

hss-problem-id-missing = The id is missing.

hss-problem-time-missing = The time is missing.

hss-copy-effect = Copy effect

hss-paste-effect = Paste effect

hss-effect-copied = Copied the effect of line { $line }

hss-no-effect-copied = Copy a line’s effect first

hss-effect-pasted = { $count ->
    [one] Pasted the effect on { $count } line
   *[other] Pasted the effect on { $count } lines
}

hss-effect-not-pasted = Effect not pasted

hss-effect-replaced = { $count ->
    [one] { $count } line had another effect, which was replaced.
   *[other] { $count } lines had another effect, which was replaced.
}

hss-effect-outside-track = { $count ->
    [one] The motion data doesn’t cover { $count } line.
   *[other] The motion data doesn’t cover { $count } lines.
}

hss-effect-unfit = { $count ->
    [one] { $count } line can’t have it: effects are for ordinary lines, templates for karaoke.
   *[other] { $count } lines can’t have it: effects are for ordinary lines, templates for karaoke.
}

hss-effect-is-there = These lines have it already.
