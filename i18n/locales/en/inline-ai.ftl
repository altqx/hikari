inline-ai-rewrite-979d8d07 = Rewrite

inline-ai-shorten = Shorten

inline-ai-fix-spelling = Fix spelling

inline-ai-translate = Translate

inline-ai-line-s-25057915 =
    { $count ->
        [one] { $arg1 } ({ $count } line)
       *[other] { $arg1 } ({ $count } lines)
    }

inline-ai-synonym = Synonym

inline-ai-ai-actions = AI actions

inline-ai-rewrite-2c9969e5 = Rewrite…

inline-ai-line-s-72ff3084 =
    { $count ->
        [one] { $count } line
       *[other] { $count } lines
    }

inline-ai-shorten-to-cps = Shorten to { $arg1 } CPS

inline-ai-rewrites-each-line-over-characters = Rewrites lines over { $arg1 } CPS to stay within that limit

inline-ai-fix-spelling-and-grammar = Fix spelling and grammar

inline-ai-suggest-synonyms = Suggest synonyms

inline-ai-no-synonyms-for = No synonyms for “{ $arg1 }”

inline-ai-couldn-t-suggest-synonyms = Couldn’t suggest synonyms: { $arg1 }

inline-ai-today-s-cost-cap-is = Daily cost limit reached.

inline-ai-finding-synonyms = Finding synonyms…

inline-ai-translate-to-53957e44 = Translate to { $arg1 }

inline-ai-translate-to-bd4422fb = Translate to…

inline-ai-text = { $arg1 }…

inline-ai-edit-actions = Edit actions

inline-ai-add-a-model-in-settings = Add a model in Settings › AI

inline-ai-chat = Chat

inline-ai-translator = Translator

inline-ai-reviewer = Reviewer

inline-ai-line-s-b7bd305a =
    { $count ->
        [one] { $arg1 } { $count } line
       *[other] { $arg1 } { $count } lines
    }

inline-ai-close = Close

inline-ai-how-to-rewrite-for-example = How to rewrite (e.g. less formal, fewer words)

inline-ai-instruction = Instruction

inline-ai-language = Language

inline-ai-no-model-for-this-role = No model for this role

inline-ai-request-s-about =
    { $count ->
        [one] { $count } request · about { $arg1 }
       *[other] { $count } requests · about { $arg1 }
    }

inline-ai-request-s =
    { $count ->
        [one] { $count } request
       *[other] { $count } requests
    }

inline-ai-line-s-aren-t-sent =
    { $count ->
        [one] { $count } line skipped (comments, blank, tag-only, drawings or karaoke).
       *[other] { $count } lines skipped (comments, blank, tag-only, drawings or karaoke).
    }

inline-ai-left-of-today-s-cap = { $arg1 } remaining of today’s { $arg2 } limit.

inline-ai-this-sends-request-s-to =
    { $count ->
        [one] Sends { $count } request to { $arg1 } using { $arg2 } ({ $arg3 }).
       *[other] Sends { $count } requests to { $arg1 } using { $arg2 } ({ $arg3 }).
    }

inline-ai-about = About { $arg1 }.

inline-ai-the-model-has-no-price = Cost unknown (no pricing data for this model).

inline-ai-the-run-stops-if-it = Stops automatically at the daily limit, or whenever you press Stop.

inline-ai-results-wait-for-you-to = Manual mode: review and apply results yourself

inline-ai-changes-go-into-the-review-8b015fcb = Full access: changes appear in the review

inline-ai-changes-go-into-the-review-d1a5d10c = Auto: changes appear in the review

inline-ai-cancel = Cancel

inline-ai-rewriting-line-s =
    { $count ->
        [one] Rewriting { $count } line
       *[other] Rewriting { $count } lines
    }

inline-ai-shortening-line-s =
    { $count ->
        [one] Shortening { $count } line
       *[other] Shortening { $count } lines
    }

inline-ai-fixing-spelling-in-line-s =
    { $count ->
        [one] Fixing spelling in { $count } line
       *[other] Fixing spelling in { $count } lines
    }

inline-ai-translating-line-s =
    { $count ->
        [one] Translating { $count } line
       *[other] Translating { $count } lines
    }

inline-ai-line-s-a0d5ea07 =
    { $count ->
        [one] { $arg1 }: { $count } line
       *[other] { $arg1 }: { $count } lines
    }

inline-ai-no-model-for-this-action = No model for this action. Add one in Settings › AI.

inline-ai-stopped = Stopped.

inline-ai-not-changed-because-the-answer-b6ad0c4c =
    { $count ->
        [one] Unchanged (dropped a tag): line { $arg1 }.
       *[other] Unchanged (dropped a tag): lines { $arg1 }.
    }

inline-ai-not-changed-because-the-answer-b3a71be3 =
    { $count ->
        [one] Unchanged (empty response): line { $arg1 }.
       *[other] Unchanged (empty response): lines { $arg1 }.
    }

inline-ai-came-back-the-same-line =
    { $count ->
        [one] No changes suggested: line { $arg1 }.
       *[other] No changes suggested: lines { $arg1 }.
    }

inline-ai-you-edited-line-first-so =
    { $count ->
        [one] Skipped line { $arg1 } because you edited it first.
       *[other] Skipped lines { $arg1 } because you edited them first.
    }

inline-ai-stopped-at-today-s-cost = Stopped at today’s cost limit.

inline-ai-line-failed =
    { $count ->
        [one] Line { $arg1 } failed: { $arg2 }.
       *[other] Lines { $arg1 } failed: { $arg2 }.
    }

inline-ai-answer-not-written =
    { $count ->
        [one] Couldn’t write the answer to line { $arg1 }.
       *[other] Couldn’t write the answers to lines { $arg1 }.
    }

inline-ai-the-reviewer-didn-t-approve-d37dfff5 =
    { $count ->
        [one] Line { $arg1 } wasn’t approved by the reviewer and is marked Unconfirmed.
       *[other] Lines { $arg1 } weren’t approved by the reviewer and are marked Unconfirmed.
    }

inline-ai-the-reviewer-didn-t-approve-2bfbaa73 =
    { $count ->
        [one] Line { $arg1 } wasn’t approved by the reviewer. Check it before keeping it.
       *[other] Lines { $arg1 } weren’t approved by the reviewer. Check them before keeping them.
    }

inline-ai-this-project-s-translator-and = Used your models instead. Trust this project folder to use its translator and reviewer models.

inline-ai-line-s-weren-t-sent =
    { $count ->
        [one] { $count } line wasn’t sent.
       *[other] { $count } lines weren’t sent.
    }

inline-ai-of-done = { $arg1 } of { $arg2 } done

inline-ai-stop = Stop

inline-ai-progress = Progress

inline-ai-retry = Retry

inline-ai-open-settings-ai = Open Settings › AI

inline-ai-result-s =
    { $count ->
        [one] { $arg1 } · { $count } result
       *[other] { $arg1 } · { $count } results
    }

inline-ai-manual = Manual

inline-ai-discard = Discard

inline-ai-apply-line = Apply line { $arg1 }

inline-ai-out-of-date-you-edited = Out of date: you edited line { $arg1 } after it was sent.

inline-ai-not-approved-by-the-reviewer = Not approved by the reviewer: { $arg1 }

inline-ai-of-ticked-click-a-row = { $arg1 } of { $arg2 } ticked · click a row to select it in the Grid

inline-ai-apply = Apply { $arg1 }
