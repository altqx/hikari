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

hss-problem-row-and-column = Row { $row }, column { $column }

hss-problem-in-line = in line { $line }

hss-problem-before-line = before line { $line }

hss-problem-after-line = after line { $line }

hss-problem-not-utf-8 = The file isn’t UTF-8 text.

hss-problem-file-too-large = A .hss file can’t be larger than { $limit } MB.

hss-problem-too-many-blocks = A .hss file can’t have more than { $limit } blocks. The rest isn’t read.

hss-problem-too-many-fields = This block has more than { $limit } rows of settings.

hss-problem-too-many-rows = This text has more than { $limit } rows.

hss-problem-no-first-row = The first row has to be “{ $first }”.

hss-problem-no-version = The first row has no version number.

hss-problem-newer-version = A newer HikariSub made this file.

hss-problem-unknown-feature = This file needs “{ $feature }”, which this HikariSub doesn’t know.

hss-problem-unknown-text-format = “{ $format }” isn’t a text format HikariSub knows.

hss-problem-conflict-marker = Git put two versions here, and nobody has chosen one yet.

hss-problem-unreadable-row = HikariSub can’t read this row.

hss-problem-value-missing = “{ $key }” has no value.

hss-problem-value-on-next-row = The value of “{ $key }” has to be on the same row.

hss-problem-id-missing = The id is missing.

hss-problem-not-an-id = “{ $value }” isn’t an id.

hss-problem-id-used-twice = The id { $id } is used twice. This one gets a new id when you save.

hss-problem-names-nothing = “{ $key }” names { $id }, which isn’t in the file.

hss-problem-key-twice = “{ $key }” is here twice. The first one counts.

hss-problem-time-missing = The time is missing.

hss-problem-not-a-time = “{ $value }” isn’t a time.

hss-problem-time-below-zero = “{ $value }” is before the start of the video, which isn’t possible here.

hss-problem-not-a-number = “{ $value }” isn’t a number that “{ $key }” can have.

hss-problem-not-a-colour = “{ $value }” isn’t a colour.

hss-problem-wrong-value = “{ $key }” can’t be “{ $value }”.

hss-problem-key-missing = “{ $key }” is missing.

hss-problem-style-twice = Two styles are named “{ $name }”.

hss-problem-plugin-twice = The data of the plugin { $name } is here twice.

hss-problem-two-default-editions = Two editions are the default one.

hss-problem-two-effects-for-line = Two effects make lines from the line with the id { $id }.

hss-problem-chapter-in-itself = This chapter is inside itself.

hss-problem-chapter-parent-missing = This chapter is inside { $id }, which isn’t in the file.

hss-problem-syllable-too-early = This syllable starts before the one above it.

hss-problem-syllable-after-end = This syllable starts after the end of its line.

hss-problem-ends-with-empty-row = “{ $key }” ends with an empty row.

hss-problem-line-without-text = This line has no text.

hss-problem-line-text-twice = This line has two texts.

hss-problem-line-text-not-last = The text has to be the last part of a line.

hss-problem-unknown-part = This HikariSub doesn’t know “{ $name }”. It stays in the file.

hss-problem-includes-not-read = The included files can’t be read before this file is saved.

hss-problem-include-cycle = These files include each other: { $files }

hss-problem-include-same-id = { $first } and { $second } both use the id { $id }.

hss-problem-include-resolution = { $file } has another resolution, so its lines can look different here.

hss-problem-include-chapters = The chapters in { $file } aren’t used here.

hss-problem-include-unreadable = An included file can’t be read.

hss-problem-includes-too-large = The included files are too many or too large.

hss-problem-include-has-error = { $file } has an error in row { $row }, column { $column }.

hss-problem-script-not-in-ass = An .ass can’t hold the path of the script { $file }.

hss-problem-script-found = The script { $file } was found beside the file.

hss-problem-file-not-found = { $file } can’t be found.

hss-problem-file-outside-project = { $file } is outside the project folder.

hss-problem-file-unreadable = { $file } can’t be read.
