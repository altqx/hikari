plugins-the-file-is-not-a = Not a valid plugin package (expected a zip containing hikari-plugin.json).

plugins-the-package-holds-a-link = Package contains a symlink, which HikariSub won’t install: { $arg1 }

plugins-the-package-is-too-large = Package exceeds the limit of { $arg1 } files or { $arg2 } MB unpacked.

plugins-hikari-plugin-json-is-not = hikari-plugin.json is not valid JSON: { $arg1 }

plugins-hikari-plugin-json-repeats-the = hikari-plugin.json has duplicate id “{ $arg1 }” at { $arg2 }.

plugins-this-plugin-needs-hikari-api = Requires Hikari API { $arg1 }, but this version provides { $arg2 }. Update HikariSub to install it.

plugins-hikari-plugin-json-fails-the = hikari-plugin.json fails the plugin schema at { $arg1 }: { $arg2 }

plugins-the-package-holds-a-file = Package contains a disallowed filename: { $arg1 }

plugins-the-package-has-no-hikari = Package is missing a top-level hikari-plugin.json.

plugins-the-package-lacks-its-main = Package is missing its main file: { $arg1 }.

plugins-the-package-breaks-the-media = Package violates media rules: { $arg1 } { $arg2 }.

plugins-the-package-lacks-its-panel = Package is missing its panel file: { $arg1 }.

plugins-imports-which-plugin-panels-can = { $arg1 } imports disallowed module { $arg2 }.

plugins-the-package-lacks-its-content = Package is missing its content file: { $arg1 }.

plugins-the-package-s-content-file = Can’t read content file { $arg1 }: it { $arg2 }.

plugins-names-the-text-at-and = { $arg1 } references { $arg2 } at { $arg3 }, which is missing from i18n/en.json.

plugins-the-package-has-a-signature = Package is signed, but its manifest has no publicKey to verify it.

plugins-plugins-json-in-the-user = Can’t read plugins.json in the user folder: { $arg1 }

plugins-the-download-isn-t-the = Downloaded file doesn’t match the marketplace listing: { $arg1 }.

plugins-the-package-is-signed-by = Package is signed by a key not listed in its manifest.

plugins-the-signature-doesn-t-match = Signature doesn’t match the package; it may have been tampered with.

plugins-the-signature-s-trusted-comment = Signature’s trusted comment was modified after signing.

plugins-the-minisig-file-beside-the = Adjacent .minisig file is not a valid minisign signature.

plugins-full-trust-it-may-show = Full trust: can show its own web panels inside HikariSub.

plugins-shows-its-own-panels-inside = Shows its own panels inside HikariSub

plugins-read-and-edit-every-open = Read and edit every open subtitle file: { $arg1 }

plugins-connect-to = Connect to { $arg1 }: { $arg2 }

plugins-read-git-repositories = Read open Git repositories (changes, branches, tags and history): { $arg1 }

plugins-change-git-repositories = Modify open Git repositories (stage, commit, switch branches, stash, pull and push). HikariSub asks before discarding or pushing: { $arg1 }

plugins-use-git-sites = Use your Git host account to read pull requests and, with your approval each time, comment, review, create and merge. Never sees your token: { $arg1 }

plugins-git-question = { $plugin } wants to run this Git action. Content under “Message”, “Title”, “Text”, “Stash” and “Thread” comes from the plugin or other people.

plugins-git-allow = Allow once

plugins-git-deny = Don’t allow

plugins-set-text-in-your-discord = Set text in your Discord status: { $arg1 }

plugins-ask-you-for-a-folder-e5a4d263 = Ask you for a folder to read and write, { $arg1 }: { $arg2 }

plugins-ask-you-for-a-folder-4e2cf5f0 = Ask you for a folder to read, { $arg1 }: { $arg2 }

plugins-the-marketplace-revoked-this-version = The marketplace revoked this version. Install another one to turn it on.

plugins-command = Command: { $arg1 }

plugins-panel = Panel: { $arg1 }

plugins-hikarisub-couldn-t-finish = HikariSub couldn’t finish: { $arg1 }

plugins-plugins-need-a-user-folder = Plugins require a user folder, which this copy doesn’t have.

plugins-the-package-is-larger-than = Package exceeds 1 MiB; agents can’t install it.

plugins-hikarisub-can-t-read = HikariSub can’t read { $arg1 }.

plugins-there-is-no-user-folder = There is no user folder to write the plugin to.

plugins-that-is-not-a-plugin = Not a valid plugin id.

plugins-hikari-plugin-json-isn-t = hikari-plugin.json isn’t valid: { $arg1 }

plugins-hikarisub-can-t-write = HikariSub can’t write { $arg1 }.

plugins-plugins-are-not-available = Plugins are not available.

plugins-the-package-changed-after-the = Package changed after approval; installation cancelled.

plugins-the-plugin-changed-while-its = The plugin changed while its update downloaded.

plugins-this-package-is-not-an = This package is “{ $arg1 }”, not an update of “{ $arg2 }”.

plugins-choose-a-plugin-package-first = Choose a plugin package first.

plugins-plugins = Plugins

plugins-turned-off-206b6f8c = Turned off

plugins-didn-t-start-1830168e = Didn’t start

plugins-stopped-52e7f157 = Stopped

plugins-from-the-marketplace = From the marketplace

plugins-ok = OK

plugins-the-signing-key-changed-the = Signing key changed from { $arg1 } to { $arg2 }. Install only if you know the author rotated keys.

plugins-this-package-isn-t-signed = This package is unsigned, while the installed copy was signed by key { $arg1 }. Install only if you trust the source.

plugins-unverified-source-signed-by-key = Unverified source, signed by key { $arg1 }. Updates must be signed by the same key.

plugins-unverified-the-package-isn-t = Unverified: unsigned package; author cannot be verified.

plugins-plugin-not-installed = Plugin not installed

plugins-install-plugin = Install plugin

plugins-can-t-be-installed-while = “{ $arg1 }” can’t be installed while plugin updates are off.

plugins-the-link-came-from-the = HikariSub verifies marketplace links against its signed index, so plugin updates must be enabled first.

plugins-turn-on-plugin-updates = Turn on plugin updates

plugins-update-plugin = Update plugin

plugins-reinstall-plugin = Reinstall plugin

plugins-downgrade-plugin = Downgrade plugin

plugins-install-3654a168 = Install “{ $arg1 }” { $arg2 }?

plugins-update-from-to = Update “{ $arg1 }” from { $arg2 } to { $arg3 }?

plugins-reinstall = Reinstall “{ $arg1 }” { $arg2 }?

plugins-replace-with-the-older = Replace “{ $arg1 }” { $arg2 } with the older { $arg3 }?

plugins-it-asks-for-these-permissions = Requested permissions

plugins-it-asks-for-no-permissions = No extra permissions beyond the active subtitle file.

plugins-install-it-only-if-trusted = Install only if you trust { $arg1 }. It can show its own web panels inside HikariSub.

plugins-signed-by-and-checked-against = Signed by { $arg1 } and checked against the marketplace.

plugins-trust-and-install = Trust and install

plugins-install-with-full-trust = Install with full trust

plugins-cancelling = Cancelling…

plugins-progress = Progress

plugins-the-plugin-hasn-t-stopped = The plugin is still running. Stopping it now discards unapplied work.

plugins-stop = Stop

plugins-cancel = Cancel

plugins-every-plugin-can-read-and = All plugins can read and edit the active document in a single undo step.

plugins-uninstall-keep-its-data = Uninstall, keep its data

plugins-uninstall-and-remove-its-data = Uninstall and remove its data

plugins-uninstall-65596b44 = Uninstall

plugins-uninstall-plugin = Uninstall plugin

plugins-uninstall-75389a99 = Uninstall “{ $arg1 }”?

plugins-it-has-saved-data-in = Saved data is in the user folder. Keep it if you plan to reinstall later.

plugins-plugin-not-uninstalled = Plugin not uninstalled

plugins-updates = Updates

plugins-disabled = Disabled

plugins-installed-4005b21d = Installed

plugins-marketplace = Marketplace

plugins-check-for-updates = Check for updates

plugins-filter = Filter

plugins-filter-plugins = Filter plugins

plugins-no-plugins-installed-install-one = No plugins installed. Install one from a .hikariplugin file.

plugins-no-plugin-matches-the-filter = No plugin matches the filter.

plugins-no-plugin-is-disabled = No plugin is disabled.

plugins-every-plugin-is-up-to = Every plugin is up to date.

plugins-checking-for-updates = Checking for updates…

plugins-no-check-for-updates-yet = Not checked for updates yet.

plugins-installed-plugins = Installed plugins

plugins-unverified-signed-by-key = Unverified, signed by key { $arg1 }

plugins-unverified-unsigned = Unverified, unsigned

plugins-full-trust = Full trust

plugins-revoked = Revoked

plugins-waits-for-you = { $arg1 } waits for you

plugins-by-hikarisub = By HikariSub

plugins-new = New

plugins-allowed-now = allowed now

plugins-it-asks-for-more-than-8839cfad = Requests more permissions than { $arg1 }

plugins-changes-in = Changes in { $arg1 }

plugins-keep = Keep { $arg1 }

plugins-this-project-turns-plugins-on = This project overrides plugin states or settings.

plugins-trust-this-folder-to-use = Trust this folder to use them

plugins-this-project-uses-which-isn = This project uses { $arg1 }, which isn’t installed.

plugins-install-from-the-marketplace = Install from the marketplace

plugins-search-plugins = Search plugins

plugins-all-categories = All categories

plugins-category = Category

plugins-loading-the-marketplace = Loading the marketplace…

plugins-the-marketplace-lists-no-plugins = The marketplace lists no plugins yet.

plugins-no-plugin-matches-the-search = No plugin matches the search.

plugins-try-again = Try again

plugins-marketplace-plugins = Marketplace plugins

plugins-update = Update

plugins-downloading-f881517a = Downloading…

plugins-update-to = Update to { $arg1 }

plugins-install-ee473786 = Install

plugins-it-needs-hikarisub-or-later = It needs HikariSub { $arg1 } or later. Update HikariSub to install it.

plugins-nothing-beyond-the-basics-no = Active document only; no network, folder or other-document access.

plugins-what-s-new-in = What’s new in { $arg1 }

plugins-needs = Needs

plugins-hikarisub-or-later = HikariSub { $arg1 } or later

plugins-licence = Licence

plugins-updated = Updated

plugins-source = Source

plugins-is-in-the-marketplace-signed = “{ $arg1 }” is in the marketplace with the same signing key. Switch to marketplace to get automatic updates.

plugins-not-now = Not now

plugins-move-to-the-marketplace = Move to the marketplace

plugins-the-marketplace-revoked-version-so = The marketplace revoked version { $arg1 }, so HikariSub turned it off: { $arg2 }

plugins-install-cdc12bbe = Install { $arg1 }

plugins-asks-for-more-than-does = { $arg1 } requests more permissions than { $arg2 } and needs your approval.

plugins-review = Review…

plugins-roll-back-to = Roll back to { $arg1 }

plugins-plugin-not-rolled-back = Plugin not rolled back

plugins-on = On

plugins-off = Off

plugins-plugin-not-changed = Plugin not changed

plugins-install-updates-automatically = Install updates automatically

plugins-trust-tool-marks-from = Trust tool marks from { $arg1 }

plugins-its-tools-that-only-read = Read-only tools will run without asking. Until then, every tool asks for approval first.

plugins-it-didn-t-start = It didn’t start.

plugins-sandbox-not-applied = Not started: HikariSub can’t sandbox it on this computer ({ $arg1 }).

plugins-a-program-didn-t-start = A program of { $arg1 } didn’t start.

plugins-its-program-wasn-t-started = Program not started: HikariSub can’t sandbox it on this computer ({ $arg1 }).

plugins-plugins-run-without-a-complete = Plugins run without a complete sandbox on this system: { $arg1 }

plugins-it-stopped = It stopped.

plugins-start-again = Start again

plugins-copy-0be4419c = Copy

plugins-permissions = Permissions

plugins-hikarisub-keeps-it-to-these = Enforces these permissions, though OS sandboxing isn’t available on this system.

plugins-remembered-folders = Remembered folders

plugins-remembered-folder = { $arg1 }: { $arg2 }

# A plugin's background job: the plugin's name, then what the job does
plugins-text-c31e6138 = { $arg1 }: { $arg2 }

plugins-forget = Forget

plugins-asks-again-the-next-time = { $arg1 } asks again the next time it needs this folder

plugins-marks = Marks

plugins-clear-marks = Clear marks

plugins-removes-s-marks-from-the = Removes { $arg1 }’s marks from the Grid of { $arg2 }

plugins-what-it-adds = What it adds

plugins-settings = Settings

plugins-open-in-settings = Open in Settings…

plugins-update-from-file = Update from file…

plugins-open-data-folder = Open data folder

plugins-open-plugins-folder = Open plugins folder

plugins-uninstall-3361dfee = Uninstall…

plugins-install-from-file = Install from file…

plugins-marks-line-s-in =
    { $count ->
        [one] Marks { $count } line in { $arg1 }
       *[other] Marks { $count } lines in { $arg1 }
    }

plugins-check-for-plugin-updates = Check for plugin updates

plugins-at-start-and-once-a = On startup and once a day. Downloads the full index without sending your installed plugins.

plugins-only-for-marketplace-plugins-once = Marketplace plugins only, once idle. Updates requesting new permissions wait for approval.

plugins-close = Close

plugins-also-in-settings-updates-and = Also in Settings › Updates and privacy

plugins-choose-a-plugin-package = Choose a plugin package

plugins-hikarisub-plugins-hikariplugin = HikariSub plugins (*.hikariplugin)

plugins-the-plugin-isn-t-installed = The plugin isn’t installed, is turned off, or no longer has this command

plugins-it-stopped-unexpectedly = It stopped unexpectedly.

plugins-it-was-force-stopped = It was force stopped.

plugins-can-t-start = Can’t start: { $arg1 }

plugins-its-nodes-can-t-run = Its nodes can’t run: { $arg1 }

# $arg1: a node's id. $arg2: its code file in the plugin's folder. Shown inside "Its nodes can’t run: …".
plugins-node-code-unreadable = the node “{ $arg1 }”: can’t read { $arg2 }

# $arg1: a node's id. $arg2: its code file in the plugin's folder. Shown inside "Its nodes can’t run: …".
plugins-node-code-too-large = the node “{ $arg1 }”: { $arg2 } is larger than 1 MiB

plugins-the-plugin-didn-t-start = The plugin didn’t start.

plugins-failed = “{ $arg1 }” failed.

plugins-its-handler-failed = Its { $arg1 } handler failed: { $arg2 }

plugins-the-plugin-stopped-unexpectedly-its = Plugin stopped unexpectedly. It will restart on its next command.

plugins-force-stopped = Force stopped.

plugins-the-plugin-isn-t-running = The plugin isn’t running.

plugins-from = { $arg1 }, from { $arg2 }

plugins-about = About { $arg1 }

plugins-rolled-back-to = { $arg1 } rolled back to { $arg2 }

plugins-automatic-updates-skip-the-version = Automatic updates will skip the version you rolled back from.

plugins-undo = Undo

plugins-turned-off-104fb34a = { $arg1 } turned off

plugins-the-marketplace-revoked-version = The marketplace revoked version { $arg1 }: { $arg2 }.

plugins-show = Show

plugins-hikarisub-closed-while-s-panel = HikariSub closed while { $arg1 }’s panel was open.

plugins-loading-the-panel = Loading the panel…

plugins-the-panel-couldn-t-load = The panel couldn’t load.

plugins-its-panels-stay-closed-until = Its panels stay closed until you choose Load again.

plugins-load-again = Load again

plugins-isn-t-installed = { $arg1 } isn’t installed.

plugins-its-plugin = Its plugin

plugins-is-turned-off = { $arg1 } is turned off.

plugins-is-turned-off-by-this-project = { $arg1 } is turned off by this project.

plugins-didn-t-start-6ba6a093 = { $arg1 } didn’t start.

plugins-stopped-a051c57e = { $arg1 } stopped.

plugins-the-layout-keeps-this-place = The layout keeps this place for its panel “{ $arg1 }”.

plugins-open-plugins = Open Plugins…

plugins-turn-on = Turn on

plugins-details = Details

plugins-the-marketplace-s-list-isn = Ignored marketplace index: not signed by the marketplace key.

plugins-the-marketplace-s-signature-belongs = Ignored marketplace index: signature belongs to a different file.

plugins-the-marketplace-sent-an-older = Ignored marketplace index: older than the version already cached.

plugins-couldn-t-read-the-marketplace = Couldn’t read the marketplace’s list: { $arg1 }

plugins-hikarisub-couldn-t-reach-the = HikariSub couldn’t reach the marketplace: { $arg1 }

plugins-isn-t-in-the-marketplace = “{ $arg1 }” isn’t in the marketplace for this HikariSub.

plugins-the-marketplace-lists-a-download = Refused download: URL is outside the marketplace domain.

plugins-couldn-t-download-the-plugin = Couldn’t download the plugin: { $arg1 }

plugins-asks-for-a-folder-to-308d051e = { $arg1 } asks for a folder to read and write: { $arg2 }

plugins-asks-for-a-folder-to-b7bd0b0f = { $arg1 } asks for a folder to read: { $arg2 }

plugins-remember-this-folder-for = Remember this folder for { $arg1 }

plugins-choose-folder = Choose folder…

plugins-save-a-file = { $arg1 }: save a file

plugins-choose-a-file = { $arg1 }: choose a file

plugins-all-files = All files (*)

plugins-hikarisub-closed-while-its-panel = HikariSub closed while its panel was open, so its panels stay closed until you choose Load again.

plugins-its-panel-couldn-t-load = Its panel “{ $arg1 }” couldn’t load: { $arg2 }

plugins-works-in-the-background-while = Works in the background while HikariSub is open: { $arg1 }

# A plugin's command or event has run for more than 10 seconds
plugins-is-still-working = { $arg1 } is still working

plugins-a-timer = A timer

plugins-suggestions = Suggestions

plugins-starting = Starting

plugins-the-plugin-is-stopped-start = Plugin is stopped. Restart it from its details panel.

plugins-has-too-much-to-do = Plugin is busy. Try again shortly.

plugins-runs-programs-that-come-with-253dd197 = Runs programs that come with it: { $arg1 }

plugins-runs-programs-that-come-with-0586728c = Runs programs that come with it: { $arg1 }: { $arg2 }

plugins-connects-to-the-internet = Connects to the internet

plugins-can-read-your-files = Can read your files

plugins-hikari-plugin-json-names-the = hikari-plugin.json references undeclared command “{ $arg1 }” at { $arg2 }.

plugins-hikari-plugin-json-binds-twice = hikari-plugin.json binds { $arg1 } twice, at { $arg2 }.

plugins-status-bar-item = Status bar item: { $arg1 }

plugins-shortcut-for = Shortcut: { $arg1 } for { $arg2 }

plugins-is-taken-by = { $arg1 } is taken by { $arg2 }

plugins-needs-an-open-file = Needs an open file

plugins-works-only-without-an-open-076acc74 = Works only without an open file

plugins-needs-a-selection = Needs a selection

plugins-works-only-without-a-selection = Works only without a selection

plugins-needs-two-or-more-selected = Needs two or more selected lines

plugins-works-only-with-one-line = Works only with one line selected or none

plugins-needs-an-open-video = Needs an open video

plugins-works-only-without-an-open-a9d41019 = Works only without an open video

plugins-needs-open-audio = Needs open audio

plugins-works-only-without-open-audio = Works only without open audio

plugins-needs-a-karaoke-line = Needs a karaoke line

plugins-works-only-on-a-line = Works only on a line without karaoke

plugins-needs-translation-mode = Needs Translation mode

plugins-works-only-outside-translation-mode = Works only outside Translation mode

plugins-the-package-lacks-its-program = The package lacks its program for this computer, { $arg1 }.

plugins-downloads-from = Downloads { $arg1 } from { $arg2 } ({ $arg3 })

plugins-not-available-for-this-computer = Not available for this computer

plugins-programs = Programs

plugins-isn-t-available-for-this = { $arg1 } isn’t available for this computer

plugins-isn-t-downloaded = { $arg1 } isn’t downloaded

plugins-downloading-4aa09d1c = Downloading { $arg1 }…

plugins-download-now = Download now

plugins-downloads-the-programs-needs = Downloads the programs { $arg1 } needs

plugins-its-programs-aren-t-downloaded = Its programs aren’t downloaded: “Let plugins connect to the internet” is off.

plugins-couldn-t-be-downloaded = { $arg1 } couldn’t be downloaded: { $arg2 }

plugins-it-isn-t-the-file = it isn’t the file the plugin names.

plugins-it-couldn-t-be-unpacked = it couldn’t be unpacked ({ $arg1 }).

plugins-it-doesn-t-hold = it doesn’t hold { $arg1 }.

plugins-it-couldn-t-be-kept = it couldn’t be kept.

plugins-the-plugin-is-the-program = The plugin is the program { $arg1 }, which isn’t available for this computer.

plugins-offers-mcp-servers-in-settings = Offers MCP servers in Settings › AI, off until you turn them on: { $arg1 }

plugins-text-71d2fba9 = { $arg1 } ({ $arg2 })

plugins-the-plugin-isn-t-on = The plugin isn’t on.

plugins-colour-theme = Colour theme: { $arg1 }

plugins-icon-theme = Icon theme: { $arg1 }

plugins-a-theme-can-t-be = A theme can’t be used: { $arg1 }

plugins-it-asks-for-more-than-f7459256 = Requests new permissions; waiting for your review.

# The badge on a plugin run from a folder while its author works on it
plugins-dev = Dev

plugins-dev-plugin-runs-from = Dev plugin, runs from { $arg1 }

plugins-load-dev-plugin = Load dev plugin

plugins-reload-dev-plugin = Reload dev plugin

plugins-load-from-its-folder = Load “{ $arg1 }” { $arg2 } from its folder?

plugins-reload-from-its-folder = Reload “{ $arg1 }” { $arg2 } from its folder?

plugins-it-asks-for-more-than-29bb32b3 = Requests new permissions

plugins-a-dev-plugin-runs-from = Runs unsigned from { $arg1 } and reloads on file changes. Uses separate data, settings and folders from any installed copy.

plugins-unload-and-remove-its-data = Unload and remove its data

plugins-unload-dev-plugin = Unload dev plugin

plugins-unload-a440ee98 = Unload “{ $arg1 }”?

plugins-the-installed-runs-again = The installed { $arg1 } runs again.

plugins-its-folder-stays-as-it = Its folder stays as it is.

plugins-unload-b54e1656 = Unload

plugins-plugin-not-unloaded = Plugin not unloaded

plugins-install-dev-plugin = Install dev plugin…

plugins-its-files-changed-but-hikarisub = Files changed with errors; kept running the last working version: { $arg1 }

plugins-its-files-changed-and-ask = Files changed and request new permissions; waiting for approval.

plugins-the-installed-is-overridden-by = A dev plugin overrides the installed { $arg1 } until unloaded.

plugins-choose-a-plugin-folder = Choose a plugin folder

plugins-unload-85f14665 = Unload…

plugins-its-manifest-now-says-the = Manifest id changed to “{ $arg1 }”. Unload and reload the folder.

plugins-stopped-020af7ed = { $arg1 } stopped: { $arg2 }

plugins-theme-gone = “{ $theme }” from { $plugin } is no longer available; switched to { $instead }.

plugins-icon-theme-gone = Icons “{ $theme }” from { $plugin } are no longer available; using HikariSub’s default icons.

plugins-save-a-copy-as-a = Save a copy as a theme plugin…

plugins-choose-where-to-save-the = Choose where to save the theme plugin

# disambiguation: a theme plugin saved from a theme
plugins-copy-192718eb = { $arg1 } copy

plugins-can-t-write-the-theme = Can’t write the theme plugin to { $arg1 }.

plugins-takes-text = “{ $arg1 }” takes text

plugins-no-system-keychain-to-keep = No system keychain to keep it in

plugins-couldn-t-keep-in-the = Couldn’t keep “{ $arg1 }” in the system keychain

plugins-webview-needs-x11 = This panel needs X11

plugins-webview-restart-xwayland = Restart on XWayland

plugins-webview-disabled-almalinux9 = Web view panels are disabled on AlmaLinux 9.

plugins-settings-ellipsis = Settings…

plugins-built-in-since = Built in since { $version }

plugins-node-plugin-turned-off = Plugin { $name } ({ $id }) is turned off

plugins-made-for-an-older-hikarisub = Built for an older HikariSub and incompatible with this version. Install a newer version.

plugins-sync-pending-heading = Waiting for approval (synced) ({ $count })

plugins-sync-pending-subtitle = Verify signatures and approve permissions on this computer before installing synced plugins.

plugins-sync-approve-install = Review and install…

plugins-sync-approving = Verifying…

plugins-sync-skip = Skip

plugins-sync-source-marketplace = Source: Marketplace ({ $origin })

plugins-sync-source-marketplace-author = Source: Marketplace · { $author }

plugins-sync-permissions-label = Requested permissions: { $permissions }

plugins-sync-permissions-none = No extra permissions requested

plugins-sync-permissions-unverified = Marketplace index not loaded yet; permissions will be checked before installing

plugins-sync-revoked-in-marketplace = Revoked in the marketplace; cannot install

plugins-sync-not-in-marketplace = Not available in the signed marketplace index

plugins-sync-remote-file-heading = From another machine (installed from file)

plugins-sync-remote-file-subtitle = Installed from a local file; listed only, not synced automatically. Install from file to add it here.

plugins-sync-local-file-note = Installed from a local file; listed only, not synced across computers.

plugins-sync-marketplace-unavailable = Marketplace is not available to verify this synced plugin.

plugins-sync-install-approved = Installed synced plugin “{ $name }”.
