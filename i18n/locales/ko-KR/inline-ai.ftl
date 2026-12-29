inline-ai-rewrite-979d8d07 = 다시 쓰기

inline-ai-shorten = 줄이기

inline-ai-fix-spelling = 철자 수정

inline-ai-translate = 번역

inline-ai-line-s-25057915 =
    { $count ->
        [0] { $arg1 } (0줄)
       *[other] { $arg1 } ({ $count }줄)
    }

inline-ai-synonym = 동의어

inline-ai-ai-actions = AI 작업

inline-ai-rewrite-2c9969e5 = 다시 쓰기…

inline-ai-line-s-72ff3084 =
    { $count ->
        [0] 0줄
       *[other] { $count }줄
    }

inline-ai-shorten-to-cps = { $arg1 } CPS 이하로 줄이기

inline-ai-rewrites-each-line-over-characters = { $arg1 } CPS를 초과하는 줄을 제한 내에 맞도록 다시 씁니다

inline-ai-fix-spelling-and-grammar = 철자 및 문법 수정

inline-ai-suggest-synonyms = 동의어 제안

inline-ai-no-synonyms-for = “{ $arg1 }”의 동의어 없음

inline-ai-couldn-t-suggest-synonyms = 동의어를 제안하지 못했습니다: { $arg1 }

inline-ai-today-s-cost-cap-is = 일일 비용 한도에 도달했습니다.

inline-ai-finding-synonyms = 동의어를 찾는 중…

inline-ai-translate-to-53957e44 = { $arg1 }(으)로 번역

inline-ai-translate-to-bd4422fb = 다른 언어로 번역…

inline-ai-text = { $arg1 }…

inline-ai-edit-actions = 작업 편집

inline-ai-add-a-model-in-settings = 설정 › AI에서 모델을 추가하십시오

inline-ai-chat = 채팅

inline-ai-translator = 번역기

inline-ai-reviewer = 검토기

inline-ai-line-s-b7bd305a =
    { $count ->
        [0] { $arg1 } 0줄
       *[other] { $arg1 } { $count }줄
    }

inline-ai-close = 닫기

inline-ai-how-to-rewrite-for-example = 다시 쓸 방향 (예: 덜 격식 있게, 더 짧게)

inline-ai-instruction = 지시 사항

inline-ai-language = 언어

inline-ai-no-model-for-this-role = 이 역할에 지정된 모델 없음

inline-ai-request-s-about =
    { $count ->
        [0] 요청 0건 · 약 { $arg1 }
       *[other] 요청 { $count }건 · 약 { $arg1 }
    }

inline-ai-request-s =
    { $count ->
        [0] 요청 0건
       *[other] 요청 { $count }건
    }

inline-ai-line-s-aren-t-sent =
    { $count ->
        [0] 건너뛴 줄이 없습니다.
       *[other] { $count }줄을 건너뛰었습니다(주석, 빈 줄, 태그 전용, 도형 또는 노래방).
    }

inline-ai-left-of-today-s-cap = 오늘의 한도 { $arg2 } 중 { $arg1 } 남았습니다.

inline-ai-this-sends-request-s-to =
    { $count ->
        [0] { $arg2 }({ $arg3 })을(를) 사용하여 { $arg1 }에 요청을 보내지 않습니다.
       *[other] { $arg2 }({ $arg3 })을(를) 사용하여 { $arg1 }에 요청 { $count }건을 보냅니다.
    }

inline-ai-about = 약 { $arg1 }.

inline-ai-the-model-has-no-price = 비용을 알 수 없습니다(이 모델의 요금 정보가 없음).

inline-ai-the-run-stops-if-it = 일일 한도에 도달하거나 중지를 누르면 자동으로 멈춥니다.

inline-ai-results-wait-for-you-to = 수동 모드: 결과를 직접 검토하고 적용합니다

inline-ai-changes-go-into-the-review-8b015fcb = 전체 권한: 변경 사항이 검토 패널에 표시됩니다

inline-ai-changes-go-into-the-review-d1a5d10c = 자동: 변경 사항이 검토 패널에 표시됩니다

inline-ai-cancel = 취소

inline-ai-rewriting-line-s =
    { $count ->
        [0] 줄 다시 쓰는 중
       *[other] { $count }줄 다시 쓰는 중
    }

inline-ai-shortening-line-s =
    { $count ->
        [0] 줄 줄이는 중
       *[other] { $count }줄 줄이는 중
    }

inline-ai-fixing-spelling-in-line-s =
    { $count ->
        [0] 철자 수정 중
       *[other] { $count }줄 철자 수정 중
    }

inline-ai-translating-line-s =
    { $count ->
        [0] 줄 번역 중
       *[other] { $count }줄 번역 중
    }

inline-ai-line-s-a0d5ea07 =
    { $count ->
        [0] { $arg1 }: 0줄
       *[other] { $arg1 }: { $count }줄
    }

inline-ai-no-model-for-this-action = 이 작업에 지정된 모델이 없습니다. 설정 › AI에서 모델을 추가하십시오.

inline-ai-stopped = 중지되었습니다.

inline-ai-not-changed-because-the-answer-b6ad0c4c =
    { $count ->
        [0] 변경되지 않은 줄 없음(태그 누락).
       *[other] 변경되지 않음(태그 누락): { $arg1 }번 줄.
    }

inline-ai-not-changed-because-the-answer-b3a71be3 =
    { $count ->
        [0] 변경되지 않은 줄 없음(빈 응답).
       *[other] 변경되지 않음(빈 응답): { $arg1 }번 줄.
    }

inline-ai-came-back-the-same-line =
    { $count ->
        [0] 제안된 변경 없음.
       *[other] 제안된 변경 없음: { $arg1 }번 줄.
    }

inline-ai-you-edited-line-first-so =
    { $count ->
        [0] 건너뛴 줄 없음.
       *[other] 먼저 편집했으므로 { $arg1 }번 줄을 건너뛰었습니다.
    }

inline-ai-stopped-at-today-s-cost = 오늘의 비용 한도에 도달하여 중지되었습니다.

inline-ai-line-failed =
    { $count ->
        [0] 실패한 줄 없음.
       *[other] { $arg1 }번 줄 실패: { $arg2 }.
    }

inline-ai-answer-not-written =
    { $count ->
        [0] 쓰지 못한 줄 없음.
       *[other] { $arg1 }번 줄에 응답을 쓸 수 없습니다.
    }

inline-ai-the-reviewer-didn-t-approve-d37dfff5 =
    { $count ->
        [0] 미승인 줄 없음.
       *[other] { $arg1 }번 줄이 검토기의 승인을 받지 못해 미확인으로 표시되었습니다.
    }

inline-ai-the-reviewer-didn-t-approve-2bfbaa73 =
    { $count ->
        [0] 미승인 줄 없음.
       *[other] { $arg1 }번 줄이 검토기의 승인을 받지 못했습니다. 유지하기 전에 확인하십시오.
    }

inline-ai-this-project-s-translator-and = 대신 사용자 모델을 사용했습니다. 프로젝트의 번역기 및 검토기 모델을 사용하려면 이 프로젝트 폴더를 신뢰하십시오.

inline-ai-line-s-weren-t-sent =
    { $count ->
        [0] 전송되지 않은 줄이 없습니다.
       *[other] { $count }줄이 전송되지 않았습니다.
    }

inline-ai-of-done = { $arg1 }/{ $arg2 } 완료

inline-ai-stop = 중지

inline-ai-progress = 진행률

inline-ai-retry = 다시 시도

inline-ai-open-settings-ai = 설정 › AI 열기

inline-ai-result-s =
    { $count ->
        [0] { $arg1 } · 결과 없음
       *[other] { $arg1 } · 결과 { $count }건
    }

inline-ai-manual = 수동

inline-ai-discard = 버리기

inline-ai-apply-line = { $arg1 }번 줄 적용

inline-ai-out-of-date-you-edited = 최신 아님: 전송된 이후 { $arg1 }번 줄을 직접 편집했습니다.

inline-ai-not-approved-by-the-reviewer = 검토기 미승인: { $arg1 }

inline-ai-of-ticked-click-a-row = { $arg1 }/{ $arg2 } 선택됨 · 행을 클릭하면 자막 목록에서 해당 줄을 선택합니다

inline-ai-apply = { $arg1 } 적용
