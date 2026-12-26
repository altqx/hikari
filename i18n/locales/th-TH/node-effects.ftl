node-effects-opens-node-effects-with-the = เปิดเอฟเฟกต์โหนดโดยใช้บรรทัดที่เลือกเป็นต้นทางสำหรับกราฟไทป์เซ็ต

node-effects-edits-this-file-s-node = แก้ไขเอฟเฟกต์โหนดของไฟล์นี้บนแคนวาส พร้อมตัวอย่างบนวิดีโอ

node-effects-bypassed-passes-nothing-through = “{ $arg1 }” ถูกข้าม: ไม่ส่งต่อข้อมูลใด

node-effects-bypassed-passes-through = “{ $arg1 }” ถูกข้าม: ส่งต่อ { $arg2 }

node-effects-node-effects = เอฟเฟกต์โหนด

node-effects-minimap = แผนที่ย่อ

node-effects-graph-8163805a = กราฟ

node-effects-graph-6df83d14 = กราฟ: { $arg1 }

node-effects-node = โหนด

node-effects-source-lines = บรรทัดต้นทาง

node-effects-undo = เลิกทำ

node-effects-select-the-lines-a-typesetting = เลือกบรรทัดที่จะใช้รันกราฟไทป์เซ็ต

# A node on the canvas for a screen reader: "Choose, palette: 1 of 1 inputs wired"
node-effects-of-inputs-wired = { $arg1 }, { $arg2 }: เชื่อมต่ออินพุตแล้ว { $arg3 } จาก { $arg4 }

node-effects-that-node-doesn-t-fit = โหนดนั้นแทรกลงในเส้นเชื่อมนี้ไม่ได้

node-effects-add-node-cfb3ebda = เพิ่มโหนด

# The graph's size in the Graph header: "12 nodes · 13 wires"
node-effects-1-node = 1 โหนด

# The node menu's heading when it acts on several nodes: "3 nodes"
node-effects-nodes-c6df613e =
    { $count ->
        [1] 1 โหนด
       *[other] { $count } โหนด
    }

node-effects-1-wire = 1 เส้นเชื่อม

node-effects-wires =
    { $count ->
        [1] 1 เส้นเชื่อม
       *[other] { $count } เส้นเชื่อม
    }

node-effects-fit-the-graph-in-view = ปรับกราฟให้พอดีกับมุมมอง

# The canvas zoom: "100 %"
node-effects-text-b4cc66b3 = { $arg1 } %

# The title a new frame on the node graph gets
node-effects-frame = กรอบ

node-effects-bypassed = ถูกข้าม

node-effects-zoom-out = ซูมออก

node-effects-reset-to-100 = รีเซ็ตเป็น 100 %

node-effects-zoom-in = ซูมเข้า

# Details of the Lua trust bar: the id of the graph's Lua node, e.g. "In this graph, Lua code runs in the node “sweep”."
node-effects-in-this-graph-lua-code-8ac53922 = ในกราฟนี้ โค้ด Lua ทำงานในโหนด “{ $arg1 }”

# Details of the Lua trust bar: the ids of the graph's Lua nodes, joined by ”, “ as in "the nodes “sweep”, “glow”."
node-effects-in-this-graph-lua-code-c723fa3c = ในกราฟนี้ โค้ด Lua ทำงานในโหนด “{ $arg1 }”

node-effects-applying-node-effect = กำลังนำเอฟเฟกต์โหนดไปใช้…

# While Apply runs: %1 the Lines done so far, %n all the Lines it runs on
node-effects-applying-node-effect-of-line =
    { $count ->
        [1] กำลังนำเอฟเฟกต์โหนดไปใช้ · { $arg1 } จาก 1 บรรทัด
       *[other] กำลังนำเอฟเฟกต์โหนดไปใช้ · { $arg1 } จาก { $count } บรรทัด
    }

# While Apply runs: %1 the karaoke Lines done so far, %n all the karaoke Lines it runs on
node-effects-applying-node-effect-of-karaoke =
    { $count ->
        [1] กำลังนำเอฟเฟกต์โหนดไปใช้ · { $arg1 } จาก 1 บรรทัดคาราโอเกะ
       *[other] กำลังนำเอฟเฟกต์โหนดไปใช้ · { $arg1 } จาก { $count } บรรทัดคาราโอเกะ
    }

node-effects-stop = หยุด

node-effects-has-a-problem = มีปัญหา

node-effects-node-name = ชื่อโหนด

node-effects-not-trusted = ไม่ได้รับความเชื่อถือ

node-effects-1-more-output = อีก 1 เอาต์พุต

node-effects-more-outputs =
    { $count ->
        [1] อีก 1 เอาต์พุต
       *[other] อีก { $count } เอาต์พุต
    }

node-effects-fewer-outputs = แสดงเอาต์พุตน้อยลง

node-effects-insert-a-node-here-d7b7673c = แทรกโหนดที่นี่

node-effects-this-file-has-no-node = ไฟล์นี้ยังไม่มีเอฟเฟกต์โหนด

node-effects-this-graph-can-t-be = อ่านกราฟนี้ไม่ได้

node-effects-a-graph-turns-karaoke-lines = กราฟจะสร้างบรรทัดใหม่จากบรรทัดคาราโอเกะ โดยบันทึกเป็นบรรทัดความคิดเห็น และบรรทัดที่สร้างขึ้นจะระบุ “fx” ตามด้วยชื่อกราฟ

node-effects-a-graph-in-a-hss = กราฟจะสร้างบรรทัดใหม่จากบรรทัดคาราโอเกะและบันทึกเป็นบล็อกแยกของตัวเอง บรรทัดคาราโอเกะของคุณจะไม่ถูกแก้ไข และบรรทัดที่สร้างขึ้นจะอัปเดตอัตโนมัติขณะที่คุณแก้ไข

node-effects-new-graph = กราฟใหม่

node-effects-from-a-preset = จากพรีเซ็ต

node-effects-from-the-library = จากไลบรารี

node-effects-number = ตัวเลข

node-effects-text-a933a209 = ข้อความ

node-effects-colour = สี

node-effects-alpha-47ae0306 = อัลฟา

node-effects-time-64d916b3 = เวลา

node-effects-point = จุด

node-effects-tags = แท็ก

node-effects-drawing = ภาพวาด

node-effects-yes-or-no = ใช่หรือไม่

node-effects-units = หน่วย

node-effects-texture = พื้นผิว

# Under the levels field of Texture levels: how many levels it makes and how large each generated Line's drawing is
node-effects-texture-size =
    { $count ->
        [1] 1 ระดับ · { $kilobytes } KB ต่อบรรทัด
       *[other] { $count } ระดับ · { $kilobytes } KB ต่อบรรทัด
    }

# Over the Add node list after a wire is dropped in empty space: "Nodes with a Tags input, for fade › tags"
node-effects-nodes-with-a-input-for = โหนดที่มีอินพุต { $arg1 } สำหรับ { $arg2 } › { $arg3 }

node-effects-recently-added = เพิ่มล่าสุด

node-effects-all = ทั้งหมด

node-effects-maths = คณิตศาสตร์

node-effects-snippets-3f1ec35a = สนิปเพ็ต

node-effects-plugins = ปลั๊กอิน

node-effects-this-project = โปรเจกต์นี้

node-effects-yours = ของคุณ

node-effects-snippets-cae914be = สนิปเพ็ต · { $arg1 }

# Over the Add node list when inserting into a wire: "Nodes that fit sweep › colour → pop › colour"
node-effects-nodes-that-fit = โหนดที่เข้ากับ { $arg1 } › { $arg2 } → { $arg3 } › { $arg4 }

# After a snippet's name in the Add node list, under a heading that already names its library
node-effects-snippet-108a97f0 = สนิปเพ็ต

# After a snippet's name in the Add node list: "Yours · snippet"
node-effects-snippet-7f2dbff2 = { $arg1 } · สนิปเพ็ต

# After a plugin node's name in the Add node list: "Tags · plugin Sparkle"
node-effects-plugin = { $arg1 } · ปลั๊กอิน { $arg2 }

# After a node found only by its description in the Add node list: "Units · in its description"
node-effects-in-its-description = { $arg1 } · ในคำอธิบาย

node-effects-search-nodes-that-fit = ค้นหาโหนดที่เข้ากัน

node-effects-search-nodes-snippets-and-plugins = ค้นหาโหนด สนิปเพ็ต และปลั๊กอิน

node-effects-wired-from = เชื่อมต่อจาก { $arg1 } › { $arg2 }

node-effects-inserts-between-and = แทรกระหว่าง { $arg1 } › { $arg2 } และ { $arg3 } › { $arg4 }

node-effects-result-s-tab-next-category =
    { $count ->
        [0] ไม่พบผลลัพธ์ · Tab: หมวดหมู่ถัดไป
        [1] 1 ผลลัพธ์ · Tab: หมวดหมู่ถัดไป
       *[other] { $count } ผลลัพธ์ · Tab: หมวดหมู่ถัดไป
    }

node-effects-adds-at-the-pointer = เพิ่มที่ตัวชี้

node-effects-adds-at-the-centre = เพิ่มที่กึ่งกลาง

node-effects-nodes-2843924b = โหนด

node-effects-no-node-matches = ไม่มีโหนดที่ตรงกัน

node-effects-no-node-fits-this-wire = ไม่มีโหนดที่เข้ากับเส้นเชื่อมนี้

node-effects-move = ย้าย

node-effects-add = เพิ่ม

node-effects-add-and-keep-open = เพิ่มและเปิดค้างไว้

node-effects-close-1793b949 = ปิด

# A time a node effect took: %1 milliseconds
# ----------
# The preview's Lines and the run's time: "6 lines · 3.8 ms"
node-effects-ms-128e54c8 = { $arg1 } ms

node-effects-not-wired = ไม่ได้เชื่อมต่อ

node-effects-disconnect = ตัดการเชื่อมต่อ

node-effects-choose-a-colour = เลือกสี

node-effects-select-a-node-to-see = เลือกโหนดเพื่อดูช่องตั้งค่า

node-effects-nodes-927e4992 =
    { $count ->
        [1] โหนด { $arg1 } 1 โหนด
       *[other] โหนด { $arg1 } { $count } โหนด
    }

node-effects-is-not-a-node-this = HikariSub ไม่รู้จักโหนด “{ $arg1 }” ซึ่งอาจมาจากเวอร์ชันใหม่กว่า อัปเดต HikariSub หรือลบโหนดออก ช่องค่าและเส้นเชื่อมจะถูกเก็บไว้จนกว่าจะแก้ไข

node-effects-drag-a-value-to-change = ลากค่าเพื่อเปลี่ยน · กด Shift เพื่อปรับละเอียด

node-effects-wired = เชื่อมต่อแล้ว

# The Node panel's heading for the values from the last preview run on a line
node-effects-on-line = บนบรรทัด { $arg1 }

node-effects-from-the-last-run-a = จากการทำงานครั้งล่าสุด · บรรทัดละ { $arg1 }

# An output's wires in the Node panel: "→ fade › tags, emit › tags"
node-effects-text-8288c105 = → { $arg1 }

node-effects-selection = ส่วนที่เลือก

# A node's port in a heading: "pop › scale"
node-effects-text-0a130562 = { $arg1 } › { $arg2 }

node-effects-copy-a99274c1 = คัดลอก

node-effects-cut = ตัด

node-effects-disconnect-all = ตัดการเชื่อมต่อทั้งหมด

node-effects-bypass = ข้าม

node-effects-collapse = ย่อ

node-effects-group = จัดกลุ่ม

node-effects-put-in-a-frame = ใส่ในกรอบ

# Opens the user guide at the node's page: About “Transform”
node-effects-about = เกี่ยวกับ “{ $arg1 }”

node-effects-delete = ลบ

node-effects-add-node-3cc62b1b = เพิ่มโหนด…

node-effects-paste = วาง

node-effects-select-all = เลือกทั้งหมด

node-effects-add-a-frame = เพิ่มกรอบ

node-effects-fit-the-graph = ซูมให้พอดีกับกราฟ

node-effects-zoom-to-100 = ซูม 100 %

# A wire's menu heading: "sweep › colour → pop › colour"
node-effects-text-6294ebef = { $arg1 } → { $arg2 }

node-effects-insert-a-node-here-7c43d2c9 = แทรกโหนดที่นี่…

node-effects-add-a-reroute-point = เพิ่มจุดเปลี่ยนเส้นทาง

# A port's menu heading: "pop › scale · Number"
node-effects-text-185ea33c = { $arg1 } · { $arg2 }

node-effects-connect-to = เชื่อมต่อไปยัง…

node-effects-connect-from = เชื่อมต่อจาก…

# Sets an input's field back to its default: "Reset to 100"
node-effects-reset-to = รีเซ็ตเป็น { $arg1 }

# A check row in an input's menu: edit the input's value on the node's card
node-effects-show-on-the-node = แสดงบนโหนด

node-effects-search-inputs = ค้นหาอินพุต

node-effects-search-outputs = ค้นหาเอาต์พุต

node-effects-no-input-can-take-this = ไม่มีอินพุตที่เข้ากันได้สำหรับเอาต์พุตนี้

node-effects-no-output-can-feed-this = ไม่มีเอาต์พุตที่เข้ากันได้สำหรับอินพุตนี้

# Removes the frame but keeps the nodes in it
node-effects-delete-the-frame = ลบกรอบ

node-effects-values-from-the-last-run = เลือกโหนดเดียวเพื่อตรวจสอบค่าจากการทำงานครั้งล่าสุด

node-effects-problems-266ce18e = ปัญหา

node-effects-name = ชื่อ

node-effects-fields = ช่องค่า

node-effects-mixed = หลายค่า

# Read out by screen readers for a Node panel field whose value isn't the node's default
node-effects-changed-from-the-default = เปลี่ยนจากค่าเริ่มต้น

node-effects-reset-to-the-default = รีเซ็ตเป็นค่าเริ่มต้น

# Under a Random node's seed: its numbers also depend on the graph's seed
node-effects-graph-seed = + ค่าตั้งต้นกราฟ { $arg1 }

# Selects and centres the node a wired input comes from
node-effects-go-to = ไปยัง “{ $arg1 }”

node-effects-default = ค่าเริ่มต้น

# The axis after a point's coordinate in the Node panel
node-effects-x = x

node-effects-y = y

node-effects-pick-on-the-video = เลือกบนวิดีโอ

node-effects-alpha-103424a1 = อัลฟา { $arg1 }

node-effects-time-a3f45c76 = เวลา { $arg1 }

node-effects-lua-code = โค้ด Lua

node-effects-value-77936790 = ค่า { $arg1 }

node-effects-remove-value = ลบค่า { $arg1 }

node-effects-add-value = เพิ่มค่า

# A field's range in the Node panel, and the refusal of a smaller value: "At least 1"
node-effects-at-least = อย่างน้อย { $arg1 }

# A field's range in the Node panel, and the refusal of a larger value: "At most 400"
node-effects-at-most = ไม่เกิน { $arg1 }

# A refused value in the Node panel: "Between 10 and 400"
node-effects-between-and = ระหว่าง { $arg1 } ถึง { $arg2 }

# A unit after a number in the Node panel: pixels
node-effects-px = px

# A unit after a karaoke time in the Node panel: centiseconds
node-effects-cs = cs

# The unit after a time in the Node panel: milliseconds
node-effects-ms-22ac97cf = ms

# Placeholder in Move's optional Lua path expression field
node-effects-lua-e-g-u-x = Lua เช่น u.x + t * 80, u.y

node-effects-enter-a-number = ป้อนตัวเลข

node-effects-enter-a-whole-number = ป้อนจำนวนเต็ม

node-effects-enter-alpha-values-0-255 = ป้อนค่าอัลฟา 0–255 และเวลาเป็น ms

node-effects-enter-x-and-y-as = ป้อน X และ Y เป็นตัวเลข

node-effects-enter-a-colour-as-rrggbb = ป้อนสีในรูปแบบ #RRGGBB

# A refused path list in the Node panel's Move node
node-effects-enter-at-least-two-points = ป้อนอย่างน้อยสองจุดในรูปแบบ x1, y1, x2, y2…

# Approximate smoothing window in video frames beside Audio peaks' Smoothing field: "≈ 2 frames"
node-effects-frame-s =
    { $count ->
        [1] ≈ 1 เฟรม
       *[other] ≈ { $count } เฟรม
    }

node-effects-enter-a-name = ป้อนชื่อ

node-effects-use-only-letters-digits-and = ใช้ได้เฉพาะตัวอักษร ตัวเลข _ และ -

# A refused node name: “fade” is the name another node has
node-effects-another-node-is-called = มีโหนดอื่นชื่อ “{ $arg1 }” แล้ว

node-effects-new-seed = สุ่มค่าตั้งต้นใหม่

node-effects-x-position = ตำแหน่ง X

node-effects-y-position = ตำแหน่ง Y

node-effects-outputs = เอาต์พุต

node-effects-not-run-the-graph-has = ไม่ได้รัน: กราฟมีปัญหา

node-effects-not-run-the-file-s = ไม่ได้รัน: โค้ด Lua ของไฟล์ไม่ได้รับความเชื่อถือ

node-effects-no-values-this-node-didn = ไม่มีค่า: โหนดนี้ไม่ได้ทำงานบนบรรทัดนี้

# A node's timing beside "On line 46": "from the last run · 0.3 ms a line"; an Emit says how many lines it wrote
node-effects-wrote-lines-in-on-the =
    { $count ->
        [1] เขียน 1 บรรทัดใน { $arg1 } จากการทำงานครั้งล่าสุด
       *[other] เขียน { $count } บรรทัดใน { $arg1 } จากการทำงานครั้งล่าสุด
    }

node-effects-1-line = 1 บรรทัด

node-effects-lines =
    { $count ->
        [1] 1 บรรทัด
       *[other] { $count } บรรทัด
    }

node-effects-preview-on-the-video = ดูตัวอย่างบนวิดีโอ

node-effects-loop-the-line = เล่นวนบรรทัดนี้

node-effects-preview = ตัวอย่าง

node-effects-preview-on-line = ตัวอย่างบนบรรทัด { $arg1 }

# Writes the PlayRes the preview uses into a file that has none; %1×%2 is the size
node-effects-set-to = ตั้งเป็น { $arg1 }×{ $arg2 }

node-effects-kept-from-the-last-run = คงไว้จากการทำงานครั้งล่าสุดที่สำเร็จ

node-effects-no-lines-to-preview-on = ไม่มีบรรทัดสำหรับดูตัวอย่าง เลือกบรรทัดในตาราง แล้วเลือก คำบรรยาย › กราฟไทป์เซ็ต… เพื่อเริ่มต้น

node-effects-no-karaoke-line-of-this = ไม่มีบรรทัดคาราโอเกะที่ตรงกับสไตล์ของกราฟนี้สำหรับดูตัวอย่าง

node-effects-nothing-runs-until-you-trust = จะไม่มีสิ่งใดทำงานจนกว่าคุณจะเชื่อถือโค้ด Lua ของไฟล์นี้ เลือก ตัวอย่าง ด้านบนเพื่ออนุญาต

node-effects-no-preview-the-graph-has = ไม่มีตัวอย่าง: กราฟมีปัญหา

node-effects-the-graph-writes-no-lines = กราฟนี้ไม่ได้สร้างผลลัพธ์สำหรับบรรทัด { $arg1 }

# Which karaoke lines the graph applies to: "24 karaoke lines, Default" or "24 karaoke lines, all styles"
node-effects-1-karaoke-line = 1 บรรทัดคาราโอเกะ

node-effects-karaoke-lines =
    { $count ->
        [1] 1 บรรทัดคาราโอเกะ
       *[other] { $count } บรรทัดคาราโอเกะ
    }

node-effects-all-styles-3d46a9d8 = ทุกสไตล์

node-effects-chosen-line-s =
    { $count ->
        [1] บรรทัดที่เลือกไว้ 1 บรรทัด
       *[other] บรรทัดที่เลือกไว้ { $count } บรรทัด
    }

# References the file keeps to chosen Lines that match no Line any more
node-effects-chosen-line-s-weren-t =
    { $count ->
        [1] ไม่พบบรรทัดที่เลือกไว้ 1 บรรทัด
       *[other] ไม่พบบรรทัดที่เลือกไว้ { $count } บรรทัด
    }

# Chosen Lines that a gradient, layers, frames or motion of the .hss already makes Lines from
node-effects-chosen-lines-with-an-effect =
    { $count ->
        [1] บรรทัดที่เลือกไว้ 1 บรรทัดมีเอฟเฟกต์หรือการเคลื่อนไหวอยู่แล้วและจะถูกข้าม
       *[other] บรรทัดที่เลือกไว้ { $count } บรรทัดมีเอฟเฟกต์หรือการเคลื่อนไหวอยู่แล้วและจะถูกข้าม
    }

node-effects-text-actor-or-time = ข้อความ ผู้พูด หรือเวลา

node-effects-chosen = ที่เลือกไว้

node-effects-show = แสดง

# Ticks every Line of the Style the list shows, such as "Choose all Sign"
node-effects-choose-all-766aaa84 = เลือกทั้งหมด

node-effects-choose-all-8a2a5b8c = เลือก { $arg1 } ทั้งหมด

node-effects-clear = ล้าง

node-effects-use-the-grid-s-selection = ใช้ส่วนที่เลือกในตาราง

node-effects-1-selected-line = บรรทัดที่เลือก 1 บรรทัด

node-effects-selected-lines =
    { $count ->
        [1] บรรทัดที่เลือก 1 บรรทัด
       *[other] บรรทัดที่เลือก { $count } บรรทัด
    }

node-effects-line-e77fc286 = บรรทัด { $arg1 }, { $arg2 }

node-effects-line-1024d166 = บรรทัด { $arg1 }

node-effects-pick-or-add-a-graph = เลือกหรือสร้างกราฟเพื่อดูบรรทัดคาราโอเกะเป้าหมาย

node-effects-no-graph = ไม่มีกราฟ

node-effects-style = สไตล์

node-effects-all-styles-47cacef4 = ทุกสไตล์

node-effects-seed = ค่าตั้งต้นสุ่ม

node-effects-no-problems = ไม่มีปัญหา

node-effects-1-problem = 1 ปัญหา

node-effects-problems-0b2e6b50 =
    { $count ->
        [1] 1 ปัญหา
       *[other] { $count } ปัญหา
    }

node-effects-apply-stopped-with-a-problem = หยุดการนำไปใช้เนื่องจากมีปัญหา ไม่มีการเปลี่ยนแปลงใด

# After Apply: %n the Lines written, %1 the karaoke Lines they came from, %2 the run's time
node-effects-applied-lines-from-in =
    { $count ->
        [1] นำไปใช้แล้ว: 1 บรรทัดจาก { $arg1 } ใน { $arg2 }
       *[other] นำไปใช้แล้ว: { $count } บรรทัดจาก { $arg1 } ใน { $arg2 }
    }

node-effects-apply = นำไปใช้

node-effects-apply-to-every-karaoke-line = นำไปใช้กับทุกบรรทัดคาราโอเกะ

node-effects-apply-options = ตัวเลือกการนำไปใช้

node-effects-leave-node-effects = ออกจากเอฟเฟกต์โหนด

node-effects-this-graph-was-saved-by = กราฟนี้ถูกบันทึกโดย HikariSub เวอร์ชันใหม่กว่าจึงเปิดแบบอ่านอย่างเดียว อัปเดต HikariSub เพื่อแก้ไข

node-effects-rename-194fe08b = เปลี่ยนชื่อ…

node-effects-duplicate = ทำซ้ำ

node-effects-save-to-the-library = บันทึกลงไลบรารี

node-effects-replace-in-this-project-s = แทนที่ “{ $arg1 }” ในไลบรารีของโปรเจกต์นี้หรือไม่?

node-effects-replace-in-your-library = แทนที่ “{ $arg1 }” ในไลบรารีของคุณหรือไม่?

node-effects-replace = แทนที่

# Opens Source lines; %n is how many Lines the graph runs on
node-effects-sources-chosen-line-s =
    { $count ->
        [1] ต้นทาง: บรรทัดที่เลือกไว้ 1 บรรทัด
       *[other] ต้นทาง: บรรทัดที่เลือกไว้ { $count } บรรทัด
    }

node-effects-the-file-changed-while-applying = ไฟล์เปลี่ยนไประหว่างนำไปใช้ ไม่ได้เขียนข้อมูลใด

node-effects-apply-again = นำไปใช้อีกครั้ง

node-effects-apply-to-the-chosen-lines = นำไปใช้กับบรรทัดที่เลือกไว้

node-effects-dismiss = ปิด

node-effects-keeps-a-copy-of-this = บันทึกสำเนาไว้ในโฟลเดอร์ผู้ใช้ของคุณเพื่อนำกลับมาใช้ในไฟล์อื่น

node-effects-keeps-a-copy-in-the = บันทึกสำเนาไว้ในโฟลเดอร์ .hikari ของโปรเจกต์เพื่อแชร์กับทุกคนที่เปิดโปรเจกต์นี้

node-effects-export-as-template-lines = ส่งออกเป็นบรรทัดเทมเพลต

node-effects-adds-template-lines-after-the = เพิ่มบรรทัดเทมเพลตคาราโอเกะต่อจากบรรทัดกราฟเพื่อสร้างเอฟเฟกต์นี้ซ้ำใน Aegisub

node-effects-delete-graph = ลบกราฟ

node-effects-removes-the-graph-line-and = ลบบรรทัดกราฟและบรรทัดที่สร้างขึ้น คุณสามารถเลิกทำได้

node-effects-removes-the-graph-and-its-lines = ลบกราฟและบรรทัดที่สร้างขึ้น คุณสามารถเลิกทำได้

node-effects-runs-on-every-karaoke-line = ทำงานกับทุกบรรทัดคาราโอเกะในสไตล์ของกราฟนี้ ไม่ว่าจะเลือกไว้หรือไม่

node-effects-apply-to-the-selected-lines = นำไปใช้กับบรรทัดที่เลือก

# Heads the node effects' problems list; %n is how many problems the graph has
node-effects-problem-s-apply-waits-until =
    { $count ->
        [1] 1 ปัญหา · การนำไปใช้จะรอจนกว่าจะแก้ไข
       *[other] { $count } ปัญหา · การนำไปใช้จะรอจนกว่าจะแก้ไข
    }

# Heads the node effects' problems list when there are only non-blocking warnings; %n is how many
node-effects-problem-s =
    { $count ->
        [1] 1 ปัญหา
       *[other] { $count } ปัญหา
    }

node-effects-more-options = ตัวเลือกเพิ่มเติม

node-effects-only-the-lines-selected-in = สร้างใหม่เฉพาะบรรทัดที่เลือกในบรรทัดต้นทาง บรรทัดอื่นจะคงผลลัพธ์เดิมไว้

node-effects-select-lines-in-source-lines = เลือกบรรทัดใน “บรรทัดต้นทาง” ก่อน

node-effects-select-karaoke-lines-in-source = เลือกบรรทัดคาราโอเกะใน “บรรทัดต้นทาง” ก่อน

node-effects-apply-to-the-line-at = นำไปใช้กับบรรทัดที่หัวเล่น

node-effects-these-nodes-have-no-form = โหนดเหล่านี้ไม่มีรูปแบบเทียบเท่าในเทมเพลตคาราโอเกะ จึงส่งออกกราฟไม่ได้:

node-effects-graph-name = ชื่อกราฟ

node-effects-cancel = ยกเลิก

node-effects-rename-6e69cb43 = เปลี่ยนชื่อ

# Tooltip on the video preview badge; %1 is the bound key, such as ""
node-effects-compare-with-the-source-e7ec67de = เปรียบเทียบกับต้นทาง ({ $arg1 })

node-effects-compare-with-the-source-d5cd1eb2 = เปรียบเทียบกับต้นทาง

node-effects-source = ต้นทาง

# Over the video while comparing with the source: %1 is "Source", %2 is the line number
node-effects-line-e6f3ab74 = { $arg1 } · บรรทัด { $arg2 }

# Over the video: the node effects' preview has no source line chosen, or none at the playhead; %1 is "Preview"
node-effects-no-source-line-here = { $arg1 } · ไม่มีบรรทัดต้นทางที่นี่

# Over the video: the node effects' preview waits until the file's Lua is trusted; %1 is "Preview"
node-effects-off-until-you-trust-this = { $arg1 } ปิดอยู่จนกว่าคุณจะเชื่อถือไฟล์นี้

# Over the video: the graph has problems and no earlier run worked; %1 is "Preview"
node-effects-fix-the-problems-to-see = { $arg1 } · แก้ไขปัญหาเพื่อดูตัวอย่าง

# Over the video: the file has no PlayRes, and Apply writes this size with the lines; %1 is "Preview", %2×%3 the size
node-effects-no-script-resolution-apply-sets = { $arg1 } · ไม่มีความละเอียดสคริปต์ · นำไปใช้จะตั้งเป็น { $arg2 }×{ $arg3 }

# Over the video: %1 is "Preview", then the node effects' preview of Line %2, %3 "not applied" or "last run that worked"
node-effects-line-570a0075 = { $arg1 } · บรรทัด { $arg2 } · { $arg3 }

node-effects-last-run-that-worked = การทำงานครั้งล่าสุดที่สำเร็จ

node-effects-not-applied = ยังไม่ได้นำไปใช้

# In a .hss file, where a graph has no Apply: its lines follow every edit
node-effects-applied-as-you-edit = นำไปใช้ตามที่คุณแก้ไข

node-effects-yes = ใช่

node-effects-no = ไม่

node-effects-value-e1c81c0d = ค่า

node-effects-there-is-no-graph-to = ไม่มีกราฟให้เชื่อมต่อ

node-effects-a-can-t-connect-to = { $arg1 } เชื่อมต่อกับอินพุต { $arg2 } ไม่ได้

node-effects-a-node-can-t-take = โหนดรับเอาต์พุตของตัวเองไม่ได้

node-effects-that-port-doesn-t-exist = ไม่มีพอร์ตนั้น

node-effects-that-wire-would-make-a = เส้นเชื่อมนั้นจะทำให้เกิดวงวน

node-effects-gradient-strips = แถบไล่สี

node-effects-each-line-cut-into-eight = ตัดแต่ละบรรทัดเป็นแปดแถบไล่สีจากชมพูไปฟ้า

node-effects-ring-of-copies = วงสำเนา

node-effects-eight-copies-of-each-syllable = วางสำเนาแปดชิ้นของแต่ละพยางค์แบบหมุนเรียงเป็นวงกลมขณะที่ถูกร้อง

node-effects-particle-burst = อนุภาคระเบิด

node-effects-twelve-copies-of-each-syllable = กระจายสำเนาสิบสองชิ้นที่ค่อยๆ จางหายของแต่ละพยางค์ออกไปในทิศทางสุ่ม

node-effects-audio-pulse = จังหวะเสียง

node-effects-each-syllable-grows-with-how = ปรับขนาดแต่ละพยางค์ตามความดังของเสียงขณะที่ถูกร้อง ต้องเปิดเสียงไว้

node-effects-highlight-flashes = แฟลชไฮไลต์

node-effects-an-outline-flashes-on-each = กะพริบเส้นขอบบนแต่ละพยางค์สำหรับทุกไฮไลต์ คล้ายตัวปรับแต่ง multi ของตัวประมวลผลเทมเพลต

node-effects-paint-and-cloud = แต้มสีและเมฆ

node-effects-syllables-marked-paint-fill-from = พยางค์ที่ทำเครื่องหมาย {"{"}\-paint{"}"} จะไล่สีจากแดงเป็นขาว ส่วน {"{"}\-cloud{"}"} จะลอยขึ้นและเบลอ ที่เหลืออยู่กับที่

node-effects-shake = สั่นไหว

node-effects-one-line-per-frame-step = สร้างหนึ่งบรรทัดต่อขั้นเฟรม โดยเยื้องตำแหน่งแบบสุ่มภายในแอมพลิจูดที่เลือก

node-effects-typewriter = พิมพ์ดีด

node-effects-each-character-appears-after-the = แสดงทีละอักขระ (ตามกลุ่มกราฟีม) จนจบบรรทัด

node-effects-fade-by-letter = ค่อยๆ ปรากฏทีละตัวอักษร

node-effects-each-character-fades-in-after = ทำให้แต่ละอักขระค่อยๆ ปรากฏขึ้นทีละตัวต่อเนื่องกัน

node-effects-wobble = โยกคลื่น

node-effects-the-characters-rise-and-fall = เคลื่อนอักขระขึ้นลงเป็นคลื่น หนึ่งบรรทัดต่ออักขระและขั้นเฟรม

node-effects-bounce = เด้ง

node-effects-each-character-jumps-up-after = เด้งแต่ละอักขระขึ้นตามลำดับแล้วตกลงมาบางส่วน คล้าย myaa.Bounce

node-effects-focus-lines = เส้นโฟกัส

node-effects-spikes-at-random-angles-around = วาดเส้นแหลมในมุมสุ่มรอบบรรทัด โดยวาดใหม่ทุกขั้นเฟรม

node-effects-grain = เกรน

node-effects-random-characters-in-the-grain = ซ้อนอักขระสุ่มสองสีในแบบอักษร Grain ทับแต่ละตัวอักษร ต้องมีแบบอักษร Grain

node-effects-chromatic-aberration = ความคลาดสี

node-effects-two-coloured-copies-offset-either = วางสำเนาสองสีเยื้องกันไว้ทั้งสองด้านหลังบรรทัด

node-effects-random-move = เคลื่อนที่แบบสุ่ม

node-effects-the-line-moves-from-its = เคลื่อนบรรทัดไปยังจุดสุ่มภายในระยะที่เลือก

node-effects-karaoke-to-alpha = คาราโอเกะเป็นอัลฟา

node-effects-each-syllable-appears-at-its = แสดงแต่ละพยางค์ตามเวลาคาราโอเกะและคงแสดงไว้จนจบบรรทัด

node-effects-deleted-node-s =
    { $count ->
        [1] ลบ 1 โหนดแล้ว
       *[other] ลบ { $count } โหนดแล้ว
    }

node-effects-a-graph-name-can-t = ชื่อกราฟต้องไม่ว่าง ไม่ขึ้นต้นหรือลงท้ายด้วยช่องว่าง ไม่ลงท้ายด้วยจุด และไม่มีคำว่า “karaoke”, เครื่องหมายจุลภาค, อัญประกาศคู่, อักขระควบคุม หรือ / \ : * ? < > |

node-effects-another-graph-in-this-file = มีกราฟอื่นในไฟล์นี้ใช้ชื่อนั้นแล้ว

node-effects-copy-dbdb9455 = สำเนา { $arg1 }

# Shown in the Node effects mode bar after exporting a graph containing a Build node; %n is the number of template lines added
node-effects-exported-template-line-s-text =
    { $count ->
        [1] ส่งออก 1 บรรทัดเทมเพลตแล้ว ข้อความถูกวัดด้วยแบบอักษรของ HikariSub ใน Aegisub ชิ้นส่วนอาจวางต่างไปเล็กน้อย
       *[other] ส่งออก { $count } บรรทัดเทมเพลตแล้ว ข้อความถูกวัดด้วยแบบอักษรของ HikariSub ใน Aegisub ชิ้นส่วนอาจวางต่างไปเล็กน้อย
    }

node-effects-deleted = ลบ “{ $arg1 }” แล้ว

node-effects-deleted-and-its-line-s =
    { $count ->
        [1] ลบ “{ $arg1 }” และบรรทัดที่สร้างขึ้น 1 บรรทัดแล้ว
       *[other] ลบ “{ $arg1 }” และบรรทัดที่สร้างขึ้น { $count } บรรทัดแล้ว
    }

node-effects-karaok-templates = เทมเพลต karaOK

node-effects-uses-karaok-template-syntax-runs = ใช้ไวยากรณ์เทมเพลต karaOK ทำงานได้ใน HikariSub ส่วนใน Aegisub ต้องใช้ตัวประมวลผลเทมเพลต karaOK

node-effects-aegisub-3-2-2-templates = เทมเพลต Aegisub 3.2.2

node-effects-text-outlines = เส้นโครงร่างข้อความ

node-effects-each-syllable-is-drawn-as = แปลงแต่ละพยางค์เป็นเส้นโครงร่างเวกเตอร์แบบกลวงที่หนาขึ้นขณะที่ถูกร้อง

node-effects-striped-letters = ตัวอักษรลายทาง

node-effects-each-syllable-s-letters-are = หั่นตัวอักษรของแต่ละพยางค์เป็นแถบแนวนอนบางๆ ที่ค่อยๆ ปรากฏขึ้นขณะที่ถูกร้อง

node-effects-noise-fill = เติมสีนอยส์

node-effects-noise-fill-summary = เติมข้อความของแต่ละบรรทัดด้วยนอยส์สี่เฉดแบบนุ่มนวลจากฟ้าถึงขาว หนึ่งบรรทัดต่อเฉด

node-effects-striped-text = ข้อความลายทาง

node-effects-striped-text-summary = เติมข้อความของแต่ละบรรทัดด้วยแถบเฉียงสองสี หนึ่งบรรทัดต่อสี

node-effects-for-karaoke-lines = สำหรับบรรทัดคาราโอเกะ

node-effects-for-selected-lines = สำหรับบรรทัดที่เลือก

node-effects-step-down = ลดทีละขั้น

node-effects-step-up = เพิ่มทีละขั้น

node-effects-manage-library-db06d733 = จัดการไลบรารี…

node-effects-manage-library-af352ef4 = จัดการไลบรารี

node-effects-delete-from-the-library-83750e71 = ลบออกจากไลบรารี

node-effects-delete-from-the-library-691a8b98 = ลบ “{ $arg1 }” ออกจากไลบรารีหรือไม่?

node-effects-files-that-use-it-keep = ไฟล์ที่ใช้กราฟนี้จะเก็บสำเนาของตัวเองไว้

node-effects-this-project-already-has-rename = โปรเจกต์นี้มี “{ $arg1 }” อยู่แล้ว เปลี่ยนชื่อกราฟใดกราฟหนึ่งก่อนย้าย

node-effects-yours-already-has-rename-one = ไลบรารีของคุณมี “{ $arg1 }” อยู่แล้ว เปลี่ยนชื่อกราฟใดกราฟหนึ่งก่อนย้าย

node-effects-saved-graphs = กราฟที่บันทึกไว้

node-effects-move-to-yours = ย้ายไปยังของคุณ

node-effects-move-to-project = ย้ายไปยังโปรเจกต์

node-effects-close-6ea9454a = ปิด

node-effects-saved-to-this-project-s = บันทึกลงในไลบรารีของโปรเจกต์นี้แล้ว

node-effects-saved-to-your-library = บันทึกลงในไลบรารีของคุณแล้ว

node-effects-couldn-t-save-to-the = บันทึก “{ $arg1 }” ลงในไลบรารีไม่ได้

node-effects-couldn-t-move = ย้าย “{ $arg1 }” ไม่ได้

node-effects-another-graph-in-this-library = มีกราฟอื่นในไลบรารีนี้ใช้ชื่อนั้นแล้ว

node-effects-saved-in-this-project-s =
    { $count ->
        [1] บันทึกไว้ในไลบรารีของโปรเจกต์นี้ แทรก 1 โหนดเป็นกลุ่มเดียว
       *[other] บันทึกไว้ในไลบรารีของโปรเจกต์นี้ แทรก { $count } โหนดเป็นกลุ่มเดียว
    }

node-effects-saved-in-your-library-its =
    { $count ->
        [1] บันทึกไว้ในไลบรารีของคุณ แทรก 1 โหนดเป็นกลุ่มเดียว
       *[other] บันทึกไว้ในไลบรารีของคุณ แทรก { $count } โหนดเป็นกลุ่มเดียว
    }

# %1 is the plugin's name
node-effects-from-the-plugin-its-node =
    { $count ->
        [1] จากปลั๊กอิน { $arg1 } แทรก 1 โหนดเป็นกลุ่มเดียว
       *[other] จากปลั๊กอิน { $arg1 } แทรก { $count } โหนดเป็นกลุ่มเดียว
    }

node-effects-frame-title = ชื่อกรอบ

node-effects-tag = แท็ก { $arg1 }

node-effects-show-as-input = แสดงเป็นอินพุต

node-effects-remove-tag = ลบแท็ก { $arg1 }

node-effects-left = ซ้าย

node-effects-top = บน

node-effects-right = ขวา

node-effects-bottom = ล่าง

node-effects-drawing-commands = คำสั่งภาพวาด

node-effects-add-a-tag = เพิ่มแท็ก

node-effects-lua-nodes-run-without-a-complete = โหนด Lua ทำงานโดยไม่มีแซนด์บ็อกซ์สมบูรณ์บนระบบนี้: { $arg1 }

node-effects-image-cannot-export = ส่งออกเป็นบรรทัดเทมเพลตไม่ได้: ตัวประมวลผลเทมเพลตอ่านไฟล์รูปภาพไม่ได้
