review-review = Review

review-line-24de805a = Line

review-line-11b8d75f = Line { $arg1 }

review-deleted-line = Deleted line

review-new-line = New line { $arg1 }

review-style = Style { $arg1 }

review-script-info = Script Info { $arg1 }

review-deleted = Deleted

review-new = New

review-removed = Removed

review-text =
    { $count ->
        [one] { $arg1 }: { $count }
       *[other] { $arg1 }: { $count }
    }

review-changed = Changed, { $arg1 }

review-new-file = New file, { $arg1 }

review-new-file-line-s =
    { $count ->
        [one] New file, { $count } line
       *[other] New file, { $count } lines
    }

review-changed-lines = Changed, +{ $arg1 } −{ $arg2 } lines

review-re-view = Re&view

review-show-in-review-panel = Show in Review panel

review-ai-change-s-to-review =
    { $count ->
        [one] { $count } AI change to review
       *[other] { $count } AI changes to review
    }

review-restore-checkpoint = Restore checkpoint

review-every-ai-change-from-this = Undoes all AI changes from this turn onward (including kept ones) across every affected tab, as one history step per tab.

review-other-change-s =
    { $count ->
        [one] { $count } other change
       *[other] { $count } other changes
    }

review-line-s =
    { $count ->
        [one] { $count } line
       *[other] { $count } lines
    }

review-also-undo-my-edits-to =
    { $count ->
        [one] Also undo my edits on { $count } line changed after the AI
       *[other] Also undo my edits on { $count } lines changed after the AI
    }

review-your-other-edits-stay-undo = Your other edits stay untouched. You can undo this to restore the AI’s changes.

review-restore = Restore

review-cancel = Cancel

review-quit = Quit

review-keep-the-ai-s-file = Keep the AI’s file changes?

review-and-more =
    { $count ->
        [one] and { $count } more
       *[other] and { $count } more
    }

review-discard-all = Discard all

review-some-files-weren-t-kept = Couldn’t keep some files.

review-they-changed-on-disk-after = They either changed on disk after the AI wrote them or couldn’t be written. They remain in the Review panel.

review-the-file-couldn-t-be = Couldn’t write the file.

review-it-stays-in-the-review = It remains in the review. Check that the folder exists and is writable, then try again.

review-project-files = Project files

review-file-s =
    { $count ->
        [one] { $count } file
       *[other] { $count } files
    }

review-also-put-back-file-s =
    { $count ->
        [one] Also restore { $count } file changed on disk after it was kept
       *[other] Also restore { $count } files changed on disk after they were kept
    }

review-keep-ai-change = Keep AI change

review-undo-ai-change = Undo AI change

review-next-ai-change = Next AI change

review-previous-ai-change = Previous AI change

review-keep-all = Keep all

review-undo-all = Undo all

review-before-turn = Before turn { $arg1 }

review-ai-change = AI change

review-changed-by = Changed by { $arg1 }

review-undo = Undo

review-keep = Keep

review-of = { $arg1 } of { $arg2 }

review-the-ai-added-this-line = The AI added this line.

review-you-changed-this-line-after = You edited this line after the AI did. Undoing restores the version from before the AI and discards your edit.

review-undo-anyway = Undo anyway

review-change-s-to-review =
    { $count ->
        [one] { $count } change to review
       *[other] { $count } changes to review
    }

review-nothing-to-review = Nothing to review

review-turn = Turn { $arg1 }

review-sub-agent = Sub-agent { $arg1 }

review-by = By { $arg1 }

review-you-changed-line-s-after =
    { $count ->
        [one] You edited { $count } line after this AI change. Undoing restores the version from before the AI and discards your edit.
       *[other] You edited { $count } lines after this AI change. Undoing restores the version from before the AI and discards your edits.
    }

review-all-kept-or-undone = All kept or undone

review-you-edited-it-since = edited since

review-you-changed-it-after-this = You edited this after the AI change. Undoing restores the earlier version and discards your edit.

review-changed-on-disk-since = { $arg1 } · changed on disk

review-the-file-changed-on-disk = This file changed on disk after the AI wrote it. Keeping will overwrite it with the AI’s version.

review-keep-anyway = Keep anyway

review-not-a-text-file-or = Not a text file, or too large to compare.

review-you-edited-some-of-these = You edited some of these lines after the AI did. Choose whether to keep your edits or undo them too.

review-undo-all-anyway = Undo all anyway

review-leave-my-edits = Leave my edits

review-changes-the-ai-makes-to = AI changes to this tab appear here until you keep or undo them.

review-also-to-review = Also to review

review-change-s =
    { $count ->
        [one] { $count } change
       *[other] { $count } changes
    }

review-go-to-tab = Go to tab

review-show-the-review-panel = Show the Review panel

review-sub-agents = Sub-agents: { $arg1 }

review-keeps-or-undoes-the-ai = Keeps or undoes the AI’s changes

review-keeps-the-ai-s-change = Keeps the AI’s change to this line

review-undoes-the-ai-s-change = Undoes the AI’s change to this line

review-goes-to-the-next-line = Goes to the next line with an AI change

review-goes-to-the-previous-line = Goes to the previous line with an AI change

review-keeps-every-waiting-ai-change = Keeps all pending AI changes

review-undoes-every-waiting-ai-change = Undoes all pending AI changes

review-shows-the-review-panel = Shows the Review panel
