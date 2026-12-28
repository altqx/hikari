hss-not-saved = Not saved: .hss cannot represent everything in this document. File on disk unchanged.

hss-not-saved-read-only = Not saved: file is read-only.

hss-not-saved-other-format = Not saved: a .hss document saves only as .hss. Use Export for other formats.

hss-not-saved-file = Not saved: couldn’t write { $file }. File on disk unchanged.

hss-not-saved-unreadable = Not saved: couldn’t verify the generated .hss output. File on disk unchanged.

hss-not-saved-no-ids = Not saved: couldn’t generate ids for new lines. File on disk unchanged.

hss-path-not-in-file = These paths can’t be stored in .hss and won’t travel with the file:

hss-files-out-of-reach = From its new folder, this .hss file can’t reach these linked files, so their content will be missing on reopen:

hss-lost-included-line = Line { $line } comes from an included file, so it can’t be changed or removed here.

hss-lost-karaoke-line = Line { $line } belongs to a karaoke block, so it can’t be changed here.

hss-lost-group = Line { $line } has a group structure that .hss cannot represent.

hss-lost-line = Line { $line } would change on reload.

hss-lost-included-order = Lines from included files were moved.

hss-lost-included-style = The style { $name } comes from an included file, so it can’t be removed here.

hss-lost-style = Style “{ $name }” would change on reload.

hss-lost-twin-style = Duplicate style “{ $name }”: .hss allows only one. Rename or delete one.

hss-lost-style-order = Style order can’t be preserved.

hss-lost-property = Script property “{ $name }” can’t be preserved.

hss-lost-fonts = Attached fonts and graphics can’t be preserved.

hss-lost-section = Section “{ $name }” can’t be preserved.

hss-lost-record = Can’t preserve: { $name }

hss-lost-more = { $count ->
    [one] and { $count } more
   *[other] and { $count } more
}

hss-locked-lines = Skipped these lines because an included file or karaoke block owns them:

hss-saved = Saved { $file }

hss-players-cant-open-hss = Players can’t open .hss files.

hss-export-as = Export as…

hss-always-write-an-ass = Always write an .ass too

hss-saved-without-ass = Saved { $file }, but not { $ass }

hss-ass-is-another-file = { $ass } wasn’t generated from a .hss file, so it was left unchanged. Rename or move it to write a compiled .ass here.

hss-ass-was-changed = { $ass } was modified externally, so it was left unchanged.

hss-ass-not-written = Couldn’t write { $ass }. Any existing file is unchanged.

hss-making-lines = { $count ->
    [one] Making { $count } line…
   *[other] Making { $count } lines…
}

hss-stop-making-lines = Cancel

hss-ass-not-made = Row { $row } of { $file }: { $why }

hss-convert-title = Convert to .hss

hss-convert-makes-beside = Creates { $hss } beside { $ass } and opens it.

hss-convert-makes = Creates { $hss } and opens it.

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
    [one] { $count } group gets its own block
   *[other] { $count } groups get their own blocks
}

# Readings are the small text over karaoke syllables. An .ass file writes them after |, and # for one more highlight.
hss-convert-readings = { $count ->
    [one] { $count } karaoke line no longer shows its readings (|) and highlight marks (#) as text on the video
   *[other] { $count } karaoke lines no longer show their readings (|) and highlight marks (#) as text on the video
}

hss-convert-left-behind = Not carried over

hss-convert-everything = Everything is carried over.

hss-convert-hidden-style = Duplicate style “{ $name }” overridden by a later definition

hss-convert-file = Unreadable attached file { $name }

hss-convert-local-path = { $path } (.hss does not store absolute paths)

hss-convert-unreachable = { $path } (unreachable from the .hss folder)

hss-convert-unused-extradata = Unused Aegisub extradata

hss-convert-section = Section { $name }

hss-convert-project-key = Project setting { $name }

hss-convert-hikari-section = Legacy HikariSub section data

hss-convert-scripts = Scripts loaded when reopening the .hss

hss-convert-scripts-ask = HikariSub asks before running a script unless already allowed.

hss-convert-delete = Delete { $ass } afterwards

hss-convert-commit = Commit both changes together: “{ $message }”

hss-convert-commit-message = Convert { $ass } to { $hss }

hss-convert-commit-only = Commits only these two files; other changes stay untouched.

hss-convert-not-committed = Nothing was committed.

hss-convert-convert = Convert

hss-convert-other-name = Choose another name…

hss-converted = Converted to { $hss }

hss-convert-ass-stays = { $ass } is still in the folder.

hss-convert-ass-changed = { $ass } changed since it was read, so it wasn’t deleted.

hss-convert-not-confirmed = Couldn’t verify { $hss } was written to disk, so { $ass } wasn’t deleted.

hss-file-appeared = Another program created this file in the meantime; nothing was written.

hss-convert-same-file = { $hss } links to { $ass }; nothing was written. Choose another name.

hss-convert-ass-not-deleted = Couldn’t move { $ass } to trash; it remains in the folder.

hss-not-converted = Couldn’t convert this file. Nothing was written.

hss-convert-is-hss = Already a .hss file

hss-convert-only-ass = Only an .ass file can be converted

hss-offer = A HikariSub Source file (.hss) stores karaoke, effects, notes and groups cleanly in Git-friendly plain text.

hss-offer-mkv = Imported ASS subtitles from { $mkv }. Migrate to a HikariSub Source (.hss) file for Git-friendly karaoke, effects, notes, and groups?

hss-offer-convert = Convert to .hss…

hss-offer-not-now = Not now

hss-bar-newer = { $file } was created by a newer HikariSub and opened read-only.

hss-bar-feature = { $file } uses unsupported feature “{ $name }”. Opened read-only; export is disabled.

hss-bar-errors = { $count ->
    [one] { $file } has { $count } error and opened read-only.
   *[other] { $file } has { $count } errors and opened read-only.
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

hss-copy-over-open = That file is open in another tab and wasn’t replaced. Choose another name.

hss-copy-not-written = Couldn’t write the copy. Any existing file is unchanged.

hss-problem-include-cycle = Circular include between files.

hss-problem-not-utf8 = File is not valid UTF-8.

hss-problem-too-large = File exceeds the maximum .hss size.

hss-problem-first-line = The first line must be “HikariSub Source 1”.

hss-problem-newer-version = Created by a newer version of HikariSub.

hss-problem-unknown-feature = Requires unsupported feature “{ $name }”.

hss-problem-text-format = Unsupported text format “{ $name }”.

hss-problem-git-conflict = Unresolved Git conflict.

hss-problem-syntax = Invalid .hss syntax.

hss-problem-needs-value = “{ $key }” needs a value.

hss-problem-no-body = “{ $key }” takes its value on the same line.

hss-problem-id = “{ $value }” is not a valid id.

hss-problem-same-id = Duplicate id { $id }.

hss-problem-no-such-id = “{ $key }” references missing id { $id }.

hss-problem-repeated = Duplicate field “{ $key }”.

hss-problem-time = “{ $value }” is not a valid time.

hss-problem-negative-time = Time { $value } cannot be negative.

hss-problem-value = Invalid value “{ $value }” for “{ $key }”.

hss-problem-missing = “{ $key }” is missing.

hss-problem-same-style = Duplicate style “{ $name }”.

hss-problem-same-plugin = Plugin “{ $name }” has duplicate blocks.

hss-problem-default-editions = Only one edition can be the default.

hss-problem-two-effects = Another block already generates lines from { $id }. Bake it first to apply both.

hss-problem-two-effects-on-line = Another block already generates lines from line { $line }. Bake it first to apply both.

hss-problem-chapter-parent = A chapter cannot be nested inside itself.

hss-problem-chapter-end = Ordered edition chapters require an end time.

hss-problem-syllable-order = Syllable starts before the previous syllable.

hss-problem-syllable-end = Syllable starts after the karaoke block ends.

hss-problem-empty-end = “{ $key }” ends with an empty line.

hss-problem-no-text = This line has no text.

hss-problem-text-last = Text must appear once, after all other fields.

hss-problem-unknown = Unknown field “{ $name }”.

hss-problem-playres = Script resolution differs from the file that includes it.

hss-problem-chapters-dropped = Chapters from this included file are ignored.

hss-problem-change-without-line = This override no longer matches any generated line and is ignored, though still kept in the file.

hss-problem-script-path = ASS cannot reference { $file }; script omitted.

hss-problem-script-found = The script { $file } was found beside the file.

# Why a template, graph, effect or motion block made no Lines, after “Couldn’t make lines · ”
hss-failure-lua = Lua execution not allowed yet

hss-failure-stopped = Stopped

hss-failure-not-supported = Unsupported by this version of HikariSub

hss-failure-frame-times = Needs video frame times

hss-failure-too-many-lines = Generates too many lines. Lower the loop count or apply to fewer syllables.

hss-failure-field = “{ $key }” is missing or invalid

hss-failure-too-many-frames = Line spans too many frames or ends too late

hss-failure-gradient-points = “from” and “to” must be different points

hss-generated-lines = Generated lines

# { $line } is the number of the source line
hss-bake-bar = Generated from line { $line }.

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

hss-reroll-choose = Pick a variant, or press Esc to keep the current one.

hss-reroll-try = Try { $number }

# In the place of a picture that isn’t there yet
hss-reroll-making = Making…

# Said instead of a small picture of how generated lines will look
hss-picture-not-drawn = Preview couldn’t be rendered.

hss-reroll-six-more = Six more

hss-reroll-also-changes = { $count ->
    [one] { $count } other line shares this effect and changes with it.
   *[other] { $count } other lines share this effect and change with it.
}

hss-reroll-all-alike = All variants look identical; this effect doesn’t use randomness.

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
    [one] Applies to style “{ $style }”: { $count } karaoke line will change.
   *[other] Applies to style “{ $style }”: { $count } karaoke lines will change.
}

hss-gallery-replaces = { $count ->
    [one] Replaces { $count } existing template.
   *[other] Replaces { $count } existing templates.
}

hss-gallery-removes-graphs = { $count ->
    [one] Removes { $count } node graph for this karaoke: { $names }.
   *[other] Removes { $count } node graphs for this karaoke: { $names }.
}

hss-gallery-stays = { $count ->
    [one] { $count } shared or included template stays untouched.
   *[other] { $count } shared or included templates stay untouched.
}

hss-gallery-graphs-stay = { $count ->
    [one] { $count } node graph stays and continues generating lines.
   *[other] { $count } node graphs stay and continue generating lines.
}

hss-gallery-apply = Apply

hss-gallery-loop = Loop the line

hss-gallery-save-ask = Save to your templates…

hss-gallery-save = Save

hss-gallery-name = Name

hss-gallery-name-empty = Enter a name.

hss-gallery-name-taken = A template with this name already exists.

hss-gallery-not-saved = Couldn’t save to your user folder.

hss-gallery-delete-ask = Delete…

hss-gallery-delete = Delete

hss-gallery-delete-title = Delete this template?

hss-gallery-delete-text = Removes “{ $title }” from your templates. Files already using it keep their copy.

hss-gallery-not-deleted = Couldn’t delete template.

hss-gallery-holds-lua = Contains third-party Lua code and hasn’t run yet.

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
hss-change-stays = Generated from line { $line }. Your edit is preserved when lines regenerate.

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

hss-change-not-ready = Not changed: generated lines aren’t ready yet. Try again shortly.

hss-change-moved = Not changed: lines regenerated and this index now refers to another line. Try again.

hss-change-stale = Not changed: the line changed. Reopen this dialog and try again.

hss-change-no-place = This generated line can’t be edited individually because its generator doesn’t assign stable keys. Bake it instead.

# Changes the user made in single generated lines
hss-changes-left-out =
    { $count ->
        [one] { $count } override on a generated line was dropped. Undo restores it.
       *[other] { $count } overrides on generated lines were dropped. Undo restores them.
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

hss-bar-ass-was-changed = { $ass } was edited externally. Regenerating lines will overwrite those changes.

hss-bar-bake-the-edits = Bake the edits

hss-bar-make-them-again = Regenerate…

hss-make-the-lines-again = Regenerate lines?

hss-changes-in-the-ass-are-lost = External changes in { $ass } will be lost.

hss-make-them-again = Regenerate

hss-baked-lines = { $count ->
    [one] Baked { $count } line
   *[other] Baked { $count } lines
}

# Shown under “Baked 97 lines”
hss-baked-left = { $count ->
    [one] { $count } source stayed generated (not ready yet or in an included file).
   *[other] { $count } sources stayed generated (not ready yet or in an included file).
}

# Shown under “Baked 97 lines” after “Bake the edits”. { $ass } is the .ass file that was edited
hss-edits-left-in-includes = { $count ->
    [one] { $count } source in an included file wasn’t baked. External edits to its lines in { $ass } will be lost on recompile.
   *[other] { $count } sources in included files weren’t baked. External edits to their lines in { $ass } will be lost on recompile.
}

hss-hide-in-the-preview = Hide in the preview

hss-update-rules = Update rules

hss-update-rules-title = Update the rules?

hss-update-rules-text = Generated lines may change slightly. You can undo this.

hss-generated-included = Not baked: line { $line } comes from an included file. Bake it in that file.

hss-generated-nothing = Nothing changed: line { $line } has no generated lines.

hss-generated-nothing-to-bake = Nothing changed: this file has no generated lines.

hss-generated-not-ready = Not baked: some generated lines aren’t ready yet. Nothing was changed.

hss-generated-read-only = This file is read-only.

hss-generated-no-seed = Nothing changed: couldn’t generate a random seed.

hss-only-in-hss = Only a .hss file has these.

hss-generated-none = This file has no generators.

hss-generated-none-selected = Selected lines have no generators.

hss-rules-are-newest = Already using the latest rules level.

hss-edits-not-baked = Couldn’t bake the edits

hss-file-and-ass-are-unchanged = The .hss and the .ass are unchanged.
hss-bar-no-include = Missing included file { $file }; its lines and styles are omitted.

hss-bar-include-unused = Can’t use included file { $file }; its lines and styles are omitted. { $why }

hss-bar-find-file = Find file…

hss-bar-remove-include = Remove from this file

hss-include-not-changed = Nothing was changed. { $why }

hss-include-must-be-inside = Included files must be in the project folder.

hss-include-stale = The document changed. Try again.

# A line group of a .hss file whose lines aren't all next to each other
hss-problem-group-split = “{ $name }” is split.

# Brings the parts of a split line group together
hss-move-together = Move together

hss-step-find-include = Find an included file

hss-step-remove-include = Remove an included file

hss-problem-unreadable = This file can’t be read.

hss-problem-no-file = File not found: { $file }.

hss-problem-full-path = { $file } is an absolute path. Use a path relative to the .hss file.

hss-problem-outside = { $file } is outside the project folder and won’t be read.

hss-problem-not-a-file = { $file } isn’t a file.

hss-problem-includes-too-large = Too many or too large included files.

hss-problem-id-in-two-files = Duplicate id { $id } in { $first } and { $second }.

hss-bar-other-frames = This video has { $now } frames; subtitles were timed to { $was }.

hss-bar-other-rate = This video is { $now } fps; subtitles were timed to { $was } fps.

hss-bar-other-length = This video is { $now } long; subtitles were timed to { $was }.

hss-bar-use-this-video = Use this video

hss-bar-open-another-video = Open another video…

hss-bar-local-video = { $file } is outside the project folder. Remembered locally only, not saved in the .hss file.

hss-bar-choose-another-video = Choose another video…

hss-compile-warning = Warning: { $text }

hss-compile-no-format = Can’t infer format from { $file }. Pass --format.

hss-compile-only-for-ass = { $option } works only for ASS.

hss-compile-over-its-source = Output path matches a source file of this .hss; nothing written. Choose another name.

hss-compile-not-written = Couldn’t write file. Any existing file is unchanged.

hss-compile-names-no-video = This block needs video frame times. Set “video: ep01.mkv” in the .hss header, or export from HikariSub.

hss-compile-video-unread = Can’t read { $video } for frame times. Fix the “video:” header in the .hss, or export from HikariSub.

hss-problem-cant-make-lines = This block type isn’t supported for line generation yet.

hss-problem-lua-not-allowed = Lua execution isn’t allowed for this file yet.

hss-problem-lines-stopped = Line generation was cancelled.

hss-problem-no-frame-times = Needs video frame times. Open the linked video.

hss-problem-bad-field = Field “{ $field }” is missing or invalid.

hss-problem-script = This block’s script failed: { $text }

hss-problem-file-changed = { $file } has changed since this .hss was saved.

hss-problem-font-not-found = Font “{ $name }” wasn’t found in the file, video or system; measured with a fallback font.

hss-problem-video-not-read = Can’t read { $video }, so its attached fonts weren’t used. Fix the “video:” header.

hss-effect-not-split = Not split into frames

hss-effect-other-generator = Another effect or node graph already generates lines here. Bake or remove it first.

hss-effect-not-a-line = Can’t add an effect to karaoke blocks, included lines or group headers.

hss-effect-not-saved = The effect can’t be added to this file.

hss-slow-to-play = { $count ->
    [one] Slow to play: { $count } line
   *[other] Slow to play: { $count } lines
}

hss-slow-menu = Slow to play

hss-slow-detail = { $ms } ms/frame ({ $budget } ms budget)

hss-slow-looking = Looking for quicker settings…

hss-slow-nothing-quicker = No setting makes it quicker

hss-slow-ignore = Don’t warn about this line

hss-quicker-way = { $change }: saves { $ms } ms/frame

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

hss-quicker-bar = Preview: { $change } ({ $ms } ms/frame, down from { $before } ms).

hss-quicker-bar-others = { $count ->
    [one] It also changes { $count } other source line.
   *[other] It also changes { $count } other source lines.
}

hss-quicker-use = Use it

hss-quicker-step = Make lines quicker to play

hss-quicker-stale = The document changed. Try again.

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
    [one] Replaced an existing effect on { $count } line.
   *[other] Replaced existing effects on { $count } lines.
}

hss-effect-outside-track = { $count ->
    [one] The motion data doesn’t cover { $count } line.
   *[other] The motion data doesn’t cover { $count } lines.
}

hss-effect-unfit = { $count ->
    [one] Skipped { $count } incompatible line (effects apply to ordinary lines; templates to karaoke).
   *[other] Skipped { $count } incompatible lines (effects apply to ordinary lines; templates to karaoke).
}

hss-effect-is-there = These lines already have this effect.
