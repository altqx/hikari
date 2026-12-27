template-editor-template-editor = ตัวแก้ไขเทมเพลต

# A time a template took: %1 milliseconds
template-editor-ms = { $arg1 } มิลลิวินาที

# A time a template took: %1 seconds
template-editor-s = { $arg1 } วินาที

template-editor-preview-on-the-video = แสดงตัวอย่างบนวิดีโอ

template-editor-the-karaoke-templater-runs-on = ทำงานกับไฟล์คำบรรยายที่เปิดอยู่เมื่อโหลดตัวประมวลผลเทมเพลตคาราโอเกะในตัวแล้ว

template-editor-new = ใหม่

template-editor-delete = ลบเทมเพลต

template-editor-line-baa1bbac = บรรทัด { $arg1 }, { $arg2 }

template-editor-apply-templates = นำเทมเพลตไปใช้

template-editor-in-this-file-1-template = ในไฟล์นี้ มีเทมเพลต 1 รายการที่เรียกใช้โค้ด Lua

# Details of the Lua trust bar over the Template editor: "In this file, 3 templates run Lua code."
template-editor-in-this-file-templates-run = ในไฟล์นี้ มีเทมเพลต { $arg1 } รายการที่เรียกใช้โค้ด Lua

# While the templates are applied: %1 how far the run is, in percent
template-editor-applying-templates-bdfe0949 = กำลังนำเทมเพลตไปใช้ · { $arg1 } %

template-editor-applying-templates-cd254d64 = กำลังนำเทมเพลตไปใช้…

template-editor-stop = หยุด

template-editor-show-the-line = แสดงบรรทัด

template-editor-details = รายละเอียด

template-editor-no-templates-in-this-file = ไม่มีเทมเพลตในไฟล์นี้

template-editor-new-template = เทมเพลตใหม่

template-editor-from-a-preset-5e9ce4ba = จากพรีเซ็ต…

template-editor-templates-turn-karaoke-lines-into = เทมเพลตจะสร้างบรรทัดเอฟเฟกต์จากบรรทัดคาราโอเกะเมื่อนำไปใช้

template-editor-templates-make-effect-lines-live = เทมเพลตจะสร้างบรรทัดเอฟเฟกต์จากบรรทัดคาราโอเกะและอัปเดตโดยอัตโนมัติ

template-editor-problem = ปัญหา

template-editor-line-bd5a424b = บรรทัด { $arg1 }

template-editor-effect = เอฟเฟกต์

template-editor-choose-what-the-template-runs = เลือกว่าเทมเพลตทำงานกับอะไร

template-editor-style = สไตล์

template-editor-layer = ชั้น

template-editor-template-text = ข้อความเทมเพลต

template-editor-in = { $arg1 } ใน { $arg2 }: { $arg3 }

template-editor-inserts-a-variable = แทรกตัวแปร

template-editor-starts-a-lua-expression-both = เริ่มนิพจน์ Lua ทั้งสองแบบจะเปิดรายการสิ่งที่ใช้ได้

template-editor-preview = ตัวอย่าง

template-editor-kept-from-the-last-run = จากการทำงานครั้งล่าสุดที่สำเร็จ

template-editor-no-templates-yet-add-one = ยังไม่มีเทมเพลต เพิ่มด้วย “ใหม่” เพื่อดูตัวอย่างที่นี่

template-editor-these-templates-made-the-active = บรรทัดนี้สร้างขึ้นโดยไม่มีบรรทัดคาราโอเกะต้นทาง นำเทมเพลตไปใช้กับทั้งไฟล์เพื่อดูตัวอย่าง

# The preview's column: the Line's layer
template-editor-l = ชั้น

template-editor-start = เริ่มต้น

template-editor-end = สิ้นสุด

template-editor-text-4c8f9839 = ข้อความ

template-editor-apply-is-off-while-a = แก้ข้อผิดพลาดของเทมเพลตก่อนนำไปใช้

# After an Apply with problems: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines")
template-editor-applied-with-problems-lines-from =
    { $count ->
        [1] นำไปใช้แล้วแต่มีปัญหา: 1 บรรทัดจาก { $arg1 } (ดูในล็อก) เลิกทำจะลบออกในขั้นตอนเดียว
       *[other] นำไปใช้แล้วแต่มีปัญหา: { $count } บรรทัดจาก { $arg1 } (ดูในล็อก) เลิกทำจะลบออกในขั้นตอนเดียว
    }

# After Apply: %n the Lines written, %1 the karaoke Lines they came from ("1 karaoke line", "%n karaoke lines"), %2 the run's time
template-editor-applied-lines-from-in-s =
    { $count ->
        [1] นำไปใช้แล้ว: 1 บรรทัดจาก { $arg1 } ใน { $arg2 } วินาที เลิกทำจะลบออกในขั้นตอนเดียว
       *[other] นำไปใช้แล้ว: { $count } บรรทัดจาก { $arg1 } ใน { $arg2 } วินาที เลิกทำจะลบออกในขั้นตอนเดียว
    }

template-editor-changes-not-applied = ยังไม่ได้นำการเปลี่ยนแปลงไปใช้

template-editor-template-for-each-syllable = เทมเพลตสำหรับแต่ละพยางค์

template-editor-template-for-each-character = เทมเพลตสำหรับแต่ละอักขระ

template-editor-template-for-each-furigana-syllable = เทมเพลตสำหรับแต่ละพยางค์ฟุริงานะ

template-editor-code-run-once = โค้ดที่เรียกใช้ครั้งเดียว

template-editor-code-for-each-syllable = โค้ดสำหรับแต่ละพยางค์

template-editor-code-for-each-furigana-syllable = โค้ดสำหรับแต่ละพยางค์ฟุริงานะ

template-editor-from-a-preset-078db356 = จากพรีเซ็ต

template-editor-1-line = 1 บรรทัด

template-editor-lines =
    { $count ->
        [1] 1 บรรทัด
       *[other] { $count } บรรทัด
    }

template-editor-loop-the-line = เล่นบรรทัดวนซ้ำ

# The Template editor's counts: "2 template lines · 1 code line · 18 karaoke lines"
template-editor-1-template-line = บรรทัดเทมเพลต 1 บรรทัด

template-editor-template-lines =
    { $count ->
        [1] บรรทัดเทมเพลต 1 บรรทัด
       *[other] บรรทัดเทมเพลต { $count } บรรทัด
    }

template-editor-1-code-line = บรรทัดโค้ด 1 บรรทัด

template-editor-code-lines =
    { $count ->
        [1] บรรทัดโค้ด 1 บรรทัด
       *[other] บรรทัดโค้ด { $count } บรรทัด
    }

template-editor-1-karaoke-line = บรรทัดคาราโอเกะ 1 บรรทัด

template-editor-karaoke-lines =
    { $count ->
        [1] บรรทัดคาราโอเกะ 1 บรรทัด
       *[other] บรรทัดคาราโอเกะ { $count } บรรทัด
    }

template-editor-code-line = บรรทัดโค้ด: { $arg1 }

template-editor-template-line = บรรทัดเทมเพลต: { $arg1 }

template-editor-preview-on-line = ตัวอย่างบนบรรทัด { $arg1 }

template-editor-select-a-karaoke-line-to = เลือกบรรทัดคาราโอเกะเพื่อดูตัวอย่างเทมเพลตบนบรรทัดนั้น

template-editor-running-the-templates-on-line = กำลังเรียกใช้เทมเพลตบนบรรทัด { $arg1 }…

template-editor-no-preview-of-line-the = แสดงตัวอย่างบรรทัด { $arg1 } ไม่ได้: เทมเพลตล้มเหลว

template-editor-line-changed-since-the-last = บรรทัด { $arg1 } เปลี่ยนไปตั้งแต่การนำไปใช้ครั้งล่าสุด บรรทัดที่สร้างขึ้นจึงล้าสมัย

template-editor-template-lines-changed-since-the =
    { $count ->
        [1] บรรทัดเทมเพลต 1 บรรทัดเปลี่ยนไปตั้งแต่การนำไปใช้ครั้งล่าสุด บรรทัดที่สร้างขึ้นจึงล้าสมัย
       *[other] บรรทัดเทมเพลต { $count } บรรทัดเปลี่ยนไปตั้งแต่การนำไปใช้ครั้งล่าสุด บรรทัดที่สร้างขึ้นจึงล้าสมัย
    }

template-editor-apply-to-every-karaoke-line = นำไปใช้กับทุกบรรทัดคาราโอเกะ

template-editor-apply-to-the-selected-lines = นำไปใช้กับบรรทัดที่เลือก

template-editor-template-for-each-line = เทมเพลตสำหรับแต่ละบรรทัด

template-editor-template-before-each-line = เทมเพลตก่อนแต่ละบรรทัด

template-editor-code-for-each-line = โค้ดสำหรับแต่ละบรรทัด

template-editor-uses-karaok-template-syntax-switch = ใช้ไวยากรณ์เทมเพลต karaOK สลับภาษาเทมเพลตเป็น karaOK เพื่อใช้งาน

template-editor-nothing-runs-until-you-trust = โค้ด Lua จะไม่ทำงานจนกว่าคุณจะเชื่อถือไฟล์นี้ เลือก “ตัวอย่าง” ในแถบด้านบน

template-editor-the-new-line-goes-above = แทรกเหนือบรรทัดคาราโอเกะแรกโดยใช้สไตล์ของบรรทัดนั้น

template-editor-the-new-template-goes-last = เพิ่มต่อท้ายเทมเพลตที่มีอยู่โดยใช้สไตล์ของบรรทัดคาราโอเกะแรก

template-editor-once = ครั้งเดียว

template-editor-line-15bb50bf = บรรทัด

template-editor-syllable = พยางค์

template-editor-furigana-syllable = พยางค์ฟุริงานะ

template-editor-line-before-its-syllables = บรรทัด ก่อนพยางค์ในบรรทัด

template-editor-character = อักขระ

template-editor-skip-blank-syllables = ข้ามพยางค์ว่าง

template-editor-every-style-not-only = ทุกสไตล์ ไม่ใช่เฉพาะ { $arg1 }

template-editor-repeat = วนซ้ำ

template-editor-keep-the-line-s-override = คงแท็กของบรรทัดไว้

template-editor-the-effect-text-keeps-the = เขียนไวยากรณ์เทมเพลตมาตรฐานลงในช่องเอฟเฟกต์

# The variables list's title: their values on the current Line's first syllable
template-editor-syllable-variables-values-for-line = ตัวแปรพยางค์ · ค่าของบรรทัด { $arg1 } พยางค์ที่ 1

template-editor-only-syllables-marked-with-an = เฉพาะพยางค์ที่มีเอฟเฟกต์กำกับ

template-editor-no-text-tags-only = ไม่มีข้อความ มีเฉพาะแท็ก

template-editor-runs-for-each = ทำงานกับแต่ละ

template-editor-modifiers = ตัวปรับแต่ง

template-editor-template-functions = ฟังก์ชันเทมเพลต

template-editor-syllable-variables = ตัวแปรพยางค์

template-editor-choose = เลือก ·

template-editor-enter = Enter

template-editor-insert = แทรก ·

template-editor-esc = Esc

template-editor-close = ปิด

# Over the video: the Template editor's preview of Line %1, %2 "not applied" or "last run that worked"
template-editor-preview-line = ตัวอย่าง · บรรทัด { $arg1 } · { $arg2 }

template-editor-last-run-that-worked = การทำงานครั้งล่าสุดที่สำเร็จ

template-editor-not-applied = ยังไม่ได้นำไปใช้

template-editor-classic-fill = เติมสีแบบคลาสสิก

template-editor-staggered-fade = เฟดเข้าแบบเหลื่อมกัน

template-editor-syllables-fade-in-one-after = พยางค์เฟดเข้าตามลำดับ ไฮไลต์ขณะร้อง แล้วเฟดออกพร้อมกัน

template-editor-colour-sweep = กวาดสี

template-editor-a-second-colour-wipes-across = สีที่สองกวาดจากซ้ายไปขวาผ่านแต่ละพยางค์ขณะร้อง

template-editor-scale-pop = ขยายเด้ง

template-editor-each-syllable-swells-as-it = แต่ละพยางค์ขยายใหญ่ขึ้นขณะร้อง แล้วกลับสู่ขนาดปกติในสีที่ร้องแล้ว

template-editor-bounce = กระดอน

template-editor-each-syllable-hops-up-and = แต่ละพยางค์กระดอนขึ้นลงขณะร้อง

template-editor-glow = เรืองแสง

template-editor-a-soft-halo-flares-behind = รัศมีนุ่มนวลสว่างขึ้นด้านหลังแต่ละพยางค์ขณะร้อง แล้วจางหายไป

template-editor-sparkles = ประกายระยิบ

template-editor-small-sparks-scatter-from-each = ประกายเล็กๆ กระจายออกจากแต่ละพยางค์ขณะร้อง

template-editor-echo = เงาซ้อน

template-editor-a-copy-of-each-syllable = สำเนาของแต่ละพยางค์ขยายใหญ่และเฟดออกขณะร้อง

template-editor-falling-letters = ตัวอักษรร่วง

template-editor-letters-drop-into-place-one = ตัวอักษรร่วงลงเข้าที่ทีละตัว แล้วสว่างขึ้นทีละพยางค์

template-editor-colour-per-line = สีตามบรรทัด

# Template variables' descriptions in the template editor's list (karaoke templater docs)
template-editor-syllable-start-from-the-line = จุดเริ่มพยางค์ นับจากจุดเริ่มบรรทัด (ms)

template-editor-syllable-end-from-the-line = จุดสิ้นสุดพยางค์ นับจากจุดเริ่มบรรทัด (ms)

template-editor-middle-of-the-syllable-from = กึ่งกลางพยางค์ นับจากจุดเริ่มบรรทัด (ms)

template-editor-number-of-the-syllable-in = ลำดับของพยางค์ในบรรทัด เริ่มจาก 1 (0: ข้อความก่อน \k แรก)

template-editor-the-line-s-layer = ชั้นของบรรทัด

template-editor-middle-of-the-line-from = กึ่งกลางบรรทัด นับจากจุดเริ่มวิดีโอ (ms)

template-editor-the-line-s-style = สไตล์ของบรรทัด

template-editor-the-line-s-actor = ผู้พูดของบรรทัด

template-editor-number-of-syllables-in-the = จำนวนพยางค์ในบรรทัด

template-editor-index-of-the-line-in = ลำดับของบรรทัดในไฟล์ รวมรายการ Script Info และสไตล์ก่อนหน้า

template-editor-x-of-the-line-s-f443a2eb = x ของขอบซ้ายบรรทัด (px)

template-editor-x-of-the-line-s-f59bd641 = x ของกึ่งกลางบรรทัด (px)

template-editor-x-of-the-line-s-007b8aff = x ของขอบขวาบรรทัด (px)

template-editor-width-of-the-line-px = ความกว้างของบรรทัด (px)

template-editor-y-of-the-line-s-0ad5f982 = y ของขอบบนบรรทัด (px)

template-editor-y-of-the-line-s-efa9ac1c = y ของกึ่งกลางบรรทัด (px)

template-editor-y-of-the-line-s-3fc78a24 = y ของขอบล่างบรรทัด (px)

template-editor-height-of-the-line-px = ความสูงของบรรทัด (px)

template-editor-skdur-the-line-s-duration = skdur; ระยะเวลาของบรรทัดเป็นเซนติวินาทีในเทมเพลต pre-line

template-editor-smid-from-the-line-s = smid นับจากจุดเริ่มบรรทัด; lmid นับจากจุดเริ่มวิดีโอ ในเทมเพลต pre-line (ms)

template-editor-sets-the-generated-line-s-d90394db = ตั้งเวลาของบรรทัดที่สร้างขึ้นตามโหมด

template-editor-sets-the-generated-line-s-86620c25 = ตั้งชั้นของบรรทัดที่สร้างขึ้น

template-editor-sets-the-generated-line-s-601924ce = ตั้งสไตล์ของบรรทัดที่สร้างขึ้น

template-editor-the-line-being-generated = บรรทัดที่กำลังสร้าง

template-editor-the-karaoke-line = บรรทัดคาราโอเกะ

template-editor-lines-take-turns-through-a = บรรทัดหมุนเวียนสีพื้นตามลำดับจากชุดสี

template-editor-the-karaoke-fills-from-left = เติมสีจากซ้ายไปขวา เฟดเข้าพร้อมบรรทัดและเฟดออกหลังจบ

template-editor-word-pop = คำเด้ง

template-editor-each-word-swells-as-it = แต่ละคำขยายขึ้นเมื่อเริ่มและหดกลับขณะร้อง

template-editor-word-wipe = กวาดสีรายคำ

template-editor-the-line-shows-whole-and = แสดงทั้งบรรทัดขณะที่สีที่สองกวาดผ่านแต่ละคำขณะร้อง

template-editor-letter-cascade = ตัวอักษรไล่ระดับ

template-editor-letters-appear-one-after-another = ตัวอักษรปรากฏทีละตัวตามแนวบรรทัดก่อนเริ่มร้อง

template-editor-letter-shimmer = ตัวอักษรวิบวับ

template-editor-each-letter-tilts-and-brightens = แต่ละตัวอักษรเอียงและสว่างขึ้นขณะร้อง แล้วตั้งตรงดังเดิม

template-editor-furigana-rise = ฟุริงานะลอยขึ้น

template-editor-furigana-rises-into-place-over = ฟุริงานะลอยขึ้นเข้าที่เหนือแต่ละพยางค์ขณะร้อง

template-editor-early-lead-in = นำจังหวะล่วงหน้า

template-editor-each-syllable-lights-up-a = แต่ละพยางค์สว่างขึ้นครู่หนึ่งก่อนเริ่มร้อง

template-editor-wave-bounce = เด้งตามคลื่น

template-editor-each-syllable-bobs-up-and = แต่ละพยางค์ขยับขึ้นลงตามคลื่นไซน์ขณะร้อง (ln.kara)

template-editor-shape-burst = ดาวกระจาย

template-editor-six-stars-burst-out-of = ดาวหกดวงกระจายออกจากแต่ละพยางค์ขณะร้อง (ln.kara)

template-editor-line-gradient = ไล่สีทั้งบรรทัด

template-editor-the-line-s-letters-run = ตัวอักษรในบรรทัดไล่เฉดสีจากซ้ายไปขวา (ln.kara)

template-editor-thai-fade = เฟดเข้าแบบภาษาไทย

template-editor-each-character-cluster-fades-in = แต่ละกลุ่มอักขระเฟดเข้าขณะร้อง เพื่อให้สระและวรรณยุกต์ไทยอยู่ติดกับพยัญชนะ

template-editor-syllable-duration-ms = ระยะเวลาพยางค์ (ms)

template-editor-syllable-duration-in-centiseconds = ระยะเวลาพยางค์เป็นเซนติวินาที

template-editor-x-of-the-syllable-s-a4e9491a = x ของขอบซ้ายพยางค์ (px)

template-editor-x-of-the-syllable-s-18d7f58a = x ของกึ่งกลางพยางค์ (px)

template-editor-x-of-the-syllable-s-9e853d22 = x ของขอบขวาพยางค์ (px)

template-editor-width-of-the-syllable-px = ความกว้างของพยางค์ (px)

template-editor-y-of-the-syllable-s-aa9af98c = y ของขอบบนพยางค์ (px)

template-editor-y-of-the-syllable-s-35aeb1c4 = y ของกึ่งกลางพยางค์ (px)

template-editor-y-of-the-syllable-s-88535f24 = y ของขอบล่างพยางค์ (px)

template-editor-height-of-the-syllable-px = ความสูงของพยางค์ (px)

template-editor-syllable-position-for-pos-by = ตำแหน่งพยางค์สำหรับ \pos ตามการจัดแนว

template-editor-line-start-from-the-video = จุดเริ่มบรรทัด นับจากจุดเริ่มวิดีโอ (ms)

template-editor-line-end-from-the-video = จุดสิ้นสุดบรรทัด นับจากจุดเริ่มวิดีโอ (ms)

template-editor-line-duration-ms = ระยะเวลาบรรทัด (ms)

template-editor-left-margin = ระยะขอบซ้าย

template-editor-right-margin = ระยะขอบขวา

template-editor-vertical-margin = ระยะขอบแนวตั้ง

template-editor-top-margin = ระยะขอบบน

template-editor-bottom-margin = ระยะขอบล่าง

template-editor-line-position-for-pos-by = ตำแหน่งบรรทัดสำหรับ \pos ตามการจัดแนว

template-editor-sstart-lstart-in-a-pre = sstart; lstart ในเทมเพลต pre-line

template-editor-send-lend-in-a-pre = send; lend ในเทมเพลต pre-line

template-editor-sdur-ldur-in-a-pre = sdur; ldur ในเทมเพลต pre-line (ms)

template-editor-si-li-in-a-pre = si; li ในเทมเพลต pre-line

template-editor-sleft-lleft-in-a-pre = sleft; lleft ในเทมเพลต pre-line

template-editor-scenter-lcenter-in-a-pre = scenter; lcenter ในเทมเพลต pre-line

template-editor-sright-lright-in-a-pre = sright; lright ในเทมเพลต pre-line

template-editor-swidth-lwidth-in-a-pre = swidth; lwidth ในเทมเพลต pre-line

template-editor-stop-ltop-in-a-pre = stop; ltop ในเทมเพลต pre-line

template-editor-smiddle-lmiddle-in-a-pre = smiddle; lmiddle ในเทมเพลต pre-line

template-editor-sbottom-lbottom-in-a-pre = sbottom; lbottom ในเทมเพลต pre-line

template-editor-sheight-lheight-in-a-pre = sheight; lheight ในเทมเพลต pre-line

template-editor-sx-lx-in-a-pre = sx; lx ในเทมเพลต pre-line

template-editor-sy-ly-in-a-pre = sy; ly ในเทมเพลต pre-line

template-editor-runs-the-template-this-many = เรียกใช้เทมเพลตตามจำนวนครั้งนี้

template-editor-sets-the-loop-s-counter = ตั้งตัวนับและจำนวนรอบของลูป

template-editor-keeps-a-value-for-recall = เก็บค่าไว้ให้ recall และคืนค่านั้น

template-editor-keeps-a-value-when-the = เก็บค่าเมื่อเงื่อนไขเป็นจริง

template-editor-a-value-kept-by-remember = ค่าที่เก็บไว้ด้วย remember

template-editor-the-loop-s-counter-from = ตัวนับของลูป เริ่มจาก 1

template-editor-the-loop-s-count = จำนวนรอบของลูป

template-editor-the-syllable = พยางค์

template-editor-the-syllable-a-furigana-part = พยางค์ที่ส่วนฟุริงานะอยู่

template-editor-the-script-s-resolution-and = ความละเอียดและคุณสมบัติสคริปต์

template-editor-lua-s-math-library = ไลบรารี math ของ Lua

template-editor-lua-s-string-library = ไลบรารี string ของ Lua

template-editor-every-global-karaskel-s-included = ตัวแปรส่วนกลางทั้งหมด รวมถึง karaskel

template-editor-line-45925605 = { $arg1 }, บรรทัด { $arg2 }: { $arg3 }

# Where a template stopped: %1 the template's Effect, %2 Lua's message
template-editor-text-ead9191f = { $arg1 }: { $arg2 }

template-editor-templates-applied-with-problems-and =
    { $count ->
        [1] นำเทมเพลตไปใช้แล้วแต่มีปัญหา: { $arg1 } (และอีก 1 รายการ)
       *[other] นำเทมเพลตไปใช้แล้วแต่มีปัญหา: { $arg1 } (และอีก { $count } รายการ)
    }

template-editor-templates-applied-with-problems = นำเทมเพลตไปใช้แล้วแต่มีปัญหา: { $arg1 }

template-editor-templates-not-applied = ไม่ได้นำเทมเพลตไปใช้: { $arg1 }

template-editor-the-templater-stopped-before-it-352a06ff = ตัวประมวลผลเทมเพลตหยุดก่อนเสร็จ

# A plugin's karaoke preset in the Template editor: the preset's title, then the plugin's name.
template-editor-text-ff6a670c = { $arg1 } ({ $arg2 })

template-editor-the-templater-stopped-before-it-c41eae36 = ตัวประมวลผลเทมเพลตหยุดก่อนเสร็จ

template-editor-template-language = ภาษาเทมเพลต

template-editor-binds-ln-kara-to-the = ผูก ln.kara เข้ากับสภาพแวดล้อมเทมเพลตและเพิ่มคำสั่งย่อ

template-editor-the-unit-s-start-plus = จุดเริ่มหน่วยบวกสัดส่วนของระยะเวลา (ms)

template-editor-this-share-of-the-unit = สัดส่วนของระยะเวลาหน่วย หรือระยะเวลาเต็มหากละไว้ (ms)

template-editor-sets-a-template-variable-to = ตั้งตัวแปรเทมเพลตเป็นจำนวนเต็มสุ่มหนึ่งครั้ง

template-editor-tags-and-sizes-of-the-939b118b = แท็กและขนาดของบรรทัดคาราโอเกะ

template-editor-tags-and-sizes-of-the-509d0ab0 = แท็กและขนาดของหน่วยปัจจุบัน

template-editor-builds-pos-move-and-t = สร้างแท็ก \pos, \move และ \t

template-editor-periodic-animation-as-t-steps = แอนิเมชันเป็นคาบในรูปขั้นของ \t

template-editor-colours-from-rgb-or-hsl = สีจาก RGB หรือ HSL

template-editor-rounding-ranges-and-interpolation = การปัดเศษ ช่วงค่า และการประมาณค่าในช่วง

template-editor-drawings-for-p1 = ภาพวาดสำหรับ \p1

template-editor-the-progress-bar = แถบความคืบหน้า

template-editor-the-first-of-each-named-c6c9ee3b = แท็กแรกของแต่ละชื่อในบรรทัดคาราโอเกะ

template-editor-every-one-of-each-named-695d9445 = แท็กทุกตัวของแต่ละชื่อในบรรทัดคาราโอเกะ

template-editor-the-karaoke-line-s-colour = สี N ของบรรทัดคาราโอเกะ หรือของสไตล์

template-editor-the-karaoke-line-s-alpha = อัลฟา N ของบรรทัดคาราโอเกะ หรือของสไตล์

template-editor-the-style-s-colour-n = สี N ของสไตล์

template-editor-the-style-s-alpha-n = อัลฟา N ของสไตล์

template-editor-lead-in-and-lead-out = ช่วงนำและช่วงต่อท้าย จาก \fad หรือพยางค์หัวท้ายที่ว่าง (ms)

template-editor-characters-in-the-karaoke-line-acae9030 = อักขระในบรรทัดคาราโอเกะโดยไม่มีแท็ก

template-editor-characters-in-the-karaoke-line-730714aa = อักขระในข้อความของบรรทัดคาราโอเกะ

template-editor-characters-in-the-karaoke-line-c3f827cb = อักขระในบรรทัดคาราโอเกะตามที่เขียน

template-editor-the-first-of-each-named-f8218a89 = แท็กแรกของแต่ละชื่อในหน่วย

template-editor-every-one-of-each-named-cc2e791b = แท็กทุกตัวของแต่ละชื่อในหน่วย

template-editor-the-unit-s-colour-n = สี N ของหน่วย หรือของสไตล์

template-editor-the-unit-s-alpha-n = อัลฟา N ของหน่วย หรือของสไตล์

template-editor-characters-in-the-unit-without = อักขระในหน่วยโดยไม่มีแท็ก

template-editor-characters-in-the-unit-s = อักขระในข้อความของหน่วย

template-editor-an-and-pos-at-the = \an และ \pos ที่จุดยึดของหน่วย

template-editor-an-and-move-from-offsets = \an และ \move จากระยะเยื้องไปยังจุดยึดของหน่วย

template-editor-vertical-placement-for-kanji-in = การวางตำแหน่งแนวตั้งสำหรับคันจิในโหมด karaOK

template-editor-t-with-whole-millisecond-times = \t ที่มีเวลาเป็นจำนวนเต็มมิลลิวินาที

template-editor-reads-a-t-into-a = อ่าน \t เป็นตาราง

template-editor-changes-a-t-s-times = เปลี่ยนเวลาหรือแท็กของ \t

template-editor-reads-a-move-into-a = อ่าน \move เป็นตาราง

template-editor-a-wave-sine-square-triangle = คลื่น: sine, square, triangle, sawtooth หรือ noise

template-editor-t-steps-that-follow-a = ขั้น \t ที่เปลี่ยนตามคลื่น

template-editor-a-colour-from-red-green = สีจาก RGB (0–255)

template-editor-a-colour-from-hue-saturation-4d6a7e23 = สีจาก HSL (0–255)

template-editor-a-colour-from-hue-saturation-35e601dd = สีจากเฉดสี ความอิ่มตัว และความสว่าง (0–255)

template-editor-reads-or-adds-to-a-b573b3bd = อ่านหรือชดเชยช่องสี RGB ของสี

template-editor-reads-or-adds-to-a-9d4bc40f = อ่านหรือชดเชยช่องสี HSL ของสี

template-editor-n-kept-between-min-and = จำกัดค่า n ให้อยู่ระหว่าง min และ max

template-editor-n-wrapped-into-a-range = วนค่า n ให้อยู่ในช่วง

template-editor-n-bounced-back-and-forth = สะท้อนค่า n กลับไปกลับมาในช่วง

template-editor-the-logarithm-of-n-to = ลอการิทึมของ n ตามฐานที่กำหนด

template-editor-1-for-a-negative-n = -1 ถ้า n เป็นลบ มิฉะนั้นเป็น 1

template-editor-n-rounded-to-this-many = ปัดเศษ n ตามจำนวนตำแหน่งทศนิยมที่กำหนด

template-editor-n-rounded-to-a-whole = ปัดเศษ n เป็นจำนวนเต็มที่ใกล้ที่สุด

template-editor-a-random-number-to-4 = ตัวเลขสุ่มทศนิยม 4 ตำแหน่ง

template-editor-between-two-numbers-colours-or = ประมาณค่าในช่วงระหว่างตัวเลข สี หรืออัลฟาสองค่า

template-editor-between-two-values-with-acceleration = ประมาณค่าในช่วงระหว่างสองค่าพร้อมความเร่ง

template-editor-a-drawing-moved-by-x = ภาพวาดที่เลื่อนตาม x และ y

template-editor-a-rectangle-drawing = ภาพวาดสี่เหลี่ยมผืนผ้า

template-editor-a-rectangle-drawing-with-round = ภาพวาดสี่เหลี่ยมผืนผ้ามุมโค้ง

template-editor-a-circle-drawing = ภาพวาดวงกลม

template-editor-an-equilateral-triangle-drawing = ภาพวาดสามเหลี่ยมด้านเท่า

template-editor-a-regular-polygon-drawing = ภาพวาดรูปหลายเหลี่ยมด้านเท่า

template-editor-a-gear-drawing = ภาพวาดฟันเฟือง

template-editor-a-ready-made-drawing = ภาพวาดสำเร็จรูป

template-editor-sets-the-progress-bar-0 = ตั้งค่าแถบความคืบหน้า (0–1)

template-editor-sets-a-template-variable = ตั้งค่าตัวแปรเทมเพลต

template-editor-n-rounded-down = ปัดค่า n ลง

template-editor-karaok-s-ln-kara-library = ไลบรารี ln.kara ของ karaOK
