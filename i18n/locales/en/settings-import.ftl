settings-import-cannot-read = Couldn’t read { $arg1 }

settings-import-cannot-write-the-snapshot = Couldn’t save the settings backup

settings-import-conflict = Conflict

settings-import-same = Same

settings-import-file-read = File read

settings-import-not-here = Not found

settings-import-roll-back-import = Roll back import

settings-import-go-back-to-the-settings = Restore the settings from before the last import?

settings-import-cancel = Cancel

settings-import-roll-back-f0189322 = Roll back

settings-import-choose-folder = Choose folder…

settings-import-latin-1-iso-8859-1 = Latin-1 (ISO 8859-1)

settings-import-windows-1252 = Windows-1252

settings-import-unresolved = Unresolved

settings-import-proposed-choice = Proposed choice

settings-import-an-import-waits-for-the-71644d2b = An import is queued for the next restart.

settings-import-import = Import

settings-import-review = Review

settings-import-step-of-3 = Step { $arg1 } of 3: { $arg2 }

settings-import-import-settings = Import settings

settings-import-they-take-effect-the-next = Changes take effect on the next restart. The source files stay untouched.

settings-import-these-settings-you-changed-since = Settings you changed since the import will also be reverted: { $arg1 }. Source files stay untouched.

settings-import-choose-a-hikarisub-0-0 = Choose a HikariSub 0.0.x installation or Aegisub settings folder

settings-import-source = Source

settings-import-choose-what-to-import-from = Choose what to import from

settings-import-hikarisub-0-0-x-installations = Detected HikariSub 0.0.x installations and Aegisub settings folders. None of these files will be modified.

settings-import-places-to-import-from = Import sources

settings-import-files-that-are-not-utf = Fallback encoding for non-UTF-8 files

settings-import-choose = Choose…

settings-import-an-import-waits-for-the-b8014ecb = An import is queued for the next restart. Settings you changed since then will keep your values: { $arg1 }.

settings-import-the-last-import-is-in = The last import is active.

settings-import-roll-back-fc487af3 = Roll back…

settings-import-review-what-to-import = Review what to import

settings-import-a-conflict-is-a-setting = Conflicts are settings that differ from your current ones. Proposed imports are ticked; untick any you want to keep as they are.

settings-import-every-record-read-with-its = All scanned settings and their status. Only conflicts can be imported.

settings-import-rolled-back-to-the-settings = Restored settings from before the last import.

settings-import-conflicts = Conflicts { $arg1 }

settings-import-all = All { $arg1 }

settings-import-search-settings = Search settings

settings-import-of-chosen = { $arg1 } of { $arg2 } chosen

settings-import-setting = Setting

settings-import-legacy = Legacy

settings-import-now = Now

settings-import-status = Status

settings-import-settings-to-review = Settings to review

settings-import-no-conflicts-the-legacy-settings = No conflicts. All legacy settings already match yours or need no changes.

settings-import-nothing-matches = Nothing matches.

settings-import-choose-a-row-to-see = Select a row to see its source.

settings-import-paths-not-found-kept-as = Missing paths (kept unchanged): { $arg1 }

settings-import-all-conflicts = All conflicts

settings-import-none = None

settings-import-setting-s-imported =
    { $count ->
        [one] { $count } setting imported.
       *[other] { $count } settings imported.
    }

settings-import-nothing-was-imported = Nothing was imported.

settings-import-back = Back

settings-import-next = Next

settings-import-import-setting-s =
    { $count ->
        [one] Import { $count } setting
       *[other] Import { $count } settings
    }

settings-import-close = Close

settings-import-to-import-of-changes-unchanged = { $arg1 } to import of { $arg2 } changes, { $arg3 } unchanged, { $arg4 } unresolved, { $arg5 } excluded, { $arg6 } retired

settings-import-nothing-to-import-was-found = Nothing found to import. Choose another folder.

settings-import-holds-no-legacy-settings-no = No legacy settings found in { $arg1 } (missing “Config” or “Dictionary” folder).

settings-import-imported-the-settings-take-effect = Imported. Changes take effect on the next restart. Any setting you change before then keeps your value, and the legacy files stay untouched.

settings-import-nothing-to-import-the-chosen = Nothing to import: the selected settings already match yours.

settings-import-the-legacy-files-changed-since = The legacy files changed since they were scanned. Scan them again to review.

settings-import-the-current-settings-changed-since = Your settings changed during review. Rescan to review the import again.

settings-import-the-import-could-not-be = Couldn’t prepare the import. Your current settings remain unchanged.

settings-import-there-is-no-earlier-generation = No earlier settings backup is available to restore.

settings-import-the-settings-before-the-import = Your previous settings will take effect on the next restart.

settings-import-note-file-encoding = Read as { $arg1 }

settings-import-note-file-records = Records read: { $arg1 }

settings-import-note-file-not-text = This isn’t valid text, so nothing is read from it

settings-import-note-file-choose-encoding = This isn’t UTF-8. Nothing is read from it until you choose an encoding

settings-import-note-file-too-large = Larger than 16 MB, so nothing is read from it

settings-import-note-old-names = From an older version: old names are read as their new ones

settings-import-note-unclosed-block = A block without its closing “{ "}" }” is skipped

settings-import-note-short-config = The legacy version didn’t use a file with 10 or fewer records

settings-import-note-hotkeys-outdated = The legacy version treated this file as outdated and used its default shortcuts instead

settings-import-note-hotkeys-recovered = The legacy version used its default shortcuts instead of this file; the file’s own shortcuts are read here

settings-import-note-personal-dictionary = Your personal dictionary

settings-import-note-fix-minor-errors = HikariSub no longer has Fix minor errors

settings-import-note-themes = Legacy themes and theme colours aren’t imported

settings-import-note-renamed = Renamed from { $arg1 }

settings-import-note-no-toolbar = HikariSub has no main toolbar

settings-import-note-updater = HikariSub’s own default is used instead

settings-import-note-editor-always = The editor is always shown; layouts replace its switch

settings-import-note-layouts = Layout presets and saved layouts replace the View arrangements

settings-import-note-old-name = An old name that the legacy version no longer read

settings-import-note-unknown-option = HikariSub doesn’t know this setting

settings-import-note-read-as = Not a valid value; the legacy version read it as “{ $arg1 }”

settings-import-note-not-settled = Kept for review: HikariSub may not use it

settings-import-note-foreign-path = Includes a path from another operating system

settings-import-note-no-renderer = { $arg1 } isn’t installed here, so libass is used

settings-import-note-yours-kept = Your current value is kept unless you choose to import

settings-import-note-changed-since = Changed since the last import, so your value is kept

settings-import-note-set-again = Set again at { $arg1 }; the last one counts

settings-import-note-audio-reset = The legacy version used its audio defaults, because AudioConfig.txt was missing or from another version

settings-import-note-not-in-files = Not in the legacy files; your current value stays

settings-import-note-blank-keys = No keys are set, which doesn’t prove it was unbound on purpose

settings-import-note-bad-macro-name = This name doesn’t say which script and macro it belongs to

settings-import-note-macro-later = Matched to its script when scripts load

settings-import-note-macro-taken = Another macro already has these keys

settings-import-note-exit-closes = Exit on Alt+F4 only closes its window here, like Close window

settings-import-note-no-panel-letter = It doesn’t say which panel the shortcut is for

settings-import-note-no-such-key = HikariSub has no key named “{ $arg1 }”

settings-import-note-keys-as-text = These keys have no match here and are kept as text

settings-import-note-default-not-listed = Not in the legacy file, which then used { $arg1 }; choose it to unbind

settings-import-note-legacy-unbound = Not in the legacy file, so it had no keys there; choose it to unbind

settings-import-note-your-keys = Your shortcut for { $arg1 } uses these keys; review it before importing

settings-import-note-default-keys = These keys are the default shortcut for { $arg1 }

settings-import-note-keys-go-to = Its keys go to { $arg1 }

settings-import-note-aegisub-unbound = Aegisub has no keys for it in this panel; choose it to unbind

settings-import-note-indexing = Indexing runs automatically

settings-import-note-macros-panel = Macros and their shortcuts are in the Automation panel

settings-import-note-dummy-audio = A dummy video has its own silent audio

settings-import-note-save-as = Save as converts to ASS

settings-import-note-export-as = Export as writes a copy in that format

settings-import-note-aegisub-hotkeys = Aegisub shortcuts read: { $arg1 }

settings-import-note-aegisub-invalid = This isn’t a valid Aegisub hotkey file, so nothing is read from it

settings-import-note-no-command = HikariSub has no such command

settings-import-note-recent-menu = A menu of recent files, not a command

settings-import-note-mac-window = A macOS window command; the system’s own shortcut does it

settings-import-note-audio-setting = Set in Settings › Audio instead

settings-import-note-language = Set the language in Settings › General

settings-import-note-new-window = Move a tab out to open a new window

settings-import-note-karaoke = Use the karaoke switch in the audio panel

settings-import-note-charset = HikariSub detects a file’s encoding itself

settings-import-note-select-all = Select all in the Grid always uses Ctrl+A

settings-import-note-aspect = Use Change aspect ratio… instead

settings-import-note-detach = Change the layout to move the video panel

settings-import-note-no-panel = HikariSub has no panel for “{ $arg1 }”

settings-import-note-one-key = Each panel keeps one shortcut per command; { $arg1 } is imported

settings-import-note-keys-taken = These keys go to { $arg1 }, which comes first

settings-import-note-copied = Copied unchanged

settings-import-note-dictionary-pair = A dictionary needs both its .dic and .aff files

settings-import-note-bundled = It would replace the dictionary of the same name that comes with HikariSub
