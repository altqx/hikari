review-review = ตรวจทาน

review-line-24de805a = บรรทัด

review-line-11b8d75f = บรรทัด { $arg1 }

review-deleted-line = บรรทัดที่ลบ

review-new-line = บรรทัดใหม่ { $arg1 }

review-style = สไตล์ { $arg1 }

review-script-info = ข้อมูลสคริปต์ { $arg1 }

review-deleted = ลบแล้ว

review-new = ใหม่

review-removed = นำออกแล้ว

review-text =
    { $count ->
        [1] { $arg1 }: 1
       *[other] { $arg1 }: { $count }
    }

review-changed = เปลี่ยนแปลง, { $arg1 }

review-new-file = ไฟล์ใหม่, { $arg1 }

review-new-file-line-s =
    { $count ->
        [1] ไฟล์ใหม่, 1 บรรทัด
       *[other] ไฟล์ใหม่, { $count } บรรทัด
    }

review-changed-lines = เปลี่ยนแปลง, +{ $arg1 } −{ $arg2 } บรรทัด

review-re-view = ตรวจ&ทาน

review-show-in-review-panel = แสดงในแผงตรวจทาน

review-ai-change-s-to-review =
    { $count ->
        [1] การเปลี่ยนแปลงจาก AI 1 รายการรอตรวจทาน
       *[other] การเปลี่ยนแปลงจาก AI { $count } รายการรอตรวจทาน
    }

review-restore-checkpoint = คืนค่าจุดตรวจสอบ

review-every-ai-change-from-this = เลิกทำการเปลี่ยนแปลงของ AI ทั้งหมดตั้งแต่รอบนี้เป็นต้นไป (รวมรายการที่คงไว้แล้ว) ในทุกแท็บที่ได้รับผลกระทบ เป็นหนึ่งขั้นในประวัติต่อแท็บ

review-other-change-s =
    { $count ->
        [1] การเปลี่ยนแปลงอื่น 1 รายการ
       *[other] การเปลี่ยนแปลงอื่น { $count } รายการ
    }

review-line-s =
    { $count ->
        [1] 1 บรรทัด
       *[other] { $count } บรรทัด
    }

review-also-undo-my-edits-to =
    { $count ->
        [1] เลิกทำการแก้ไขของฉันใน 1 บรรทัดที่แก้หลังจาก AI ด้วย
       *[other] เลิกทำการแก้ไขของฉันใน { $count } บรรทัดที่แก้หลังจาก AI ด้วย
    }

review-your-other-edits-stay-undo = การแก้ไขส่วนอื่นจะไม่ถูกแตะต้อง สามารถเลิกทำคำสั่งนี้เพื่อนำการเปลี่ยนแปลงของ AI กลับมาได้

review-restore = คืนค่า

review-cancel = ยกเลิก

review-quit = ออก

review-keep-the-ai-s-file = คงการเปลี่ยนแปลงไฟล์ของ AI ไว้หรือไม่

review-and-more =
    { $count ->
        [1] และอีก 1 รายการ
       *[other] และอีก { $count } รายการ
    }

review-discard-all = ทิ้งทั้งหมด

review-some-files-weren-t-kept = คงบางไฟล์ไว้ไม่ได้

review-they-changed-on-disk-after = ไฟล์เหล่านั้นเปลี่ยนบนดิสก์หลังจาก AI เขียน หรือเขียนไม่ได้ และยังคงอยู่ในแผงตรวจทาน

review-the-file-couldn-t-be = เขียนไฟล์ไม่ได้

review-it-stays-in-the-review = ไฟล์ยังคงอยู่ในการตรวจทาน ตรวจสอบว่าโฟลเดอร์มีอยู่และเขียนได้ แล้วลองอีกครั้ง

review-project-files = ไฟล์ในโปรเจกต์

review-file-s =
    { $count ->
        [1] 1 ไฟล์
       *[other] { $count } ไฟล์
    }

review-also-put-back-file-s =
    { $count ->
        [1] คืนค่า 1 ไฟล์ที่เปลี่ยนบนดิสก์หลังจากคงไว้แล้วด้วย
       *[other] คืนค่า { $count } ไฟล์ที่เปลี่ยนบนดิสก์หลังจากคงไว้แล้วด้วย
    }

review-keep-ai-change = คงการเปลี่ยนแปลงของ AI ไว้

review-undo-ai-change = เลิกทำการเปลี่ยนแปลงของ AI

review-next-ai-change = การเปลี่ยนแปลงของ AI ถัดไป

review-previous-ai-change = การเปลี่ยนแปลงของ AI ก่อนหน้า

review-keep-all = คงไว้ทั้งหมด

review-undo-all = เลิกทำทั้งหมด

review-before-turn = ก่อนรอบที่ { $arg1 }

review-ai-change = การเปลี่ยนแปลงของ AI

review-changed-by = เปลี่ยนแปลงโดย { $arg1 }

review-undo = เลิกทำ

review-keep = คงไว้

review-of = { $arg1 } จาก { $arg2 }

review-the-ai-added-this-line = AI เพิ่มบรรทัดนี้

review-you-changed-this-line-after = บรรทัดนี้ถูกแก้ไขเพิ่มเติมหลังจาก AI การเลิกทำจะคืนฉบับก่อนใช้ AI และทิ้งการแก้ไขที่ทำไว้

review-undo-anyway = เลิกทำต่อไป

review-change-s-to-review =
    { $count ->
        [1] 1 การเปลี่ยนแปลงรอตรวจทาน
       *[other] { $count } การเปลี่ยนแปลงรอตรวจทาน
    }

review-nothing-to-review = ไม่มีรายการรอตรวจทาน

review-turn = รอบที่ { $arg1 }

review-sub-agent = เอเจนต์ย่อย { $arg1 }

review-by = โดย { $arg1 }

review-you-changed-line-s-after =
    { $count ->
        [1] มีการแก้ไข 1 บรรทัดหลังการเปลี่ยนแปลงนี้ของ AI การเลิกทำจะคืนฉบับก่อนใช้ AI และทิ้งการแก้ไขที่ทำไว้
       *[other] มีการแก้ไข { $count } บรรทัดหลังการเปลี่ยนแปลงนี้ของ AI การเลิกทำจะคืนฉบับก่อนใช้ AI และทิ้งการแก้ไขที่ทำไว้
    }

review-all-kept-or-undone = คงไว้หรือเลิกทำทั้งหมดแล้ว

review-you-edited-it-since = แก้ไขเพิ่มเติมแล้ว

review-you-changed-it-after-this = รายการนี้ถูกแก้ไขเพิ่มเติมหลังการเปลี่ยนแปลงของ AI การเลิกทำจะคืนฉบับก่อนหน้าและทิ้งการแก้ไขที่ทำไว้

review-changed-on-disk-since = { $arg1 } · เปลี่ยนแปลงบนดิสก์

review-the-file-changed-on-disk = ไฟล์นี้เปลี่ยนบนดิสก์หลังจาก AI เขียน การคงไว้จะเขียนทับด้วยฉบับของ AI

review-keep-anyway = คงไว้ต่อไป

review-not-a-text-file-or = ไม่ใช่ไฟล์ข้อความ หรือใหญ่เกินกว่าจะเปรียบเทียบ

review-you-edited-some-of-these = บางบรรทัดเหล่านี้ถูกแก้ไขเพิ่มเติมหลังจาก AI เลือกว่าจะเก็บการแก้ไขที่ทำไว้หรือเลิกทำไปด้วย

review-undo-all-anyway = เลิกทำทั้งหมดต่อไป

review-leave-my-edits = เก็บการแก้ไขของฉันไว้

review-changes-the-ai-makes-to = การเปลี่ยนแปลงที่ AI ทำกับแท็บนี้จะแสดงที่นี่จนกว่าจะกดคงไว้หรือเลิกทำ

review-also-to-review = รายการอื่นที่รอตรวจทาน

review-change-s =
    { $count ->
        [1] 1 การเปลี่ยนแปลง
       *[other] { $count } การเปลี่ยนแปลง
    }

review-go-to-tab = ไปยังแท็บ

review-show-the-review-panel = แสดงแผงตรวจทาน

review-sub-agents = เอเจนต์ย่อย: { $arg1 }

review-keeps-or-undoes-the-ai = คงไว้หรือเลิกทำการเปลี่ยนแปลงของ AI

review-keeps-the-ai-s-change = คงการเปลี่ยนแปลงของ AI ในบรรทัดนี้ไว้

review-undoes-the-ai-s-change = เลิกทำการเปลี่ยนแปลงของ AI ในบรรทัดนี้

review-goes-to-the-next-line = ไปยังบรรทัดถัดไปที่มีการเปลี่ยนแปลงของ AI

review-goes-to-the-previous-line = ไปยังบรรทัดก่อนหน้าที่มีการเปลี่ยนแปลงของ AI

review-keeps-every-waiting-ai-change = คงการเปลี่ยนแปลงของ AI ที่รออยู่ทั้งหมดไว้

review-undoes-every-waiting-ai-change = เลิกทำการเปลี่ยนแปลงของ AI ที่รออยู่ทั้งหมด

review-shows-the-review-panel = แสดงแผงตรวจทาน
