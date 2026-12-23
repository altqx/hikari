session-open = Open

session-open-autosave = Open autosave

session-today-88e88c5f = Today { $arg1 }

session-yesterday = Yesterday { $arg1 }

session-autosaves-44870b76 = Autosaves

session-delete-old-autosaves = Delete old autosaves

session-search-autosaves = Search autosaves

session-saved = Saved

session-any-time = Any time

session-today-29ebed93 = Today

session-last-7-days = Last 7 days

session-last-30-days = Last 30 days

session-before-a-date = Before a date

session-saved-before = Saved before

session-document = Document

session-version = Version

session-there-are-no-autosaves = There are no autosaves.

session-no-matching-autosaves = No matching autosaves

session-previous-version = Previous version

session-earlier-save-ffc25c40 = Earlier save

session-autosave-of-the-previous-version = Autosave of the previous version

session-never-saved = Never saved

session-version-of = Version of { $arg1 }

session-opens-it-as-a-new = Opens it as a new unsaved copy

session-read-only = Read only

session-delete = Delete

session-each-opens-as-a-new-4d25337b = Each opens as a new unsaved copy; the original file is not changed. Earlier saves are the file as it was before a save replaced it. Autosaves of the previous version are read only.

session-delete-older-than = Delete older than…

session-close = Close

session-delete-autosaves-saved-before = Delete autosaves saved before

session-a-week-ago = A week ago

session-a-month-ago = A month ago

session-everything = Everything

session-delete-1-autosave = Delete 1 autosave

session-delete-autosaves =
    { $count ->
        [one] Delete { $count } autosave
       *[other] Delete { $count } autosaves
    }

session-autosave = Autosave

session-open-copy = Open copy

session-save-session = Save session

session-load-session = Load session

session-all-files = All files (*)

session-is-read-only = “{ $arg1 }” is read-only.

session-save-the-session-under-another = Save the session under another name, or make the file writable and save again.

session-save-as = Save as…

session-cancel = Cancel

session-sessions-hksession-kls = Sessions (*.hksession *.kls)

session-sessions-hksession = Sessions (*.hksession)

session-already-exists = “{ $arg1 }” already exists.

session-sessions-are-saved-as-hksession = Sessions are saved as .hksession files. Replace the one there?

session-replace = Replace

session-this-session-opens-files-on = This session opens files on another computer.

session-names-files-on-opening-it = “{ $arg1 }” names files on { $arg2 }. Opening it connects to them.

session-subtitles = subtitles

session-video = video

session-audio = audio

session-keyframes = keyframes

session-timecodes = timecodes

session-this-tab-s-subtitles-was = { $arg1 }, this tab’s subtitles, was not found.

session-this-tab-s-video-was = { $arg1 }, this tab’s video, was not found.

session-this-tab-s-audio-was = { $arg1 }, this tab’s audio, was not found.

session-this-tab-s-keyframes-was = { $arg1 }, this tab’s keyframes, was not found.

session-this-tab-s-timecodes-file = { $arg1 }, this tab’s timecodes file, was not found.

session-was-not-found = { $arg1 } was not found.

session-find = Find “{ $arg1 }”

session-subtitles-ass-ssa-srt-sub = Subtitles (*.ass *.ssa *.srt *.sub *.txt *.mpl)

session-keyframes-file-txt-pass-stats = Keyframes file (*.txt *.pass *.stats *.log)

session-timecodes-file-txt = Timecodes file (*.txt)

session-restore = Restore

session-autosaves-924803ce = Autosaves…

session-retry = Retry

session-relink = Relink…

session-remove = Remove

session-could-not-open-nothing-was = Could not open { $arg1 }; nothing was changed.

session-earlier-save-c180196f = { $arg1 } (earlier save)

session-recovered = { $arg1 } (recovered)

session-the-autosave-folder-is-empty = The autosave folder is empty.

session-the-autosave-folder-cannot-be = The autosave folder cannot be opened.

session-failed-to-load-autosave = Failed to load autosave

session-line = { $arg1 }, line { $arg2 }: { $arg3 }

session-text = { $arg1 }: { $arg2 }

session-it-was-kept-as = { $arg1 } It was kept as { $arg2 }.

session-no-tabs-were-restored-and = { $arg1 } No tabs were restored, and HikariSub will not write over it.

session-it-was-kept-as-no = { $arg1 } It was kept as { $arg2 }; no tabs were restored.

session-it-could-not-be-read = It could not be read.

session-restore-session = Restore session

session-could-not-find = Could not find { $arg1 }

session-the-tab-of-has-other = The tab of { $arg1 } has other work now; open the file in a new tab.

session-the-last-session-had-1 = The last session had 1 document: { $arg1 }.

session-the-last-session-had-documents =
    { $count ->
        [one] The last session had { $count } document: { $arg1 }.
       *[other] The last session had { $count } documents: { $arg1 }.
    }

session-unsaved-work-in-1-document = Unsaved work in 1 document was autosaved.

session-unsaved-work-in-documents-was =
    { $count ->
        [one] Unsaved work in { $count } document was autosaved.
       *[other] Unsaved work in { $count } documents was autosaved.
    }

session-hikarisub-did-not-close-properly-fb8c89fd = HikariSub did not close properly

session-unsaved-copies = There are unsaved copies from earlier

session-unsaved-copies-bar = There are unsaved copies from earlier.

session-restore-the-last-session = Restore the last session?

session-1-document = 1 document

session-documents =
    { $count ->
        [one] { $count } document
       *[other] { $count } documents
    }

session-hikarisub-did-not-close-properly-07ca92df = HikariSub did not close properly.

session-restore-the-last-session-1 = Restore the last session (1 document)?

session-restore-the-last-session-documents =
    { $count ->
        [one] Restore the last session ({ $count } document)?
       *[other] Restore the last session ({ $count } documents)?
    }

session-session-file-is-corrupt = Session file is corrupt.

session-it-is-not-valid-json = It is not valid JSON: { $arg1 }.

session-it-is-not-a-session = It is not a session file.

session-tabs-is-not-a-list = “tabs” is not a list.

session-closed-is-not-true-or = “closed” is not true or false.

session-windows-is-not-a-list = “windows” is not a list.

session-window-is-not-an-object = Window { $arg1 } is not an object.

session-window-has-the-wrong-type = Window { $arg1 }: “{ $arg2 }” has the wrong type.

session-tab-is-not-an-object = Tab { $arg1 } is not an object.

session-tab-has-the-wrong-type = Tab { $arg1 }: “{ $arg2 }” has the wrong type.

# Title of the notice about files HikariSub no longer tries to open
session-files-not-opened = Files not opened

# { $arg1 }: the file names
session-closed-twice-while-opening = HikariSub closed twice before these files were open, so it didn’t try again: { $arg1 }
