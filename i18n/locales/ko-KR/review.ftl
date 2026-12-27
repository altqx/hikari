review-review = 검토

review-line-24de805a = 줄

review-line-11b8d75f = { $arg1 }번 줄

review-deleted-line = 삭제된 줄

review-new-line = 새 줄 { $arg1 }

review-style = 스타일 { $arg1 }

review-script-info = 스크립트 정보 { $arg1 }

review-deleted = 삭제됨

review-new = 새로 추가됨

review-removed = 제거됨

review-text =
    { $count ->
        [0] { $arg1 }: 0
       *[other] { $arg1 }: { $count }
    }

review-changed = 변경됨, { $arg1 }

review-new-file = 새 파일, { $arg1 }

review-new-file-line-s =
    { $count ->
        [0] 새 파일, 0줄
       *[other] 새 파일, { $count }줄
    }

review-changed-lines = 변경됨, +{ $arg1 } −{ $arg2 }줄

review-re-view = 검토[&V]

review-show-in-review-panel = 검토 패널에서 보기

review-ai-change-s-to-review =
    { $count ->
        [0] 검토할 AI 변경 사항 없음
       *[other] 검토할 AI 변경 사항 { $count }건
    }

review-restore-checkpoint = 체크포인트 복원

review-every-ai-change-from-this = 이 턴 이후의 모든 AI 변경 사항(유지한 항목 포함)을 영향을 받은 모든 탭에서 탭당 하나의 실행 취소 단계로 되돌립니다.

review-other-change-s =
    { $count ->
        [0] 기타 변경 사항 없음
       *[other] 기타 변경 사항 { $count }건
    }

review-line-s =
    { $count ->
        [0] 0줄
       *[other] { $count }줄
    }

review-also-undo-my-edits-to =
    { $count ->
        [0] AI 이후 수정한 내 편집도 함께 실행 취소
       *[other] AI 이후 수정한 { $count }줄의 내 편집도 함께 실행 취소
    }

review-your-other-edits-stay-undo = 다른 편집 내용은 그대로 유지됩니다. 이 작업을 실행 취소하면 AI 변경 사항을 다시 복원할 수 있습니다.

review-restore = 복원

review-cancel = 취소

review-quit = 종료

review-keep-the-ai-s-file = AI의 파일 변경 사항을 유지하시겠습니까?

review-and-more =
    { $count ->
        [0] 외 없음
       *[other] 외 { $count }건
    }

review-discard-all = 모두 버리기

review-some-files-weren-t-kept = 일부 파일을 유지하지 못했습니다.

review-they-changed-on-disk-after = AI가 작성한 이후 디스크에서 변경되었거나 쓸 수 없는 파일입니다. 해당 파일은 검토 패널에 남아 있습니다.

review-the-file-couldn-t-be = 파일을 쓰지 못했습니다.

review-it-stays-in-the-review = 항목이 검토 목록에 유지됩니다. 폴더가 존재하고 쓰기 가능한지 확인한 뒤 다시 시도하십시오.

review-project-files = 프로젝트 파일

review-file-s =
    { $count ->
        [0] 파일 0개
       *[other] 파일 { $count }개
    }

review-also-put-back-file-s =
    { $count ->
        [0] 유지 후 디스크에서 변경된 파일도 함께 복원
       *[other] 유지 후 디스크에서 변경된 파일 { $count }개도 함께 복원
    }

review-keep-ai-change = AI 변경 유지

review-undo-ai-change = AI 변경 실행 취소

review-next-ai-change = 다음 AI 변경

review-previous-ai-change = 이전 AI 변경

review-keep-all = 모두 유지

review-undo-all = 모두 실행 취소

review-before-turn = { $arg1 }번 턴 이전

review-ai-change = AI 변경

review-changed-by = { $arg1 }이(가) 변경함

review-undo = 실행 취소

review-keep = 유지

review-of = { $arg1 }/{ $arg2 }

review-the-ai-added-this-line = AI가 이 줄을 추가했습니다.

review-you-changed-this-line-after = AI 작업 이후 이 줄을 직접 편집했습니다. 실행 취소하면 AI 이전 버전으로 돌아가며 직접 편집한 내용은 사라집니다.

review-undo-anyway = 그래도 실행 취소

review-change-s-to-review =
    { $count ->
        [0] 검토할 변경 사항 없음
       *[other] 검토할 변경 사항 { $count }건
    }

review-nothing-to-review = 검토할 항목 없음

review-turn = { $arg1 }번 턴

review-sub-agent = 하위 에이전트 { $arg1 }

review-by = { $arg1 } 작성

review-you-changed-line-s-after =
    { $count ->
        [0] 이 AI 변경 이후 편집한 줄이 없습니다.
       *[other] 이 AI 변경 이후 { $count }줄을 직접 편집했습니다. 실행 취소하면 AI 이전 버전으로 돌아가며 직접 편집한 내용은 사라집니다.
    }

review-all-kept-or-undone = 모두 유지되거나 실행 취소됨

review-you-edited-it-since = 이후 편집됨

review-you-changed-it-after-this = AI 변경 이후 이 항목을 직접 편집했습니다. 실행 취소하면 이전 버전으로 돌아가며 직접 편집한 내용은 사라집니다.

review-changed-on-disk-since = { $arg1 } · 디스크에서 변경됨

review-the-file-changed-on-disk = AI가 작성한 이후 이 파일이 디스크에서 변경되었습니다. 유지하면 AI 버전으로 덮어씁니다.

review-keep-anyway = 그래도 유지

review-not-a-text-file-or = 텍스트 파일이 아니거나 너무 커서 비교할 수 없습니다.

review-you-edited-some-of-these = AI 작업 이후 이 줄 중 일부를 직접 편집했습니다. 직접 편집한 내용을 유지할지 함께 실행 취소할지 선택하십시오.

review-undo-all-anyway = 그래도 모두 실행 취소

review-leave-my-edits = 내 편집 유지

review-changes-the-ai-makes-to = 이 탭에 대한 AI 변경 사항은 유지하거나 실행 취소할 때까지 여기에 표시됩니다.

review-also-to-review = 함께 검토할 항목

review-change-s =
    { $count ->
        [0] 변경 사항 없음
       *[other] 변경 사항 { $count }건
    }

review-go-to-tab = 탭으로 이동

review-show-the-review-panel = 검토 패널 표시

review-sub-agents = 하위 에이전트: { $arg1 }

review-keeps-or-undoes-the-ai = AI의 변경 사항을 유지하거나 실행 취소합니다

review-keeps-the-ai-s-change = 이 줄의 AI 변경 사항을 유지합니다

review-undoes-the-ai-s-change = 이 줄의 AI 변경 사항을 실행 취소합니다

review-goes-to-the-next-line = AI 변경 사항이 있는 다음 줄로 이동합니다

review-goes-to-the-previous-line = AI 변경 사항이 있는 이전 줄로 이동합니다

review-keeps-every-waiting-ai-change = 대기 중인 모든 AI 변경 사항을 유지합니다

review-undoes-every-waiting-ai-change = 대기 중인 모든 AI 변경 사항을 실행 취소합니다

review-shows-the-review-panel = 검토 패널을 표시합니다
