source-control-panel-title = Source control
source-control-pull-requests-title = Pull requests
source-control-start-repository = Start a repository
source-control-clone-repository = Clone repository…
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
source-control-trust-folder = Trust folder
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
source-control-sync-tooltip = Pull, push or fetch
source-control-open-pr-prefix = Open pull request
source-control-changes-label = changes
source-control-style-label = Style
source-control-unchanged-lines-label = unchanged lines
source-control-conflict-label = Conflict
source-control-commit-disabled-conflicts = Resolve merge conflicts first
source-control-commit-disabled-no-message = Enter a commit message
source-control-commit-disabled-no-changes = No changes to commit
source-control-switch-branch-tooltip = Switch branch ({ $branch })
source-control-pr-noun = pull request
source-control-mr-noun = merge request
source-control-changes-tab-title = { $file } · Changes
source-control-merge-tab-title = { $file } · Merge
source-control-pr-state-open = Open
source-control-pr-state-draft = Draft
source-control-pr-state-merged = Merged
source-control-pr-state-closed = Closed
source-control-merge-all-resolved = All conflicts resolved
source-control-merge-conflicts-left = { $count } conflicts left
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
source-control-wide-repository-detail = It holds your whole home folder or a whole drive, so HikariSub doesn’t open it on its own.
source-control-open-repository = Open this repository
source-control-repository = Repository
source-control-cannot-read = Git couldn’t read this repository
source-control-cannot-watch = Changes made by other programs don’t show here by themselves
source-control-refresh = Refresh
source-control-git-missing = Git isn’t installed
source-control-git-missing-detail = Source control needs Git { $name } or newer.
source-control-git-too-old = Git { $version } is too old: HikariSub needs { $needed } or newer
source-control-install-git = How to install Git
source-control-choose-git = Choose git…
source-control-check-again = Check again
source-control-cancel = Cancel
source-control-and-more = … and { $count } more

source-control-untrusted-banner = Commit, pull and push in { $name } wait for trust
source-control-trust-wide-title = Trust a folder with many others?
source-control-trust-wide-question = { $name } holds many folders. If you trust it, everything in them is trusted too, also what you add later: Git runs their hooks and filters.
source-control-trust-wide-now = Trust all of it
source-control-trust-first = Trust this folder first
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
source-control-message-placeholder = Message ({ $key } to commit on { $branch })
source-control-continue-rebase = Continue the rebase
source-control-more-ways-to-commit = More ways to commit
source-control-only-media = Stage all leaves video and audio out. Stage them one by one to commit them.
source-control-left-out = Stage all leaves this out
source-control-nothing-staged-now = Nothing is staged now, so there was nothing to commit
source-control-amend = Amend the last commit
source-control-undo-commit = Undo the last commit…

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

source-control-open-file = Open file
source-control-stage = Stage
source-control-unstage = Unstage
source-control-mark-resolved = Mark resolved
source-control-discard-ellipsis = Discard…
source-control-add-to-gitignore = Add to .gitignore
source-control-copy-path = Copy path
source-control-show-in-folder = Open in the file manager
source-control-switch-to = Switch to
source-control-new-branch = New branch…
source-control-new-branch-from-here = New branch from here…
source-control-merge-into-current = Merge into the current branch…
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

source-control-staging = Staging…
source-control-unstaging = Unstaging…
source-control-discarding = Discarding…
source-control-committing = Committing…
source-control-undoing-commit = Undoing the last commit…
source-control-rebasing = Rebasing…
source-control-switching = Switching branch…
source-control-renaming = Renaming…
source-control-deleting = Deleting…
source-control-merging = Merging…
source-control-aborting = Aborting…
source-control-stashing = Stashing…
source-control-applying-stash = Applying the stash…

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
source-control-abort-failed = Couldn’t abort
source-control-stash-failed = Couldn’t stash the changes
source-control-apply-stash-failed = Couldn’t apply the whole stash
source-control-drop-stash-failed = Couldn’t drop the stash
source-control-save-failed = Couldn’t save a document
source-control-start-failed = Couldn’t start the repository
source-control-has-conflicts = Some files have conflicts. Resolve them under Merge conflicts.
source-control-took-too-long = Git took too long and was stopped
source-control-git-was-busy = Another Git command was using this repository. Try again.
source-control-not-staged-again = Your changes are back. What was staged isn’t staged any more.
source-control-loose-commits-title = Keep these commits?
source-control-loose-commits-question =
    { $count ->
        [one] { $count } commit here is on no branch. Once you leave it, it doesn’t show here any more.
       *[other] { $count } commits here are on no branch. Once you leave them, they don’t show here any more.
    }
source-control-loose-commits-leave = Leave without them
source-control-marks-left-title = Mark it resolved?
source-control-marks-left-question = { $name } still has the marks Git puts around a conflict.
source-control-marks-left-anyway = Mark resolved anyway
source-control-still-stashed = Your changes couldn’t be put back on this branch. They are safe in the newest stash.
source-control-stash-message = HikariSub: changes from before switching

source-control-discard-title = Discard changes
source-control-discard = Discard
source-control-discard-question =
    { $count ->
        [one] Discard changes to { $count } file? This can’t be undone. A new file goes to the trash.
       *[other] Discard changes to { $count } files? This can’t be undone. New files go to the trash.
    }
source-control-abort-merge-title = Abort the merge
source-control-abort-merge-question = Abort the merge? The files go back to how they were before it, and conflicts you resolved are lost.
source-control-abort-merge-now = Abort merge
source-control-abort-rebase-title = Abort the rebase
source-control-abort-rebase-question = Abort the rebase? The branch goes back to how it was before it, and conflicts you resolved are lost.
source-control-abort-rebase-now = Abort rebase
source-control-drop-stash-title = Drop the stash
source-control-drop-stash-question = Drop “{ $name }”? Its changes are lost.
source-control-drop-stash-now = Drop
source-control-delete-branch-title = Delete the branch
source-control-delete-branch-question = Delete the local branch { $name }?
source-control-delete-branch-now = Delete
source-control-delete-unmerged-question = { $name } has commits that aren’t merged. Delete it anyway? You could lose them.
source-control-delete-anyway = Delete anyway
source-control-undo-commit-title = Undo the last commit
source-control-undo-commit-question = Undo the last commit? Its changes stay staged.
source-control-undo-commit-now = Undo the commit
source-control-amend-title = Amend the last commit
source-control-amend-anyway = Amend anyway
source-control-commit-is-published = The last commit is already on { $name }. If you change it here, you can only push it with force.
source-control-merge-title = Merge
source-control-merge-question = Merge { $name } into { $into }?
source-control-merge-now = Merge
source-control-lock-title = Repository locked
source-control-lock-question = Git left a lock in { $name }, most likely because it was stopped before it finished. HikariSub isn’t running Git there now. If Git is working in a terminal or another app, let it finish. Otherwise remove the lock to go on. Your files aren’t touched.
source-control-lock-remove = Remove the lock
source-control-lock-removed = The lock is gone. Try again.
source-control-lock-not-removed = The lock couldn’t be removed. Something may still be using it.
source-control-large-files-title = Large files
source-control-large-file = { $name } is { $size }
source-control-large-files-why = Large files slow the repository down for everyone.
source-control-track-with-lfs = Track with Git LFS
source-control-commit-anyway = Commit anyway
source-control-unsaved-title = Unsaved changes
source-control-unsaved-question =
    { $count ->
        [one] { $count } open document has changes that aren’t saved. Git only sees what is saved.
       *[other] { $count } open documents have changes that aren’t saved. Git only sees what is saved.
    }
source-control-save-and-continue = Save and continue
source-control-stash-and-continue = Stash and continue
source-control-start-title = Start a repository
source-control-start-about = Git will keep the history of this folder. A .gitignore keeps these files out of it:
source-control-start-now = Start
source-control-start-without-gitignore = Start without .gitignore
source-control-new-branch-title = New branch
source-control-new-branch-now = Create and switch
source-control-rename-branch-title = Rename the branch
source-control-rename-branch-now = Rename
source-control-branch-name = Branch name
source-control-branch-name-not-allowed = Git doesn’t allow this name. Leave out spaces and characters such as ~ ^ : ? * [
source-control-branch-name-taken = There is already a branch named { $name }
