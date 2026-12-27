template-editor-template-editor = 템플릿 편집기

# A time a template took: %1 milliseconds
template-editor-ms = { $arg1 } ms

# A time a template took: %1 seconds
template-editor-s = { $arg1 }초

template-editor-preview-on-the-video = 영상에서 미리 보기

template-editor-the-karaoke-templater-runs-on = 기본 제공 노래방 템플릿 실행기를 불러오면 열려 있는 자막 파일에서 실행됩니다.

template-editor-new = 새로 만들기

template-editor-delete = 템플릿 삭제

template-editor-line-baa1bbac = { $arg1 }번 줄, { $arg2 }

template-editor-apply-templates = 템플릿 적용

template-editor-in-this-file-1-template = 이 파일에서는 템플릿 1개가 Lua 코드를 실행합니다.

# Details of the Lua trust bar over the Template editor: "In this file, 3 templates run Lua code."
template-editor-in-this-file-templates-run = 이 파일에서는 템플릿 { $arg1 }개가 Lua 코드를 실행합니다.

# While the templates are applied: %1 how far the run is, in percent
template-editor-applying-templates-bdfe0949 = 템플릿 적용 중 · { $arg1 }%

template-editor-applying-templates-cd254d64 = 템플릿 적용 중…

template-editor-stop = 중지

template-editor-show-the-line = 줄 보기

template-editor-details = 세부 정보

template-editor-no-templates-in-this-file = 이 파일에 템플릿이 없습니다

template-editor-new-template = 새 템플릿

template-editor-from-a-preset-5e9ce4ba = 프리셋에서…

template-editor-templates-turn-karaoke-lines-into = 템플릿을 적용하면 노래방 줄에서 효과 줄을 생성합니다.

template-editor-templates-make-effect-lines-live = 템플릿이 노래방 줄에서 효과 줄을 생성하고 자동으로 업데이트합니다.

template-editor-problem = 문제

template-editor-line-bd5a424b = { $arg1 }번 줄

template-editor-effect = 효과

template-editor-choose-what-the-template-runs = 템플릿 실행 대상 선택

template-editor-style = 스타일

template-editor-layer = 레이어

template-editor-template-text = 템플릿 텍스트

template-editor-in = { $arg1 }, { $arg2 }에서: { $arg3 }

template-editor-inserts-a-variable = 변수를 삽입하고,

template-editor-starts-a-lua-expression-both = Lua 식을 시작합니다. 둘 다 알맞은 항목 목록을 엽니다.

template-editor-preview = 미리 보기

template-editor-kept-from-the-last-run = 마지막 성공 실행 결과

template-editor-no-templates-yet-add-one = 템플릿이 아직 없습니다. 새로 만들기로 추가하면 여기서 미리 볼 수 있습니다.

template-editor-these-templates-made-the-active = 이 줄은 원본 노래방 줄 없이 생성되었습니다. 미리 보려면 파일 전체에 템플릿을 적용하십시오.

# The preview's column: the Line's layer
template-editor-l = L

template-editor-start = 시작 시간

template-editor-end = 종료 시간

template-editor-text-4c8f9839 = 텍스트

template-editor-apply-is-off-while-a = 적용하기 전에 템플릿 오류를 수정하십시오.

# After an Apply with problems: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines")
template-editor-applied-with-problems-lines-from =
    { $count ->
        [0] 문제가 있는 채로 적용했습니다({ $arg1 }, 로그 참조).
       *[other] 문제가 있는 채로 적용했습니다: { $arg1 }에서 { $count }줄 생성(로그 참조). 실행 취소로 한 번에 제거됩니다.
    }

# After Apply: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines"), %2 the run's time
template-editor-applied-lines-from-in-s =
    { $count ->
        [0] 적용했습니다: { $arg1 }에서 0줄 생성({ $arg2 }초).
       *[other] 적용했습니다: { $arg1 }에서 { $count }줄 생성({ $arg2 }초). 실행 취소로 한 번에 제거됩니다.
    }

template-editor-changes-not-applied = 변경 사항이 적용되지 않음

template-editor-template-for-each-syllable = 음절별 템플릿

template-editor-template-for-each-character = 글자별 템플릿

template-editor-template-for-each-furigana-syllable = 후리가나 음절별 템플릿

template-editor-code-run-once = 한 번 실행하는 코드

template-editor-code-for-each-syllable = 음절별 코드

template-editor-code-for-each-furigana-syllable = 후리가나 음절별 코드

template-editor-from-a-preset-078db356 = 프리셋에서

template-editor-1-line = 1줄

template-editor-lines =
    { $count ->
        [0] 0줄
       *[other] { $count }줄
    }

template-editor-loop-the-line = 줄 반복 재생

# The Template editor's counts: "2 template lines · 1 code line · 18 karaoke lines"
template-editor-1-template-line = 템플릿 줄 1개

template-editor-template-lines =
    { $count ->
        [0] 템플릿 줄 0개
       *[other] 템플릿 줄 { $count }개
    }

template-editor-1-code-line = 코드 줄 1개

template-editor-code-lines =
    { $count ->
        [0] 코드 줄 0개
       *[other] 코드 줄 { $count }개
    }

template-editor-1-karaoke-line = 노래방 줄 1개

template-editor-karaoke-lines =
    { $count ->
        [0] 노래방 줄 0개
       *[other] 노래방 줄 { $count }개
    }

template-editor-code-line = 코드 줄: { $arg1 }

template-editor-template-line = 템플릿 줄: { $arg1 }

template-editor-preview-on-line = { $arg1 }번 줄 미리 보기

template-editor-select-a-karaoke-line-to = 템플릿을 미리 보려면 노래방 줄을 선택하십시오.

template-editor-running-the-templates-on-line = { $arg1 }번 줄에서 템플릿 실행 중…

template-editor-no-preview-of-line-the = { $arg1 }번 줄을 미리 볼 수 없습니다. 템플릿 실행에 실패했습니다.

template-editor-line-changed-since-the-last = 마지막 적용 이후 { $arg1 }번 줄이 변경되어 생성된 줄이 최신 상태가 아닙니다.

template-editor-template-lines-changed-since-the =
    { $count ->
        [0] 마지막 적용 이후 변경된 템플릿 줄이 없습니다.
       *[other] 마지막 적용 이후 템플릿 줄 { $count }개가 변경되어 생성된 줄이 최신 상태가 아닙니다.
    }

template-editor-apply-to-every-karaoke-line = 모든 노래방 줄에 적용

template-editor-apply-to-the-selected-lines = 선택한 줄에 적용

template-editor-template-for-each-line = 줄별 템플릿

template-editor-template-before-each-line = 줄 앞 템플릿

template-editor-code-for-each-line = 줄별 코드

template-editor-uses-karaok-template-syntax-switch = karaOK 템플릿 구문을 사용합니다. 사용하려면 템플릿 언어를 karaOK로 전환하십시오.

template-editor-nothing-runs-until-you-trust = 이 파일을 신뢰하기 전에는 Lua 코드가 실행되지 않습니다. 위 막대에서 미리 보기를 선택하십시오.

template-editor-the-new-line-goes-above = 첫 번째 노래방 줄 위에 해당 줄의 스타일로 삽입됩니다.

template-editor-the-new-template-goes-last = 기존 템플릿 뒤에 첫 번째 노래방 줄의 스타일로 추가됩니다.

template-editor-once = 한 번

template-editor-line-15bb50bf = 줄

template-editor-syllable = 음절

template-editor-furigana-syllable = 후리가나 음절

template-editor-line-before-its-syllables = 줄 (음절보다 먼저)

template-editor-character = 글자

template-editor-skip-blank-syllables = 빈 음절 건너뛰기

template-editor-every-style-not-only = { $arg1 }뿐 아니라 모든 스타일

template-editor-repeat = 반복

template-editor-keep-the-line-s-override = 줄의 재정의 태그 유지

template-editor-the-effect-text-keeps-the = 효과 필드에 표준 템플릿 구문을 기록합니다.

# The variables list's title: their values on the current Line's first syllable
template-editor-syllable-variables-values-for-line = 음절 변수 · { $arg1 }번 줄, 1번 음절의 값

template-editor-only-syllables-marked-with-an = 효과가 지정된 음절만

template-editor-no-text-tags-only = 텍스트 없이 태그만

template-editor-runs-for-each = 실행 대상

template-editor-modifiers = 수정자

template-editor-template-functions = 템플릿 함수

template-editor-syllable-variables = 음절 변수

template-editor-choose = 선택 ·

template-editor-enter = Enter

template-editor-insert = 삽입 ·

template-editor-esc = Esc

template-editor-close = 닫기

# Over the video: the Template editor's preview of Line %1, %2 "not applied" or "last run that worked"
template-editor-preview-line = 미리 보기 · { $arg1 }번 줄 · { $arg2 }

template-editor-last-run-that-worked = 마지막 성공 실행

template-editor-not-applied = 적용 안 됨

template-editor-classic-fill = 클래식 채우기

template-editor-staggered-fade = 순차 페이드

template-editor-syllables-fade-in-one-after = 음절이 차례로 페이드 인하고, 부를 때 강조된 뒤 함께 페이드 아웃합니다.

template-editor-colour-sweep = 색상 훑기

template-editor-a-second-colour-wipes-across = 각 음절을 부를 때 두 번째 색상이 왼쪽에서 오른쪽으로 지나갑니다.

template-editor-scale-pop = 크기 팝

template-editor-each-syllable-swells-as-it = 각 음절이 부를 때 커졌다가 부른 뒤 색상으로 원래 크기로 돌아옵니다.

template-editor-bounce = 튀어 오르기

template-editor-each-syllable-hops-up-and = 각 음절이 부를 때 위아래로 튀어 오릅니다.

template-editor-glow = 글로우

template-editor-a-soft-halo-flares-behind = 각 음절을 부를 때 뒤에서 부드러운 빛이 번졌다가 사라집니다.

template-editor-sparkles = 반짝임

template-editor-small-sparks-scatter-from-each = 각 음절을 부를 때 작은 불꽃이 흩어집니다.

template-editor-echo = 잔상

template-editor-a-copy-of-each-syllable = 각 음절을 부를 때 복제본이 커지면서 페이드 아웃합니다.

template-editor-falling-letters = 떨어지는 글자

template-editor-letters-drop-into-place-one = 글자가 하나씩 제자리로 떨어진 뒤 음절별로 밝아집니다.

template-editor-colour-per-line = 줄별 색상

# Template variables' descriptions in the template editor's list (karaoke templater docs)
template-editor-syllable-start-from-the-line = 줄 시작 기준 음절 시작 시간 (ms)

template-editor-syllable-end-from-the-line = 줄 시작 기준 음절 종료 시간 (ms)

template-editor-middle-of-the-syllable-from = 줄 시작 기준 음절 중간 시간 (ms)

template-editor-number-of-the-syllable-in = 줄 내 음절 번호, 1부터 (0: 첫 \k 앞 텍스트)

template-editor-the-line-s-layer = 줄의 레이어

template-editor-middle-of-the-line-from = 영상 시작 기준 줄 중간 시간 (ms)

template-editor-the-line-s-style = 줄의 스타일

template-editor-the-line-s-actor = 줄의 배우

template-editor-number-of-syllables-in-the = 줄의 음절 수

template-editor-index-of-the-line-in = 파일 내 줄 인덱스 (앞선 Script Info 및 스타일 항목 포함)

template-editor-x-of-the-line-s-f443a2eb = 줄 왼쪽 가장자리의 x (px)

template-editor-x-of-the-line-s-f59bd641 = 줄 중심의 x (px)

template-editor-x-of-the-line-s-007b8aff = 줄 오른쪽 가장자리의 x (px)

template-editor-width-of-the-line-px = 줄 너비 (px)

template-editor-y-of-the-line-s-0ad5f982 = 줄 위쪽의 y (px)

template-editor-y-of-the-line-s-efa9ac1c = 줄 중간의 y (px)

template-editor-y-of-the-line-s-3fc78a24 = 줄 아래쪽의 y (px)

template-editor-height-of-the-line-px = 줄 높이 (px)

template-editor-skdur-the-line-s-duration = skdur; 줄 앞 템플릿에서는 센티초 단위의 줄 길이

template-editor-smid-from-the-line-s = smid (줄 시작 기준); 줄 앞 템플릿에서는 lmid (영상 시작 기준) (ms)

template-editor-sets-the-generated-line-s-d90394db = 모드에 따라 생성된 줄의 시간 설정

template-editor-sets-the-generated-line-s-86620c25 = 생성된 줄의 레이어 설정

template-editor-sets-the-generated-line-s-601924ce = 생성된 줄의 스타일 설정

template-editor-the-line-being-generated = 생성 중인 줄

template-editor-the-karaoke-line = 노래방 줄

template-editor-lines-take-turns-through-a = 줄이 채우기 색상 팔레트를 순서대로 순환합니다.

template-editor-the-karaoke-fills-from-left = 왼쪽에서 오른쪽으로 채워지며 줄과 함께 페이드 인하고 끝난 뒤 페이드 아웃합니다.

template-editor-word-pop = 단어 팝

template-editor-each-word-swells-as-it = 각 단어가 시작할 때 커졌다가 부르는 동안 원래 크기로 돌아옵니다.

template-editor-word-wipe = 단어 훑기

template-editor-the-line-shows-whole-and = 전체 줄을 표시한 채 각 단어를 부를 때 두 번째 색상이 지나갑니다.

template-editor-letter-cascade = 글자 연쇄

template-editor-letters-appear-one-after-another = 줄을 부르기 전에 글자가 줄을 따라 차례로 나타납니다.

template-editor-letter-shimmer = 글자 반짝임

template-editor-each-letter-tilts-and-brightens = 각 글자가 부를 때 기울어지며 밝아졌다가 바로 섭니다.

template-editor-furigana-rise = 후리가나 떠오르기

template-editor-furigana-rises-into-place-over = 각 음절을 부를 때 후리가나가 음절 위로 떠오릅니다.

template-editor-early-lead-in = 빠른 도입

template-editor-each-syllable-lights-up-a = 각 음절이 부르기 직전에 미리 밝아집니다.

template-editor-wave-bounce = 물결 튀어 오르기

template-editor-each-syllable-bobs-up-and = 각 음절이 부르는 동안 사인파를 따라 위아래로 흔들립니다 (ln.kara).

template-editor-shape-burst = 도형 폭발

template-editor-six-stars-burst-out-of = 각 음절을 부를 때 별 여섯 개가 퍼져 나갑니다 (ln.kara).

template-editor-line-gradient = 줄 그라데이션

template-editor-the-line-s-letters-run = 줄의 글자가 왼쪽에서 오른쪽으로 색상 띠를 따라 변합니다 (ln.kara).

template-editor-thai-fade = 태국어 페이드

template-editor-each-character-cluster-fades-in = 각 문자 클러스터가 부를 때 페이드 인하여 태국어 모음과 성조 기호가 글자에 유지됩니다.

template-editor-syllable-duration-ms = 음절 길이 (ms)

template-editor-syllable-duration-in-centiseconds = 센티초 단위의 음절 길이

template-editor-x-of-the-syllable-s-a4e9491a = 음절 왼쪽 가장자리의 x (px)

template-editor-x-of-the-syllable-s-18d7f58a = 음절 중심의 x (px)

template-editor-x-of-the-syllable-s-9e853d22 = 음절 오른쪽 가장자리의 x (px)

template-editor-width-of-the-syllable-px = 음절 너비 (px)

template-editor-y-of-the-syllable-s-aa9af98c = 음절 위쪽의 y (px)

template-editor-y-of-the-syllable-s-35aeb1c4 = 음절 중간의 y (px)

template-editor-y-of-the-syllable-s-88535f24 = 음절 아래쪽의 y (px)

template-editor-height-of-the-syllable-px = 음절 높이 (px)

template-editor-syllable-position-for-pos-by = 정렬에 따른 \pos용 음절 위치

template-editor-line-start-from-the-video = 영상 시작 기준 줄 시작 시간 (ms)

template-editor-line-end-from-the-video = 영상 시작 기준 줄 종료 시간 (ms)

template-editor-line-duration-ms = 줄 길이 (ms)

template-editor-left-margin = 왼쪽 여백

template-editor-right-margin = 오른쪽 여백

template-editor-vertical-margin = 세로 여백

template-editor-top-margin = 위쪽 여백

template-editor-bottom-margin = 아래쪽 여백

template-editor-line-position-for-pos-by = 정렬에 따른 \pos용 줄 위치

template-editor-sstart-lstart-in-a-pre = sstart; 줄 앞 템플릿에서는 lstart

template-editor-send-lend-in-a-pre = send; 줄 앞 템플릿에서는 lend

template-editor-sdur-ldur-in-a-pre = sdur; 줄 앞 템플릿에서는 ldur (ms)

template-editor-si-li-in-a-pre = si; 줄 앞 템플릿에서는 li

template-editor-sleft-lleft-in-a-pre = sleft; 줄 앞 템플릿에서는 lleft

template-editor-scenter-lcenter-in-a-pre = scenter; 줄 앞 템플릿에서는 lcenter

template-editor-sright-lright-in-a-pre = sright; 줄 앞 템플릿에서는 lright

template-editor-swidth-lwidth-in-a-pre = swidth; 줄 앞 템플릿에서는 lwidth

template-editor-stop-ltop-in-a-pre = stop; 줄 앞 템플릿에서는 ltop

template-editor-smiddle-lmiddle-in-a-pre = smiddle; 줄 앞 템플릿에서는 lmiddle

template-editor-sbottom-lbottom-in-a-pre = sbottom; 줄 앞 템플릿에서는 lbottom

template-editor-sheight-lheight-in-a-pre = sheight; 줄 앞 템플릿에서는 lheight

template-editor-sx-lx-in-a-pre = sx; 줄 앞 템플릿에서는 lx

template-editor-sy-ly-in-a-pre = sy; 줄 앞 템플릿에서는 ly

template-editor-runs-the-template-this-many = 템플릿을 지정한 횟수만큼 실행

template-editor-sets-the-loop-s-counter = 반복 카운터와 반복 횟수 설정

template-editor-keeps-a-value-for-recall = recall용으로 값을 저장하고 반환

template-editor-keeps-a-value-when-the = 조건이 참일 때 값 저장

template-editor-a-value-kept-by-remember = remember로 저장한 값

template-editor-the-loop-s-counter-from = 반복 카운터 (1부터)

template-editor-the-loop-s-count = 반복 횟수

template-editor-the-syllable = 음절

template-editor-the-syllable-a-furigana-part = 후리가나가 붙은 음절

template-editor-the-script-s-resolution-and = 스크립트 해상도와 속성

template-editor-lua-s-math-library = Lua math 라이브러리

template-editor-lua-s-string-library = Lua string 라이브러리

template-editor-every-global-karaskel-s-included = karaskel을 포함한 모든 전역 변수

template-editor-line-45925605 = { $arg1 }, { $arg2 }번 줄: { $arg3 }

# Where a template stopped: %1 the template's Effect, %2 Lua's message
template-editor-text-ead9191f = { $arg1 }: { $arg2 }

template-editor-templates-applied-with-problems-and =
    { $count ->
        [0] 문제가 있는 채로 템플릿을 적용했습니다: { $arg1 }.
       *[other] 문제가 있는 채로 템플릿을 적용했습니다: { $arg1 } (외 { $count }건).
    }

template-editor-templates-applied-with-problems = 문제가 있는 채로 템플릿을 적용했습니다: { $arg1 }.

template-editor-templates-not-applied = 템플릿이 적용되지 않았습니다: { $arg1 }.

template-editor-the-templater-stopped-before-it-352a06ff = 템플릿 실행기가 도중에 중단됨

# A plugin's karaoke preset in the Template editor: the preset's title, then the plugin's name.
template-editor-text-ff6a670c = { $arg1 } ({ $arg2 })

template-editor-the-templater-stopped-before-it-c41eae36 = 템플릿 실행기가 도중에 중단되었습니다.

template-editor-template-language = 템플릿 언어

template-editor-binds-ln-kara-to-the = ln.kara를 템플릿 환경에 바인딩하고 축약형을 추가

template-editor-the-unit-s-start-plus = 단위 시작 시간 + 길이의 일정 비율 (ms)

template-editor-this-share-of-the-unit = 단위 길이의 비율, 생략 시 전체 길이 (ms)

template-editor-sets-a-template-variable-to = 템플릿 변수를 임의의 정수로 한 번 설정

template-editor-tags-and-sizes-of-the-939b118b = 노래방 줄의 태그와 크기

template-editor-tags-and-sizes-of-the-509d0ab0 = 현재 단위의 태그와 크기

template-editor-builds-pos-move-and-t = \pos, \move 및 \t 태그 생성

template-editor-periodic-animation-as-t-steps = \t 단계로 주기적 애니메이션 생성

template-editor-colours-from-rgb-or-hsl = RGB 또는 HSL에서 색상 생성

template-editor-rounding-ranges-and-interpolation = 반올림, 범위 및 보간

template-editor-drawings-for-p1 = \p1용 도형

template-editor-the-progress-bar = 진행률 표시줄

template-editor-the-first-of-each-named-c6c9ee3b = 노래방 줄에서 지정한 각 태그의 첫 번째 값

template-editor-every-one-of-each-named-695d9445 = 노래방 줄에서 지정한 각 태그의 모든 값

template-editor-the-karaoke-line-s-colour = 노래방 줄의 색상 N (없으면 스타일 색상)

template-editor-the-karaoke-line-s-alpha = 노래방 줄의 알파 N (없으면 스타일 알파)

template-editor-the-style-s-colour-n = 스타일의 색상 N

template-editor-the-style-s-alpha-n = 스타일의 알파 N

template-editor-lead-in-and-lead-out = \fad 또는 빈 끝 음절에서 구한 도입부 및 종결부 (ms)

template-editor-characters-in-the-karaoke-line-acae9030 = 태그를 제외한 노래방 줄의 글자

template-editor-characters-in-the-karaoke-line-730714aa = 노래방 줄 텍스트의 글자

template-editor-characters-in-the-karaoke-line-c3f827cb = 기록된 그대로의 노래방 줄 글자

template-editor-the-first-of-each-named-f8218a89 = 단위에서 지정한 각 태그의 첫 번째 값

template-editor-every-one-of-each-named-cc2e791b = 단위에서 지정한 각 태그의 모든 값

template-editor-the-unit-s-colour-n = 단위의 색상 N (없으면 스타일 색상)

template-editor-the-unit-s-alpha-n = 단위의 알파 N (없으면 스타일 알파)

template-editor-characters-in-the-unit-without = 태그를 제외한 단위의 글자

template-editor-characters-in-the-unit-s = 단위 텍스트의 글자

template-editor-an-and-pos-at-the = 단위 기준점의 \an 및 \pos

template-editor-an-and-move-from-offsets = 오프셋에서 단위 기준점까지의 \an 및 \move

template-editor-vertical-placement-for-kanji-in = karaOK 모드의 한자 세로 배치

template-editor-t-with-whole-millisecond-times = 정수 밀리초 시간을 사용하는 \t

template-editor-reads-a-t-into-a = \t를 테이블로 읽기

template-editor-changes-a-t-s-times = \t의 시간 또는 태그 변경

template-editor-reads-a-move-into-a = \move를 테이블로 읽기

template-editor-a-wave-sine-square-triangle = 파형: sine, square, triangle, sawtooth 또는 noise

template-editor-t-steps-that-follow-a = 파형을 따르는 \t 단계

template-editor-a-colour-from-red-green = RGB(0–255)로 색상 생성

template-editor-a-colour-from-hue-saturation-4d6a7e23 = HSL(0–255)로 색상 생성

template-editor-a-colour-from-hue-saturation-35e601dd = 색조, 채도 및 휘도(0–255)로 색상 생성

template-editor-reads-or-adds-to-a-b573b3bd = 색상의 RGB 채널 읽기 또는 오프셋 추가

template-editor-reads-or-adds-to-a-9d4bc40f = 색상의 HSL 채널 읽기 또는 오프셋 추가

template-editor-n-kept-between-min-and = n을 min과 max 사이로 제한

template-editor-n-wrapped-into-a-range = n을 범위 안으로 순환

template-editor-n-bounced-back-and-forth = n을 범위 안에서 왕복

template-editor-the-logarithm-of-n-to = 지정한 밑에 대한 n의 로그

template-editor-1-for-a-negative-n = n이 음수이면 -1, 아니면 1

template-editor-n-rounded-to-this-many = n을 지정한 소수 자릿수로 반올림

template-editor-n-rounded-to-a-whole = n을 가장 가까운 정수로 반올림

template-editor-a-random-number-to-4 = 소수 넷째 자리까지의 난수

template-editor-between-two-numbers-colours-or = 두 숫자, 색상 또는 알파 사이 보간

template-editor-between-two-values-with-acceleration = 가속도를 적용해 두 값 사이 보간

template-editor-a-drawing-moved-by-x = x와 y만큼 이동한 도형

template-editor-a-rectangle-drawing = 사각형 도형

template-editor-a-rectangle-drawing-with-round = 모서리가 둥근 사각형 도형

template-editor-a-circle-drawing = 원 도형

template-editor-an-equilateral-triangle-drawing = 정삼각형 도형

template-editor-a-regular-polygon-drawing = 정다각형 도형

template-editor-a-gear-drawing = 톱니바퀴 도형

template-editor-a-ready-made-drawing = 미리 만들어진 도형

template-editor-sets-the-progress-bar-0 = 진행률 표시줄 설정 (0–1)

template-editor-sets-a-template-variable = 템플릿 변수 설정

template-editor-n-rounded-down = n 내림

template-editor-karaok-s-ln-kara-library = karaOK의 ln.kara 라이브러리
