layers-turn-on-glow-border-or = เปิดเรืองแสง ขอบ หรือเงา

layers-select-the-lines-to-build = เลือกบรรทัดที่จะสร้างชั้นไว้ด้านล่าง

layers-at-most-glow-layer-s =
    { $count ->
        [1] คุณสร้างชั้นเรืองแสงได้สูงสุด 1 ชั้นต่อครั้ง
       *[other] คุณสร้างชั้นเรืองแสงได้สูงสุด { $count } ชั้นต่อครั้ง
    }

layers-a-shadow-can-have-at =
    { $count ->
        [1] เงารองรับสูงสุด 1 ขั้น เลือกจำนวนขั้นให้น้อยลง
       *[other] เงารองรับสูงสุด { $count } ขั้น เลือกจำนวนขั้นให้น้อยลง
    }

layers-that-builds-more-than-line =
    { $count ->
        [1] การตั้งค่านี้จะสร้างเกิน 1 บรรทัด เลือกบรรทัดให้น้อยลง
       *[other] การตั้งค่านี้จะสร้างเกิน { $count } บรรทัด เลือกบรรทัดให้น้อยลง
    }

layers-nothing-to-build-for-the = ไม่มีอะไรให้สร้างสำหรับบรรทัดที่เลือก

layers-builds-line-s-under-line =
    { $count ->
        [1] สร้าง 1 บรรทัดใต้บรรทัด { $arg1 }
       *[other] สร้าง { $count } บรรทัดใต้บรรทัด { $arg1 }
    }

layers-it-moves-up-from-layer = บรรทัดนี้เลื่อนจากชั้น { $arg1 } ขึ้นไปชั้น { $arg2 }

layers-builds-line-s-under-the =
    { $count ->
        [1] สร้าง 1 บรรทัดใต้บรรทัดที่เลือก
       *[other] สร้าง { $count } บรรทัดใต้บรรทัดที่เลือก
    }

layers-each-moves-up-by-the = แต่ละบรรทัดจะเลื่อนขึ้นตามจำนวนชั้นที่สร้างไว้ด้านล่าง

layers-line-s-have-no-border =
    { $count ->
        [1] 1 บรรทัดไม่มีขอบ จึงข้ามส่วนขอบ
       *[other] { $count } บรรทัดไม่มีขอบ จึงข้ามส่วนขอบ
    }

layers-line-s-have-a-shadow =
    { $count ->
        [1] 1 บรรทัดมีเงาน้อยกว่า 1 px จึงข้ามส่วนเงา
       *[other] { $count } บรรทัดมีเงาน้อยกว่า 1 px จึงข้ามส่วนเงา
    }

layers-line-layer-is-shown-with = บรรทัด { $arg1 } (ชั้น { $arg2 }) ซ้อนทับบรรทัด { $arg3 } และอยู่ด้านบน การสร้างชั้นใต้บรรทัด { $arg3 } จะบังบรรทัดนี้

layers-the-layers-can-t-be = สร้างชั้นที่นี่ไม่ได้

layers-build-layers-once-from-blur = เรียกใช้ “ชั้นเบลอและเรืองแสง…” หนึ่งครั้งก่อนเพื่อตั้งค่า

layers-built-layer-line-s =
    { $count ->
        [1] สร้างบรรทัดชั้นแล้ว 1 บรรทัด
       *[other] สร้างบรรทัดชั้นแล้ว { $count } บรรทัด
    }

layers-blur-and-glow-layers = ชั้นเบลอและเรืองแสง

layers-line = บรรทัด

layers-glow = เรืองแสง

layers-blurred-copies-under-each-line = สำเนาเบลอใต้แต่ละบรรทัด

layers-blur = เบลอ

layers-border = ขอบ

layers-colour = สี

layers-alpha = อัลฟา

layers-glow-blur = เบลอเรืองแสง { $arg1 }

layers-glow-border-added-to-the = ขอบเรืองแสง { $arg1 } (เพิ่มจากขอบของบรรทัด)

layers-glow-colour-the-line-s = สีเรืองแสง { $arg1 } (ใช้สีเส้นขอบของบรรทัด)

layers-glow-colour = สีเรืองแสง { $arg1 }

layers-glow-alpha-hex = อัลฟาเรืองแสง { $arg1 } (เลขฐานสิบหก)

layers-remove-glow = ลบเรืองแสง { $arg1 }

layers-add-a-glow-layer = เพิ่มชั้นเรืองแสง

layers-the-border-on-its-own = ชั้นเส้นขอบแยกต่างหาก เบลอแยกจากพื้น

layers-under-the-border = ใต้ขอบ

layers-border-colour = สีเส้นขอบ

layers-transparent = โปร่งใส

layers-a-thin-fill-coloured-border = ขอบบางสีเดียวกับพื้นเพื่อปิดช่องว่างใต้การเบลอ

layers-border-blur = เบลอขอบ

layers-line-s = ของบรรทัด

layers-the-fill-keeps-the-line = พื้นยังคงใช้ค่าเบลอของบรรทัด

layers-hide-the-fill-under-the = ซ่อนพื้นใต้ขอบระหว่างเฟด

layers-fade-transition-ms = ช่วงเปลี่ยนของการเฟด (มิลลิวินาที)

layers-ms = มิลลิวินาที

layers-second-border = ขอบที่สอง

layers-second-border-width = ความหนาขอบที่สอง

layers-second-border-colour-the-line = สีขอบที่สอง (ใช้สีพื้นของบรรทัด)

layers-second-border-colour = สีขอบที่สอง

layers-shadow = เงา

layers-a-3d-shadow-of-stacked = เงา 3D จากสำเนาที่ซ้อนกัน

layers-steps = ขั้น

layers-auto = อัตโนมัติ

layers-auto-one-a-pixel-of = อัตโนมัติ: หนึ่งขั้นต่อระยะเงา 1 พิกเซลของแต่ละบรรทัด

layers-nearest-copy-the-line-s = สีสำเนาใกล้สุด (ใช้สีเงาของบรรทัด)

layers-nearest-copy-colour = สีสำเนาใกล้สุด

layers-farthest-copy-the-line-s = สีสำเนาไกลสุด (ใช้สีเงาของบรรทัด)

layers-farthest-copy-colour = สีสำเนาไกลสุด

layers-nearest-copy-alpha-hex = อัลฟาสำเนาใกล้สุด (เลขฐานสิบหก)

layers-farthest-copy-alpha-hex = อัลฟาสำเนาไกลสุด (เลขฐานสิบหก)

layers-blur-where-a-line-has = ค่าเบลอเริ่มต้นสำหรับบรรทัดที่ไม่ได้กำหนด

layers-preview-on-video = แสดงตัวอย่างบนวิดีโอ

layers-build-layers = สร้างชั้น

layers-cancel = ยกเลิก
