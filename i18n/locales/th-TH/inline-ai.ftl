inline-ai-rewrite-979d8d07 = เขียนใหม่

inline-ai-shorten = ย่อข้อความ

inline-ai-fix-spelling = แก้การสะกด

inline-ai-translate = แปล

inline-ai-line-s-25057915 =
    { $count ->
        [1] { $arg1 } (1 บรรทัด)
       *[other] { $arg1 } ({ $count } บรรทัด)
    }

inline-ai-synonym = คำพ้องความหมาย

inline-ai-ai-actions = คำสั่ง AI

inline-ai-rewrite-2c9969e5 = เขียนใหม่…

inline-ai-line-s-72ff3084 =
    { $count ->
        [1] 1 บรรทัด
       *[other] { $count } บรรทัด
    }

inline-ai-shorten-to-cps = ย่อให้ไม่เกิน { $arg1 } CPS

inline-ai-rewrites-each-line-over-characters = เขียนบรรทัดที่เกิน { $arg1 } CPS ใหม่ให้อยู่ในขีดจำกัด

inline-ai-fix-spelling-and-grammar = แก้การสะกดและไวยากรณ์

inline-ai-suggest-synonyms = แนะนำคำพ้องความหมาย

inline-ai-no-synonyms-for = ไม่มีคำพ้องความหมายสำหรับ “{ $arg1 }”

inline-ai-couldn-t-suggest-synonyms = แนะนำคำพ้องความหมายไม่ได้: { $arg1 }

inline-ai-today-s-cost-cap-is = ถึงวงเงินค่าใช้จ่ายรายวันแล้ว

inline-ai-finding-synonyms = กำลังค้นหาคำพ้องความหมาย…

inline-ai-translate-to-53957e44 = แปลเป็น { $arg1 }

inline-ai-translate-to-bd4422fb = แปลเป็น…

inline-ai-text = { $arg1 }…

inline-ai-edit-actions = แก้ไขคำสั่ง

inline-ai-add-a-model-in-settings = เพิ่มโมเดลในการตั้งค่า › AI

inline-ai-chat = แชต

inline-ai-translator = ผู้แปล

inline-ai-reviewer = ผู้ตรวจทาน

inline-ai-line-s-b7bd305a =
    { $count ->
        [1] { $arg1 } 1 บรรทัด
       *[other] { $arg1 } { $count } บรรทัด
    }

inline-ai-close = ปิด

inline-ai-how-to-rewrite-for-example = วิธีเขียนใหม่ (เช่น เป็นกันเองขึ้น กระชับลง)

inline-ai-instruction = คำสั่ง

inline-ai-language = ภาษา

inline-ai-no-model-for-this-role = ไม่มีโมเดลสำหรับบทบาทนี้

inline-ai-request-s-about =
    { $count ->
        [1] 1 คำขอ · ประมาณ { $arg1 }
       *[other] { $count } คำขอ · ประมาณ { $arg1 }
    }

inline-ai-request-s =
    { $count ->
        [1] 1 คำขอ
       *[other] { $count } คำขอ
    }

inline-ai-line-s-aren-t-sent =
    { $count ->
        [1] ข้าม 1 บรรทัด (ความคิดเห็น บรรทัดว่าง มีเฉพาะแท็ก ภาพวาด หรือคาราโอเกะ)
       *[other] ข้าม { $count } บรรทัด (ความคิดเห็น บรรทัดว่าง มีเฉพาะแท็ก ภาพวาด หรือคาราโอเกะ)
    }

inline-ai-left-of-today-s-cap = เหลือ { $arg1 } จากวงเงิน { $arg2 } ของวันนี้

inline-ai-this-sends-request-s-to =
    { $count ->
        [1] ส่ง 1 คำขอไปยัง { $arg1 } ด้วย { $arg2 } ({ $arg3 })
       *[other] ส่ง { $count } คำขอไปยัง { $arg1 } ด้วย { $arg2 } ({ $arg3 })
    }

inline-ai-about = ประมาณ { $arg1 }

inline-ai-the-model-has-no-price = ไม่ทราบค่าใช้จ่าย (ไม่มีข้อมูลราคาสำหรับโมเดลนี้)

inline-ai-the-run-stops-if-it = หยุดอัตโนมัติเมื่อถึงวงเงินรายวัน หรือเมื่อกดหยุด

inline-ai-results-wait-for-you-to = โหมดด้วยตนเอง: ตรวจทานและนำผลลัพธ์ไปใช้ด้วยตนเอง

inline-ai-changes-go-into-the-review-8b015fcb = สิทธิ์เต็ม: การเปลี่ยนแปลงจะแสดงในการตรวจทาน

inline-ai-changes-go-into-the-review-d1a5d10c = อัตโนมัติ: การเปลี่ยนแปลงจะแสดงในการตรวจทาน

inline-ai-cancel = ยกเลิก

inline-ai-rewriting-line-s =
    { $count ->
        [1] กำลังเขียนใหม่ 1 บรรทัด
       *[other] กำลังเขียนใหม่ { $count } บรรทัด
    }

inline-ai-shortening-line-s =
    { $count ->
        [1] กำลังย่อ 1 บรรทัด
       *[other] กำลังย่อ { $count } บรรทัด
    }

inline-ai-fixing-spelling-in-line-s =
    { $count ->
        [1] กำลังแก้การสะกดใน 1 บรรทัด
       *[other] กำลังแก้การสะกดใน { $count } บรรทัด
    }

inline-ai-translating-line-s =
    { $count ->
        [1] กำลังแปล 1 บรรทัด
       *[other] กำลังแปล { $count } บรรทัด
    }

inline-ai-line-s-a0d5ea07 =
    { $count ->
        [1] { $arg1 }: 1 บรรทัด
       *[other] { $arg1 }: { $count } บรรทัด
    }

inline-ai-no-model-for-this-action = ไม่มีโมเดลสำหรับคำสั่งนี้ เพิ่มโมเดลในการตั้งค่า › AI

inline-ai-stopped = หยุดแล้ว

inline-ai-not-changed-because-the-answer-b6ad0c4c =
    { $count ->
        [1] ไม่เปลี่ยนแปลง (แท็กหายไป): บรรทัด { $arg1 }
       *[other] ไม่เปลี่ยนแปลง (แท็กหายไป): บรรทัด { $arg1 }
    }

inline-ai-not-changed-because-the-answer-b3a71be3 =
    { $count ->
        [1] ไม่เปลี่ยนแปลง (ผลลัพธ์ว่าง): บรรทัด { $arg1 }
       *[other] ไม่เปลี่ยนแปลง (ผลลัพธ์ว่าง): บรรทัด { $arg1 }
    }

inline-ai-came-back-the-same-line =
    { $count ->
        [1] ไม่มีคำแนะนำให้แก้ไข: บรรทัด { $arg1 }
       *[other] ไม่มีคำแนะนำให้แก้ไข: บรรทัด { $arg1 }
    }

inline-ai-you-edited-line-first-so =
    { $count ->
        [1] ข้ามบรรทัด { $arg1 } เพราะมีการแก้ไขไปก่อนแล้ว
       *[other] ข้ามบรรทัด { $arg1 } เพราะมีการแก้ไขไปก่อนแล้ว
    }

inline-ai-stopped-at-today-s-cost = หยุดเมื่อถึงวงเงินค่าใช้จ่ายของวันนี้

inline-ai-line-failed =
    { $count ->
        [1] บรรทัด { $arg1 } ล้มเหลว: { $arg2 }
       *[other] บรรทัด { $arg1 } ล้มเหลว: { $arg2 }
    }

inline-ai-answer-not-written =
    { $count ->
        [1] เขียนคำตอบลงในบรรทัด { $arg1 } ไม่ได้
       *[other] เขียนคำตอบลงในบรรทัด { $arg1 } ไม่ได้
    }

inline-ai-the-reviewer-didn-t-approve-d37dfff5 =
    { $count ->
        [1] ผู้ตรวจทานไม่อนุมัติบรรทัด { $arg1 } และทำเครื่องหมายว่ายังไม่ยืนยัน
       *[other] ผู้ตรวจทานไม่อนุมัติบรรทัด { $arg1 } และทำเครื่องหมายว่ายังไม่ยืนยัน
    }

inline-ai-the-reviewer-didn-t-approve-2bfbaa73 =
    { $count ->
        [1] ผู้ตรวจทานไม่อนุมัติบรรทัด { $arg1 } ตรวจสอบก่อนคงไว้
       *[other] ผู้ตรวจทานไม่อนุมัติบรรทัด { $arg1 } ตรวจสอบก่อนคงไว้
    }

inline-ai-this-project-s-translator-and = ใช้โมเดลส่วนตัวแทน เชื่อถือโฟลเดอร์โปรเจกต์นี้เพื่อใช้โมเดลผู้แปลและผู้ตรวจทานของโปรเจกต์

inline-ai-line-s-weren-t-sent =
    { $count ->
        [1] ไม่ได้ส่ง 1 บรรทัด
       *[other] ไม่ได้ส่ง { $count } บรรทัด
    }

inline-ai-of-done = เสร็จ { $arg1 } จาก { $arg2 }

inline-ai-stop = หยุด

inline-ai-progress = ความคืบหน้า

inline-ai-retry = ลองอีกครั้ง

inline-ai-open-settings-ai = เปิดการตั้งค่า › AI

inline-ai-result-s =
    { $count ->
        [1] { $arg1 } · 1 ผลลัพธ์
       *[other] { $arg1 } · { $count } ผลลัพธ์
    }

inline-ai-manual = ด้วยตนเอง

inline-ai-discard = ทิ้ง

inline-ai-apply-line = ใช้กับบรรทัด { $arg1 }

inline-ai-out-of-date-you-edited = ล้าสมัย: บรรทัด { $arg1 } ถูกแก้ไขหลังจากส่งไปแล้ว

inline-ai-not-approved-by-the-reviewer = ผู้ตรวจทานไม่อนุมัติ: { $arg1 }

inline-ai-of-ticked-click-a-row = เลือก { $arg1 } จาก { $arg2 } · คลิกแถวเพื่อเลือกในตาราง

inline-ai-apply = นำไปใช้ { $arg1 }
