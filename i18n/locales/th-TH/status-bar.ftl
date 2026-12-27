status-bar-status-bar = แถบสถานะ

status-bar-1-line-selected = เลือก 1 บรรทัด

status-bar-lines-selected = เลือก { $arg1 } บรรทัด

status-bar-hidden = (ซ่อน { $arg1 })

status-bar-time-elapsed = ใช้เวลาไปแล้ว: { $arg1 }

status-bar-video-zoom = ซูมวิดีโอ

status-bar-video-duration = ระยะเวลาวิดีโอ

status-bar-frames-per-second = เฟรมต่อวินาที

status-bar-frames-per-second-average-of = เฟรมต่อวินาที (ค่าเฉลี่ยจาก { $arg1 })

status-bar-subtitles-resolution = ความละเอียดคำบรรยาย

status-bar-video-file-name = ชื่อไฟล์วิดีโอ

# The status bar's busy icon: how many background plugins are working
status-bar-plugin-s-working =
    { $count ->
        [0] ไม่มีปลั๊กอินกำลังทำงาน
        [1] ปลั๊กอินกำลังทำงาน 1 ตัว
       *[other] ปลั๊กอินกำลังทำงาน { $count } ตัว
    }

# The status bar's video zoom; %1 is the percentage
status-bar-zoom = ซูม { $arg1 }

# A percentage in the status bar; %1 is a number
status-bar-text = { $arg1 } %

# The status bar's video size; %1 is the width × height
status-bar-video = วิดีโอ { $arg1 }

# The status bar's video size tooltip; %1 is the aspect ratio (4 : 3), %2 the shown size as a percentage
status-bar-video-resolution-aspect-ratio-shown = ความละเอียดวิดีโอ อัตราส่วนภาพ { $arg1 } แสดงที่ { $arg2 } %

# The status bar's subtitles size (PlayResX × PlayResY); %1 is the width × height
status-bar-subtitles = คำบรรยาย { $arg1 }

# The status bar's frame rate; %1 is a number
status-bar-fps = { $arg1 } fps

# The status bar's video length; %1 is a time
status-bar-length = ความยาว { $arg1 }

status-bar-plugins-working = ปลั๊กอินที่กำลังทำงาน

status-bar-stop = หยุด

# The status bar's AI review count; clicking it shows the Review panel
status-bar-ai-changes-to-review =
    { $count ->
        [0] ไม่มีการเปลี่ยนแปลงจาก AI ที่รอตรวจทาน
        [1] มีการเปลี่ยนแปลงจาก AI 1 รายการรอตรวจทาน
       *[other] มีการเปลี่ยนแปลงจาก AI { $count } รายการรอตรวจทาน
    }
