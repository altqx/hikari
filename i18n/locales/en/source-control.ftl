source-control-panel-title = Source control
source-control-pull-requests-title = Pull requests
source-control-start-repository = Start a repository
source-control-clone-repository = Clone repository…
source-control-switch-branch = Switch branch…
source-control-clone-help = Copies a repository from a Git server and opens it as a project
source-control-show-help = Shows the changed files, commits and branches of the project
source-control-pull = Pull
source-control-push = Push
source-control-commit = Commit
source-control-commit-all = Commit all
source-control-merge-conflicts = Merge conflicts
source-control-staged-changes = Staged changes
source-control-changes = Changes
source-control-branches = Branches
source-control-stashes = Stashes
source-control-stage-all = Stage all
source-control-unstage-all = Unstage all
source-control-discard-all = Discard all…
source-control-pr-filter-placeholder = Filter by title, author or #
source-control-pr-this-branch = This branch
source-control-pr-waiting-review = Waiting for your review
source-control-pr-yours = Yours
source-control-pr-all-open = All open
source-control-pr-create = Create pull request…
source-control-pr-publish-and-create = Publish branch and create pull request…
source-control-mr-create = Create merge request…
source-control-mr-publish-and-create = Publish branch and create merge request…
source-control-sign-in = Sign in
source-control-connect-host = Connect this host…
source-control-changes-lines = Lines
source-control-changes-raw = Raw text
source-control-merge-finish = Finish
source-control-merge-take-yours = Take yours
source-control-merge-take-theirs = Take theirs
source-control-merge-take-both = Take both
source-control-merge-base = Base
source-control-merge-yours = Yours
source-control-merge-theirs = Theirs
source-control-merge-conflicts-only = Conflicts
source-control-merge-all-changes = All changes
source-control-commit-disabled-conflicts = Resolve merge conflicts first
source-control-commit-disabled-no-message = Enter a commit message
source-control-commit-disabled-no-changes = No changes to commit
source-control-switch-branch-tooltip = Switch branch ({ $branch })
source-control-changes-tab-title = { $file } · Changes
source-control-merge-tab-title = { $file } · Merge
source-control-pr-state-open = Open
source-control-pr-state-draft = Draft
source-control-pr-state-merged = Merged
source-control-pr-state-closed = Closed
source-control-merge-all-resolved = All conflicts resolved
source-control-merge-conflicts-left =
    { $count ->
        [one] { $count } conflict left
       *[other] { $count } conflicts left
    }
source-control-merged-alone =
    { $count ->
        [one] { $count } change merged on its own
       *[other] { $count } changes merged on their own
    }
source-control-merge-conflict-number = Conflict { $number } of { $count }
source-control-made-from-line = Generated line, made from line { $number }
source-control-previous-conflict = Previous conflict
source-control-next-conflict = Next conflict
source-control-resolve-conflicts = Resolve conflicts
source-control-merge-edit = Edit…
source-control-merge-edit-label = Merged text
source-control-merge-use-text = Use this text
source-control-merge-stop-editing = Cancel
source-control-merge-bad-text = This text doesn’t fit the expected format here. Keep the original line structure.
source-control-merge-open-as-text = Open as text
source-control-merge-stashed = Stashed changes
source-control-merge-no-conflicts = Everything merged automatically. Click Finish to write and stage the file.
source-control-merge-same-as-yours = Same result as yours
source-control-merge-file-rewritten = The file changed since this tab opened. Finish will overwrite it.
source-control-merge-file-deleted = One side deleted this file. Mark it as resolved to keep it deleted.
source-control-merge-cannot-open = Couldn’t open the merge
source-control-merge-finish-failed = Couldn’t finish the merge
source-control-merge-unsaved = This file has unsaved changes in another tab. Save or undo them first.
source-control-leave-merge-title = Close the merge
source-control-leave-merge-question = Close this tab? Your conflict resolutions will be lost.
source-control-leave-merge-now = Close
source-control-merge-removed = (removed)
source-control-merge-absent = (absent)
source-control-merge-resolved-yours = Resolved: yours
source-control-merge-resolved-theirs = Resolved: theirs
source-control-merge-resolved-both = Resolved: both
source-control-merge-resolved-edited = Resolved: edited
source-control-merge-unresolved = Unresolved
source-control-no-repository = Open a folder or a file in a Git repository to see its changes
source-control-folder-has-no-repository = This folder isn’t in a Git repository yet
source-control-open-folder = Open folder…
source-control-wide-repository = Files here are in the repository { $name }
source-control-wide-repository-detail = This repository covers your home folder or an entire drive, so HikariSub doesn’t open it automatically.
source-control-open-repository = Open this repository
source-control-repository = Repository
source-control-cannot-read = Git couldn’t read this repository
source-control-cannot-watch = Changes made by other programs won’t appear automatically
source-control-refresh = Refresh
source-control-git-missing = Git isn’t installed
source-control-git-missing-detail = Source control needs Git { $name } or newer.
source-control-git-too-old = Git { $version } is too old: HikariSub needs { $needed } or newer
source-control-install-git = How to install Git
source-control-choose-git = Choose git…
source-control-check-again = Check again
source-control-cancel = Cancel
source-control-and-more = … and { $count } more

source-control-untrusted-banner = Trust { $name } to commit, pull and push
source-control-trust-first = Trust this folder first
source-control-needs-repository = Open a file or folder in a Git repository first
source-control-publish-git-is-busy = Git is busy in this repository. Wait until it finishes.
source-control-publish-needs-commit = Make an initial commit before publishing
source-control-publish-needs-branch = Switch to a branch first
source-control-publish-has-remote = This repository already has a remote. Push sends your commits there.
source-control-trust-to-commit = Trust this folder to commit
source-control-merge-in-progress =
    { $conflicts ->
        [0] Merging { $name } into { $into }: commit to finish
        [one] Merging { $name } into { $into }: { $conflicts } file has conflicts
       *[other] Merging { $name } into { $into }: { $conflicts } files have conflicts
    }
source-control-unnamed-merge-in-progress =
    { $conflicts ->
        [0] Merging into { $into }: commit to finish
        [one] Merging into { $into }: { $conflicts } file has conflicts
       *[other] Merging into { $into }: { $conflicts } files have conflicts
    }
source-control-rebase-in-progress =
    { $conflicts ->
        [0] Rebasing { $name }: continue to finish
        [one] Rebasing { $name }: { $conflicts } file has conflicts
       *[other] Rebasing { $name }: { $conflicts } files have conflicts
    }
source-control-abort-merge = Abort merge…
source-control-abort-rebase = Abort rebase…

source-control-message = Commit message
source-control-write-message = Write commit message
source-control-stop-writing-message = Stop writing the message
source-control-writing-message = Reading the changes…
source-control-write-message-failed = Couldn’t write the message
source-control-message-all-kept = Nothing was sent because every changed file is excluded from AI.
source-control-message-files-kept =
    { $count ->
        [one] { $count } file excluded from AI
       *[other] { $count } files excluded from AI
    }
source-control-ai-said-nothing = The model returned an empty response. Try again.
source-control-ai-no-answer = No response received. Try again.
source-control-message-placeholder = Message ({ $key } to commit on { $branch })
source-control-commit-and-push = Commit and push
source-control-continue-rebase = Continue the rebase
source-control-more-ways-to-commit = More ways to commit
source-control-only-media = Stage all skips video and audio files. Stage them individually to commit them.
source-control-left-out = Skipped by “Stage all”
source-control-nothing-staged-now = Nothing is staged to commit
source-control-amend = Amend the last commit
source-control-undo-commit = Undo the last commit

source-control-remote-branches = Remote branches
source-control-tags = Tags
source-control-modified = modified
source-control-added = added
source-control-new = new
source-control-deleted = deleted
source-control-renamed = renamed
source-control-in-conflict = in conflict
source-control-upstream-gone = remote deleted
source-control-just-now = Just now
source-control-minutes-ago =
    { $count ->
        [one] { $count } minute ago
       *[other] { $count } minutes ago
    }
source-control-hours-ago =
    { $count ->
        [one] { $count } hour ago
       *[other] { $count } hours ago
    }
source-control-days-ago =
    { $count ->
        [one] { $count } day ago
       *[other] { $count } days ago
    }

source-control-open-changes = Open changes
source-control-open-file = Open file
source-control-stage = Stage
source-control-unstage = Unstage
source-control-mark-resolved = Mark resolved
source-control-discard-ellipsis = Discard…
source-control-add-to-gitignore = Add to .gitignore
source-control-copy-path = Copy path
source-control-show-in-folder = Show in folder
source-control-show-in-explorer = Show in explorer
source-control-settings = Settings…
source-control-switch-to = Switch to
source-control-new-branch = New branch…
source-control-new-branch-from-here = New branch from here…
source-control-merge-into-current = Merge into the current branch
source-control-rename-branch = Rename…
source-control-delete-branch = Delete…
source-control-stash = Stash
source-control-stash-changes = Stash changes
source-control-stash-staged = Stash staged changes
source-control-stash-apply-latest = Apply the latest
source-control-stash-pop-latest = Pop the latest
source-control-stash-apply = Apply
source-control-stash-pop = Pop
source-control-stash-drop = Drop…
source-control-stash-show = Show changes
source-control-stash-show-failed = Couldn’t read the stash

source-control-fetching = Fetching…
source-control-pulling = Pulling…
source-control-pushing = Pushing…
source-control-staging = Staging…
source-control-thread-changes = AI is changing the repository…
source-control-plugin-changes = A plugin is changing the repository…
source-control-unstaging = Unstaging…
source-control-discarding = Discarding…
source-control-committing = Committing…
source-control-undoing-commit = Undoing the last commit…
source-control-rebasing = Rebasing…
source-control-switching = Switching branch…
source-control-renaming = Renaming…
source-control-deleting = Deleting…
source-control-merging = Merging…
source-control-going-back = Going back…
source-control-aborting = Aborting…
source-control-stashing = Stashing…
source-control-applying-stash = Applying the stash…

source-control-fetch-failed = Couldn’t fetch
source-control-pull-failed = Pull stopped
source-control-push-failed = Couldn’t push
source-control-clone-failed = Couldn’t clone the repository
source-control-stage-failed = Couldn’t stage
source-control-unstage-failed = Couldn’t unstage
source-control-ignore-failed = Couldn’t add to .gitignore
source-control-discard-failed = Couldn’t discard the changes
source-control-commit-failed = Couldn’t commit
source-control-undo-commit-failed = Couldn’t undo the last commit
source-control-rebase-failed = Rebase stopped
source-control-switch-failed = Couldn’t switch branch
source-control-create-branch-failed = Couldn’t create the branch
source-control-rename-branch-failed = Couldn’t rename the branch
source-control-delete-branch-failed = Couldn’t delete the branch
source-control-merge-failed = Merge stopped
source-control-go-back-failed = Couldn’t go back
source-control-moved-since = The branch or what’s staged has changed since then, so nothing was undone.
source-control-abort-failed = Couldn’t abort
source-control-stash-failed = Couldn’t stash the changes
source-control-apply-stash-failed = Couldn’t apply the whole stash
source-control-drop-stash-failed = Couldn’t drop the stash
source-control-save-failed = Couldn’t save a document
source-control-start-failed = Couldn’t start the repository
source-control-has-conflicts = Some files have conflicts. Resolve them under Merge conflicts.
source-control-took-too-long = Git took too long and was stopped
source-control-git-was-busy = Another Git command was using this repository. Try again.
source-control-not-staged-again = Your changes are back, but previously staged files are now unstaged.
source-control-loose-commits-title = Keep these commits?
source-control-loose-commits-question =
    { $count ->
        [one] { $count } commit isn’t on any branch. Once you leave it, it won’t appear here.
       *[other] { $count } commits aren’t on any branch. Once you leave them, they won’t appear here.
    }
source-control-loose-commits-leave = Leave without them
source-control-unmerged-title = Mark it resolved?
source-control-unmerged-question = { $name } still looks unmerged: it contains Git conflict markers or only one side’s changes.
source-control-unmerged-anyway = Mark resolved anyway
source-control-still-stashed = Couldn’t restore your changes on this branch. They’re safe in the newest stash.
source-control-stash-message = HikariSub: changes put aside
source-control-stash-left-behind = Your stashed changes are still in the newest stash. Pop it to restore them.

source-control-discard-title = Discard changes
source-control-discard = Discard
source-control-discard-question =
    { $count ->
        [one] Discard changes to { $count } file? This can’t be undone. A new file moves to the trash.
       *[other] Discard changes to { $count } files? This can’t be undone. New files move to the trash.
    }
source-control-abort-merge-title = Abort the merge
source-control-abort-merge-question = Abort the merge? Files revert to their previous state and resolved conflicts will be lost.
source-control-abort-merge-now = Abort merge
source-control-abort-rebase-title = Abort the rebase
source-control-abort-rebase-question = Abort the rebase? The branch reverts to its previous state and resolved conflicts will be lost.
source-control-abort-rebase-now = Abort rebase
source-control-drop-stash-title = Drop the stash
source-control-drop-stash-question = Drop “{ $name }”? Its changes are lost.
source-control-drop-stash-now = Drop
source-control-delete-branch-title = Delete the branch
source-control-delete-branch-question = Delete the local branch { $name }?
source-control-delete-branch-now = Delete
source-control-delete-unmerged-question = { $name } has unmerged commits. Delete it anyway? Those commits may be lost.
source-control-delete-anyway = Delete anyway
source-control-undo-commit-title = Undo the last commit
source-control-undo-commit-question = Undo the last commit? Its changes stay staged.
source-control-undo-commit-joins-staged = They’ll be staged together with what you’ve already staged.
source-control-commit-undone-title = Last commit undone
source-control-commit-undone = Its changes are staged. Git still has the commit as { $commit }.
source-control-undo-commit-now = Undo the commit
source-control-amend-title = Amend the last commit
source-control-amend-anyway = Amend anyway
source-control-commit-is-published = The last commit is already pushed to { $name }. Amending it requires a force push.
source-control-committer-title = Who is committing?
source-control-committer-about = Git needs a name and email address. They’re recorded in every commit and visible to anyone with access to the repository.
source-control-committer-name = Name
source-control-committer-email = Email
source-control-committer-go = Save and continue
source-control-no-committer = Git needs your name and email. Commit here once to set them.
source-control-merge-title = Merge
source-control-merge-question = Merge { $name } into { $into }?
source-control-merge-over-changes = You have uncommitted changes. If the merge stops on conflicts, aborting it may not bring them all back.
source-control-merged = Merged { $name } into { $into }, which was at { $commit } before.
source-control-merge-nothing-new = { $name } has nothing new for { $into }.
source-control-merge-now = Merge
source-control-lock-title = Repository locked
source-control-lock-question = Git left a lock file in { $name }, probably from an interrupted command. HikariSub isn’t running Git there now. If Git is running in another app or terminal, let it finish. Otherwise, remove the lock to continue. Your files won’t be touched.
source-control-lock-remove = Remove the lock
source-control-lock-removed = Lock removed. Try again.
source-control-lock-not-removed = The lock couldn’t be removed. Something may still be using it.
source-control-large-files-title = Large files
source-control-large-file = { $name } is { $size }
source-control-large-files-why = Large files slow the repository down for everyone.
source-control-track-with-lfs = Track with Git LFS
source-control-commit-anyway = Commit anyway
source-control-unsaved-title = Unsaved changes
source-control-unsaved-question =
    { $count ->
        [one] { $count } open document has unsaved changes. Git only sees saved files.
       *[other] { $count } open documents have unsaved changes. Git only sees saved files.
    }
source-control-save-and-continue = Save and continue
source-control-stash-and-continue = Stash and continue
source-control-start-title = Start a repository
source-control-start-about = Git will keep the history of this folder. A .gitignore keeps these files out of it:
source-control-start-now = Start
source-control-start-without-gitignore = Start without .gitignore
source-control-new-branch-title = New branch
source-control-rename-branch-title = Rename the branch
source-control-branch-name = Branch name
source-control-branch-name-not-allowed = Invalid Git branch name. Avoid spaces and characters such as ~ ^ : ? * [
source-control-branch-name-taken = There is already a branch named { $name }

source-control-fetch = Fetch
source-control-pull-rebase = Pull (rebase)
source-control-publish-branch = Publish branch
source-control-pull-first = The remote branch has newer commits. Pull first.
source-control-no-push-remote = Git doesn’t know which remote to push to. Push this branch once in a terminal with: git push -u <remote> <branch>
source-control-pushed-to-unknown-site = Pushed to { $name }. To see its pull requests here, choose “Connect this host…” in the Pull requests panel.
source-control-sign-in-first = Pushing to { $name } needs a sign-in.
source-control-use-password = Use a password or token
source-control-rejected-title = Push refused
source-control-rejected-question = { $name } has newer commits. Pull first, then push again.
source-control-pull-and-push = Pull, then push
source-control-force-push = Force push (with lease)…
source-control-force-push-title = Force push
source-control-force-push-question = Replace { $name } with your branch? Commits only on the remote will be lost. If someone pushed newer commits you haven’t fetched, the push is cancelled.
source-control-force-push-now = Force push

source-control-sign-in-to = Git needs to sign in to { $name }
source-control-sign-in-as = Git needs the password or token of { $user } on { $name }
source-control-sign-in-not-encrypted = This connection isn’t encrypted. Others on the network could read your password.
source-control-user-name = User name
source-control-password-or-token = Password or token
source-control-password = Password
source-control-ssh-password-for = SSH needs the password of { $name }
source-control-passphrase-for = SSH needs the passphrase of the key { $name }
source-control-git-asks = Git asks: { $name }
source-control-touch-key = Touch your security key to continue
source-control-new-host-title = Unknown server
source-control-new-host-question = First SSH connection to { $name }. Trust it only if this key matches the server owner’s fingerprint:
source-control-trust-host = Trust this host
source-control-no-password-store = Your system password store isn’t available
source-control-not-signed-in = Not signed in, or the site refused your credentials
source-control-server-not-trusted = SSH doesn’t trust the server’s key. See the details for more.

source-control-clone-title = Clone repository
source-control-clone-now = Clone
source-control-clone-address = Address
source-control-clone-parent = Folder to put it in
source-control-clone-choose = Choose…
source-control-clone-name = Name of the new folder
source-control-clone-trust = Trust this folder
source-control-clone-name-not-allowed = This can’t be a folder name
source-control-clone-name-taken = A file or folder with this name already exists there
source-control-clone-connecting = Connecting…
source-control-clone-downloading = Downloading…
source-control-clone-unpacking = Unpacking…
source-control-clone-writing = Writing the files…

source-control-ahead-and-behind = { $ahead } to push, { $behind } to pull
source-control-options-git = Git
source-control-options-git-path = Git program
source-control-options-git-path-help = Leave empty to use the system Git installation
source-control-options-git-at = Git { $version } · { $path }
source-control-options-git-bundled = Git { $version } · comes with HikariSub
source-control-options-fetching = Fetching
source-control-options-fetch = Fetch automatically
source-control-options-fetch-help = Checks for new commits every 5 minutes and when you return to HikariSub. Never prompts for sign-in.

source-control-disk-and-staged = On disk ↔ staged
source-control-staged-and-commit = Staged ↔ last commit
source-control-disk-and-before-merge = On disk, with conflict marks ↔ before the merge
source-control-commit-and-parent = Commit { $name } ↔ its parent
source-control-stashed-and-before = Stashed ↔ the commit before
source-control-previous-change = Previous change
source-control-next-change = Next change
source-control-changes-mode = Show the changes as
source-control-changes-layout = Layout
source-control-inline = Inline
source-control-side-by-side = Side by side
source-control-unchanged-lines =
    { $count ->
        [one] { $count } unchanged line
       *[other] { $count } unchanged lines
    }
source-control-unchanged-text-lines =
    { $count ->
        [one] { $count } unchanged line
       *[other] { $count } unchanged lines
    }
source-control-column-start = Start
source-control-column-end = End
source-control-column-style = Style
source-control-column-actor = Actor
source-control-column-effect = Effect
source-control-column-layer = Layer
source-control-column-margins = Margins
source-control-column-text = Text
source-control-became-comment = Now a comment
source-control-became-dialogue = No longer a comment
source-control-no-differences = Both sides are the same
source-control-no-file = no file
source-control-megabytes = { $size } MB
source-control-binary-file = Binary file · { $old } → { $new }
source-control-file-too-large = This file is too large to compare · { $old } → { $new }
source-control-stage-line = Stage this line
source-control-stage-change = Stage this change
source-control-unstage-line = Unstage this line
source-control-unstage-change = Unstage this change
source-control-discard-line = Discard this line…
source-control-discard-change = Discard this change…
source-control-discard-line-title = Discard this line’s change
source-control-discard-line-question = Revert this line? This can’t be undone.
source-control-discard-change-title = Discard this change
source-control-discard-change-question = Revert this change? This can’t be undone.
source-control-changed-meanwhile = The file changed since this view loaded, so nothing was applied. Reload and try again.

source-control-compare-rows-with = Compare rows with…
source-control-last-commit = Last commit (HEAD)
source-control-recent-commits = Recent commits
source-control-added-since = Added since { $name }
source-control-changed-since = Changed since { $name }: { $fields }
source-control-removed-since =
    { $count ->
        [one] { $count } line removed since { $name }
       *[other] { $count } lines removed since { $name }
    }
source-control-field-comment = Comment

source-control-line-history = Line history…
source-control-line-history-failed = Couldn’t read the line’s history
source-control-not-committed-yet = Not committed yet
source-control-line-added = Added
source-control-line-changed-text = { $fields } · “{ $old }” → “{ $new }”
source-control-line-converted-from = Converted from { $name }
source-control-line-not-found-before = No match for this line in earlier commits
source-control-line-more-before = There may be older changes
source-control-line-shallow-clone = This clone has no older commits

source-control-set-up-drivers = Merge subtitles with HikariSub…
source-control-drivers-title = Merge subtitles with HikariSub
source-control-drivers-question =
    Git will merge and compare .ass and .hss files in this repository by line, including from a terminal. This updates .git/config in this clone with HikariSub’s path.

    Git will also stop converting line endings for these files, and re-checkout unchanged files whose endings it had converted.
source-control-drivers-lines =
    Adds these lines to .gitattributes in a separate commit:

    { $lines }
source-control-drivers-now = Set up
source-control-drivers-missing = This repository merges subtitles with HikariSub. Set it up for this clone.
source-control-define-drivers = Set up
source-control-setting-up-drivers = Setting up…
source-control-drivers-failed = Couldn’t set up merging with HikariSub
source-control-drivers-unavailable = Git can’t launch HikariSub from this package format
source-control-drivers-done = Git now merges and compares subtitles here with HikariSub.
source-control-attributes-not-committed = .gitattributes already had changes, so it isn’t committed yet.
source-control-attributes-commit-failed = .gitattributes couldn’t be committed: { $reason }
source-control-attributes-kept =
    These .gitattributes lines already define another driver and stay unchanged:
    { $name }
source-control-line-ends-left =
    These files keep their line endings for now:
    { $name }
source-control-line-ends-failed = Not every file could be checked out again: { $reason }
source-control-left-has-changes = it has changes
source-control-left-has-unsaved-edits = it has unsaved edits
source-control-left-failed = it couldn’t be replaced

source-control-accounts-sites = Git sites
source-control-accounts-keywords = GitHub, GitLab, Codeberg, Forgejo, Gitea, sign in, token
source-control-accounts-about = Your accounts on Git hosts, used for cloning, pulling, pushing and pull requests. Tokens stay in your system password store.
source-control-account-signed-out = Not signed in
source-control-account-signed-in = Signed in as { $name }
source-control-account-until-closed = Signed in as { $name } until HikariSub closes
source-control-account-sign-in = Sign in…
source-control-account-sign-out = Sign out
source-control-sign-out-failed = Couldn’t sign out
source-control-remove-host = Remove
source-control-connect-another = Connect another site…
source-control-account-sign-in-title = Sign in
source-control-type-this-code = Type this code on the site’s page
source-control-copy-code = Copy
source-control-open-page = Open { $name }
source-control-open-page-again = Open the page again
source-control-code-ends-in = Code ends in { $time }
source-control-sign-in-starting = Asking { $name } for a code…
source-control-sign-in-in-browser = Sign in to { $name } in your browser, then return here.
source-control-sign-in-checking = Signing in at { $name }…
source-control-sign-in-denied = { $name } reported that sign-in was cancelled.
source-control-sign-in-too-late = Sign-in to { $name } timed out.
source-control-sign-in-not-offered = { $name } doesn’t support this sign-in method.
source-control-site-unreachable = { $name } can’t be reached. Check your connection.
source-control-site-asked-too-much = { $name } is rate-limiting requests. HikariSub will wait before trying again.
source-control-token-refused = { $name } rejected this sign-in.
source-control-try-again = Try again
source-control-use-a-code = Use a code
source-control-use-the-browser = Sign in through the browser
source-control-use-a-token = Use a token instead
source-control-token = Token
source-control-token-help-github = Create a token in developer settings. Classic tokens need repo, workflow and read:org. Fine-grained tokens need read and write for Contents, Pull requests and Actions, plus read for Commit statuses and Metadata.
source-control-token-help-gitlab = Create a personal access token in your profile preferences with the api scope.
source-control-token-help-forgejo = Make a token under Settings › Applications, with write:repository, write:issue, read:user and read:organization. To publish new repositories, add write:user or write:organization.
source-control-stay-until-closed = Stay signed in until HikariSub closes
source-control-connect-title = Connect a Git site
source-control-connect = Connect
source-control-host-address = Address
source-control-look-up = Look it up
source-control-looking-up = Looking it up…
source-control-host-is-known = { $name } is in the list already.
source-control-host-not-recognised = Couldn’t detect the host type. Choose a host kind and enter its API URL.
source-control-host-kind = Kind of site
source-control-host-api-url = API address
source-control-host-client-id = Client ID (optional)
source-control-host-uses-app = Client ID: { $name }
source-control-client-id-help-github = For device-code sign-in, create an OAuth app in developer settings with callback URL { $name } and device flow enabled (no client secret needed). Without a client ID, sign in with a token.
source-control-client-id-help-gitlab = For browser or device-code sign-in, add an application in profile preferences with redirect URI { $name }, the api scope and Confidential unchecked (no secret needed). Without a client ID, sign in with a token.
source-control-client-id-help-forgejo = For browser sign-in, add an OAuth2 application under Settings › Applications with redirect URI { $name } and Confidential client unchecked (no secret needed). Without a client ID, sign in with a token.
source-control-edit-host = Edit…
source-control-edit-host-title = Edit Git site
source-control-edit-host-save = Save
source-control-signed-in-by-code = Device code
source-control-signed-in-by-browser = Browser
source-control-signed-in-by-token = Token
source-control-signed-in-with-rights = { $method } · { $scopes }
source-control-clone-from = From { $name }…
source-control-clone-pick = Clone one of your repositories
source-control-show-pull-requests-help = Shows the pull requests of the project’s repository
source-control-publish = Publish to…
source-control-publish-title = Publish repository
source-control-publish-now = Publish
source-control-publish-site = Site
source-control-publish-owner = Owner
source-control-publish-name = Name
source-control-publish-about = Description (optional)
source-control-publish-private = Private
source-control-publish-private-help = Only you and the people you invite can see it.
source-control-publish-private-shared-help = Visible to members of the organisation or group and people you invite.
source-control-publish-public-help = Everyone can see it.
source-control-publish-sign-in-first = Sign in to the Git host where you want to publish.
source-control-publish-by-hand = Create an empty repository on the { $name } page in your browser, then paste its URL here.
source-control-publish-address = Address
source-control-publishing = Publishing…
source-control-publish-failed = Couldn’t publish the repository
source-control-published = This repository is published. Push sends new commits there.
source-control-sign-in-at = Sign in to { $name }
source-control-pr-no-remote = Publish this repository to a Git site to work with pull requests.
source-control-pr-not-at-site = This repository’s remote isn’t at a Git site, so it has no pull requests.
source-control-pr-unknown-site = HikariSub doesn’t recognise { $name } yet.
source-control-pr-signed-out = Sign in to see the pull requests here.
source-control-pr-show-more = Show more
source-control-pr-open-at-site = Open in the browser
source-control-pr-copy-link = Copy link
source-control-pr-verified = Verified
source-control-pr-detail = { $author } · { $branch } → { $base } · { $age }
source-control-pr-approved = Approved
source-control-pr-changes-requested = Changes requested
source-control-pr-approvals = { $given } of { $needed } approvals
source-control-pr-status = #{ $number } { $title }. { $state }
source-control-pr-asks-for-review = Review requested
source-control-checks-passed = Checks passed
source-control-checks-failed = Checks failed
source-control-checks-running = Checks are running
source-control-pr-create-title = Create pull request
source-control-mr-create-title = Create merge request
source-control-pr-create-now = Create
source-control-pr-title = Title
source-control-pr-description = Description
source-control-pr-base = Base
source-control-pr-as-draft = Draft
source-control-pr-creating = Creating the pull request…
source-control-pr-pushes-and-asks = Pushes { $branch } to { $from } and opens a request to merge into { $to }.
source-control-pr-asks = Opens a request to merge { $branch } from { $from } into { $to }.
source-control-pr-not-created = Couldn’t create the pull request
source-control-pr-created = Pull request #{ $number } was created.
source-control-mr-created = Merge request !{ $number } was created.
source-control-options-notifications = Desktop notifications
source-control-options-notifications-help = Notifies you when someone requests your review or when checks finish on your branch.
source-control-options-grid = Grid
source-control-options-row-marks = Mark changed lines
source-control-options-row-marks-help = Marks the lines that changed since the last commit
source-control-options-line-history = Show who last changed a line
source-control-options-line-history-help = Hover over a row number to see the commit
source-control-pr-open = Open pull request
source-control-mr-open = Open merge request
source-control-pr-conversation = Conversation
source-control-pr-files = Files ({ $count })
source-control-pr-files-label = Changed files
source-control-pr-checks = Checks ({ $count })
source-control-pr-checks-label = Checks
source-control-pr-wants = { $author } wants to merge { $branch } into { $base }
source-control-pr-check-out = Check out
source-control-pr-checked-out = Checked out
source-control-pr-merge = Merge
source-control-pr-merge-methods = Other ways to merge
source-control-pr-merge-commit = Merge commit
source-control-pr-squash = Squash and merge
source-control-pr-rebase = Rebase and merge
source-control-pr-merge-question = Merge #{ $number } into { $base }?
source-control-pr-mark-ready = Mark ready for review
source-control-pr-to-draft = Convert to draft
source-control-pr-close = Close…
source-control-pr-close-title = Close pull request
source-control-pr-close-question = Close #{ $number } without merging it?
source-control-pr-close-now = Close it
source-control-more = More
source-control-pr-blocked-account = Your account can’t merge here
source-control-pr-blocked-draft = Drafts can’t be merged
source-control-pr-blocked-conflicts = It has conflicts
source-control-pr-blocked-behind = Branch is behind the base branch
source-control-pr-blocked-approvals = { $count ->
    [one] 1 approval needed
   *[other] { $count } approvals needed
}
source-control-pr-blocked-approval = Approval needed
source-control-pr-blocked-threads = Resolve open threads first
source-control-pr-blocked-unknown = Checking whether it can be merged…
source-control-pr-blocked-rule = Blocked by a repository rule
source-control-pr-no-description = No description
source-control-pr-did-approve = { $author } approved
source-control-pr-did-request-changes = { $author } requested changes
source-control-pr-did-review = { $author } reviewed
source-control-pr-was-dismissed = { $author }’s review was dismissed
source-control-pr-write-comment = Write a comment
source-control-pr-write-reply = Write a reply
source-control-pr-comment = Comment
source-control-pr-comment-here = Comment on this line
source-control-pr-approve = Approve
source-control-pr-request-changes = Request changes
source-control-pr-review-summary = Summary of your review
source-control-pr-pending = { $count ->
    [one] Pending review · 1 comment
   *[other] Pending review · { $count } comments
}
source-control-pr-submit = Submit review
source-control-pr-submit-as = Submit as…
source-control-pr-maybe-sent = { $name } timed out. Your submission may have gone through, so check before sending again.
source-control-pr-new-commits = There are new commits.
source-control-pr-default-branch = Default branch
source-control-pr-new-commits-wait = New commits are available. Submit or discard your pending comments to load them.
source-control-pr-show-new-commits = Show them
source-control-pr-read-the-rest = Read the rest in the browser
source-control-pr-leave-title = Unsent comments
source-control-pr-leave-question = Your pending comments haven’t been submitted and will be lost.
source-control-pr-leave-now = Discard and close
source-control-pr-resolved = Resolved
source-control-pr-outdated = Outdated
source-control-pr-comment-count = { $count ->
    [one] 1 comment
   *[other] { $count } comments
}
source-control-pr-thread-count = { $count ->
    [one] 1 thread
   *[other] { $count } threads
}
source-control-pr-reply = Reply
source-control-pr-resolve = Resolve
source-control-pr-unresolve = Unresolve
source-control-pr-new-comment = New comment
source-control-pr-pending-comment = Pending comment
source-control-pr-draft-by-ai = Draft · AI
source-control-pr-review-with-ai = Review with AI
source-control-pr-ai-reviewing = Drafting a review. Nothing is posted until you submit it.
source-control-pr-stop-ai-review = Stop
source-control-pr-ai-review-failed = Couldn’t write a review
source-control-pr-ai-review-ready = Review written
source-control-pr-ai-no-review = The model didn’t return a valid review. Try again.
source-control-pr-ai-read-a-part = This pull request is large, so only part of its diff was reviewed.
source-control-pr-add-to-review = Add to review
source-control-pr-edit-comment = Edit
source-control-pr-remove-comment = Remove
source-control-pr-suggested-change = Suggested change
source-control-pr-took-seconds = { $seconds } s
source-control-pr-took-minutes = { $minutes } min { $seconds } s
source-control-pr-no-checks = No checks ran for this pull request.
source-control-pr-run-failed-again = Re-run failed
source-control-pr-skipped = Skipped
source-control-pr-open-log = Open log
source-control-pr-fetching = Fetching the pull request…
source-control-pr-not-fetched = Couldn’t read the changed files
source-control-pr-reading-files = Reading the changed files…
source-control-pr-trust-to-fetch = Trust this folder to fetch the changed files.
source-control-pr-try-again = Try again
source-control-pr-apply-suggestion = Apply suggestion
source-control-pr-open-to-apply = Open the file to apply it
source-control-pr-suggestion-applied = Suggestion applied to { $name }. It isn’t saved yet.
source-control-pr-suggestion-does-not-fit = Can’t apply this suggestion: the line has changed, or the suggestion adds or removes lines.
source-control-open-review-thread = Open the review thread
source-control-clone-url-invalid = Enter an https://, ssh://, or git@ repository address
source-control-clone-your-github-repos = Your GitHub repositories
source-control-clone-filter-repos = Filter repositories…
source-control-clone-include-private = Include private repositories…
source-control-clone-connecting-github = Connecting…
source-control-clone-cancel-connect = Cancel
source-control-clone-loading-repos = Loading repositories…
source-control-clone-no-repos = No repositories found.
source-control-clone-no-matching-repos = No matching repositories.
source-control-clone-private-badge = Private
source-control-clone-refresh-repos = Refresh
source-control-clone-retry = Retry
source-control-github-clone-section = GitHub cloning
source-control-github-clone-description = Connect the read-only HikariSub Repository Reader GitHub App (Contents: read, Metadata: read) to browse and clone private GitHub repositories. Commits, pulls and pushes stay in Source control.
source-control-github-clone-connected = Private GitHub repositories are connected.
source-control-github-clone-not-connected = Only public GitHub repositories are listed until you connect private repositories.
source-control-github-clone-connect = Connect private repositories…
source-control-github-clone-disconnect = Disconnect
source-control-github-clone-open-browser = Open browser again
