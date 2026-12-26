search-text-884364be = “{ $arg1 }”

search-or = { $arg1 } or { $arg2 }

search-text-5fce334e = ,{" "}

search-has-no-style-named = { $arg1 } has no style named { $arg2 }.

search-the-other-chosen-styles-are = The other chosen styles exist. Keeping the missing ones narrows the search.

search-has-none-of-the-chosen = { $arg1 } has none of the chosen styles.

search-searching-only-these-styles-would = Searching only these styles will find nothing.

search-replace-in-files-0680b145 = Replace in files

search-replace-in-every-matching-file = Replace in every matching file in “{ $arg1 }”?

search-the-files-are-changed-on = Files are modified on disk and can’t be undone. Backups are saved to ReplaceBackup first.

search-find = Find

search-could-not-find = Could not find “{ $arg1 }”.

search-the-search-folder-does-not = Folder “{ $arg1 }” does not exist.

search-line-cannot-be-replaced-because = Line { $arg1 } was edited and can’t be replaced.

search-match-case = Match case

search-all-styles = All styles

search-in-text = In text

search-match-at = Match at

search-include-comments = Include comments

search-text-a0c30920 = Text

search-styles = Styles

search-actor = Actor

search-from-the-selection = From the selection

search-match-at-start = Match at start

search-match-at-end = Match at end

search-comments-too = Comments too

search-subfolders = Subfolders

search-hidden-folders = Hidden folders

search-no-matches = No matches

# The live match count: the current match, then all matches
search-of = { $arg1 } of { $arg2 }

search-match-es =
    { $count ->
        [one] { $count } match
       *[other] { $count } matches
    }

search-of-match-es =
    { $count ->
        [one] { $arg1 } of { $count } match
       *[other] { $arg1 } of { $count } matches
    }

search-this-document = This document

search-open-documents = Open documents

search-folder = Folder

search-style = Style

search-effect = Effect

search-all = All

search-selected = Selected

search-all-text = All text

search-outside-tags = Outside tags

search-inside-tags = Inside tags

search-anywhere = Anywhere

search-start = Start

search-end = End

search-show-replace = Show replace

search-hide-replace = Hide replace

search-regular-expression = Regular expression

search-find-previous = Find previous

search-find-next = Find next

search-find-all = Find all

search-options = Options

search-options-that-differ-from-the = Non-default options

search-replace-with = Replace with

search-replace-in-file-s =
    { $count ->
        [one] Replace in { $count } file…
       *[other] Replace in { $count } files…
    }

search-replace-in-files-55c51610 = Replace in files…

search-search-in = Search in

search-choose-folder-0b50a2ac = Choose folder…

search-files = Files

search-file-patterns-separated-by-semicolons = Semicolon-separated patterns, e.g. *.ass; *.srt

search-field = Field

search-lines = Lines

search-results = Results

# %1 is the number of matches, such as "5 matches"
search-in-file-s =
    { $count ->
        [one] { $arg1 } in { $count } file
       *[other] { $arg1 } in { $count } files
    }

search-in-line-s =
    { $count ->
        [one] { $arg1 } in { $count } line
       *[other] { $arg1 } in { $count } lines
    }

search-close-results = Close results

search-line = Line { $arg1 }: { $arg2 }

search-replace-checked =
    { $count ->
        [one] Replace { $count } checked
       *[other] Replace { $count } checked
    }

search-choose-folder-59b82299 = Choose folder

search-selected-lines = Selected lines

search-from-selected = From selected

search-drop-the-missing-styles = Drop the missing styles

search-search-every-style = Search every style

search-keep-them = Keep them

search-replace-in-the-files = Replace in the files

search-replace-all = Replace all

search-check-all = Check all

search-uncheck-all = Uncheck all

search-replace = Replace

search-cancel = Cancel

search-replaced-times = Replaced { $arg1 } times.

search-invalid-regular-expression = Invalid regular expression “{ $arg1 }”: { $arg2 }

search-failed-to-find-match-for = Could not match regular expression: { $arg1 }

search-cannot-back-up = Cannot back up { $arg1 }.

search-cannot-open-file = Cannot open file { $arg1 }.

search-cannot-write-file-it-was = Cannot write { $arg1 }; file left unchanged.

search-file-has-bytes-it-would-lose = Cannot replace in { $arg1 }: some bytes can’t be decoded and written back safely. File left unchanged.

search-file-saved-as-utf-8 = Saved { $arg1 } as UTF-8 because its original encoding can’t hold the new text.

search-lines-locked = Skipped lines owned by a karaoke block in { $arg1 }: { $arg2 }

search-could-not-be-restored-its = Could not restore { $arg1 }; its backup is in { $arg2 }.
