status-bar-status-bar = நிலைப் பட்டி

status-bar-1-line-selected = 1 வரி தேர்ந்தெடுக்கப்பட்டது

status-bar-lines-selected = { $arg1 } வரிகள் தேர்ந்தெடுக்கப்பட்டன

status-bar-hidden = ({ $arg1 } மறைக்கப்பட்டன)

status-bar-time-elapsed = கடந்த நேரம்: { $arg1 }

status-bar-video-zoom = வீடியோ பெரிதாக்கம்

status-bar-video-duration = வீடியோ கால அளவு

status-bar-frames-per-second = நொடிக்குச் சட்டகங்கள்

status-bar-frames-per-second-average-of = நொடிக்குச் சட்டகங்கள் ({ $arg1 }-இலிருந்து சராசரி)

status-bar-subtitles-resolution = வசன வரிகள் தெளிவுத்திறன்

status-bar-video-file-name = வீடியோ கோப்புப் பெயர்

# The status bar's busy icon: how many background plugins are working
status-bar-plugin-s-working =
    { $count ->
        [one] { $count } செருகுநிரல் இயங்குகிறது
       *[other] { $count } செருகுநிரல்கள் இயங்குகின்றன
    }

# The status bar's video zoom; %1 is the percentage
status-bar-zoom = பெரிதாக்கம் { $arg1 }

# A percentage in the status bar; %1 is a number
status-bar-text = { $arg1 } %

# The status bar's video size; %1 is the width × height
status-bar-video = வீடியோ { $arg1 }

# The status bar's video size tooltip; %1 is the aspect ratio (4 : 3), %2 the shown size as a percentage
status-bar-video-resolution-aspect-ratio-shown = வீடியோ தெளிவுத்திறன், தோற்ற விகிதம் { $arg1 }, { $arg2 } % அளவில் காட்டப்படுகிறது

# The status bar's subtitles size (PlayResX × PlayResY); %1 is the width × height
status-bar-subtitles = வசன வரிகள் { $arg1 }

# The status bar's frame rate; %1 is a number
status-bar-fps = { $arg1 } fps

# The status bar's video length; %1 is a time
status-bar-length = நீளம் { $arg1 }

status-bar-plugins-working = இயங்கும் செருகுநிரல்கள்

status-bar-stop = நிறுத்து

# The status bar's AI review count; clicking it shows the Review panel
status-bar-ai-changes-to-review =
    { $count ->
        [one] மதிப்பாய்வுக்கான { $count } AI மாற்றம்
       *[other] மதிப்பாய்வுக்கான { $count } AI மாற்றங்கள்
    }
