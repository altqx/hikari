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

hss-ass-not-written = { $ass } couldn’t be written. If there was one before, it is unchanged.

hss-ass-has-generated-lines = It has templates, graphs or effects that HikariSub can’t turn into lines yet.

hss-ass-not-made = The file has a problem in line { $line } of { $file }.

hss-convert-title = Convert to .hss

hss-convert-makes-beside = This makes { $hss } beside { $ass } and opens it. The subtitles look the same.

hss-convert-makes = This makes { $hss } and opens it. The subtitles look the same.

hss-convert-changes = What changes

hss-convert-notes = { $count ->
    [one] { $count } QC note is kept as a note
   *[other] { $count } QC notes are kept as notes
}

hss-convert-groups = { $count ->
    [one] { $count } group gets its own place in the file
   *[other] { $count } groups get their own place in the file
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

hss-problem-row = Row { $row }, column { $column }: { $text }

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

hss-problem-two-effects = The line { $id } has two effects of the same kind.

hss-problem-chapter-parent = This chapter can’t be in the chapter that it names.

hss-problem-syllable-order = This syllable starts before the one above it.

hss-problem-syllable-end = This syllable starts after the end of its karaoke.

hss-problem-empty-end = “{ $key }” ends with an empty line.

hss-problem-no-text = This line has no text.

hss-problem-text-last = The text must be there once, after everything else.

hss-problem-unknown = HikariSub doesn’t know “{ $name }”.

hss-problem-playres = This file has another script resolution than the one that includes it.

hss-problem-chapters-dropped = The chapters of this included file aren’t used.

hss-problem-script-path = An ASS file can’t name { $file }, so the script was left out.

hss-problem-script-found = The script { $file } was found beside the file.

hss-effect-not-split = Not split into frames

hss-effect-other-generator = Another effect already makes lines from one of these. Bake or remove it first.

hss-effect-not-a-line = Karaoke, included lines and group names can’t have an effect.

hss-effect-not-saved = The effect can’t be added to this file.

hss-generated-lines = Generated lines

# { $line } is the number of the source line
hss-bake-bar = This line is made from line { $line }.

hss-bake-bar-edit = Edit line { $line }

# Keeps the line generated and stores the change beside its source
hss-bake-bar-change = Change only this line

hss-bake-bar-bake = Bake into ordinary lines

hss-generated-bake = Bake

hss-generated-bake-all = Bake all

hss-generated-reroll = Reroll

hss-generated-reroll-all = Reroll all

hss-generated-remove = Remove effect

hss-generated-undo = Undo

hss-edit-gradient = Edit gradient…

hss-edit-layers = Edit layers…

hss-edit-motion = Edit motion…

hss-edit-graph = Edit node graph…

hss-remove-gradient = Remove gradient

hss-remove-layers = Remove layers

hss-remove-frames = Remove frames

hss-remove-motion = Remove motion

hss-baked-lines = { $count ->
    [one] Baked { $count } line
   *[other] Baked { $count } lines
}

# Shown under “Baked 97 lines”
hss-baked-left = { $count ->
    [one] The lines of { $count } source stay generated: they aren’t made yet, or an included file has the source.
   *[other] The lines of { $count } sources stay generated: they aren’t made yet, or an included file has the source.
}

hss-update-rules = Update rules

hss-update-rules-title = Update the rules?

hss-update-rules-text = Generated lines may look a little different. You can undo this.

hss-generated-included = Not baked: line { $line } comes from an included file. Bake it in that file.

hss-generated-nothing = Nothing changed: line { $line } has no generated lines.

hss-generated-not-ready = Not baked: some of the generated lines aren’t made yet. Nothing was changed.

hss-generated-read-only = This file is read-only.

hss-generated-no-seed = Nothing changed: the system gave no random numbers.

hss-only-in-hss = Only a .hss file has these.

hss-generated-none = This file has nothing that makes lines.

hss-generated-none-selected = The selected lines have nothing to do this with.

hss-rules-are-newest = This file already has this version’s rules.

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
