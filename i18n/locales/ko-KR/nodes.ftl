nodes-for-each = 반복 대상

nodes-repeat = 반복

nodes-each-unit-count-times-j = 각 단위를 `count`회 반복합니다. j는 1부터 count까지 증가합니다.

nodes-frames = 프레임

nodes-unit-info = 단위 정보

nodes-each-unit-of-every-karaoke = 그래프가 적용되는 모든 노래방 줄의 각 단위(줄 자체, 음절, 글자 또는 후리가나)입니다. 빈 단위(길이가 0이거나 공백만 있는 경우)는 건너뛸 수 있습니다.

nodes-each-unit-once-per-step = `start`부터 `end`(절대 ms)까지 시간 단계마다 각 단위를 한 번씩 생성합니다. 지정하지 않으면 단위 자체의 구간을 사용합니다.

nodes-number = 숫자

nodes-a-number = 숫자 값입니다.

nodes-text = 텍스트

nodes-a-text = 텍스트 문자열입니다.

nodes-colour = 색상

nodes-a-colour = 색상 값입니다.

nodes-point = 점

nodes-a-point-from-its-coordinates = 좌표로 이루어진 점입니다.

nodes-choose = 선택

nodes-one-of-a-list-of = 1부터 시작하는 인덱스로 목록에서 값을 선택합니다(끝을 넘어가면 순환).

nodes-calculate = 계산

nodes-compare = 비교

nodes-whether-a-stands-in-that = a와 b가 선택한 비교 조건을 만족하는지 확인합니다.

nodes-progress = 진행률

nodes-how-far-index-is-through = count 안에서 index의 정규화된 위치(0~1)이며, 선택적으로 이징을 적용합니다.

nodes-random = 난수

nodes-a-seeded-random-number-from = min에서 max 사이의 시드 기반 난수입니다. step이 0보다 크면 min 기준 step의 배수로 생성됩니다. 그래프 시드, 노드, 범위가 같으면 실행 환경에 관계없이 항상 같은 값을 반환합니다.

nodes-retime = 시간 재조정

nodes-a-line-s-start-and = 템플릿 실행기의 retime(mode, start_offset, end_offset)과 동일하게 시작·종료 시간을 계산합니다.

nodes-several-tags = 여러 태그

nodes-move-after-before-with-its = `before` 뒤에 \move를 추가합니다(시간 지정 시 t1·t2 포함). 또는 빌드 내부에서 그림자 경로를 따라 조각을 이동합니다.

nodes-how-loud-the-audio-is = 단위 구간(또는 Start~End ms)의 소리 크기를 측정합니다. Level은 최대 진폭(0~1), Low와 High는 최소·최대 샘플(−1~1)입니다. 소리가 없으면 0을 반환합니다.

nodes-the-units-of-the-current = 현재 줄의 단위들을 한 줄로 합칩니다. 각 단위의 재정의 태그 뒤에 텍스트가 이어집니다(연결하지 않으면 단위 자체의 텍스트 사용).

nodes-one-line-per-unit-the = 단위당 한 줄을 출력합니다. 원본 줄에 이 시간, 레이어, 태그, 텍스트(또는 도형)와 효과 “fx <그래프 이름>”을 적용합니다. 연결하지 않은 시간은 원본 줄의 시간을 따릅니다. 줄은 템플릿 실행기 순서(줄 단위 먼저, 그다음 음절별, 그다음 `order`순)로 정렬됩니다.

nodes-a-graph-inside-a-node = 노드 안의 하위 그래프입니다. 입력은 그룹 입력의 포트, 출력은 그룹 출력의 포트입니다.

nodes-lua-code-run-in-the = 자동화 도우미에서 줄마다 한 번씩 Lua 코드를 실행합니다(문서의 Lua 신뢰 필요). 입력은 전역 변수로 읽고 출력은 전역 변수에 씁니다. 난수는 제공되지 않습니다.

nodes-the-first-step-s-start = 첫 단계의 시작(null이면 단위의 시작 사용).

nodes-the-last-step-s-end = 마지막 단계의 끝(null이면 단위의 끝 사용).

nodes-the-values-type = 값의 유형.

nodes-added-to-the-graph-s-51f1fea7 = 그래프의 시드에 더해지는 값.

nodes-the-templater-s-retime-mode = 템플릿 실행기의 retime 모드.

nodes-when-it-starts-from-the = 줄 시작 기준 시작 시점.

nodes-the-unit-s-text-while-6ff94710 = 연결되지 않았을 때 사용할 기본 단위 텍스트(일반 텍스트, 태그 포함, 없음).

nodes-write-the-line = 줄 출력 여부.

nodes-its-layer = 출력 레이어.

nodes-the-unit-s-text-while-6fd78121 = 텍스트나 도형이 연결되지 않았을 때 사용할 기본 단위 텍스트(일반 텍스트, 태그 포함, 없음).

nodes-stagger = 시차

nodes-clip-gradient = 클립 그라데이션

nodes-each-unit-once-per-strip = 각 단위를 상자의 띠마다 한 번씩 생성합니다(가로 나란히 또는 세로 쌓기). 각 띠의 \clip 사각형(정수 픽셀, 경계 공유)과 그라데이션 색상을 제공합니다.

nodes-array = 배열

nodes-each-unit-once-per-copy = 각 단위를 위치 기준으로 격자, 원형 또는 경로를 따라 균등하게 복제합니다. 각도는 도 단위(\frz와 동일)입니다.

nodes-particles = 입자

nodes-each-unit-once-per-particle = 각 단위를 중심으로 하는 사각형 또는 타원 영역에 복제본을 무작위로 흩뿌립니다. 시드와 줄이 같으면 실행 환경에 관계없이 동일한 결과를 냅니다.

nodes-highlights = 강조 구간

nodes-each-syllable-or-character-once = 템플릿 실행기의 multi 수정자처럼 각 음절 또는 글자를 강조 구간마다 한 번씩 생성하여 시작, 종료, 길이를 제공합니다. 후리가나나 줄 단위는 자체 구간 1개만 갖습니다.

nodes-inline-fx = Inline-fx

nodes-only-the-units-whose-inline = 템플릿 실행기의 fx 수정자처럼 inline-fx({"{"}\-name{"}"}, 다음 지정 전까지 유지)가 `fx`와 일치하는 단위만 통과시킵니다. 글자는 소속 음절의 값을 따르며 줄 단위에는 없습니다.

nodes-what-the-karaoke-templater-s = 현재 단위와 소속 줄에 대한 노래방 템플릿 실행기의 $variables 값(동일한 반올림 적용)입니다. 음절 시간은 줄 시작 기준이며, line_alignment는 줄의 첫 \an 또는 스타일 정렬입니다.

nodes-source-tags = 원본 태그

nodes-the-unit-s-values-from = 원본 줄의 재정의 태그에서 읽은 단위 값입니다(없으면 스타일 값 사용).

nodes-works-out-a-number-from = 선택한 연산으로 입력값에서 숫자를 계산합니다.

nodes-step-times-the-place-index = 위치에 step을 곱한 값입니다. 시작 기준 index - 1, 끝 기준 count - index, 또는 가운데에서의 거리입니다.

nodes-tag = 태그

nodes-one-override-tag-after-before = `before` 뒤에 재정의 태그 1개를 추가합니다.

nodes-several-override-tags-after-before = Before 뒤에 여러 재정의 태그를 순서대로 추가합니다. 각 행은 고정 값을 쓰거나 입력 포트를 노출할 수 있습니다.

nodes-move = 이동

nodes-fade = 페이드

nodes-fad-after-before = `before` 뒤에 \fad를 추가합니다.

nodes-transform = 변환

nodes-t-over-tags-after-before = `before` 뒤에 `tags`에 대한 \t를 추가합니다(시간 지정 시 t1·t2 포함, 가속도가 1이 아니면 accel 포함).

nodes-gradient = 그라데이션

nodes-the-colour-at-progress-0 = 균등 간격의 색상 정지점 사이에서 progress(0~1) 위치의 색상입니다.

nodes-audio-peaks = 소리 피크

nodes-shape = 도형

nodes-a-vector-drawing = 벡터 도형입니다.

nodes-join = 합치기

nodes-build = 빌드

nodes-gathers-pieces-into-one-line = 조각들을 가장 이른 시작부터 가장 늦은 종료까지 하나의 줄로 모읍니다. 연결하지 않은 조각 텍스트는 출력 노드의 단위 텍스트를 사용합니다.

nodes-emit = 출력

nodes-group = 그룹

nodes-group-input = 그룹 입력

nodes-inside-a-group-its-inputs = 그룹 내부에서 그룹의 입력을 노출합니다.

nodes-group-output = 그룹 출력

nodes-inside-a-group-its-outputs = 그룹 내부의 값을 모아 그룹 출력으로 내보냅니다.

nodes-lua = Lua

nodes-what-one-unit-is = 하나의 단위를 구성하는 기준.

nodes-leave-out-units-with-no = 길이가 0이거나 공백만 있는 단위를 건너뜁니다.

nodes-keep-the-source-line-s = 원본 줄의 첫 재정의 블록과 본문 태그를 각 단위에 유지합니다. 충돌 시 그래프 태그가 우선합니다.

nodes-how-many-times = 반복 횟수.

nodes-one-step-in-ms = 한 단계의 길이(ms).

nodes-how-many-strips = 띠 개수.

nodes-strips-side-by-side-from = 띠를 왼쪽에서 오른쪽으로 나란히 배치할지, 위에서 아래로 쌓을지 선택합니다.

nodes-the-gradient-s-stops-as = #RRGGBB 형식의 그라데이션 정지점(최소 1개).

nodes-added-to-the-box-on = 상자 사방에 추가할 여백(픽셀).

nodes-where-the-copies-go = 복제본 배치 방식.

nodes-grid-copies-in-a-row = 격자: 한 행의 복제본 수.

nodes-grid-rows = 격자: 행 수.

nodes-grid-from-one-copy-to = 격자: 복제본 간격([가로, 세로]).

nodes-circle-and-path-how-many = 원형 및 경로: 복제본 수.

nodes-circle-its-radius = 원형: 반지름.

nodes-circle-the-first-copy-s = 원형: 첫 복제본의 각도(오른쪽 기준 시계 반대 방향, 도 단위).

nodes-rotate-and-scale-the-copies = 단위 위치를 기준으로 복제본 오프셋을 회전하고 크기를 조정합니다.

nodes-degrees-counter-clockwise-to-rotate-2453e857 = 오프셋을 회전하고 각도에 더할 각도(시계 반대 방향, 도 단위).

nodes-scale-the-offsets-in-percent = 오프셋 배율(%).

nodes-how-many-particles = 입자 개수.

nodes-the-area-they-spread-over = 입자가 퍼지는 영역 모양.

nodes-the-area-s-width = 영역 너비.

nodes-the-area-s-height = 영역 높이.

nodes-one-layout-for-the-whole = 전체 실행에 하나, 줄별, 단위별(반복·프레임 간 동일) 또는 조각별 배치.

nodes-the-span-s-start-null = 구간 시작(null이면 단위의 시작 사용).

nodes-the-span-s-end-null = 구간 끝(null이면 단위의 끝 사용).

nodes-the-window-in-ms-the = 평균화 창 길이(ms, 0이면 부드럽게 끄기).

nodes-whether-to-read-the-whole = 구간 전체를 읽을지 특정 시점을 읽을지 선택합니다.

nodes-leave-out-highlights-with-no = 길이가 0인 강조 구간을 건너뜁니다.

nodes-the-inline-fx-name-empty = 일치시킬 inline-fx 이름(비우면 없는 단위와 일치).

nodes-the-number = 숫자 값.

nodes-the-text = 텍스트 값.

nodes-the-colour-as-rrggbb = #RRGGBB 형식의 색상.

nodes-across = 가로 좌표.

nodes-down = 세로 좌표.

nodes-the-values-at-least-one = 값 목록(최소 1개).

nodes-the-place = 선택할 위치.

nodes-the-operation = 연산 종류.

nodes-the-first-operand = 첫 번째 피연산자.

nodes-the-second-operand = 두 번째 피연산자.

nodes-the-third-operand = 세 번째 피연산자.

nodes-the-fourth-operand = 네 번째 피연산자.

nodes-the-fifth-operand = 다섯 번째 피연산자.

nodes-the-first-point = 첫 번째 점.

nodes-the-second-point = 두 번째 점.

nodes-the-easing-quadratic-for-ease = ease 연산에 사용할 2차 이징 곡선.

nodes-the-relation = 비교 관계.

nodes-the-easing-quadratic = 2차 이징 곡선.

nodes-the-place-from-1 = 1부터 시작하는 위치.

nodes-how-many-places = 전체 개수.

nodes-the-smallest-value = 최솟값.

nodes-the-largest-value = 최댓값.

nodes-0-any-value = 단계 크기(0이면 모든 값 허용).

nodes-one-number-for-the-whole = 전체 실행에 하나, 줄별, 단위별(반복·프레임 간 동일) 또는 조각별 난수.

nodes-added-to-the-start-sylpct = 시작 시간에 더할 값(sylpct에서는 백분율).

nodes-added-to-the-end-sylpct = 종료 시간에 더할 값(sylpct에서는 백분율).

nodes-where-the-first-unit-is = 첫 단위의 기준 위치.

nodes-the-time-between-places = 위치 간 시간 간격.

nodes-the-tag-without-its-backslash = 앞의 역슬래시를 뺀 태그 이름.

nodes-its-number = 태그 숫자 값.

nodes-its-point-as-x-y = [x, y] 형식의 점 좌표.

nodes-its-second-point = 두 번째 점 좌표.

nodes-its-colour-as-rrggbb = #RRGGBB 형식의 색상.

nodes-its-alpha-0-opaque-to = 알파 값(0 불투명 ~ 255 투명).

nodes-its-text = 태그 텍스트 값.

nodes-vector-drawing-commands-for-clip = clip 또는 iclip용 벡터 그리기 명령.

nodes-seven-fade-values-a1-a2 = 7개의 페이드 값: a1, a2, a3 (0~255) 및 t1, t2, t3, t4 (ms).

nodes-the-tag-rows-each-a = 태그 행 목록(각 행은 태그, 값, 선택적 입력 플래그로 구성).

nodes-where-it-starts-as-x = [x, y] 형식의 시작 위치.

nodes-where-it-ends = 종료 위치.

nodes-write-t1-and-t2 = t1과 t2 기록 여부.

nodes-when-it-ends = 종료 시점.

nodes-read-from-and-to-as = from과 to를 단위 위치 기준 오프셋으로 해석하고 회전·크기 조정합니다.

nodes-degrees-counter-clockwise-to-rotate-e203cccf = 오프셋을 회전할 각도(시계 반대 방향, 도 단위).

nodes-move-the-whole-line-with = \move로 줄 전체를 이동할지, 빌드 내부의 각 조각을 그림자 경로로 이동할지 선택합니다.

nodes-points-along-the-path-as = x1, y1, x2, y2… 형식의 경로 위 점들.

nodes-lua-expression-giving-x-y = t(0~1), index, count, u로부터 x, y를 반환하는 Lua 식.

nodes-how-steps-share-the-piece = 조각의 시간을 단계에 나누는 방식(거리 비례 또는 균등 분할).

nodes-the-fade-in-in-ms = 페이드 인 시간(ms).

nodes-the-fade-out-in-ms = 페이드 아웃 시간(ms).

nodes-the-acceleration = 가속도.

nodes-the-stops-as-rrggbb-at = #RRGGBB 형식의 색상 정지점(최소 1개).

nodes-how-far-along = 그라데이션 진행 위치.

nodes-the-drawing-commands = 그리기 명령.

nodes-the-p-scale = \p 크기 배율.

nodes-what-one-built-line-holds = 빌드된 한 줄에 담길 범위(원본 줄의 모든 조각 또는 한 단위의 조각).

nodes-what-each-piece-means-for = 이 빌드 아래의 난수·입자 노드에서 “각 조각별”이 의미하는 단위.

nodes-added-to-the-graph-s-3e1738af = 이 빌드 아래의 노드에 대해 그래프 시드에 더해지는 값.

nodes-its-place-among-the-emits = 한 단위의 출력 노드 중 순서(동률이면 그래프 순서 유지).

nodes-the-inner-nodes-and-wires = 내부 노드와 연결선.

nodes-the-ports-each-a-name = 포트 목록(각 항목은 이름과 포트 유형).

nodes-its-inputs-each-a-name = 입력 목록(각 항목은 이름과 포트 유형).

# A line under the Calculate node's operation in the Node panel, on what the operation "add" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-plus-b = A 더하기 B.

# A line under the Calculate node's operation in the Node panel, on what the operation "subtract" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-minus-b = A 빼기 B.

# A line under the Calculate node's operation in the Node panel, on what the operation "multiply" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-times-b = A 곱하기 B.

# A line under the Calculate node's operation in the Node panel, on what the operation "divide" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-divided-by-b = A 나누기 B.

# A line under the Calculate node's operation in the Node panel, on what the operation "modulo" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-what-is-left-of-a = A를 B로 나눈 나머지.

# A line under the Calculate node's operation in the Node panel, on what the operation "power" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-to-the-power-of = A의 B 거듭제곱.

# A line under the Calculate node's operation in the Node panel, on what the operation "minimum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-smaller-of-a-and = A와 B 중 작은 값.

# A line under the Calculate node's operation in the Node panel, on what the operation "maximum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-larger-of-a-and = A와 B 중 큰 값.

# A line under the Calculate node's operation in the Node panel, on what the operation "floor" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-down-to-a = A를 정수로 내립니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "ceil" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-up-to-a = A를 정수로 올립니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "round" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-to-the-nearest = A를 가장 가까운 정수로 반올림합니다(0.5는 올림).

# A line under the Calculate node's operation in the Node panel, on what the operation "absolute" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-without-its-sign = 부호를 제거한 A의 절댓값.

# A line under the Calculate node's operation in the Node panel, on what the operation "negate" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-with-its-sign-flipped = 부호를 반전한 A.

# A line under the Calculate node's operation in the Node panel, on what the operation "sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-sine-of-a-degrees = A도(°)의 사인 값(소수점 6자리까지 반올림).

# A line under the Calculate node's operation in the Node panel, on what the operation "cosine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-cosine-of-a-degrees = A도(°)의 코사인 값(소수점 6자리까지 반올림).

# A line under the Calculate node's operation in the Node panel, on what the operation "clamp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-value-between-low-and = Value를 Low와 High 사이로 제한합니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "lerp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-point-t-of-the = A에서 B 사이 T 지점의 값(0이면 A, 1이면 B).

# A line under the Calculate node's operation in the Node panel, on what the operation "map_range" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-moves-value-from-one-range = Value를 한 범위에서 다른 범위의 같은 상대 위치로 매핑합니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "snap" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-value-to-the-nearest = Value를 가장 가까운 Step의 배수로 맞춥니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "sign" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-1-when-a-is-above = A가 양수면 1, 음수면 −1, 0이면 0을 반환합니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "fraction" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-part-of-a-after = A의 소수점 이하 부분.

# A line under the Calculate node's operation in the Node panel, on what the operation "square_root" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-square-root-of-a = A의 제곱근입니다. 0 미만이면 0을 반환하고 문제를 보고합니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "log" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-natural-log-of-a = A의 자연로그(소수점 6자리까지 반올림). 0 이하이면 0을 반환하고 문제를 보고합니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "exp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-raises-e-to-the-power = e의 A 거듭제곱(소수점 6자리까지 반올림).

# A line under the Calculate node's operation in the Node panel, on what the operation "tangent" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-tangent-of-a-degrees = A도(°)의 탄젠트 값(소수점 6자리까지 반올림).

# A line under the Calculate node's operation in the Node panel, on what the operation "atan2" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-angle-of-the-point = 오른쪽 기준 시계 반대 방향 (X, Y)의 각도(도 단위, 소수점 6자리까지 반올림).

# A line under the Calculate node's operation in the Node panel, on what the operation "distance" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-how-far-it-is-from = From에서 To까지의 거리.

# A line under the Calculate node's operation in the Node panel, on what the operation "angle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-direction-from-from-to = \frz 회전 기준 From에서 To 방향의 각도(오른쪽 위가 45도).

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-smoothly-from-low-to = Phase가 0에서 1로 변할 때 Low에서 High로 부드럽게 오르내리며 반복합니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_triangle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-e663593c = Phase가 0에서 1로 변할 때 Low에서 High로 직선으로 오르내리며 반복합니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_square" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-low-for-the-first-half = Phase 0~1의 전반부는 Low, 후반부는 High를 유지하며 반복합니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_saw" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-71f1ecad = Phase가 0에서 1로 변할 때 Low에서 High로 직선으로 오른 뒤 Low로 돌아옵니다.

# A line under the Calculate node's operation in the Node panel, on what the operation "ease" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-t-between-0-and = T를 0과 1 사이로 제한한 뒤 곡선으로 이징을 적용합니다.

# A Random node's scope choice in the Node panel: one value for the whole graph run
# ----------
# A Particles node's scope choice in the Node panel: one layout for the whole graph run
# ----------
# A Build node's scope choice in the Node panel: one value for the whole graph run
nodes-the-graph-s-seed = 그래프 시드

# A Random node's scope choice in the Node panel: one value per subtitle line
# ----------
# A Particles node's scope choice in the Node panel: one layout per subtitle line
# ----------
# A Build node's scope choice in the Node panel: one value per built line
nodes-each-line = 각 줄별

# A Random node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
# ----------
# A Particles node's scope choice in the Node panel: one layout per unit (syllable, character or furigana)
# ----------
# A Build node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
nodes-each-unit = 각 단위별

# A Random node's scope choice in the Node panel: one value per generated piece
# ----------
# A Particles node's scope choice in the Node panel: one layout per generated piece
# ----------
# A Build node's scope choice in the Node panel: one value per generated piece
nodes-each-piece = 각 조각별

# An Audio peaks anchor choice in the Node panel: read across the whole span
nodes-span = 전체 구간

# An Audio peaks anchor choice in the Node panel: read around the span's start
nodes-start = 시작

# An Audio peaks anchor choice in the Node panel: read around the span's midpoint
nodes-middle = 가운데

# An Audio peaks anchor choice in the Node panel: read around the span's end
nodes-end = 끝

nodes-the-code = Lua 코드.

nodes-its-outputs = 출력 목록.

nodes-units = 단위

nodes-values = 값

nodes-math = 수학

nodes-time = 시간

nodes-tags = 태그

nodes-colours = 색상

nodes-audio = 소리

nodes-drawings = 도형

nodes-output = 출력

nodes-groups = 그룹

nodes-text-to-drawing = 텍스트를 도형으로

nodes-the-text-unwired-the-unit = 텍스트(미연결 시 단위의 텍스트)를 줄의 스타일 글꼴로 왼쪽 위 기준 \p1 도형으로 변환합니다(Yutils의 text_to_shape와 동일). width와 height는 텍스트 크기입니다.

nodes-combine-drawings = 도형 결합

nodes-a-and-b-combined-each = 도형 a와 b를 결합합니다(합집합, a에서 b 빼기, 교집합, 배타적 합집합). 각 입력의 \p 배율을 유지하고 \p1로 출력합니다.

nodes-how-to-combine-them = 결합 방식.

nodes-group-arithmetic = 사칙 연산
nodes-group-rounding = 반올림
nodes-group-comparison = 비교
nodes-group-waves-trig = 파형 및 삼각 함수
nodes-group-curves-mapping = 곡선 및 매핑
nodes-group-points = 점
nodes-group-retime-line = 줄
nodes-group-retime-syl = 음절
nodes-group-retime-absolute = 절대 시간
nodes-group-tag-position = 위치 및 레이아웃
nodes-group-tag-colour = 색상 및 알파
nodes-group-tag-border = 테두리 및 그림자
nodes-group-tag-font = 글꼴 및 크기
nodes-group-tag-transform = 변환 및 클립
nodes-group-tag-karaoke = 노래방

nodes-choice-precision-auto = 자동(태그별)
nodes-choice-precision-0 = 정수 (0)
nodes-choice-precision-1 = 소수 1자리
nodes-choice-precision-2 = 소수 2자리
nodes-choice-precision-3 = 소수 3자리
nodes-choice-precision-4 = 소수 4자리
nodes-choice-precision-5 = 소수 5자리
nodes-choice-precision-6 = 소수 6자리

nodes-choice-unit-syl = 음절
nodes-choice-unit-line = 줄
nodes-choice-unit-char = 글자
nodes-choice-unit-furi = 후리가나
nodes-choice-direction-across = 가로(왼쪽에서 오른쪽)
nodes-choice-direction-down = 세로(위에서 아래)
nodes-choice-shape-grid = 격자
nodes-choice-shape-circle = 원형
nodes-choice-shape-path = 경로
nodes-choice-area-rectangle = 사각형
nodes-choice-area-ellipse = 타원
nodes-choice-noise-gradient = 그라데이션 노이즈
nodes-choice-noise-value = 값 노이즈
nodes-choice-space-screen = 화면
nodes-choice-space-unit = 단위
nodes-choice-pattern-stripes = 줄무늬
nodes-choice-pattern-checkers = 체커보드
nodes-choice-pattern-rings = 동심원
nodes-choice-pattern-linear = 선형 그라데이션
nodes-choice-pattern-radial = 방사형 그라데이션
nodes-choice-region-line = 줄 상자
nodes-choice-region-unit = 단위 상자
nodes-choice-region-frame = 전체 프레임
nodes-choice-trace-smooth = 부드럽게
nodes-choice-trace-blocky = 블록형
nodes-choice-layers-stacked = 누적
nodes-choice-layers-banded = 대역별
nodes-choice-cells-distance = 가장 가까운 점까지의 거리
nodes-choice-cells-edge = 셀 간 경계선
nodes-choice-cells-cell = 셀당 단일 값
nodes-choice-mix-mix = 혼합
nodes-choice-mix-add = 더하기
nodes-choice-mix-multiply = 곱하기
nodes-choice-mix-minimum = 최솟값
nodes-choice-mix-maximum = 최댓값
nodes-choice-image-luma = 휘도
nodes-choice-image-alpha = 알파
nodes-choice-image-red = 빨강
nodes-choice-image-green = 초록
nodes-choice-image-blue = 파랑
nodes-choice-image-once = 한 번
nodes-choice-image-tile = 바둑판식 배열
nodes-choice-type-number = 숫자
nodes-choice-type-text = 텍스트
nodes-choice-type-colour = 색상
nodes-choice-type-alpha = 알파
nodes-choice-type-time = 시간
nodes-choice-ease-linear = 선형
nodes-choice-ease-in = 가속(Ease in)
nodes-choice-ease-out = 감속(Ease out)
nodes-choice-ease-in-out = 가감속(Ease in-out)
nodes-choice-cmp-less = 미만 (<)
nodes-choice-cmp-less-or-equal = 이하 (≤)
nodes-choice-cmp-equal = 같음 (=)
nodes-choice-cmp-not-equal = 같지 않음 (≠)
nodes-choice-cmp-greater-or-equal = 이상 (≥)
nodes-choice-cmp-greater = 초과 (>)
nodes-choice-calc-add = 더하기 (+)
nodes-choice-calc-subtract = 빼기 (−)
nodes-choice-calc-multiply = 곱하기 (×)
nodes-choice-calc-divide = 나누기 (÷)
nodes-choice-calc-modulo = 나머지
nodes-choice-calc-power = 거듭제곱
nodes-choice-calc-square-root = 제곱근
nodes-choice-calc-log = 자연로그
nodes-choice-calc-exp = 지수
nodes-choice-calc-absolute = 절댓값
nodes-choice-calc-negate = 부호 반전
nodes-choice-calc-sign = 부호
nodes-choice-calc-floor = 내림
nodes-choice-calc-ceil = 올림
nodes-choice-calc-round = 반올림
nodes-choice-calc-fraction = 소수부
nodes-choice-calc-snap = 단계에 맞추기
nodes-choice-calc-minimum = 최솟값
nodes-choice-calc-maximum = 최댓값
nodes-choice-calc-clamp = 범위 제한
nodes-choice-calc-sine = 사인
nodes-choice-calc-cosine = 코사인
nodes-choice-calc-tangent = 탄젠트
nodes-choice-calc-atan2 = 각도 (atan2)
nodes-choice-calc-wave-sine = 사인파
nodes-choice-calc-wave-triangle = 삼각파
nodes-choice-calc-wave-square = 사각파
nodes-choice-calc-wave-saw = 톱니파
nodes-choice-calc-lerp = 선형 보간
nodes-choice-calc-map-range = 범위 매핑
nodes-choice-calc-ease = 이징
nodes-choice-calc-distance = 두 점 사이의 거리
nodes-choice-calc-angle = 두 점 사이의 각도
nodes-choice-retime-line = 줄 전체
nodes-choice-retime-preline = 줄 시작 전
nodes-choice-retime-postline = 줄 종료 후
nodes-choice-retime-syl = 음절
nodes-choice-retime-presyl = 음절 시작 전
nodes-choice-retime-postsyl = 음절 종료 후
nodes-choice-retime-start2syl = 줄 시작부터 음절까지
nodes-choice-retime-syl2end = 음절부터 줄 끝까지
nodes-choice-retime-sylpct = 음절 백분율
nodes-choice-retime-set = 시작·종료 직접 설정
nodes-choice-stagger-centre = 가운데
nodes-choice-move-line = 줄 (\move)
nodes-choice-move-pieces = 조각(그림자 경로)
nodes-choice-timing-by-length = 거리 비례
nodes-choice-timing-even = 균등 단계
nodes-choice-combine-unite = 합집합
nodes-choice-combine-subtract = 빼기
nodes-choice-combine-intersect = 교집합
nodes-choice-combine-exclude = 배타적 합집합
nodes-choice-unit-text-stripped = 일반 텍스트
nodes-choice-unit-text-raw = 태그 포함 원본 텍스트
nodes-choice-unit-text-none = 텍스트 없음
nodes-choice-tag-an = 정렬 (\an)
nodes-choice-tag-a = 이전 방식 정렬 (\a)
nodes-choice-tag-pos = 위치 (\pos)
nodes-choice-tag-org = 원점 (\org)
nodes-choice-tag-q = 줄 바꿈 스타일 (\q)
nodes-choice-tag-pbo = 도형 기준선 오프셋 (\pbo)
nodes-choice-tag-c = 기본 색상 (\c)
nodes-choice-tag-1c = 기본 색상 (\1c)
nodes-choice-tag-2c = 보조 색상 (\2c)
nodes-choice-tag-3c = 외곽선 색상 (\3c)
nodes-choice-tag-4c = 그림자 색상 (\4c)
nodes-choice-tag-alpha = 전체 알파 (\alpha)
nodes-choice-tag-1a = 기본 알파 (\1a)
nodes-choice-tag-2a = 보조 알파 (\2a)
nodes-choice-tag-3a = 외곽선 알파 (\3a)
nodes-choice-tag-4a = 그림자 알파 (\4a)
nodes-choice-tag-fade = 고급 페이드 (\fade)
nodes-choice-tag-bord = 테두리 (\bord)
nodes-choice-tag-xbord = 가로 테두리 (\xbord)
nodes-choice-tag-ybord = 세로 테두리 (\ybord)
nodes-choice-tag-shad = 그림자 깊이 (\shad)
nodes-choice-tag-xshad = 가로 그림자 (\xshad)
nodes-choice-tag-yshad = 세로 그림자 (\yshad)
nodes-choice-tag-be = 가장자리 흐림 (\be)
nodes-choice-tag-blur = 가우시안 흐림 (\blur)
nodes-choice-tag-fn = 글꼴 이름 (\fn)
nodes-choice-tag-fs = 글꼴 크기 (\fs)
nodes-choice-tag-fscx = 가로 크기 (\fscx)
nodes-choice-tag-fscy = 세로 크기 (\fscy)
nodes-choice-tag-fsp = 글자 간격 (\fsp)
nodes-choice-tag-b = 굵게 (\b)
nodes-choice-tag-i = 기울임 (\i)
nodes-choice-tag-u = 밑줄 (\u)
nodes-choice-tag-s = 취소선 (\s)
nodes-choice-tag-fe = 글꼴 인코딩 (\fe)
nodes-choice-tag-r = 스타일 재설정 (\r)
nodes-choice-tag-fr = 회전 (\fr)
nodes-choice-tag-frx = X 회전 (\frx)
nodes-choice-tag-fry = Y 회전 (\fry)
nodes-choice-tag-frz = Z 회전 (\frz)
nodes-choice-tag-fax = X 기울이기 (\fax)
nodes-choice-tag-fay = Y 기울이기 (\fay)
nodes-choice-tag-clip = 클립 (\clip)
nodes-choice-tag-iclip = 반전 클립 (\iclip)
nodes-choice-tag-p = 도형 배율 (\p)
nodes-choice-tag-raw = 원시 태그
nodes-choice-tag-k = 노래방 (\k)
nodes-choice-tag-kf = 노래방 채우기 (\kf)
nodes-choice-tag-ko = 노래방 외곽선 (\ko)
nodes-choice-tag-K = 노래방 채우기 (\K)
nodes-choice-tag-kt = 노래방 시간 (\kt)
nodes-choice-search-placeholder = 항목 검색…
nodes-choice-no-matches = 일치하는 항목 없음
nodes-field-a = A
nodes-field-accel = 가속도
nodes-field-alpha = 알파
nodes-field-amount = 양
nodes-field-anchor = 기준점
nodes-field-angle = 각도
nodes-field-area = 영역
nodes-field-b = B
nodes-field-c = C
nodes-field-cell = 셀
nodes-field-code = 코드
nodes-field-colour = 색상
nodes-field-colours = 색상 목록
nodes-field-columns = 열 수
nodes-field-count = 개수
nodes-field-d = D
nodes-field-detail = 세밀도
nodes-field-direction = 방향
nodes-field-drawing = 도형
nodes-field-e = E
nodes-field-ease = 이징
nodes-field-end = 끝
nodes-field-end-offset = 종료 오프셋
nodes-field-fade = 페이드
nodes-field-fade-in = 페이드 인
nodes-field-fade-out = 페이드 아웃
nodes-field-from = 시작
nodes-field-fx = 효과
nodes-field-height = 높이
nodes-field-high = 상한
nodes-field-index = 인덱스
nodes-field-invert = 반전
nodes-field-jitter = 떨림
nodes-field-keep-tags = 태그 유지
nodes-field-kind = 종류
nodes-field-layer = 레이어
nodes-field-layers = 레이어 방식
nodes-field-levels = 단계 수
nodes-field-low = 하한
nodes-field-max = 최댓값
nodes-field-min = 최솟값
nodes-field-mode = 모드
nodes-field-octaves = 옥타브
nodes-field-offset = 오프셋
nodes-field-op = 연산
nodes-field-order = 순서
nodes-field-channel = 채널
nodes-field-file = 파일
nodes-field-repeat = 반복
nodes-field-output = 출력
nodes-field-p = 도형 배율
nodes-field-padding = 여백
nodes-field-path = 경로
nodes-field-path-expression = 경로 식
nodes-field-per = 기준
nodes-field-period = 주기
nodes-field-point = 점
nodes-field-point2 = 두 번째 점
nodes-field-precision = 정밀도
nodes-field-progress = 진행률
nodes-field-q = 줄 바꿈 스타일
nodes-field-radius = 반지름
nodes-field-ratio = 비율
nodes-field-region = 영역
nodes-field-relative = 상대 좌표
nodes-field-rotation = 회전
nodes-field-roughness = 거칠기
nodes-field-rows = 행 수
nodes-field-scale = 크기
nodes-field-scope = 범위
nodes-field-seed = 시드
nodes-field-shape = 모양
nodes-field-size = 크기
nodes-field-skip-blank = 빈 단위 건너뛰기
nodes-field-smoothing = 부드럽게
nodes-field-space = 좌표 공간
nodes-field-spacing = 간격
nodes-field-start = 시작
nodes-field-start-angle = 시작 각도
nodes-field-start-offset = 시작 오프셋
nodes-field-step = 단계
nodes-field-strips = 띠 수
nodes-field-t1 = 시작 시간
nodes-field-t2 = 종료 시간
nodes-field-tag = 태그
nodes-field-tags = 태그 목록
nodes-field-text = 텍스트
nodes-field-threshold = 임곗값
nodes-field-time = 시간
nodes-field-timed = 시간 지정
nodes-field-timing = 타이밍
nodes-field-to = 끝
nodes-field-tolerance = 허용 오차
nodes-field-type = 유형
nodes-field-unit = 단위
nodes-field-unit-text = 단위 텍스트
nodes-field-value = 값
nodes-field-values = 값 목록
nodes-field-when = 시점
nodes-field-width = 너비
nodes-field-x = X
nodes-field-y = Y

nodes-decimal-places-for-generated-tag = 생성된 태그 숫자의 소수 자릿수(자동은 태그별 기본값 사용).

nodes-texture-levels = 텍스처 단계
nodes-each-unit-once-per-level = 텍스처의 각 단계마다 영역을 도형으로 추적해 단위를 한 번씩 생성합니다. k단계는 텍스처가 임곗값 이상인 영역(누적) 또는 다음 단계 미만인 영역(대역별)을 덮습니다. 면적이 없는 단계는 단위를 생성하지 않습니다. 도형은 \an7\pos(0,0)용 스크립트 픽셀 기준입니다.
nodes-how-many-levels = 단계 개수.
nodes-the-levels-colours-as-a = 단계별 색상을 나타내는 #RRGGBB 그라데이션(최소 1개).
nodes-what-area-is-traced-the = 추적할 영역: 단위 소속 줄의 상자, 단위 자체 상자(둘 다 여백 확장) 또는 전체 스크립트 해상도.
nodes-added-to-a-line-or = 줄 또는 단위 상자 사방에 추가할 여백(픽셀).
nodes-the-sampling-grid-s-step = 샘플링 격자 간격(픽셀).
nodes-how-far-a-simplified-outline = 단순화된 윤곽선이 벗어날 수 있는 최대 거리(픽셀).
nodes-traced-outlines-or-one-rectangle = 추적된 윤곽선 또는 같은 단계 셀 구간당 사각형 하나.
nodes-each-level-on-top-of = 각 단계를 아래 단계 위에 누적할지, 픽셀당 한 단계에만 속하게 할지 선택합니다.
nodes-the-drawings-p-scale = 도형의 \p 배율.
nodes-trace = 윤곽 추적
nodes-where-a-texture-is-at = 텍스처가 임곗값 이상인 영역을 텍스처 단계와 같은 방식으로 하나의 도형으로 추적합니다(도형 결합, 배열 경로, \clip 태그용). 도형은 스크립트 픽셀 기준입니다.
nodes-the-value-from-which-the = 텍스처 내부로 판정할 기준 값.
nodes-noise = 노이즈
nodes-seeded-noise-from-0-to = 0~1 범위의 시드 기반 노이즈입니다. 개선된 그라데이션 노이즈 또는 값 노이즈를 옥타브별로 합산합니다. time에 시간을 연결하면 세 번째 축을 따라 변화합니다. 그래프 시드, 노드, 범위가 같으면 실행 환경에 관계없이 동일한 텍스처를 생성합니다.
nodes-where-the-noise-is-along = 세 번째 축을 따라 이동한 노이즈 위치(ms).
nodes-moves-the-pattern-by-this = 샘플링 전 패턴을 이동할 거리(픽셀).
nodes-improved-gradient-noise-or-value = 개선된 그라데이션 노이즈 또는 값 노이즈.
nodes-pixels-per-feature = 특징당 픽셀 수.
nodes-octaves-summed-1-plain-noise = 합산할 옥타브 수(1이면 단순 노이즈).
nodes-each-octave-s-strength-against = 이전 옥타브 대비 각 옥타브의 세기.
nodes-each-octave-s-frequency-against = 이전 옥타브 대비 각 옥타브의 주파수.
nodes-the-ms-one-unit-of = 노이즈 변화 1단위에 걸리는 시간(ms).
nodes-one-pattern-for-the-whole = 전체 실행에 하나, 줄별, 단위별 또는 조각별 패턴.
nodes-sample-at-script-pixels-so = 스크립트 공간에서 샘플링(패턴 고정) 또는 단위 공간에서 샘플링(단위와 함께 이동).
nodes-pattern = 패턴
nodes-an-exact-pattern-from-0 = 0~1 범위의 정밀 패턴입니다. 줄무늬, 체커보드, 동심원 또는 `from`(0)에서 `to`(1)로의 선형·방사형 그라데이션을 생성합니다.
nodes-the-pattern = 패턴 종류.
nodes-pixels-per-repeat = 반복당 픽셀 수.
nodes-degrees-counter-clockwise = 시계 반대 방향 각도(도 단위).
nodes-the-share-of-each-repeat = 줄무늬, 체커보드, 동심원에서 각 반복 중 1이 차지하는 비율.
nodes-where-a-linear-or-radial-fc616378 = 선형·방사형 그라데이션이 0인 위치 및 동심원의 중심.
nodes-where-a-linear-or-radial-9360ed86 = 선형·방사형 그라데이션이 1인 위치.
nodes-sample = 샘플
nodes-a-texture-s-value-at = 특정 지점에서의 텍스처 값(0~1).
nodes-where-to-read-the-texture = 텍스처를 읽을 위치(스크립트 픽셀).
nodes-cells = 셀 노이즈
nodes-seeded-cell-noise-from-0 = 0~1 범위의 시드 기반 셀 노이즈입니다. 셀마다 떨림을 준 점 하나로 가장 가까운 점까지의 거리, 셀 간 경계선(두 번째로 가까운 거리 빼기 가장 가까운 거리), 또는 셀당 균일한 값을 반환합니다.
nodes-pixels-per-cell = 셀당 픽셀 수.
nodes-how-far-each-point-may = 각 셀 중심에서의 최대 편차(0이면 규칙적 격자).
nodes-the-distance-to-the-nearest = 가장 가까운 점까지의 거리, 셀 간 경계선 또는 셀당 단일 값.
nodes-mix = 혼합
nodes-two-textures-combined-point-by = 두 텍스처를 지점별로 결합해 0~1로 제한합니다(비율 혼합, 더하기, 곱하기, 최솟값 또는 최댓값).
nodes-how-much-of-b-0 = b의 비율(0이면 a, 1이면 b).
nodes-adjust = 조정
nodes-a-texture-s-values-with = 텍스처 값을 low~high 범위에서 0~1로 다시 매핑해 제한하며, 선택적으로 반전합니다.
nodes-the-value-that-becomes-0 = 0으로 매핑할 값.
nodes-the-value-that-becomes-1 = 1로 매핑할 값.
nodes-turn-0-into-1-and = 0을 1로, 1을 0으로 반전합니다.
nodes-image = 이미지
nodes-an-image-file-beside-the = 문서 옆의 이미지 파일을 샘플링(0~1)하여 벡터 도형으로 추적합니다. 템플릿 줄로 내보낼 수 없습니다.
nodes-relative-path-to-an-image = 문서 옆 이미지 파일의 상대 경로.
nodes-image-size-as-a-percentage = 원본 픽셀 대비 이미지 크기(%).
nodes-which-channel-of-the-image = 샘플링할 이미지 채널.
nodes-place-the-image-once-or = 이미지를 한 번만 배치하거나 양방향으로 바둑판식 배열합니다.
nodes-textures = 텍스처
