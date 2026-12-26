matroska-loading-subtitles-from = Loading subtitles from { $arg1 }

matroska-cancel = Cancel

matroska-load-subtitles-from-an-mkv = Load subtitles from an MKV/OGM file

matroska-the-file-does-not-contain = This file has no subtitle tracks.

matroska-choose-the-subtitle-track = Choose the subtitle track

matroska-load-subtitles-from-mkv = Load subtitles from MKV

matroska-save-the-changes-to-first = Save changes to “{ $arg1 }” first?

matroska-the-subtitles-from-replace-this = Subtitles from { $arg1 } will replace this tab’s content.

matroska-save-and-load = Save and load

matroska-load-without-saving = Load without saving

matroska-time-elapsed = Time elapsed: { $arg1 }

matroska-indexing-error-occurred = Indexing error: { $arg1 }

matroska-the-media-helper-stopped = The media helper isn’t running. If this happens again, reinstall HikariSub.

matroska-mux-queue-title = Mux queue
matroska-mux-chapters-title = Chapters
matroska-mux-window-title = Mux to MKV
matroska-mux-view-simple = Simple
matroska-mux-view-advanced = Advanced
matroska-mux-step-video = Video
matroska-mux-step-subtitles = Subtitles
matroska-mux-step-chapters = Chapters
matroska-mux-step-output = Output
matroska-mux-browse = Browse…
matroska-mux-add-files = Add files…
matroska-mux-append-files = Append files…
matroska-mux-appended = Then { $file }
matroska-mux-export-recipe = Export recipe…
matroska-mux-save-template = Save as template…
matroska-mux-add-to-queue = Add to queue
matroska-mux-start = Mux
matroska-mux-edit-in-place = Edit this file in place…
matroska-mux-all = Mux all
matroska-mux-changed = Mux changed
matroska-mux-clear-finished = Clear finished
matroska-mux-queue-empty = No mux jobs queued yet
matroska-mux-retry = Retry
matroska-mux-edit = Edit
matroska-mux-show-log = Show log
matroska-mux-chapters-empty = This file has no chapters
matroska-mux-add-chapter-here = Add chapter here
matroska-mux-edit-chapters = Edit chapters…
matroska-mux-tab-output = Output
matroska-mux-tab-attachments = Attachments
matroska-mux-tab-chapters = Chapters
matroska-mux-chapters-hss = .hss chapters
matroska-mux-chapters-video = Chapters from the video
matroska-mux-chapters-none = None
matroska-mux-state-pending = Pending
matroska-mux-state-running = Running
matroska-mux-state-done = Done
matroska-mux-state-done-with-warnings = Done with warnings
matroska-mux-state-failed = Failed
matroska-mux-state-cancelled = Cancelled
matroska-mux-chapter-hidden = Hidden
matroska-mux-full = Full mux
matroska-mux-none-value = (none)
matroska-mux-field-name = Name
matroska-mux-field-language = Language
matroska-mux-field-flags = Flags
matroska-mux-flag-default = Default
matroska-mux-flag-forced = Forced
matroska-mux-flag-commentary = Commentary
matroska-mux-select-track = Select a track to edit its properties
matroska-mux-attachments-count = Attachments
matroska-mux-error-no-video = No video
matroska-mux-error-choose-output = Choose an output file
matroska-mux-error-output-replaces-input = Output file can’t overwrite an input file.

matroska-mux-fonts-all-found =
    { $count ->
        [one] { $count } font, all found
       *[other] { $count } fonts, all found
    }

matroska-mux-fonts-missing =
    { $count ->
        [one] { $count } font missing
       *[other] { $count } fonts missing
    }

matroska-mux-fonts-substituted =
    { $count ->
        [one] { $count } font substituted
       *[other] { $count } fonts substituted
    }

matroska-mux-needs-project = Open a project first
matroska-mux-batch-looking = Looking for episodes…
matroska-mux-batch-looking-at = Looking at { $file }…
matroska-mux-batch-never-made = { $count } not muxed before
matroska-mux-batch-not-queued = { $count } not queued, see the Log
matroska-mux-episodes-not-queued = Some episodes weren’t queued
matroska-mux-episodes-unsaved = Some episodes have unsaved edits that weren’t included
matroska-mux-episodes-chapters-left-out = Chapters from included files weren’t added to some episodes
matroska-mux-episodes-fonts-differ = Some episodes may look different: check their fonts in the Mux window
matroska-mux-not-queued-no-video = No video. Mux it once in the Mux window to choose one.
matroska-mux-not-queued-choices-left-out = Some saved mux settings can’t be used. Open the Mux window to review them.
matroska-mux-not-queued-not-ours = { $file } wasn’t created by HikariSub, so it won’t be overwritten.
matroska-mux-cli-exists =
    { $count ->
        [one] { $file } already exists. Use --force to replace it.
       *[other] These files already exist: { $file }. Use --force to replace them.
    }
matroska-mux-cli-no-lines = This file has no lines to mux.
matroska-mux-cli-no-preset = There is no preset “{ $name }”.
matroska-mux-cli-no-video = No video. Name one with --video, or with “video:” in the header of the .hss.
matroska-mux-cli-up-to-date = Up to date, skipped
matroska-mux-not-queued-same-output = Another episode writes to the same output file. Choose a different output path.
matroska-mux-not-queued-series-missing = Included series file not found: { $file }
matroska-mux-not-queued-series-unreadable = An included series file couldn’t be used. Open this file and check Problems for details.
matroska-mux-project-file-unreadable = Couldn’t read { $file }: { $reason }
matroska-mux-cli-no-folder = Folder not found.
matroska-mux-cli-no-recipes = Nothing to mux: no .hss file here has a recipe. Mux a file once in the Mux window with “Remember these choices”, or add a [mux] block to it.
matroska-mux-cli-none-muxed-before = Nothing to mux: no .hss file here with a recipe was muxed before. Use --all to mux those too.
matroska-mux-cli-font-restricted = { $font } wasn’t attached: its licence doesn’t allow embedding.
matroska-mux-not-queued-twice = Another queued mux already writes to this output file.
matroska-mux-batch-summary = { $arg1 }: { $arg2 } queued · { $arg3 } up to date, skipped

matroska-mux-chapter-number = Chapter { $arg1 }
matroska-add-chapter = Add chapter
matroska-go-to-chapter = Go to chapter
matroska-rename-chapter = Rename chapter
matroska-hide-chapter = Hide chapter
matroska-show-chapter = Show chapter
matroska-delete-chapter = Delete chapter
matroska-chapter-name = Chapter name
matroska-chapter-starts-here-already = A chapter already starts at this frame.
matroska-chapters-not-changed = Couldn’t change the chapters
matroska-chapters-file-is-read-only = This file is read-only.
matroska-chapters-cant-be-kept = This change can’t be stored in a .hss file.
matroska-chapter-cant-be-kept = Can’t store chapter “{ $name }” at { $time } in a .hss file. It may have duplicate names for the same language.
matroska-chapters-edition-is-ordered = The default edition is ordered, so new chapters need an end time and a position.
matroska-too-many-chapters = A file can have up to { $count } chapters.
matroska-lines-not-deleted = Couldn’t delete the lines
matroska-chapters-left-out =
    { $count ->
        [one] { $count } chapter wasn’t added: one starts there already.
       *[other] { $count } chapters weren’t added: others start there already.
    }
matroska-import-chapters = Import chapters
matroska-import-chapter-file = Import chapter file…
matroska-chapter-files = Chapter files
matroska-chapters-from-the-video = From the video
matroska-chapters-from-marked-lines = From lines marked as chapters
matroska-chapters-every-n-minutes = Every N minutes…
matroska-chapters-minutes = Minutes apart
matroska-chapters-names = Names
matroska-chapters-names-help = { "{n}" } is the chapter’s number.
matroska-chapters-add = Add
matroska-chapters-not-read = Couldn’t read the chapters
matroska-no-chapters-found = No chapters found
matroska-chapters-already-here = Import chapters
matroska-file-has-chapters =
    { $count ->
        [one] This file already has { $count } chapter.
       *[other] This file already has { $count } chapters.
    }
matroska-default-edition-has-chapters =
    { $count ->
        [one] The default edition already has { $count } chapter. Other editions stay as they are.
       *[other] The default edition already has { $count } chapters. Other editions stay as they are.
    }
matroska-chapters-keep-both = Keep both
matroska-chapters-in-another-edition = Chapters are stored in another edition. Open Edit chapters to view them.
matroska-chapters-replace = Replace
matroska-chapters-delete-marked-lines =
    { $count ->
        [one] Chapter added. Delete the { $count } source line?
       *[other] Chapters added. Delete the { $count } source lines?
    }
matroska-delete-lines = Delete lines
matroska-keep-lines = Keep lines
matroska-edit-chapters-title = Edit chapters
matroska-edit-chapters-title-of = Edit chapters · { $name }
matroska-edition-number = Edition { $arg1 }
matroska-edition-default = Default
matroska-edition-ordered = Ordered
matroska-chapter-start = Start
matroska-chapter-end = End
matroska-chapter-enabled = Enabled
matroska-add-edition = Add edition
matroska-nest-chapter = Nest
matroska-move-chapter-out = Move out
matroska-delete = Delete
matroska-add-language = Add language
matroska-remove-language = Remove
matroska-chapters-renumber = Renumber names…
matroska-chapters-shift = Shift times…
matroska-chapters-snap = Snap to frames
matroska-chapters-shift-by = Shift by
matroska-chapters-shift-help = Shifts chapters across every edition. Use a negative value to shift earlier.
matroska-chapters-shift-too-far = Some chapters would clamp to 0:00 and overlap.
matroska-chapters-renumber-help = Renames chapters in the selected edition. Use { "{n}" } for the chapter number.
matroska-chapters-apply = Apply
matroska-chapters-save = Save
matroska-chapters-discard = Discard
matroska-chapters-save-changes = Save chapter changes?
matroska-chapters-delete-edition =
    { $count ->
        [one] Delete this edition with its { $count } chapter?
       *[other] Delete this edition with its { $count } chapters?
    }
matroska-show-chapter-fault = Show
matroska-chapter-time-not-read = Use the format 0:01:30.090.
matroska-chapter-language-not-read = Each name needs a language tag, such as en or pt-BR.
matroska-chapter-ends-before-start = Each chapter must end after it starts.
matroska-chapter-needs-end = Each chapter in an ordered edition needs an end time.
matroska-chapter-two-names = Two names have the same language.
matroska-chapters-file-closed = This file is closed, so its chapters can’t be saved.
matroska-chapters-changed-since = The file’s chapters changed on disk. Overwrite them with your changes?

matroska-mux-preset = Preset
matroska-mux-preset-this-project = This project
matroska-mux-preset-default = Default
matroska-mux-preset-yours = Yours
matroska-mux-preset-of-yours = { $name } (yours)
matroska-mux-preset-options-left-out = Ignored the preset’s additional options because this project isn’t trusted.
matroska-mux-preset-output-left-out = Untrusted project: the preset can’t save outside the project folder.
matroska-mux-preset-unreadable = Couldn’t read the preset “{ $name }”: { $reason }
matroska-mux-hss-making = Compiling { $file }…
matroska-mux-hss-problem = Can’t mux { $file } (row { $row }): { $why }
matroska-mux-hss-no-frame-times = Can’t mux { $file }: row { $row } needs video frame times. Open the file and its video in HikariSub and mux from there.
matroska-mux-hss-lua-not-allowed = Can’t mux { $file }: row { $row } runs Lua that isn’t allowed. Trust its folder to allow it, or use --trust on the command line.
matroska-mux-hss-read-only = Can’t mux { $file }: it requires a newer version of HikariSub and is open read-only.
matroska-mux-hss-not-saveable = Can’t mux { $file }: some changes can’t be stored in a .hss file. Save the file to see details.
matroska-mux-picks-options-left-out = Ignored saved additional options because this file isn’t in a trusted project.
matroska-mux-picks-files-left-out = Untrusted project: can’t access files outside this folder.
matroska-mux-picks-unreadable = Couldn’t read saved mux settings: { $reason }
matroska-mux-remember-in-file = Remember these choices in { $file }
matroska-mux-remember-in-project = Remember these choices in the project
matroska-mux-remember-undo = Mux choices
matroska-mux-picks-video-outside = This file references a video outside its folder. Since the project isn’t trusted, choose the video manually.
matroska-mux-picks-video-missing = This file’s video wasn’t found: { $file }
matroska-mux-picks-set-more = This file also sets options, tags, flags or splitting that this window doesn’t show.
matroska-mux-picks-unknown-fields = Unrecognised track fields: { $fields }
matroska-mux-picks-unknown-name-parts = Ignored output or title using unrecognised placeholders: { $parts }
matroska-mux-not-remembered = Couldn’t save mux settings
matroska-mux-not-remembered-closed = The file was closed.
matroska-mux-not-remembered-changed = Settings were modified elsewhere since this window opened.
matroska-mux-not-remembered-would-lose-text = Can’t update project.toml without losing formatting or comments. Edit it manually.
matroska-mux-not-remembered-unwritten = Couldn’t write to the file.
matroska-mux-error-picked-tracks-gone = Not found in this video: { $tracks }
matroska-mux-leave-out-gone = Leave them out
matroska-mux-hss-included-chapters-left-out = An included file has chapters. They aren’t added.
matroska-mux-export = Export…
matroska-mux-export-recipe-file = Recipe (.mux.hss), for other episodes to include
matroska-mux-export-options-file = Options for mkvmerge (.options.json)
matroska-mux-export-command-file = Command line (.command.txt)
matroska-mux-export-powershell-file = Command line for PowerShell (.command.txt)
matroska-mux-export-paths = The options and command line include full file paths, which may contain your username.
matroska-mux-export-exists = These files already exist
matroska-mux-choose-export = Export the recipe as
matroska-mux-hss-files = HikariSub files
matroska-mux-json-files = JSON files
matroska-mux-text-files = Text files
matroska-mux-exporting = Exporting the recipe…
matroska-mux-exported = Recipe exported
matroska-mux-copy-command = Copy command
matroska-mux-import-settings = Import MKVToolNix settings…
matroska-mux-choose-settings = Choose a MKVToolNix settings file
matroska-mux-mtxcfg-files = MKVToolNix settings
matroska-mux-not-imported-appended = Not imported: files appended to non-video tracks, or partial segments.
matroska-mux-not-imported-emphasis = Not imported: audio emphasis.
matroska-mux-not-imported-chapter-file = Chapter file kept as-is under additional options.
matroska-mux-not-imported-generation = Generated chapters kept under additional options.
matroska-mux-not-imported-playlist = Not imported: playlists aren’t supported.
matroska-mux-imported-file = Imported from outside { $folder }: { $file }
matroska-mux-imported-options = Imported options for mkvmerge: { $options }
matroska-mux-not-imported-file = Not imported: { $file } can’t be used from here.
matroska-mux-template-replace = Replace “{ $name }”
matroska-mux-template-new = New template
matroska-mux-template-name = Name
matroska-mux-template-place = Save in
matroska-mux-template-save = Save
matroska-mux-template-name-taken = A preset with this name already exists.
matroska-mux-template-bad-name = Invalid file name.
matroska-mux-template-would-lose-text = This would remove comments from the preset. Save it as a new template.
matroska-mux-template-not-saved = Couldn’t save the template: { $reason }

matroska-mux-no-video-selected = No video selected

matroska-mux-video-summary = { $arg1 } · { $arg2 } video kept

matroska-mux-video-audio-summary = { $arg1 } · { $arg2 } video, { $arg3 } audio ({ $arg4 }) kept

matroska-mux-subtitles-summary =
    { $count ->
        [one] { $count } subtitle track · { $arg1 }
       *[other] { $count } subtitle tracks · { $arg1 }
    }

matroska-mux-chapters-from-hss =
    { $count ->
        [one] { $count } chapter from .hss
       *[other] { $count } chapters from .hss
    }

matroska-mux-chapters-from-video =
    { $count ->
        [one] { $count } chapter from video
       *[other] { $count } chapters from video
    }

matroska-mux-no-chapters = No chapters

matroska-mux-output-replaces-existing = { $arg1 } · replaces existing

matroska-mux-output-already-exists = { $arg1 } · already exists

matroska-mux-output-new-file = { $arg1 } · new file

matroska-mux-error-hss-forbidden = Can’t attach a .hss file directly. Add it as a subtitle track to mux its compiled ASS.

matroska-mux-no-title = (no title)

matroska-mux-window-title-of = Mux to MKV · { $arg1 }
matroska-mux-reading = Reading { $file }…
matroska-mux-choose-video = Choose a video
matroska-mux-choose-output = Save the MKV as
matroska-mux-tools-found = MKVToolNix { $version } · { $folder }
matroska-mux-install-command = Install it with: { $command }
matroska-mux-install-website = Download MKVToolNix from mkvtoolnix.download.
matroska-mux-choose-mkvtoolnix = Choose the MKVToolNix folder
matroska-mux-mkv-files = MKV files
matroska-mux-locate = Locate MKVToolNix…
matroska-mux-close = Close
matroska-mux-replace = Replace
matroska-mux-stop = Stop
matroska-mux-stop-question = Stop muxing? The incomplete output file will be deleted.
matroska-mux-keep-muxing = Keep muxing
matroska-mux-back = Back
matroska-mux-show-in-folder = Show in folder
matroska-mux-checking = Checking the file…
matroska-mux-done = { $file } is ready
matroska-mux-done-with-warnings = { $file } is ready (with MKVToolNix warnings)
matroska-mux-needs-full-mux = Needs a full mux
matroska-mux-in-place-no-tool = mkvpropedit wasn’t found
matroska-mux-in-place-no-changes = No changes to the video yet
matroska-mux-edit-in-place-question = Modify { $file } in place?
matroska-mux-edit-in-place-copy = Changes are applied to a copy and verified first, requiring { $size } MB of free space.
matroska-mux-edit-in-place-other-names = This file has another hard link, which will keep the previous version.
matroska-mux-edit-in-place-yes = Edit in place
matroska-mux-editing-in-place = Editing { $file }…
matroska-mux-edited-in-place = Updated { $file }
matroska-mux-edited-in-place-with-warnings = Updated { $file } (with MKVToolNix warnings)
matroska-mux-edited-in-place-failed = Couldn’t update { $file }
matroska-mux-change-title = New title: { $title }
matroska-mux-change-no-title = Title removed
matroska-mux-change-track-name = Track { $number }, new name: { $name }
matroska-mux-change-no-track-name = Track { $number }, name removed
matroska-mux-change-track-language = Track { $number }, new language: { $language }
# { $flag } is a flag's name such as "Forced", and { $value } is "on" or "off".
matroska-mux-change-track-flag = Track { $number }, { $flag }: { $value }
matroska-mux-change-no-chapters = Chapters removed
matroska-mux-change-chapters = Chapters replaced with document chapters
matroska-mux-change-attachment-removed = Attachment removed: { $name }
matroska-mux-change-attachment-added = Attachment added: { $name } ({ $file })
matroska-mux-done-parts =
    { $count ->
        [one] { $count } file is ready
       *[other] { $count } files are ready
    }
matroska-mux-failed = Couldn’t create { $file }
matroska-mux-partial-kept = Kept the incomplete file; no existing files were overwritten.
matroska-mux-partial-parts-kept = Kept incomplete files (nothing overwritten): { $files }
matroska-mux-old-parts = Leftover files from an interrupted mux: { $files }
# Files beside the parts of a split output, with the names of further parts.
matroska-mux-other-parts = Not from this mux: { $files }
matroska-mux-fonts-checking = Checking the fonts…
matroska-mux-fonts-not-checked = Fonts weren’t checked. Existing fonts in the video will be kept.
matroska-mux-fonts-none-used = no fonts used
matroska-mux-fonts-left-out = A used subtitle font was excluded
matroska-mux-fonts-look-different = Subtitles render differently with only these fonts
matroska-mux-fonts-show = Show
matroska-mux-fonts-hide = Hide
matroska-mux-font-not-on-this-computer = Not on this computer
matroska-mux-font-drawn-with-another = Drawn with another font
matroska-mux-font-has-no-characters = Has no { $characters }
matroska-mux-font-unused = Unused
matroska-mux-font-restricted = Licence forbids embedding
matroska-mux-font-in-the-video = In the video
matroska-mux-font-for-subtitles = For subtitles
matroska-mux-font-subset = Only the characters in use
matroska-mux-font-not-subset = Can’t subset; attached whole
matroska-mux-fonts-whole = Attached whole: { $fonts }
matroska-mux-error-no-renderer = The subtitle renderer isn’t available.
matroska-mux-error-not-drawable = The subtitle renderer can’t read these subtitles.
matroska-mux-check-fonts = Track { $number } renders differently using only the fonts in this file.
matroska-mux-from-this-file = This file
matroska-mux-from-an-earlier-mux = From an earlier mux · replaced
matroska-mux-chapters-need-hss = Convert to .hss to keep chapters with the subtitles
matroska-mux-video-has-no-chapters = No chapters in the video
matroska-mux-field-track = Track
matroska-mux-field-file = File
matroska-mux-field-title = Title
matroska-mux-field-type = Type
matroska-mux-field-codec = Codec
matroska-mux-type-video = Video
matroska-mux-type-audio = Audio
matroska-mux-type-subtitles = Subtitles
matroska-mux-type-buttons = Buttons
matroska-mux-flag-enabled = Enabled
matroska-mux-flag-hearing-impaired = Hearing impaired
matroska-mux-flag-visual-impaired = Visual impaired
matroska-mux-flag-text-descriptions = Text descriptions
matroska-mux-flag-original = Original
matroska-mux-flag-on = on
matroska-mux-flag-off = off

matroska-mux-subtitle-tracks =
    { $count ->
        [one] { $count } subtitle track
       *[other] { $count } subtitle tracks
    }

matroska-mux-error-language = “{ $tag }” is not a language code
matroska-mux-view = View
matroska-mux-tracks = Tracks
matroska-mux-add-subtitles = Add subtitles…
matroska-mux-remove-file = Remove
matroska-mux-choose-files = Choose files
matroska-mux-track-files = Video, audio and subtitle files
matroska-mux-all-files = All files
matroska-mux-attachment-from = From { $file }
matroska-mux-add-attachment = Add attachment…
matroska-mux-field-mime = MIME type
matroska-mux-field-description = Description
matroska-mux-picks-attachments-gone = These attachments weren’t found or have changed, so they were left out: { $names }
matroska-mux-legacy-font-types = Legacy font types, for older players
matroska-mux-subset-fonts = Subset fonts
matroska-mux-field-split = Split
matroska-mux-field-split-places = Where to split
matroska-mux-split-none = Don’t split
matroska-mux-split-size = After a size
matroska-mux-split-duration = After a duration
matroska-mux-split-timestamps = At timestamps
matroska-mux-split-parts = Only parts, by timestamps
matroska-mux-split-parts-frames = Only parts, by frames
matroska-mux-split-frames = After frames
matroska-mux-split-chapters = Before chapters
matroska-mux-legacy-font-types-need = Legacy font types need MKVToolNix { $version } or newer
matroska-mux-webm = WebM mode
matroska-mux-stop-after-video = Stop after the video ends
matroska-mux-by-mkvmerge = Chosen by MKVToolNix
matroska-mux-yes = Yes
matroska-mux-no = No
matroska-mux-group-general = General
matroska-mux-group-timing = Timing
matroska-mux-group-colour = Colour
matroska-mux-group-projection = Projection
matroska-mux-group-miscellaneous = Miscellaneous
matroska-mux-field-global-tags = Global tags file
matroska-mux-field-segment-info = Segment info file
matroska-mux-field-segment-uid = Segment UID
matroska-mux-field-previous-uid = Previous segment UID
matroska-mux-field-next-uid = Next segment UID
matroska-mux-field-options = Additional options
matroska-mux-field-tags = Tags file
matroska-mux-field-compression = Compression
matroska-mux-field-delay = Delay (ms)
matroska-mux-field-stretch = Stretch
matroska-mux-field-default-duration = Default duration or FPS
matroska-mux-field-timestamps = Timestamp file
matroska-mux-field-character-set = Character set
matroska-mux-field-cues = Cues
matroska-mux-field-display-size = Display size
matroska-mux-field-aspect-ratio = Aspect ratio
matroska-mux-field-aspect-factor = Aspect ratio factor
matroska-mux-field-cropping = Cropping
matroska-mux-field-field-order = Field order
matroska-mux-field-stereo-mode = Stereo mode
matroska-mux-field-fix-timing = Fix bitstream timing
matroska-mux-field-colour-matrix = Matrix coefficients
matroska-mux-field-colour-bits = Bits per channel
matroska-mux-field-chroma-subsampling = Chroma subsampling
matroska-mux-field-cb-subsampling = Cb subsampling
matroska-mux-field-chroma-siting = Chroma siting
matroska-mux-field-colour-range = Range
matroska-mux-field-colour-transfer = Transfer characteristics
matroska-mux-field-colour-primaries = Primaries
matroska-mux-field-max-content-light = Max content light
matroska-mux-field-max-frame-light = Max frame light
matroska-mux-field-chromaticity = Chromaticity coordinates
matroska-mux-field-white-point = White point
matroska-mux-field-max-luminance = Max luminance
matroska-mux-field-min-luminance = Min luminance
matroska-mux-field-projection-type = Projection type
matroska-mux-field-projection-data = Private data
matroska-mux-field-projection-yaw = Yaw
matroska-mux-field-projection-pitch = Pitch
matroska-mux-field-projection-roll = Roll
matroska-mux-field-aac-sbr = AAC is SBR
matroska-mux-field-reduce-to-core = Reduce to core
matroska-mux-field-remove-dialogue-gain = Remove dialogue normalisation gain
matroska-mux-cues-iframes = Only keyframes
matroska-mux-cues-all = All frames
matroska-mux-range-unspecified = Unspecified
matroska-mux-range-broadcast = Broadcast
matroska-mux-range-full = Full
matroska-mux-range-by-matrix = By the matrix and transfer
matroska-mux-projection-rectangular = Rectangular
matroska-mux-projection-equirectangular = Equirectangular
matroska-mux-projection-cubemap = Cubemap
matroska-mux-projection-mesh = Mesh
matroska-mux-compression-zlib = zlib
matroska-mux-error-chooser = File chooser didn’t open: { $reason }
matroska-mux-error-tool-missing = Muxing requires MKVToolNix 54.0 or newer. Install it or locate an existing installation.
matroska-mux-error-tool-too-old = MKVToolNix { $found } is too old; version { $needed } or newer is required.
matroska-mux-error-tool-not-started = Couldn’t start { $tool }: { $reason }
matroska-mux-error-tool-failed = { $tool } failed: { $said }
matroska-mux-error-tool-timed-out = { $tool } timed out.
matroska-mux-error-output-exists = { $file } already exists.
matroska-mux-error-outputs-exist = These files already exist: { $files }
matroska-mux-error-part-is-link = { $file } is a symbolic link, which split output doesn’t follow. Remove it or choose another name.
matroska-mux-error-number-in-name = MKVToolNix treats “%d” in { $file } as a part-number placeholder. Choose a path without “%d”.
matroska-mux-error-not-put-back = Couldn’t restore the original files ({ $reason }). They remain at: { $files }
matroska-mux-error-video-changed = { $file } has changed since it was opened here. Choose it again.
matroska-mux-error-video-in-queue = A mux in the queue uses { $file }. Edit it when that mux is done.
matroska-mux-error-video-in-use = { $file } is in use by HikariSub or another program. Close the video first.
matroska-mux-error-stretch-appended = MKVToolNix can’t stretch a track of a video with appended files. Remove the stretch or the files.
matroska-mux-error-not-enough-space = Not enough disk space: needs { $needed } GB, only { $free } GB available.
matroska-mux-error-unsupported-source = MKVToolNix can’t read { $file }.
matroska-mux-error-unreadable = Couldn’t read { $file }: { $reason }
matroska-mux-error-not-writable = Couldn’t write { $file }: { $reason }
matroska-mux-error-unknown-name-part = Unknown name part { $part }
matroska-mux-error-bad-split = MKVToolNix can’t split the output at “{ $split }”.
matroska-mux-error-chapter-without-end = Chapter { $time } has no end time. Every chapter in an ordered edition needs one.
matroska-mux-error-messages-redirected = Additional options can’t redirect MKVToolNix’s messages to a file.
matroska-mux-error-unknown-track-property = Unknown track property { $name }
matroska-mux-error-bad-chapters = Couldn’t read chapters: { $reason }
matroska-mux-error-bad-recipe = Couldn’t read mux settings: { $reason }
matroska-mux-error-not-nameable = { $file } is on another drive, so a relative path can’t be stored.
matroska-mux-error-bad-mtxcfg = Couldn’t read MKVToolNix settings file: { $reason }
matroska-mux-error-mtxcfg-version = MKVToolNix settings version { $version } isn’t supported.
matroska-mux-error-output-busy = Another mux is currently writing { $file }.
matroska-mux-error-output-is-subtitles = { $file } has a subtitle extension. Choose a name ending in .mkv.
matroska-mux-error-leads-outside = { $file } resolves outside the untrusted project folder.
matroska-mux-error-queue-elsewhere = The mux queue is running in another HikariSub window.
matroska-mux-error-crashed = Muxing stopped unexpectedly.
matroska-mux-error-output-in-queue = { $file } is in the mux queue. Choose another name, or add this mux to the queue.
matroska-mux-outputs-are-queued = Another queued mux also writes these files. Overwrite them when this mux runs?
matroska-mux-part-and-others = { $file } and its other parts
matroska-mux-output-is-queued = Another queued mux also writes { $file }. Overwrite it when this mux runs?
matroska-mux-queue-jobs-unreadable =
    { $count ->
        [one] { $count } mux in the queue couldn’t be read. The old queue file was kept.
       *[other] { $count } muxes in the queue couldn’t be read. The old queue file was kept.
    }
matroska-mux-queue-not-saved = Couldn’t save the mux queue
matroska-mux-close-the-window-first = Another mux is open. Close it first.
matroska-mux-job-not-opened = Couldn’t reopen the mux
matroska-mux-error-bad-queue = Couldn’t read the mux queue: { $reason }
matroska-mux-error-bad-argument = Unknown argument { $argument }
matroska-mux-error-bad-jobs = --jobs takes a number from 1 to { $max }, not “{ $value }”.
matroska-mux-error-missing-argument = Missing value after { $after }
matroska-mux-error-cancelled = Muxing was cancelled.

matroska-mux-check-not-possible = Couldn’t verify the output file: { $reason }
matroska-mux-check-title = Title: expected “{ $expected }”, found “{ $found }”.
matroska-mux-check-track-count = Tracks: expected { $expected }, found { $found }.
matroska-mux-check-edition-count = Chapter editions: expected { $expected }, found { $found }.
matroska-mux-check-track = Track { $number }, { $what }: expected “{ $expected }”, found “{ $found }”.
matroska-mux-check-attachment-missing = The attachment { $name } is missing.
matroska-mux-check-attachment-differs = Attachment { $name } doesn’t match the expected type or size.
matroska-mux-check-attachment-not-left-out = Attachment { $name } should have been excluded.
matroska-mux-check-edition = Chapter edition { $number } doesn’t match the expected names, times or titles.
matroska-mux-check-input-hash = Missing input checksum metadata.

matroska-mux-language-search = Search languages…
matroska-mux-language-no-matches = No matching languages
matroska-mux-language-group-recent = Recent
matroska-mux-language-group-common = Common
matroska-mux-language-group-all = All languages
matroska-mux-language-ar = Arabic
matroska-mux-language-de = German
matroska-mux-language-en = English
matroska-mux-language-es = Spanish
matroska-mux-language-es-419 = Spanish (Latin America)
matroska-mux-language-fr = French
matroska-mux-language-hi = Hindi
matroska-mux-language-id = Indonesian
matroska-mux-language-it = Italian
matroska-mux-language-ja = Japanese
matroska-mux-language-ko = Korean
matroska-mux-language-ms = Malay
matroska-mux-language-nl = Dutch
matroska-mux-language-pl = Polish
matroska-mux-language-pt = Portuguese
matroska-mux-language-pt-br = Portuguese (Brazil)
matroska-mux-language-ru = Russian
matroska-mux-language-ta = Tamil
matroska-mux-language-th = Thai
matroska-mux-language-tr = Turkish
matroska-mux-language-uk = Ukrainian
matroska-mux-language-vi = Vietnamese
matroska-mux-language-zh-hans = Chinese (Simplified)
matroska-mux-language-zh-hant = Chinese (Traditional)

matroska-mux-fonts-without-characters =
    { $count ->
        [one] { $count } font lacks characters
       *[other] { $count } fonts lack characters
    }
