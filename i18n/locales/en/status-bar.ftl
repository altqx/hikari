status-bar-status-bar = Status bar

status-bar-1-line-selected = 1 line selected

status-bar-lines-selected = { $arg1 } lines selected

status-bar-hidden = ({ $arg1 } hidden)

status-bar-time-elapsed = Time elapsed: { $arg1 }

status-bar-video-zoom = Video zoom

status-bar-video-duration = Video duration

status-bar-frames-per-second = Frames per second

status-bar-frames-per-second-average-of = Frames per second, average of the timecodes file { $arg1 }

status-bar-subtitles-resolution = Subtitles resolution

status-bar-video-file-name = Video file name

# The status bar's busy icon: how many background plugins are working
status-bar-plugin-s-working =
    { $count ->
        [one] { $count } plugin working
       *[other] { $count } plugins working
    }

# The status bar's video zoom; %1 is the percentage
status-bar-zoom = Zoom { $arg1 }

# A percentage in the status bar; %1 is a number
status-bar-text = { $arg1 } %

# The status bar's video size; %1 is the width × height
status-bar-video = Video { $arg1 }

# The status bar's video size tooltip; %1 is the aspect ratio (4 : 3), %2 the shown size as a percentage
status-bar-video-resolution-aspect-ratio-shown = Video resolution, aspect ratio { $arg1 }, shown at { $arg2 } %

# The status bar's subtitles size (PlayResX × PlayResY); %1 is the width × height
status-bar-subtitles = Subtitles { $arg1 }

# The status bar's frame rate; %1 is a number
status-bar-fps = { $arg1 } fps

# The status bar's video length; %1 is a time
status-bar-length = Length { $arg1 }

status-bar-plugins-working = Plugins working

status-bar-stop = Stop

# The status bar's AI review count; clicking it shows the Review panel
status-bar-ai-changes-to-review = { $count ->
    [one] { $count } AI change to review
   *[other] { $count } AI changes to review
}
