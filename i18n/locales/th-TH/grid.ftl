grid-grid = ตาราง

grid-editing = กำลังแก้ไข: { $arg1 }

grid-no-document-open = ไม่มีเอกสารที่เปิดอยู่

grid-bake-animations = ตรึงแอนิเมชัน

grid-show-subtitles-preview = แสดงตัวอย่างคำบรรยาย

grid-filtering = การกรอง

grid-filter-after-loading-subtitles = กรองหลังจากโหลดคำบรรยาย

grid-reverse-filtering = กรองย้อนกลับ

grid-do-not-reset-previous-filtering = อย่ารีเซ็ตตัวกรองก่อนหน้า

grid-hide-lines-with-styles = ซ่อนบรรทัดตามสไตล์

grid-start-time = เวลาเริ่มต้น

grid-style = สไตล์

grid-filter-hides-selected-lines = ตัวกรองซ่อนบรรทัดที่เลือก

grid-hide-comments = ซ่อนความคิดเห็น

grid-show-unconfirmed = แสดงบรรทัดที่ยังไม่ยืนยัน

grid-show-untranslated = แสดงบรรทัดที่ยังไม่ได้แปล

grid-filter = ตัวกรอง

grid-turn-off-filtering = ปิดการกรอง

grid-ignore-filtering-in-some-actions = ไม่ใช้ตัวกรองกับการดำเนินการบางอย่าง

grid-hide-empty-columns = ซ่อนคอลัมน์ที่ว่าง

grid-reset-column-widths = รีเซ็ตความกว้างคอลัมน์

grid-copy-columns = คัดลอกคอลัมน์

grid-paste-columns = วางคอลัมน์

grid-select-a-line-first = เลือกอย่างน้อยหนึ่งบรรทัดก่อน

grid-the-clipboard-has-no-text = ไม่มีข้อความให้วางในคลิปบอร์ด

grid-delete-text = ลบข้อความ

grid-before = ก่อน

grid-after = หลัง

grid-before-at-video-time = ก่อน ด้วยเวลาวิดีโอ

grid-after-at-video-time = หลัง ด้วยเวลาวิดีโอ

grid-before-at-video-frame-time = ก่อน ด้วยเวลาเฟรมวิดีโอ

grid-after-at-video-frame-time = หลัง ด้วยเวลาเฟรมวิดีโอ

grid-duplicate-line-s =
    { $count ->
        [1] ทำซ้ำบรรทัด
       *[other] ทำซ้ำ { $count } บรรทัด
    }

grid-paste-special = วางแบบพิเศษ

grid-paste-translation-from-a-file = วางข้อความแปลจากไฟล์…

grid-join = ต่อ

grid-keep-first = คงบรรทัดแรก

grid-keep-last = คงบรรทัดสุดท้าย

grid-split = แบ่ง

grid-at-video-time = ที่เวลาวิดีโอ

grid-into-frames = เป็นเฟรม

grid-into-characters = เป็นอักขระ

grid-into-words = เป็นคำ

grid-by-wraps = ตามจุดตัดบรรทัด

grid-typesetting = ไทป์เซ็ต

grid-interpolate-across-lines = ประมาณค่าระหว่างบรรทัด…

grid-select-at-least-three-lines = เลือกอย่างน้อยสามบรรทัด: บรรทัดแรก บรรทัดสุดท้าย และบรรทัดระหว่างทั้งสอง

grid-fills-the-lines-between-the = ประมาณค่าแท็กในบรรทัดระหว่างบรรทัดแรกและบรรทัดสุดท้ายที่เลือก

grid-swap-lines = สลับบรรทัด

grid-make-times-continuous = ทำให้เวลาต่อเนื่อง

grid-with-the-previous-line = กับบรรทัดก่อนหน้า

grid-with-the-next-line = กับบรรทัดถัดไป

grid-convert-aegisub-folds-to-line = แปลงส่วนยุบของ Aegisub เป็นกลุ่มบรรทัด

grid-select-lines-visible-on-video = เลือกบรรทัดที่ปรากฏในวิดีโอ

grid-translation-matching = การจับคู่การแปล

grid-delete-line-s =
    { $count ->
        [1] ลบบรรทัด
       *[other] ลบ { $count } บรรทัด
    }

grid-no-lines-match-the-filter = ไม่มีบรรทัดที่ตรงกับตัวกรอง

# %1 is the translated lines; %n all the lines that aren't comments.
grid-of-line-s-translated =
    { $count ->
        [1] แปลแล้ว { $arg1 } จาก 1 บรรทัด
       *[other] แปลแล้ว { $arg1 } จาก { $count } บรรทัด
    }

grid-line-group-description = คำอธิบายกลุ่มบรรทัด

grid-rename = เปลี่ยนชื่อ

grid-add-description = เพิ่มคำอธิบาย

grid-aegisub-folds = ส่วนยุบของ Aegisub

grid-this-file-has-aegisub-folds =
    { $count ->
        [1] ไฟล์นี้มีส่วนยุบของ Aegisub 1 ส่วน
       *[other] ไฟล์นี้มีส่วนยุบของ Aegisub { $count } ส่วน
    }

grid-convert-to-line-groups = แปลงเป็นกลุ่มบรรทัด

grid-aegisub-folds-became-line-groups =
    { $count ->
        [1] ส่วนยุบของ Aegisub 1 ส่วนกลายเป็นกลุ่มบรรทัดแล้ว
       *[other] ส่วนยุบของ Aegisub { $count } ส่วนกลายเป็นกลุ่มบรรทัดแล้ว
    }

grid-folds-were-skipped-they-overlap =
    { $count ->
        [1] ข้ามส่วนยุบ 1 ส่วน เพราะซ้อนทับกลุ่มบรรทัดหรือไม่มีคู่
       *[other] ข้ามส่วนยุบ { $count } ส่วน เพราะซ้อนทับกลุ่มบรรทัดหรือไม่มีคู่
    }

grid-this-would-leave-lines-outside = การทำเช่นนี้จะทำให้มีบรรทัดอยู่นอกกลุ่มบรรทัดของตน

grid-nothing-was-changed = ไม่มีการเปลี่ยนแปลง

grid-this-would-break-the-line = การทำเช่นนี้จะทำให้กลุ่มบรรทัด “{ $arg1 }” ขาดออกจากกัน

grid-nothing-was-changed-remove-the = ไม่มีการเปลี่ยนแปลง การลบกลุ่มจะลบบรรทัดคำอธิบายของกลุ่มออกด้วย ลบกลุ่มแล้วลองอีกครั้ง หรือยกเลิก

grid-cancel = ยกเลิก

grid-line-group = กลุ่มบรรทัด

grid-columns = คอลัมน์

grid-add-selected-line-s =
    { $count ->
        [1] เพิ่มบรรทัดที่เลือก
       *[other] เพิ่ม { $count } บรรทัดที่เลือก
    }

grid-copy-line-group = คัดลอกกลุ่มบรรทัด

grid-select-the-group-s-lines = เลือกบรรทัดในกลุ่ม

grid-change-description = เปลี่ยนคำอธิบาย…

grid-ungroup = ยกเลิกการจัดกลุ่ม

grid-insert = แทรก

grid-make-line-group = สร้างกลุ่มบรรทัด

grid-cut = ตัด

grid-remove-group = ลบกลุ่ม

grid-subtitle-lines = บรรทัดคำบรรยาย

grid-line = บรรทัด { $arg1 }

# disambiguation: A plugin's mark on a Grid row: the plugin's name, then what the mark means
grid-text-9c9b054a = { $arg1 }: { $arg2 }

grid-layer = ชั้น

grid-end-time = เวลาสิ้นสุด

grid-actor = ผู้พูด

grid-speaker = ผู้พูดบท

grid-left-margin = ระยะขอบซ้าย

grid-right-margin = ระยะขอบขวา

grid-vertical-margin = ระยะขอบแนวตั้ง

grid-effect = เอฟเฟกต์

# A Line's place in the work, a column of .hss files with the five values below
grid-status = สถานะ

grid-status-draft = ฉบับร่าง

grid-status-translated = แปลแล้ว

grid-status-edited = แก้ไขแล้ว

grid-status-checked = ตรวจแล้ว

grid-status-final = ฉบับสมบูรณ์

# The menu with a line's speaker, status, forced and sound description marks, in .hss files
grid-line-details = รายละเอียดบรรทัด

grid-set-style = ตั้งสไตล์

grid-set-style-ask = ตั้งสไตล์…

grid-show-notes = แสดงโน้ต

grid-speaker-ask = ผู้พูดบท…

grid-line-speaker = ผู้ที่พูดบรรทัดที่เลือก

grid-new-speaker = ผู้พูดบทใหม่…

grid-uses-the-actor = ใช้ค่าผู้พูด

# A subtitle that is shown even with subtitles turned off
grid-forced = บังคับแสดง

# A line that describes a sound, for viewers who can't hear it
grid-sound-description = คำอธิบายเสียง

grid-show-only = แสดงเฉพาะ

grid-show-all-lines = แสดงทุกบรรทัด

# $values: the statuses that are shown, such as "Draft, Edited"
grid-shown-statuses = สถานะ: { $values }

# $values: the speakers whose lines are shown
grid-shown-speakers = ผู้พูดบท: { $values }

# $filter: one of the two texts above
grid-stop-showing-only = ปิด “{ $filter }”

# The kanji line of a karaoke block, before its style's name
grid-karaoke-kanji = คันจิ

grid-text-de40cea7 = ข้อความ

grid-text-without-tags = ข้อความที่ไม่มีแท็ก

grid-text-into-original = ข้อความลงในต้นฉบับ

grid-text-into-translation = ข้อความลงในข้อความแปล

grid-start-tag-block = บล็อกแท็กเริ่มต้น

grid-clip-clip-or-iclip = คลิป (\clip หรือ \iclip)

grid-only-these-tags = เฉพาะแท็กเหล่านี้

grid-changed = เปลี่ยนแล้ว

grid-changed-saved = เปลี่ยนแล้ว, บันทึกแล้ว

grid-unconfirmed = ยังไม่ยืนยัน

grid-bookmarked = คั่นหน้าไว้

grid-qc-note-s =
    { $count ->
        [1] โน้ต QC 1 รายการ
       *[other] โน้ต QC { $count } รายการ
    }

grid-note-s =
    { $count ->
        [1] โน้ต 1 รายการ
       *[other] โน้ต { $count } รายการ
    }

# Said for a line that belongs to an included file
grid-read-only = อ่านอย่างเดียว

grid-marked-by = ทำเครื่องหมายโดย { $arg1 }

grid-uncommitted = ยังไม่ยืนยันการแก้ไข

grid-runs-not-placed = ยังไม่ได้วางช่วง

grid-selected-hidden =
    { $count ->
        [1] เลือก 1 รายการ, ซ่อน { $arg1 }
       *[other] เลือก { $count } รายการ, ซ่อน { $arg1 }
    }

grid-selected =
    { $count ->
        [1] เลือก 1 รายการ
       *[other] เลือก { $count } รายการ
    }

grid-original-text = ข้อความต้นฉบับ

grid-l = ชั้น

grid-start = เริ่มต้น

grid-end = สิ้นสุด

grid-left = ซ้าย

grid-right = ขวา

grid-vert = แนวตั้ง

grid-cps = CPS

grid-wraps = การตัดบรรทัด

grid-translation = ข้อความแปล

grid-characters-per-second = อักขระต่อวินาที

grid-line-wraps = การตัดบรรทัด

grid-fold-generated-lines = ยุบบรรทัดที่สร้างขึ้น

# A switch in the Grid's header, on while the lines that templates, graphs and effects make are shown
grid-show-generated-lines = แสดงบรรทัดที่สร้างขึ้น

grid-generated-lines =
    { $count ->
        [1] บรรทัดที่สร้างขึ้น 1 บรรทัด
       *[other] บรรทัดที่สร้างขึ้น { $count } บรรทัด
    }

# In the Text cell of a generated line that has no words
grid-drawing = ภาพวาด

grid-folded = ยุบอยู่

grid-unfolded = ขยายอยู่

grid-paste-the-clipboard-into-these-a30b0dbe = วางลงในคอลัมน์เหล่านี้ของบรรทัดที่เลือก

grid-paste-the-clipboard-into-these-bf955ccc = วางลงในคอลัมน์เหล่านี้ของบรรทัดที่เลือก { $arg1 } บรรทัด

grid-columns-to-copy-from-the-e239d240 = คอลัมน์ที่จะคัดลอกจากบรรทัดที่เลือก

grid-columns-to-copy-from-the-3dde3264 = คอลัมน์ที่จะคัดลอกจากบรรทัดที่เลือก { $arg1 } บรรทัด

grid-tags = แท็ก

grid-paste-puts-each-tag-into = การวางจะใส่แต่ละแท็กลงในบล็อกเริ่มต้นและแทนที่แท็กชนิดเดียวกันที่มีอยู่

grid-select-all = เลือกทั้งหมด

grid-none = ไม่มี

grid-paste = วาง

grid-copy = คัดลอก

grid-at-tag-blocks = ที่บล็อกแท็ก

grid-every-n-frames-or-seconds = ทุก N เฟรมหรือวินาที…

grid-split-every = แบ่งทุก

grid-every = ทุก

grid-piece-length = ความยาวแต่ละส่วน

grid-frames = เฟรม

grid-seconds = วินาที

grid-unit = หน่วย

grid-frames-need-a-video = ต้องเปิดวิดีโอก่อน

grid-no-line-is-longer-than-a-piece = ไม่มีบรรทัดที่เลือกที่ยาวกว่าหนึ่งช่วง

grid-save-audio-of-selected-lines = บันทึกเสียงของบรรทัดที่เลือก…

grid-snap-to-the-scene = แนบกับฉาก

grid-error-s =
    { $count ->
        [1] ข้อผิดพลาด 1 รายการ
       *[other] ข้อผิดพลาด { $count } รายการ
    }

grid-warning-s =
    { $count ->
        [1] คำเตือน 1 รายการ
       *[other] คำเตือน { $count } รายการ
    }

grid-info =
    { $count ->
        [1] ข้อมูล 1 รายการ
       *[other] ข้อมูล { $count } รายการ
    }

grid-hint-s =
    { $count ->
        [1] คำแนะนำ 1 รายการ
       *[other] คำแนะนำ { $count } รายการ
    }

# disambiguation: A Grid row's problems: how many, then of each severity
grid-problem-s-cd0372f4 =
    { $count ->
        [1] ปัญหา 1 รายการ: { $arg1 }
       *[other] ปัญหา { $count } รายการ: { $arg1 }
    }

grid-filter-the-grid = กรองตาราง

grid-move-lines-up = ย้ายบรรทัดขึ้น

grid-move-lines-down = ย้ายบรรทัดลง

grid-delete-text-keep-tags = ลบข้อความ คงแท็กไว้

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-show = แท็กในตาราง: แสดง

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-replace = แท็กในตาราง: แทนที่ด้วยสัญลักษณ์

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-hide = แท็กในตาราง: ซ่อน

grid-as-karaoke = เป็นคาราโอเกะ

grid-by-karaoke-syllables = ตามพยางค์คาราโอเกะ

grid-keep-layout = คงเค้าโครง

grid-open-a-subtitle-file-to-start = เปิดไฟล์คำบรรยายเพื่อเริ่มแก้ไข

grid-clear-or-adjust-the-active-filter = ล้างหรือปรับตัวกรองที่ใช้งานอยู่เพื่อแสดงบรรทัด

# $name is a branch, a tag or a commit
grid-marks-since = เครื่องหมาย: { $name }
grid-stop-marks-since = ทำเครื่องหมายการเปลี่ยนแปลงตั้งแต่คอมมิตล่าสุดแทน { $name }

# At the end of a line in a .hss while its template, graph or effect runs
grid-making-lines = กำลังสร้าง…

# At the end of a line in a .hss after the user stopped its template, graph or effect
grid-stopped-making-lines = หยุดแล้ว

# At the end of a line in a .hss: how many lines were made from it, and what made them, as in “52 · template syl”
grid-made-lines = { $count } · { $by }

# At the end of a line in a .hss when no lines could be made from it. $reason is a short sentence
grid-couldnt-make-lines = ! { $reason }

# Tooltip of a line's generated lines after their eye was closed
grid-hidden-in-the-preview = ซ่อนในตัวอย่าง แต่ยังรวมไว้ตอนส่งออก

# In the menu of a generated line that was changed by hand
grid-undo-this-change = เลิกทำการเปลี่ยนแปลงนี้

# What made lines, after their number. $class is a template keyword such as “syl”
grid-made-by-template = เทมเพลต { $class }

grid-made-by-graph = กราฟ { $name }

grid-made-by-gradient = ไล่ระดับสี

grid-made-by-layers = ชั้น

grid-made-by-frames = เฟรม

grid-made-by-motion = การเคลื่อนไหว

grid-ask-ai-about-selection = ถาม AI เกี่ยวกับส่วนที่เลือก…
