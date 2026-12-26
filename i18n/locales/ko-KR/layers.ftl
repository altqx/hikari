layers-turn-on-glow-border-or = 글로우, 테두리 또는 그림자를 켜십시오.

layers-select-the-lines-to-build = 아래에 레이어를 만들 줄을 선택하십시오.

layers-at-most-glow-layer-s =
    { $count ->
        [0] 글로우 레이어를 만들 수 없습니다.
       *[other] 한 번에 최대 { $count }개의 글로우 레이어를 만들 수 있습니다.
    }

layers-a-shadow-can-have-at =
    { $count ->
        [0] 그림자 단계를 설정할 수 없습니다.
       *[other] 그림자는 최대 { $count }단계까지 지원합니다. 단계를 줄이십시오.
    }

layers-that-builds-more-than-line =
    { $count ->
        [0] 만들 수 있는 줄이 없습니다.
       *[other] { $count }줄을 초과하여 생성됩니다. 줄을 더 적게 선택하십시오.
    }

layers-nothing-to-build-for-the = 선택한 줄에 만들 레이어가 없습니다.

layers-builds-line-s-under-line =
    { $count ->
        [0] { $arg1 }번 줄 아래에 줄을 만들지 않습니다.
       *[other] { $arg1 }번 줄 아래에 { $count }줄을 만듭니다.
    }

layers-it-moves-up-from-layer = 레이어 { $arg1 }에서 레이어 { $arg2 }(으)로 올라갑니다.

layers-builds-line-s-under-the =
    { $count ->
        [0] 선택한 줄 아래에 줄을 만들지 않습니다.
       *[other] 선택한 줄 아래에 { $count }줄을 만듭니다.
    }

layers-each-moves-up-by-the = 각 줄은 그 아래에 만든 레이어 수만큼 위로 올라갑니다.

layers-line-s-have-no-border =
    { $count ->
        [0] 테두리가 없는 줄이 없습니다.
       *[other] { $count }줄에 테두리가 없어 테두리를 건너뜁니다.
    }

layers-line-s-have-a-shadow =
    { $count ->
        [0] 그림자가 1 px 미만인 줄이 없습니다.
       *[other] { $count }줄의 그림자가 1 px 미만이라 그림자를 건너뜁니다.
    }

layers-line-layer-is-shown-with = { $arg1 }번 줄(레이어 { $arg2 })은 { $arg3 }번 줄과 겹치며 그 위에 있었습니다. { $arg3 }번 줄 아래에 레이어를 만들면 이 줄을 덮게 됩니다.

layers-the-layers-can-t-be = 여기에서는 레이어를 만들 수 없습니다.

layers-build-layers-once-from-blur = 먼저 ‘흐림 및 글로우 레이어…’를 한 번 실행하여 값을 설정하십시오.

layers-built-layer-line-s =
    { $count ->
        [0] 만든 레이어 줄 없음
       *[other] 레이어 줄 { $count }개를 만들었습니다
    }

layers-blur-and-glow-layers = 흐림 및 글로우 레이어

layers-line = 줄

layers-glow = 글로우

layers-blurred-copies-under-each-line = 각 줄 아래의 흐린 복사본

layers-blur = 흐림

layers-border = 테두리

layers-colour = 색상

layers-alpha = 알파

layers-glow-blur = 글로우 { $arg1 } 흐림

layers-glow-border-added-to-the = 글로우 { $arg1 } 테두리 (줄 테두리에 추가)

layers-glow-colour-the-line-s = 글로우 { $arg1 } 색상 (줄의 테두리 색상 사용)

layers-glow-colour = 글로우 { $arg1 } 색상

layers-glow-alpha-hex = 글로우 { $arg1 } 알파 (16진수)

layers-remove-glow = 글로우 { $arg1 } 제거

layers-add-a-glow-layer = 글로우 레이어 추가

layers-the-border-on-its-own = 채우기와 별도로 흐리게 처리되는 독립 테두리 레이어

layers-under-the-border = 테두리 아래

layers-border-colour = 테두리 색상

layers-transparent = 투명

layers-a-thin-fill-coloured-border = 흐림 아래의 틈을 메우는 얇은 채우기 색 테두리

layers-border-blur = 테두리 흐림

layers-line-s = 줄 값

layers-the-fill-keeps-the-line = 채우기는 줄의 흐림 값을 유지합니다.

layers-hide-the-fill-under-the = 페이드 중 테두리 아래 채우기 숨기기

layers-fade-transition-ms = 페이드 전환 (ms)

layers-ms = ms

layers-second-border = 두 번째 테두리

layers-second-border-width = 두 번째 테두리 두께

layers-second-border-colour-the-line = 두 번째 테두리 색상 (줄의 채우기 색상 사용)

layers-second-border-colour = 두 번째 테두리 색상

layers-shadow = 그림자

layers-a-3d-shadow-of-stacked = 복사본을 쌓아 만든 3D 그림자

layers-steps = 단계

layers-auto = 자동

layers-auto-one-a-pixel-of = 자동: 각 줄의 그림자 오프셋 1 px당 1단계

layers-nearest-copy-the-line-s = 가장 가까운 복사본 색상 (줄의 그림자 색상 사용)

layers-nearest-copy-colour = 가장 가까운 복사본 색상

layers-farthest-copy-the-line-s = 가장 먼 복사본 색상 (줄의 그림자 색상 사용)

layers-farthest-copy-colour = 가장 먼 복사본 색상

layers-nearest-copy-alpha-hex = 가장 가까운 복사본 알파 (16진수)

layers-farthest-copy-alpha-hex = 가장 먼 복사본 알파 (16진수)

layers-blur-where-a-line-has = 흐림이 없는 줄의 기본 흐림

layers-preview-on-video = 영상에서 미리 보기

layers-build-layers = 레이어 만들기

layers-cancel = 취소
