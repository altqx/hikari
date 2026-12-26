nodes-for-each = วนซ้ำแต่ละหน่วย

nodes-repeat = วนซ้ำ

nodes-each-unit-count-times-j = แต่ละหน่วยจำนวน `count` ครั้ง โดย j นับจาก 1 ถึง count

nodes-frames = เฟรม

nodes-unit-info = ข้อมูลหน่วย

nodes-each-unit-of-every-karaoke = แต่ละหน่วยของทุกบรรทัดคาราโอเกะที่กราฟนำไปใช้: ตัวบรรทัดเอง พยางค์ อักขระ หรือฟุริงานะ สามารถข้ามหน่วยว่าง (ไม่มีระยะเวลาหรือมีเฉพาะช่องว่าง) ได้

nodes-each-unit-once-per-step = แต่ละหน่วยหนึ่งครั้งต่อขั้นเวลาตั้งแต่ `start` ถึง `end` (หน่วย ms สัมบูรณ์) หากไม่ระบุจะใช้ช่วงเวลาของหน่วยนั้นเอง

nodes-number = ตัวเลข

nodes-a-number = ตัวเลข

nodes-text = ข้อความ

nodes-a-text = สตริงข้อความ

nodes-colour = สี

nodes-a-colour = สี

nodes-point = จุด

nodes-a-point-from-its-coordinates = จุดจากพิกัดของมัน

nodes-choose = เลือกค่า

nodes-one-of-a-list-of = เลือกค่าจากรายการตามดัชนีเริ่มที่ 1 (วนกลับเมื่อเกินท้ายรายการ)

nodes-calculate = คำนวณ

nodes-compare = เปรียบเทียบ

nodes-whether-a-stands-in-that = ตรวจสอบว่า a และ b ตรงตามการเปรียบเทียบที่เลือกหรือไม่

nodes-progress = ความคืบหน้า

nodes-how-far-index-is-through = ตำแหน่งแบบปรับมาตรฐานของ index ภายใน count (0 ถึง 1) พร้อมการผ่อนจังหวะเพิ่มเติมได้

nodes-random = สุ่ม

nodes-a-seeded-random-number-from = ตัวเลขสุ่มแบบมีค่าตั้งต้นตั้งแต่ min ถึง max โดยเพิ่มทีละ step จาก min เมื่อ step มากกว่า 0 ค่าตั้งต้นกราฟ โหนด และขอบเขตเดียวกันจะให้เลขเดิมทุกครั้งและทุกแพลตฟอร์ม

nodes-retime = จัดเวลาใหม่

nodes-a-line-s-start-and = คำนวณเวลาเริ่มต้นและเวลาสิ้นสุดเหมือน retime(mode, start_offset, end_offset) ของตัวประมวลผลเทมเพลต

nodes-several-tags = หลายแท็ก

nodes-move-after-before-with-its = ต่อ \move หลัง `before` พร้อมเวลาเมื่อกำหนดเวลา หรือเคลื่อนชิ้นส่วนผ่านเงาภายใน Build

nodes-how-loud-the-audio-is = วัดความดังเสียงตลอดช่วงหน่วย (หรือตั้งแต่ Start ถึง End เป็น ms) Level คือแอมพลิจูดสูงสุด (0 ถึง 1) ส่วน Low และ High คือค่าต่ำสุดและสูงสุด (−1 ถึง 1) คืนค่า 0 เมื่อไม่มีเสียง

nodes-the-units-of-the-current = รวมหน่วยของบรรทัดปัจจุบันเป็นบรรทัดเดียว: แท็กของแต่ละหน่วยตามด้วยข้อความ (ค่าเริ่มต้นคือข้อความของหน่วยเอง)

nodes-one-line-per-unit-the = หนึ่งบรรทัดต่อหน่วย: บรรทัดต้นทางพร้อมเวลา ชั้น แท็ก และข้อความ (หรือภาพวาด) ที่กำหนด โดยมีเอฟเฟกต์เป็น “fx <graph name>” เวลาที่ไม่ได้เชื่อมจะใช้จากบรรทัดต้นทาง ลำดับบรรทัดตามตัวประมวลผลเทมเพลต: หน่วยบรรทัดก่อน ตามด้วยพยางค์ แล้วตามด้วย `order`

nodes-a-graph-inside-a-node = กราฟภายในโหนด อินพุตคือพอร์ตของอินพุตกลุ่ม และเอาต์พุตคือพอร์ตของเอาต์พุตกลุ่ม

nodes-lua-code-run-in-the = รันโค้ด Lua ในตัวช่วยสคริปต์อัตโนมัติหนึ่งครั้งต่อบรรทัด (ต้องเชื่อถือ Lua ของเอกสารก่อน) อ่านอินพุตเป็นตัวแปรโกลบอลและเขียนเอาต์พุตลงตัวแปรโกลบอล ไม่มีฟังก์ชันสุ่มให้

nodes-the-first-step-s-start = จุดเริ่มต้นของขั้นแรก (ค่าว่างจะใช้จุดเริ่มต้นของหน่วย)

nodes-the-last-step-s-end = จุดสิ้นสุดของขั้นสุดท้าย (ค่าว่างจะใช้จุดสิ้นสุดของหน่วย)

nodes-the-values-type = ชนิดของค่า

nodes-added-to-the-graph-s-51f1fea7 = บวกเพิ่มเข้ากับค่าตั้งต้นของกราฟ

nodes-the-templater-s-retime-mode = โหมด retime ของตัวประมวลผลเทมเพลต

nodes-when-it-starts-from-the = เวลาที่เริ่ม นับจากจุดเริ่มต้นของบรรทัด

nodes-the-unit-s-text-while-6ff94710 = ข้อความสำรองของหน่วยเมื่อไม่ได้เชื่อม: ข้อความธรรมดา พร้อมแท็ก หรือไม่มีข้อความ

nodes-write-the-line = เขียนบรรทัดหรือไม่

nodes-its-layer = ชั้นของบรรทัด

nodes-the-unit-s-text-while-6fd78121 = ข้อความสำรองของหน่วยเมื่อไม่ได้เชื่อมข้อความหรือภาพวาด: ข้อความธรรมดา พร้อมแท็ก หรือไม่มีข้อความ

nodes-stagger = เหลื่อมเวลา

nodes-clip-gradient = ไล่สีด้วยคลิป

nodes-each-unit-once-per-strip = แต่ละหน่วยหนึ่งครั้งต่อแถบของกรอบข้อความ เรียงข้างกันในแนวนอนหรือซ้อนกันในแนวตั้ง: สี่เหลี่ยม \clip ของแถบ (พิกเซลจำนวนเต็ม ขอบชิดกัน) และสีตามแนวไล่สี

nodes-array = อาร์เรย์

nodes-each-unit-once-per-copy = ทำซ้ำแต่ละหน่วยเป็นตาราง วงกลม หรือเรียงสม่ำเสมอตามเส้นทางจากตำแหน่งของหน่วย มุมมีหน่วยเป็นองศา (เหมือน \frz)

nodes-particles = อนุภาค

nodes-each-unit-once-per-particle = กระจายสำเนาของแต่ละหน่วยแบบสุ่มภายในสี่เหลี่ยมหรือวงรีที่มีจุดศูนย์กลางที่หน่วยนั้น ให้ผลเหมือนเดิมทุกครั้งและทุกแพลตฟอร์มเมื่อค่าตั้งต้นและบรรทัดเหมือนเดิม

nodes-highlights = ไฮไลต์

nodes-each-syllable-or-character-once = แต่ละพยางค์หรืออักขระหนึ่งครั้งต่อไฮไลต์ เหมือน multi ของตัวประมวลผลเทมเพลต: เวลาเริ่มต้น สิ้นสุด และระยะเวลาของไฮไลต์ หน่วยฟุริงานะหรือบรรทัดจะมีหนึ่งรายการของตัวเอง

nodes-inline-fx = Inline-fx

nodes-only-the-units-whose-inline = เฉพาะหน่วยที่มี inline-fx ({"{"}\-name{"}"} คงอยู่จนถึงตัวถัดไป) ตรงกับ `fx` เหมือนตัวปรับแต่ง fx ของตัวประมวลผลเทมเพลต อักขระจะใช้ค่าจากพยางค์ ส่วนหน่วยบรรทัดจะไม่มี

nodes-what-the-karaoke-templater-s = ค่าที่ $variables ของตัวประมวลผลเทมเพลตคาราโอเกะให้สำหรับหน่วยปัจจุบันและบรรทัด ปัดเศษแบบเดียวกับตัวประมวลผลเทมเพลต เวลาของพยางค์นับจากจุดเริ่มต้นบรรทัด line_alignment คือ \an ตัวแรกของบรรทัด หรือการจัดแนวของสไตล์

nodes-source-tags = แท็กต้นทาง

nodes-the-unit-s-values-from = ค่าของหน่วยจากแท็กในบรรทัดต้นทาง โดยใช้ค่าจากสไตล์หากไม่มี

nodes-works-out-a-number-from = คำนวณตัวเลขจากอินพุตด้วยการดำเนินการที่เลือก

nodes-step-times-the-place-index = step คูณกับลำดับตำแหน่ง: index - 1 จากจุดเริ่มต้น, count - index จากจุดสิ้นสุด หรือระยะห่างจากตรงกลาง

nodes-tag = แท็ก

nodes-one-override-tag-after-before = ต่อแท็กหนึ่งตัวหลัง `before`

nodes-several-override-tags-after-before = ต่อหลายแท็กหลัง Before ตามลำดับ แต่ละแถวใช้ค่าคงที่หรือเปิดเป็นพอร์ตอินพุตได้

nodes-move = เคลื่อนตำแหน่ง

nodes-fade = เฟด

nodes-fad-after-before = ต่อ \fad หลัง `before`

nodes-transform = แปลงค่า

nodes-t-over-tags-after-before = ต่อ \t ครอบ `tags` หลัง `before` (รวม t1 และ t2 เมื่อกำหนดเวลา และ accel เมื่อไม่เท่ากับ 1)

nodes-gradient = ไล่สี

nodes-the-colour-at-progress-0 = สีที่ตำแหน่งความคืบหน้า (0 ถึง 1) ตามจุดสีที่เว้นระยะเท่ากัน

nodes-audio-peaks = ยอดเสียง

nodes-shape = รูปร่าง

nodes-a-vector-drawing = ภาพวาดเวกเตอร์

nodes-join = รวมหน่วย

nodes-build = ประกอบ

nodes-gathers-pieces-into-one-line = รวบรวมชิ้นส่วนเข้าเป็นบรรทัดเดียว ครอบคลุมตั้งแต่จุดเริ่มต้นของชิ้นแรกสุดถึงจุดสิ้นสุดของชิ้นหลังสุด ข้อความชิ้นที่ไม่ได้เชื่อมจะใช้ข้อความหน่วยของ Emit

nodes-emit = สร้างบรรทัด

nodes-group = กลุ่ม

nodes-group-input = อินพุตกลุ่ม

nodes-inside-a-group-its-inputs = เปิดรับอินพุตของกลุ่มภายในกลุ่ม

nodes-group-output = เอาต์พุตกลุ่ม

nodes-inside-a-group-its-outputs = รวบรวมค่าภายในกลุ่มเป็นเอาต์พุตของกลุ่ม

nodes-lua = Lua

nodes-what-one-unit-is = สิ่งที่นับเป็นหนึ่งหน่วย

nodes-leave-out-units-with-no = ข้ามหน่วยที่ระยะเวลาเป็นศูนย์หรือมีเฉพาะช่องว่าง

nodes-keep-the-source-line-s = เก็บบล็อกแท็กแรกและแท็กแทรกในบรรทัดต้นทางไว้กับแต่ละหน่วย แท็กของกราฟจะมีผลเหนือกว่าเมื่อซ้ำกัน

nodes-how-many-times = จำนวนครั้ง

nodes-one-step-in-ms = หนึ่งขั้นเวลา หน่วย ms

nodes-how-many-strips = จำนวนแถบ

nodes-strips-side-by-side-from = แถบเรียงข้างกันจากซ้ายไปขวา หรือซ้อนกันจากบนลงล่าง

nodes-the-gradient-s-stops-as = จุดสีของการไล่สีในรูปแบบ #RRGGBB อย่างน้อยหนึ่งสี

nodes-added-to-the-box-on = ระยะที่เพิ่มรอบกรอบทุกด้าน หน่วยพิกเซล

nodes-where-the-copies-go = รูปแบบการจัดวางสำเนา

nodes-grid-copies-in-a-row = ตาราง: จำนวนสำเนาในหนึ่งแถว

nodes-grid-rows = ตาราง: จำนวนแถว

nodes-grid-from-one-copy-to = ตาราง: ระยะจากสำเนาหนึ่งไปยังถัดไป เป็น [แนวนอน, แนวตั้ง]

nodes-circle-and-path-how-many = วงกลมและเส้นทาง: จำนวนสำเนา

nodes-circle-its-radius = วงกลม: รัศมี

nodes-circle-the-first-copy-s = วงกลม: มุมของสำเนาแรก เป็นองศาทวนเข็มนาฬิกาจากด้านขวา

nodes-rotate-and-scale-the-copies = หมุนและปรับขนาดระยะเยื้องของสำเนารอบตำแหน่งหน่วย

nodes-degrees-counter-clockwise-to-rotate-2453e857 = องศาทวนเข็มนาฬิกาสำหรับหมุนระยะเยื้องและบวกเข้ากับมุม

nodes-scale-the-offsets-in-percent = ปรับขนาดระยะเยื้อง เป็นเปอร์เซ็นต์

nodes-how-many-particles = จำนวนอนุภาค

nodes-the-area-they-spread-over = รูปทรงพื้นที่ที่กระจายตัว

nodes-the-area-s-width = ความกว้างของพื้นที่

nodes-the-area-s-height = ความสูงของพื้นที่

nodes-one-layout-for-the-whole = รูปแบบเดียวตลอดการรัน รายบรรทัด รายหน่วย (เหมือนกันทุกการวนซ้ำและเฟรม) หรือรายชิ้น

nodes-the-span-s-start-null = จุดเริ่มต้นช่วง (ค่าว่างจะใช้จุดเริ่มต้นของหน่วย)

nodes-the-span-s-end-null = จุดสิ้นสุดช่วง (ค่าว่างจะใช้จุดสิ้นสุดของหน่วย)

nodes-the-window-in-ms-the = ช่วงเวลาเฉลี่ยเป็น ms (0 เพื่อปิดความเรียบ)

nodes-whether-to-read-the-whole = อ่านตลอดช่วงหรือเฉพาะจุดหนึ่งในนั้น

nodes-leave-out-highlights-with-no = ข้ามไฮไลต์ที่ระยะเวลาเป็นศูนย์

nodes-the-inline-fx-name-empty = ชื่อ inline-fx ที่ต้องการจับคู่ (เว้นว่างเพื่อจับคู่หน่วยที่ไม่มี)

nodes-the-number = ตัวเลข

nodes-the-text = ข้อความ

nodes-the-colour-as-rrggbb = สี ในรูปแบบ #RRGGBB

nodes-across = แนวนอน

nodes-down = แนวตั้ง

nodes-the-values-at-least-one = รายการค่า อย่างน้อยหนึ่งค่า

nodes-the-place = ลำดับตำแหน่ง

nodes-the-operation = การดำเนินการ

nodes-the-first-operand = ตัวถูกดำเนินการตัวที่หนึ่ง

nodes-the-second-operand = ตัวถูกดำเนินการตัวที่สอง

nodes-the-third-operand = ตัวถูกดำเนินการตัวที่สาม

nodes-the-fourth-operand = ตัวถูกดำเนินการตัวที่สี่

nodes-the-fifth-operand = ตัวถูกดำเนินการตัวที่ห้า

nodes-the-first-point = จุดแรก

nodes-the-second-point = จุดที่สอง

nodes-the-easing-quadratic-for-ease = การผ่อนจังหวะ (กำลังสอง) สำหรับ ease

nodes-the-relation = ความสัมพันธ์

nodes-the-easing-quadratic = การผ่อนจังหวะ (กำลังสอง)

nodes-the-place-from-1 = ลำดับตำแหน่ง เริ่มจาก 1

nodes-how-many-places = จำนวนตำแหน่งทั้งหมด

nodes-the-smallest-value = ค่าต่ำสุด

nodes-the-largest-value = ค่าสูงสุด

nodes-0-any-value = ขนาดขั้น (0 ยอมรับทุกค่า)

nodes-one-number-for-the-whole = ค่าเดียวตลอดการรัน รายบรรทัด รายหน่วย (เหมือนกันทุกการวนซ้ำและเฟรม) หรือรายชิ้น

nodes-added-to-the-start-sylpct = บวกเข้ากับจุดเริ่มต้น (sylpct: เป็นเปอร์เซ็นต์)

nodes-added-to-the-end-sylpct = บวกเข้ากับจุดสิ้นสุด (sylpct: เป็นเปอร์เซ็นต์)

nodes-where-the-first-unit-is = ตำแหน่งที่เริ่มหน่วยแรก

nodes-the-time-between-places = เวลาห่างระหว่างแต่ละตำแหน่ง

nodes-the-tag-without-its-backslash = ชื่อแท็กโดยไม่ต้องมีแบ็กสแลชนำหน้า

nodes-its-number = ค่าตัวเลขของแท็ก

nodes-its-point-as-x-y = ค่าจุดของแท็ก เป็น [x, y]

nodes-its-second-point = จุดที่สองของแท็ก

nodes-its-colour-as-rrggbb = ค่าสีของแท็ก ในรูปแบบ #RRGGBB

nodes-its-alpha-0-opaque-to = ค่าอัลฟาของแท็ก 0 (ทึบแสง) ถึง 255

nodes-its-text = ค่าข้อความของแท็ก

nodes-vector-drawing-commands-for-clip = คำสั่งภาพวาดเวกเตอร์สำหรับ clip หรือ iclip

nodes-seven-fade-values-a1-a2 = ค่าเฟดเจ็ดค่า: a1, a2, a3 (0 ถึง 255) และ t1, t2, t3, t4 (ms)

nodes-the-tag-rows-each-a = แถวแท็ก แต่ละแถวประกอบด้วยแท็ก ค่า และตัวเลือกพอร์ตอินพุต

nodes-where-it-starts-as-x = ตำแหน่งเริ่มต้น เป็น [x, y]

nodes-where-it-ends = ตำแหน่งสิ้นสุด

nodes-write-t1-and-t2 = เขียน t1 และ t2

nodes-when-it-ends = เวลาที่สิ้นสุด

nodes-read-from-and-to-as = อ่าน from และ to เป็นระยะเยื้องจากตำแหน่งหน่วย พร้อมหมุนและปรับขนาด

nodes-degrees-counter-clockwise-to-rotate-e203cccf = องศาทวนเข็มนาฬิกาสำหรับหมุนระยะเยื้อง

nodes-move-the-whole-line-with = เคลื่อนทั้งบรรทัดด้วย \move หรือเคลื่อนแต่ละชิ้นภายใน Build ผ่านเงา

nodes-points-along-the-path-as = จุดตามเส้นทาง เป็น x1, y1, x2, y2…

nodes-lua-expression-giving-x-y = นิพจน์ Lua ที่คืนค่า x, y จาก t (0 ถึง 1), index, count และ u

nodes-how-steps-share-the-piece = วิธีแบ่งเวลาของชิ้นส่วนระหว่างขั้น: ตามระยะทางหรือแบ่งเท่าๆ กัน

nodes-the-fade-in-in-ms = ระยะเฟดเข้า หน่วย ms

nodes-the-fade-out-in-ms = ระยะเฟดออก หน่วย ms

nodes-the-acceleration = ความเร่ง

nodes-the-stops-as-rrggbb-at = จุดสีในรูปแบบ #RRGGBB อย่างน้อยหนึ่งสี

nodes-how-far-along = ตำแหน่งความคืบหน้าตามแนวไล่สี

nodes-the-drawing-commands = คำสั่งภาพวาด

nodes-the-p-scale = มาตราส่วน \p

nodes-what-one-built-line-holds = สิ่งที่บรรทัดประกอบหนึ่งบรรทัดเก็บไว้: ทุกชิ้นจากบรรทัดต้นทาง หรือชิ้นส่วนของหนึ่งหน่วย

nodes-what-each-piece-means-for = ความหมายของ “แต่ละชิ้น” สำหรับโหนดสุ่มและอนุภาคภายใต้ Build นี้

nodes-added-to-the-graph-s-3e1738af = บวกเพิ่มเข้ากับค่าตั้งต้นกราฟสำหรับโหนดภายใต้ Build นี้

nodes-its-place-among-the-emits = ลำดับท่ามกลางโหนดสร้างบรรทัดของหนึ่งหน่วย หากเท่ากันจะคงลำดับตามกราฟ

nodes-the-inner-nodes-and-wires = โหนดและเส้นเชื่อมภายใน

nodes-the-ports-each-a-name = พอร์ต แต่ละพอร์ตมีชื่อและชนิดพอร์ต

nodes-its-inputs-each-a-name = อินพุต แต่ละอินพุตมีชื่อและชนิดพอร์ต

# A line under the Calculate node's operation in the Node panel, on what the operation "add" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-plus-b = A บวก B

# A line under the Calculate node's operation in the Node panel, on what the operation "subtract" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-minus-b = A ลบ B

# A line under the Calculate node's operation in the Node panel, on what the operation "multiply" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-times-b = A คูณ B

# A line under the Calculate node's operation in the Node panel, on what the operation "divide" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-divided-by-b = A หาร B

# A line under the Calculate node's operation in the Node panel, on what the operation "modulo" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-what-is-left-of-a = เศษจากการหาร A ด้วย B

# A line under the Calculate node's operation in the Node panel, on what the operation "power" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-to-the-power-of = A ยกกำลัง B

# A line under the Calculate node's operation in the Node panel, on what the operation "minimum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-smaller-of-a-and = ค่าน้อยกว่าระหว่าง A และ B

# A line under the Calculate node's operation in the Node panel, on what the operation "maximum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-larger-of-a-and = ค่ามากกว่าระหว่าง A และ B

# A line under the Calculate node's operation in the Node panel, on what the operation "floor" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-down-to-a = ปัด A ลงเป็นจำนวนเต็ม

# A line under the Calculate node's operation in the Node panel, on what the operation "ceil" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-up-to-a = ปัด A ขึ้นเป็นจำนวนเต็ม

# A line under the Calculate node's operation in the Node panel, on what the operation "round" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-to-the-nearest = ปัด A เป็นจำนวนเต็มที่ใกล้ที่สุด ครึ่งหนึ่งปัดขึ้น

# A line under the Calculate node's operation in the Node panel, on what the operation "absolute" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-without-its-sign = ค่า A โดยไม่มีเครื่องหมาย

# A line under the Calculate node's operation in the Node panel, on what the operation "negate" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-with-its-sign-flipped = ค่า A ที่กลับเครื่องหมาย

# A line under the Calculate node's operation in the Node panel, on what the operation "sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-sine-of-a-degrees = ไซน์ของ A องศา ปัดเศษเป็นทศนิยม 6 ตำแหน่ง

# A line under the Calculate node's operation in the Node panel, on what the operation "cosine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-cosine-of-a-degrees = โคไซน์ของ A องศา ปัดเศษเป็นทศนิยม 6 ตำแหน่ง

# A line under the Calculate node's operation in the Node panel, on what the operation "clamp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-value-between-low-and = จำกัด Value ให้อยู่ระหว่าง Low และ High

# A line under the Calculate node's operation in the Node panel, on what the operation "lerp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-point-t-of-the = จุดที่สัดส่วน T จาก A ถึง B: 0 ให้ค่า A, 1 ให้ค่า B

# A line under the Calculate node's operation in the Node panel, on what the operation "map_range" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-moves-value-from-one-range = แปลง Value จากช่วงหนึ่งไปยังตำแหน่งเดียวกันในอีกช่วงหนึ่ง

# A line under the Calculate node's operation in the Node panel, on what the operation "snap" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-value-to-the-nearest = ปัด Value เป็นพหุคูณของ Step ที่ใกล้ที่สุด

# A line under the Calculate node's operation in the Node panel, on what the operation "sign" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-1-when-a-is-above = คืนค่า 1 เมื่อ A เป็นบวก, −1 เมื่อเป็นลบ หรือ 0

# A line under the Calculate node's operation in the Node panel, on what the operation "fraction" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-part-of-a-after = ส่วนหลังจุดทศนิยมของ A

# A line under the Calculate node's operation in the Node panel, on what the operation "square_root" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-square-root-of-a = รากที่สองของ A ค่าที่น้อยกว่า 0 จะคืนค่า 0 และรายงานปัญหา

# A line under the Calculate node's operation in the Node panel, on what the operation "log" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-natural-log-of-a = ลอการิทึมธรรมชาติของ A ปัดเศษเป็นทศนิยม 6 ตำแหน่ง ค่า 0 หรือน้อยกว่าจะคืนค่า 0 และรายงานปัญหา

# A line under the Calculate node's operation in the Node panel, on what the operation "exp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-raises-e-to-the-power = ยกกำลัง e ด้วย A ปัดเศษเป็นทศนิยม 6 ตำแหน่ง

# A line under the Calculate node's operation in the Node panel, on what the operation "tangent" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-tangent-of-a-degrees = แทนเจนต์ของ A องศา ปัดเศษเป็นทศนิยม 6 ตำแหน่ง

# A line under the Calculate node's operation in the Node panel, on what the operation "atan2" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-angle-of-the-point = มุมของ (X, Y) เป็นองศาทวนเข็มนาฬิกาจากด้านขวา ปัดเศษเป็นทศนิยม 6 ตำแหน่ง

# A line under the Calculate node's operation in the Node panel, on what the operation "distance" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-how-far-it-is-from = ระยะห่างจาก From ถึง To

# A line under the Calculate node's operation in the Node panel, on what the operation "angle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-direction-from-from-to = ทิศทางจาก From ถึง To เป็นองศาตามทิศการหมุนของ \frz: ขึ้นขวาคือ 45

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-smoothly-from-low-to = เพิ่มขึ้นอย่างนุ่มนวลจาก Low ถึง High แล้วกลับลงมาเมื่อ Phase เดินจาก 0 ถึง 1 แล้ววนซ้ำ

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_triangle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-e663593c = เพิ่มขึ้นเป็นเส้นตรงจาก Low ถึง High แล้วกลับลงมาเมื่อ Phase เดินจาก 0 ถึง 1 แล้ววนซ้ำ

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_square" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-low-for-the-first-half = เป็น Low ในครึ่งแรกเมื่อ Phase เดินจาก 0 ถึง 1 และเป็น High ในครึ่งหลัง แล้ววนซ้ำ

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_saw" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-71f1ecad = เพิ่มขึ้นเป็นเส้นตรงจาก Low ถึง High เมื่อ Phase เดินจาก 0 ถึง 1 แล้วกระโดดกลับไป Low

# A line under the Calculate node's operation in the Node panel, on what the operation "ease" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-t-between-0-and = จำกัด T ให้อยู่ระหว่าง 0 และ 1 แล้วผ่อนจังหวะตามเส้นโค้ง

# A Random node's scope choice in the Node panel: one value for the whole graph run
# ----------
# A Particles node's scope choice in the Node panel: one layout for the whole graph run
# ----------
# A Build node's scope choice in the Node panel: one value for the whole graph run
nodes-the-graph-s-seed = ค่าตั้งต้นของกราฟ

# A Random node's scope choice in the Node panel: one value per subtitle line
# ----------
# A Particles node's scope choice in the Node panel: one layout per subtitle line
# ----------
# A Build node's scope choice in the Node panel: one value per built line
nodes-each-line = แต่ละบรรทัด

# A Random node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
# ----------
# A Particles node's scope choice in the Node panel: one layout per unit (syllable, character or furigana)
# ----------
# A Build node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
nodes-each-unit = แต่ละหน่วย

# A Random node's scope choice in the Node panel: one value per generated piece
# ----------
# A Particles node's scope choice in the Node panel: one layout per generated piece
# ----------
# A Build node's scope choice in the Node panel: one value per generated piece
nodes-each-piece = แต่ละชิ้น

# An Audio peaks anchor choice in the Node panel: read across the whole span
nodes-span = ตลอดช่วง

# An Audio peaks anchor choice in the Node panel: read around the span's start
nodes-start = จุดเริ่มต้น

# An Audio peaks anchor choice in the Node panel: read around the span's midpoint
nodes-middle = กึ่งกลาง

# An Audio peaks anchor choice in the Node panel: read around the span's end
nodes-end = จุดสิ้นสุด

nodes-the-code = โค้ด

nodes-its-outputs = เอาต์พุตของโหนด

nodes-units = หน่วย

nodes-values = ค่า

nodes-math = คณิตศาสตร์

nodes-time = เวลา

nodes-tags = แท็ก

nodes-colours = สี

nodes-audio = เสียง

nodes-drawings = ภาพวาด

nodes-output = เอาต์พุต

nodes-groups = กลุ่ม

nodes-text-to-drawing = ข้อความเป็นภาพวาด

nodes-the-text-unwired-the-unit = ข้อความ (หากไม่ได้เชื่อมจะใช้ของหน่วยเอง) วาดด้วยแบบอักษรของสไตล์บรรทัดที่ \p1 จากมุมบนซ้ายของข้อความ เหมือน text_to_shape ของ Yutils โดย width และ height คือขนาดของข้อความ

nodes-combine-drawings = รวมภาพวาด

nodes-a-and-b-combined-each = รวมภาพวาด a และ b (รวมกัน, ลบ b ออกจาก a, ส่วนที่ตัดกัน หรือส่วนที่ไม่ซ้อนทับ) คงมาตราส่วน \p ของแต่ละอินพุตและส่งออกที่ \p1

nodes-how-to-combine-them = วิธีรวมภาพวาด

nodes-group-arithmetic = เลขคณิต
nodes-group-rounding = การปัดเศษ
nodes-group-comparison = การเปรียบเทียบ
nodes-group-waves-trig = คลื่นและตรีโกณมิติ
nodes-group-curves-mapping = เส้นโค้งและการแปลงช่วง
nodes-group-points = จุด
nodes-group-retime-line = บรรทัด
nodes-group-retime-syl = พยางค์
nodes-group-retime-absolute = ค่าสัมบูรณ์
nodes-group-tag-position = ตำแหน่งและเค้าโครง
nodes-group-tag-colour = สีและอัลฟา
nodes-group-tag-border = เส้นขอบและเงา
nodes-group-tag-font = แบบอักษรและมาตราส่วน
nodes-group-tag-transform = การแปลงและคลิป
nodes-group-tag-karaoke = คาราโอเกะ

nodes-choice-precision-auto = อัตโนมัติ (ตามแท็ก)
nodes-choice-precision-0 = จำนวนเต็ม (0)
nodes-choice-precision-1 = ทศนิยม 1 ตำแหน่ง
nodes-choice-precision-2 = ทศนิยม 2 ตำแหน่ง
nodes-choice-precision-3 = ทศนิยม 3 ตำแหน่ง
nodes-choice-precision-4 = ทศนิยม 4 ตำแหน่ง
nodes-choice-precision-5 = ทศนิยม 5 ตำแหน่ง
nodes-choice-precision-6 = ทศนิยม 6 ตำแหน่ง

nodes-choice-unit-syl = พยางค์
nodes-choice-unit-line = บรรทัด
nodes-choice-unit-char = อักขระ
nodes-choice-unit-furi = ฟุริงานะ
nodes-choice-direction-across = แนวนอน (ซ้ายไปขวา)
nodes-choice-direction-down = แนวตั้ง (บนลงล่าง)
nodes-choice-shape-grid = ตาราง
nodes-choice-shape-circle = วงกลม
nodes-choice-shape-path = เส้นทาง
nodes-choice-area-rectangle = สี่เหลี่ยมผืนผ้า
nodes-choice-area-ellipse = วงรี
nodes-choice-noise-gradient = นอยส์เกรเดียนต์
nodes-choice-noise-value = นอยส์ค่า
nodes-choice-space-screen = หน้าจอ
nodes-choice-space-unit = หน่วย
nodes-choice-pattern-stripes = แถบ
nodes-choice-pattern-checkers = ตารางหมากรุก
nodes-choice-pattern-rings = วงแหวน
nodes-choice-pattern-linear = ไล่สีเชิงเส้น
nodes-choice-pattern-radial = ไล่สีแบบรัศมี
nodes-choice-region-line = กรอบบรรทัด
nodes-choice-region-unit = กรอบหน่วย
nodes-choice-region-frame = ทั้งเฟรม
nodes-choice-trace-smooth = เรียบ
nodes-choice-trace-blocky = เหลี่ยม
nodes-choice-layers-stacked = ซ้อนทับ
nodes-choice-layers-banded = แบ่งชั้น
nodes-choice-cells-distance = ระยะห่างถึงจุดที่ใกล้ที่สุด
nodes-choice-cells-edge = ขอบระหว่างเซลล์
nodes-choice-cells-cell = ค่าเดียวต่อเซลล์
nodes-choice-mix-mix = ผสม
nodes-choice-mix-add = บวก
nodes-choice-mix-multiply = คูณ
nodes-choice-mix-minimum = ค่าน้อยสุด
nodes-choice-mix-maximum = ค่ามากสุด
nodes-choice-image-luma = ความสว่าง
nodes-choice-image-alpha = อัลฟา
nodes-choice-image-red = แดง
nodes-choice-image-green = เขียว
nodes-choice-image-blue = น้ำเงิน
nodes-choice-image-once = ครั้งเดียว
nodes-choice-image-tile = เรียงซ้ำ
nodes-choice-type-number = ตัวเลข
nodes-choice-type-text = ข้อความ
nodes-choice-type-colour = สี
nodes-choice-type-alpha = อัลฟา
nodes-choice-type-time = เวลา
nodes-choice-ease-linear = เชิงเส้น
nodes-choice-ease-in = ผ่อนเข้า
nodes-choice-ease-out = ผ่อนออก
nodes-choice-ease-in-out = ผ่อนเข้าและออก
nodes-choice-cmp-less = น้อยกว่า (<)
nodes-choice-cmp-less-or-equal = น้อยกว่าหรือเท่ากับ (≤)
nodes-choice-cmp-equal = เท่ากับ (=)
nodes-choice-cmp-not-equal = ไม่เท่ากับ (≠)
nodes-choice-cmp-greater-or-equal = มากกว่าหรือเท่ากับ (≥)
nodes-choice-cmp-greater = มากกว่า (>)
nodes-choice-calc-add = บวก (+)
nodes-choice-calc-subtract = ลบ (−)
nodes-choice-calc-multiply = คูณ (×)
nodes-choice-calc-divide = หาร (÷)
nodes-choice-calc-modulo = หารเอาเศษ
nodes-choice-calc-power = ยกกำลัง
nodes-choice-calc-square-root = รากที่สอง
nodes-choice-calc-log = ลอการิทึมธรรมชาติ
nodes-choice-calc-exp = เอกซ์โพเนนเชียล
nodes-choice-calc-absolute = ค่าสัมบูรณ์
nodes-choice-calc-negate = กลับเครื่องหมาย
nodes-choice-calc-sign = เครื่องหมาย
nodes-choice-calc-floor = ปัดลง
nodes-choice-calc-ceil = ปัดขึ้น
nodes-choice-calc-round = ปัดเศษ
nodes-choice-calc-fraction = ส่วนทศนิยม
nodes-choice-calc-snap = ปัดลงขั้น
nodes-choice-calc-minimum = ค่าน้อยสุด
nodes-choice-calc-maximum = ค่ามากสุด
nodes-choice-calc-clamp = จำกัดช่วง
nodes-choice-calc-sine = ไซน์
nodes-choice-calc-cosine = โคไซน์
nodes-choice-calc-tangent = แทนเจนต์
nodes-choice-calc-atan2 = มุม (atan2)
nodes-choice-calc-wave-sine = คลื่นไซน์
nodes-choice-calc-wave-triangle = คลื่นสามเหลี่ยม
nodes-choice-calc-wave-square = คลื่นสี่เหลี่ยม
nodes-choice-calc-wave-saw = คลื่นฟันเลื่อย
nodes-choice-calc-lerp = ประมาณค่าเชิงเส้น
nodes-choice-calc-map-range = แปลงช่วงค่า
nodes-choice-calc-ease = ผ่อนจังหวะ
nodes-choice-calc-distance = ระยะห่างระหว่างจุด
nodes-choice-calc-angle = มุมระหว่างจุด
nodes-choice-retime-line = ทั้งบรรทัด
nodes-choice-retime-preline = ก่อนบรรทัด
nodes-choice-retime-postline = หลังบรรทัด
nodes-choice-retime-syl = พยางค์
nodes-choice-retime-presyl = ก่อนพยางค์
nodes-choice-retime-postsyl = หลังพยางค์
nodes-choice-retime-start2syl = ต้นบรรทัดถึงพยางค์
nodes-choice-retime-syl2end = พยางค์ถึงท้ายบรรทัด
nodes-choice-retime-sylpct = เปอร์เซ็นต์พยางค์
nodes-choice-retime-set = กำหนดเวลาเริ่มและสิ้นสุด
nodes-choice-stagger-centre = กึ่งกลาง
nodes-choice-move-line = บรรทัด (\move)
nodes-choice-move-pieces = ชิ้นส่วน (เส้นทางเงา)
nodes-choice-timing-by-length = ตามระยะทาง
nodes-choice-timing-even = ขั้นเท่ากัน
nodes-choice-combine-unite = รวมกัน
nodes-choice-combine-subtract = ลบออก
nodes-choice-combine-intersect = ส่วนที่ตัดกัน
nodes-choice-combine-exclude = ส่วนที่ไม่ซ้อนทับ
nodes-choice-unit-text-stripped = ข้อความธรรมดา
nodes-choice-unit-text-raw = ข้อความต้นฉบับพร้อมแท็ก
nodes-choice-unit-text-none = ไม่มีข้อความ
nodes-choice-tag-an = การจัดแนว (\an)
nodes-choice-tag-a = การจัดแนวรุ่นเดิม (\a)
nodes-choice-tag-pos = ตำแหน่ง (\pos)
nodes-choice-tag-org = จุดหมุน (\org)
nodes-choice-tag-q = รูปแบบการตัดบรรทัด (\q)
nodes-choice-tag-pbo = ระยะเยื้องเส้นฐานภาพวาด (\pbo)
nodes-choice-tag-c = สีหลัก (\c)
nodes-choice-tag-1c = สีหลัก (\1c)
nodes-choice-tag-2c = สีรอง (\2c)
nodes-choice-tag-3c = สีเส้นขอบ (\3c)
nodes-choice-tag-4c = สีเงา (\4c)
nodes-choice-tag-alpha = อัลฟาโดยรวม (\alpha)
nodes-choice-tag-1a = อัลฟาสีหลัก (\1a)
nodes-choice-tag-2a = อัลฟาสีรอง (\2a)
nodes-choice-tag-3a = อัลฟาเส้นขอบ (\3a)
nodes-choice-tag-4a = อัลฟาเงา (\4a)
nodes-choice-tag-fade = เฟดขั้นสูง (\fade)
nodes-choice-tag-bord = เส้นขอบ (\bord)
nodes-choice-tag-xbord = เส้นขอบแนวนอน (\xbord)
nodes-choice-tag-ybord = เส้นขอบแนวตั้ง (\ybord)
nodes-choice-tag-shad = ความลึกเงา (\shad)
nodes-choice-tag-xshad = เงาแนวนอน (\xshad)
nodes-choice-tag-yshad = เงาแนวตั้ง (\yshad)
nodes-choice-tag-be = เบลอขอบ (\be)
nodes-choice-tag-blur = เบลอเกาส์เซียน (\blur)
nodes-choice-tag-fn = ชื่อแบบอักษร (\fn)
nodes-choice-tag-fs = ขนาดแบบอักษร (\fs)
nodes-choice-tag-fscx = มาตราส่วนแนวนอน (\fscx)
nodes-choice-tag-fscy = มาตราส่วนแนวตั้ง (\fscy)
nodes-choice-tag-fsp = ระยะห่างตัวอักษร (\fsp)
nodes-choice-tag-b = ตัวหนา (\b)
nodes-choice-tag-i = ตัวเอียง (\i)
nodes-choice-tag-u = ขีดเส้นใต้ (\u)
nodes-choice-tag-s = ขีดฆ่า (\s)
nodes-choice-tag-fe = การเข้ารหัสแบบอักษร (\fe)
nodes-choice-tag-r = รีเซ็ตสไตล์ (\r)
nodes-choice-tag-fr = การหมุน (\fr)
nodes-choice-tag-frx = หมุนแกน X (\frx)
nodes-choice-tag-fry = หมุนแกน Y (\fry)
nodes-choice-tag-frz = หมุนแกน Z (\frz)
nodes-choice-tag-fax = เฉือนแกน X (\fax)
nodes-choice-tag-fay = เฉือนแกน Y (\fay)
nodes-choice-tag-clip = คลิป (\clip)
nodes-choice-tag-iclip = คลิปกลับด้าน (\iclip)
nodes-choice-tag-p = มาตราส่วนภาพวาด (\p)
nodes-choice-tag-raw = แท็กดิบ
nodes-choice-tag-k = คาราโอเกะ (\k)
nodes-choice-tag-kf = คาราโอเกะไล่สี (\kf)
nodes-choice-tag-ko = คาราโอเกะเส้นขอบ (\ko)
nodes-choice-tag-K = คาราโอเกะไล่สี (\K)
nodes-choice-tag-kt = เวลาคาราโอเกะ (\kt)
nodes-choice-search-placeholder = ค้นหาตัวเลือก…
nodes-choice-no-matches = ไม่มีตัวเลือกที่ตรงกัน
nodes-field-a = A
nodes-field-accel = ความเร่ง
nodes-field-alpha = อัลฟา
nodes-field-amount = ปริมาณ
nodes-field-anchor = จุดยึด
nodes-field-angle = มุม
nodes-field-area = พื้นที่
nodes-field-b = B
nodes-field-c = C
nodes-field-cell = เซลล์
nodes-field-code = โค้ด
nodes-field-colour = สี
nodes-field-colours = สี
nodes-field-columns = คอลัมน์
nodes-field-count = จำนวน
nodes-field-d = D
nodes-field-detail = รายละเอียด
nodes-field-direction = ทิศทาง
nodes-field-drawing = ภาพวาด
nodes-field-e = E
nodes-field-ease = ผ่อนจังหวะ
nodes-field-end = สิ้นสุด
nodes-field-end-offset = ระยะเยื้องท้าย
nodes-field-fade = เฟด
nodes-field-fade-in = เฟดเข้า
nodes-field-fade-out = เฟดออก
nodes-field-from = จาก
nodes-field-fx = เอฟเฟกต์
nodes-field-height = ความสูง
nodes-field-high = สูง
nodes-field-index = ดัชนี
nodes-field-invert = กลับด้าน
nodes-field-jitter = ความสั่นสุ่ม
nodes-field-keep-tags = คงแท็กไว้
nodes-field-kind = ชนิด
nodes-field-layer = ชั้น
nodes-field-layers = ชั้น
nodes-field-levels = ระดับ
nodes-field-low = ต่ำ
nodes-field-max = สูงสุด
nodes-field-min = ต่ำสุด
nodes-field-mode = โหมด
nodes-field-octaves = อ็อกเทฟ
nodes-field-offset = ระยะเยื้อง
nodes-field-op = การดำเนินการ
nodes-field-order = ลำดับ
nodes-field-channel = ช่องสัญญาณ
nodes-field-file = ไฟล์
nodes-field-repeat = วนซ้ำ
nodes-field-output = เอาต์พุต
nodes-field-p = มาตราส่วนภาพวาด
nodes-field-padding = ระยะขอบเพิ่ม
nodes-field-path = เส้นทาง
nodes-field-path-expression = นิพจน์เส้นทาง
nodes-field-per = ต่อ
nodes-field-period = คาบ
nodes-field-point = จุด
nodes-field-point2 = จุดที่สอง
nodes-field-precision = ความละเอียดทศนิยม
nodes-field-progress = ความคืบหน้า
nodes-field-q = รูปแบบการตัดบรรทัด
nodes-field-radius = รัศมี
nodes-field-ratio = อัตราส่วน
nodes-field-region = บริเวณ
nodes-field-relative = สัมพัทธ์
nodes-field-rotation = การหมุน
nodes-field-roughness = ความหยาบ
nodes-field-rows = แถว
nodes-field-scale = มาตราส่วน
nodes-field-scope = ขอบเขต
nodes-field-seed = ค่าตั้งต้นสุ่ม
nodes-field-shape = รูปร่าง
nodes-field-size = ขนาด
nodes-field-skip-blank = ข้ามหน่วยว่าง
nodes-field-smoothing = ความเรียบ
nodes-field-space = พิกัดอ้างอิง
nodes-field-spacing = ระยะห่าง
nodes-field-start = เริ่มต้น
nodes-field-start-angle = มุมเริ่มต้น
nodes-field-start-offset = ระยะเยื้องต้น
nodes-field-step = ขั้น
nodes-field-strips = แถบ
nodes-field-t1 = เวลาเริ่มต้น
nodes-field-t2 = เวลาสิ้นสุด
nodes-field-tag = แท็ก
nodes-field-tags = แท็ก
nodes-field-text = ข้อความ
nodes-field-threshold = ค่าขีดแบ่ง
nodes-field-time = เวลา
nodes-field-timed = กำหนดเวลา
nodes-field-timing = การจัดเวลา
nodes-field-to = ถึง
nodes-field-tolerance = ค่าความคลาดเคลื่อน
nodes-field-type = ชนิด
nodes-field-unit = หน่วย
nodes-field-unit-text = ข้อความหน่วย
nodes-field-value = ค่า
nodes-field-values = ค่า
nodes-field-when = เมื่อ
nodes-field-width = ความกว้าง
nodes-field-x = X
nodes-field-y = Y

nodes-decimal-places-for-generated-tag = จำนวนตำแหน่งทศนิยมของตัวเลขในแท็กที่สร้างขึ้น (อัตโนมัติจะใช้ค่าเริ่มต้นของแต่ละแท็ก)

nodes-texture-levels = ระดับพื้นผิว
nodes-each-unit-once-per-level = แต่ละหน่วยหนึ่งครั้งต่อระดับของพื้นผิว แกะเส้นตามบริเวณเป็นภาพวาด: ระดับ k ครอบคลุมส่วนที่พื้นผิวมีค่าตั้งแต่ขีดแบ่งขึ้นไป (ซ้อนทับ) หรือเฉพาะช่วงก่อนถึงระดับถัดไป (แบ่งชั้น) ระดับที่ไม่มีพื้นที่จะไม่สร้างหน่วย ภาพวาดอยู่ในพิกัดพิกเซลของสคริปต์ สำหรับ \an7\pos(0,0)
nodes-how-many-levels = จำนวนระดับ
nodes-the-levels-colours-as-a = สีของแต่ละระดับเป็นแนวไล่สี ในรูปแบบ #RRGGBB อย่างน้อยหนึ่งสี
nodes-what-area-is-traced-the = บริเวณที่แกะเส้น: กรอบบรรทัดของหน่วย กรอบของหน่วยเอง (ทั้งสองขยายด้วยระยะขอบเพิ่ม) หรือความละเอียดสคริปต์ทั้งหมด
nodes-added-to-a-line-or = ระยะที่เพิ่มรอบกรอบบรรทัดหรือกรอบหน่วยทุกด้าน หน่วยพิกเซล
nodes-the-sampling-grid-s-step = ระยะขั้นของตารางสุ่มตัวอย่าง หน่วยพิกเซล
nodes-how-far-a-simplified-outline = ระยะห่างสูงสุดที่เส้นโครงร่างแบบลดทอนจะเบี่ยงเบนได้ หน่วยพิกเซล
nodes-traced-outlines-or-one-rectangle = เส้นโครงร่างที่แกะรอย หรือสี่เหลี่ยมหนึ่งรูปต่อช่วงเซลล์ระดับเดียวกัน
nodes-each-level-on-top-of = แต่ละระดับวางซ้อนบนระดับล่าง หรือแต่ละพิกเซลอยู่ในระดับเดียวเท่านั้น
nodes-the-drawings-p-scale = มาตราส่วน \p ของภาพวาด
nodes-trace = แกะเส้น
nodes-where-a-texture-is-at = ส่วนที่พื้นผิวมีค่าตั้งแต่ขีดแบ่งขึ้นไป แกะเส้นตามบริเวณเป็นภาพวาดเดียวเหมือนระดับพื้นผิว สำหรับรวมภาพวาด เส้นทางของอาร์เรย์ หรือแท็ก \clip ภาพวาดอยู่ในพิกัดพิกเซลของสคริปต์
nodes-the-value-from-which-the = ค่าเริ่มต้นที่นับว่าอยู่ภายในพื้นผิว
nodes-noise = นอยส์
nodes-seeded-noise-from-0-to = นอยส์แบบมีค่าตั้งต้นตั้งแต่ 0 ถึง 1: นอยส์เกรเดียนต์แบบปรับปรุงหรือนอยส์ค่า รวมกันหลายอ็อกเทฟ การต่อเวลาเข้ากับ time จะเลื่อนไปตามแกนที่สาม ค่าตั้งต้นกราฟ โหนด และขอบเขตเดียวกันจะให้พื้นผิวเดิมทุกครั้งและทุกแพลตฟอร์ม
nodes-where-the-noise-is-along = ตำแหน่งของนอยส์ตามแกนที่สาม หน่วย ms
nodes-moves-the-pattern-by-this = เลื่อนลวดลายตามจำนวนพิกเซลนี้ก่อนสุ่มตัวอย่าง
nodes-improved-gradient-noise-or-value = นอยส์เกรเดียนต์แบบปรับปรุง หรือนอยส์ค่า
nodes-pixels-per-feature = พิกเซลต่อลักษณะลวดลาย
nodes-octaves-summed-1-plain-noise = จำนวนอ็อกเทฟที่รวมกัน (1 สำหรับนอยส์ปกติ)
nodes-each-octave-s-strength-against = ความเข้มของแต่ละอ็อกเทฟเทียบกับอ็อกเทฟก่อนหน้า
nodes-each-octave-s-frequency-against = ความถี่ของแต่ละอ็อกเทฟเทียบกับอ็อกเทฟก่อนหน้า
nodes-the-ms-one-unit-of = ระยะเวลาเป็น ms สำหรับวิวัฒนาการนอยส์หนึ่งหน่วย
nodes-one-pattern-for-the-whole = ลวดลายเดียวตลอดการรัน รายบรรทัด รายหน่วย หรือรายชิ้น
nodes-sample-at-script-pixels-so = สุ่มตัวอย่างในพิกัดสคริปต์ (ลวดลายอยู่กับที่) หรือพิกัดหน่วย (ลวดลายเคลื่อนตามหน่วย)
nodes-pattern = ลวดลาย
nodes-an-exact-pattern-from-0 = ลวดลายแม่นยำตั้งแต่ 0 ถึง 1: แถบ ตารางหมากรุก วงแหวน หรือไล่สีเชิงเส้นหรือรัศมีจาก `from` (0) ถึง `to` (1)
nodes-the-pattern = ลวดลาย
nodes-pixels-per-repeat = พิกเซลต่อหนึ่งรอบซ้ำ
nodes-degrees-counter-clockwise = องศาทวนเข็มนาฬิกา
nodes-the-share-of-each-repeat = สัดส่วนของแต่ละรอบซ้ำที่เป็น 1 สำหรับแถบ ตารางหมากรุก และวงแหวน
nodes-where-a-linear-or-radial-fc616378 = ตำแหน่งที่การไล่สีเชิงเส้นหรือรัศมีเป็น 0 และจุดศูนย์กลางของวงแหวน
nodes-where-a-linear-or-radial-9360ed86 = ตำแหน่งที่การไล่สีเชิงเส้นหรือรัศมีเป็น 1
nodes-sample = สุ่มตัวอย่าง
nodes-a-texture-s-value-at = ค่าของพื้นผิวที่จุดหนึ่ง ตั้งแต่ 0 ถึง 1
nodes-where-to-read-the-texture = ตำแหน่งที่จะอ่านพื้นผิว เป็นพิกเซลสคริปต์
nodes-cells = เซลล์
nodes-seeded-cell-noise-from-0 = นอยส์เซลล์แบบมีค่าตั้งต้นตั้งแต่ 0 ถึง 1: หนึ่งจุดสุ่มต่อเซลล์ ให้ค่าระยะห่างถึงจุดที่ใกล้ที่สุด ขอบระหว่างเซลล์ (ระยะใกล้สุดอันดับสองลบระยะใกล้สุด) หรือค่าคงที่หนึ่งค่าต่อเซลล์
nodes-pixels-per-cell = พิกเซลต่อเซลล์
nodes-how-far-each-point-may = ระยะเยื้องสูงสุดจากจุดศูนย์กลางแต่ละเซลล์ (0 จะได้ตารางสม่ำเสมอ)
nodes-the-distance-to-the-nearest = ระยะห่างถึงจุดที่ใกล้ที่สุด ขอบระหว่างเซลล์ หรือค่าเดียวต่อเซลล์
nodes-mix = ผสม
nodes-two-textures-combined-point-by = รวมพื้นผิวสองอันแบบจุดต่อจุด จำกัดในช่วง 0 ถึง 1: ผสมตามปริมาณ บวก คูณ ค่าน้อยสุด หรือค่ามากสุด
nodes-how-much-of-b-0 = สัดส่วนของ b: 0 ให้ค่า a, 1 ให้ค่า b
nodes-adjust = ปรับค่า
nodes-a-texture-s-values-with = แปลงช่วงค่าพื้นผิวจาก low–high เป็น 0–1 พร้อมจำกัดช่วง และกลับด้านได้
nodes-the-value-that-becomes-0 = ค่าที่จะกลายเป็น 0
nodes-the-value-that-becomes-1 = ค่าที่จะกลายเป็น 1
nodes-turn-0-into-1-and = เปลี่ยน 0 เป็น 1 และ 1 เป็น 0
nodes-image = รูปภาพ
nodes-an-image-file-beside-the = สุ่มตัวอย่างไฟล์รูปภาพข้างเอกสาร (0 ถึง 1) เพื่อแกะเส้นเป็นภาพวาดเวกเตอร์ ส่งออกเป็นบรรทัดเทมเพลตไม่ได้
nodes-relative-path-to-an-image = เส้นทางสัมพัทธ์ไปยังไฟล์รูปภาพข้างเอกสาร
nodes-image-size-as-a-percentage = ขนาดรูปภาพเป็นเปอร์เซ็นต์ของพิกเซลต้นฉบับ
nodes-which-channel-of-the-image = ช่องสัญญาณของรูปภาพที่จะสุ่มตัวอย่าง
nodes-place-the-image-once-or = วางรูปภาพครั้งเดียวหรือเรียงซ้ำทั้งสองทิศทาง
nodes-textures = พื้นผิว
