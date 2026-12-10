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

review-every-ai-change-from-this = Every AI change from this turn on is undone, kept ones too, in every tab it touched, as one history step per tab.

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
        [one] Also undo my edits to { $count } line I changed after the AI
       *[other] Also undo my edits to { $count } lines I changed after the AI
    }

review-your-other-edits-stay-undo = Your other edits stay. Undo brings the AI’s changes back.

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

review-some-files-weren-t-kept = Some files weren’t kept.

review-they-changed-on-disk-after = They changed on disk after the AI wrote them, or couldn’t be written. They stay in the Review panel.

review-the-file-couldn-t-be = The file couldn’t be written.

review-it-stays-in-the-review = It stays in the review. Check that its folder exists and that you can write there, then keep it again.

review-project-files = Project files

review-file-s =
    { $count ->
        [one] { $count } file
       *[other] { $count } files
    }

review-also-put-back-file-s =
    { $count ->
        [one] Also put back { $count } file changed on disk after it was kept
       *[other] Also put back { $count } files changed on disk after they were kept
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

review-you-changed-this-line-after = You changed this line after the AI did. Undo puts it back as it was before the AI, which drops your edit.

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
        [one] You changed { $count } line after this change. Undo puts the whole change back as it was before the AI, which drops your edits.
       *[other] You changed { $count } lines after this change. Undo puts the whole change back as it was before the AI, which drops your edits.
    }

review-all-kept-or-undone = All kept or undone

review-you-edited-it-since = you edited it since

review-you-changed-it-after-this = You changed it after this change. Undo puts it back as it was before the AI, which drops your edit.

review-changed-on-disk-since = { $arg1 }, changed on disk since

review-the-file-changed-on-disk = The file changed on disk after the AI wrote its version. Keep replaces it with the AI’s version.

review-keep-anyway = Keep anyway

review-not-a-text-file-or = Not a text file, or too large to compare.

review-you-edited-some-of-these = You edited some of these lines after the AI did. Undo all leaves them as they are unless you undo them anyway.

review-undo-all-anyway = Undo all anyway

review-leave-my-edits = Leave my edits

review-changes-the-ai-makes-to = Changes the AI makes to this tab show here until you keep or undo them.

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

review-keeps-every-waiting-ai-change = Keeps every waiting AI change

review-undoes-every-waiting-ai-change = Undoes every waiting AI change

review-shows-the-review-panel = Shows the Review panel
