status-bar-status-bar = 상태 표시줄

status-bar-1-line-selected = 1줄 선택됨

status-bar-lines-selected = { $arg1 }줄 선택됨

status-bar-hidden = ({ $arg1 }줄 숨김)

status-bar-time-elapsed = 경과 시간: { $arg1 }

status-bar-video-zoom = 영상 확대/축소

status-bar-video-duration = 영상 길이

status-bar-frames-per-second = 초당 프레임 수

status-bar-frames-per-second-average-of = 초당 프레임 수 ({ $arg1 }의 평균)

status-bar-subtitles-resolution = 자막 해상도

status-bar-video-file-name = 영상 파일 이름

# The status bar's busy icon: how many background plugins are working
status-bar-plugin-s-working =
    { $count ->
        [0] 실행 중인 플러그인 없음
       *[other] 플러그인 { $count }개 실행 중
    }

# The status bar's video zoom; %1 is the percentage
status-bar-zoom = 확대/축소 { $arg1 }

# A percentage in the status bar; %1 is a number
status-bar-text = { $arg1 }%

# The status bar's video size; %1 is the width × height
status-bar-video = 영상 { $arg1 }

# The status bar's video size tooltip; %1 is the aspect ratio (4 : 3), %2 the shown size as a percentage
status-bar-video-resolution-aspect-ratio-shown = 영상 해상도, 가로 세로 비율 { $arg1 }, { $arg2 }% 크기로 표시

# The status bar's subtitles size (PlayResX × PlayResY); %1 is the width × height
status-bar-subtitles = 자막 { $arg1 }

# The status bar's frame rate; %1 is a number
status-bar-fps = { $arg1 } fps

# The status bar's video length; %1 is a time
status-bar-length = 길이 { $arg1 }

status-bar-plugins-working = 플러그인 실행 중

status-bar-stop = 중지

# The status bar's AI review count; clicking it shows the Review panel
status-bar-ai-changes-to-review =
    { $count ->
        [0] 검토할 AI 변경 사항 없음
       *[other] 검토할 AI 변경 사항 { $count }건
    }
