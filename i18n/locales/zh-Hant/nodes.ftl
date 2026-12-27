nodes-for-each = 逐一處理

nodes-repeat = 重複

nodes-each-unit-count-times-j = 將每個單元重複 `count` 次，j 由 1 遞增至 count。

nodes-frames = 影格

nodes-unit-info = 單元資訊

nodes-each-unit-of-every-karaoke = 遍歷節點圖所套用的每列卡拉OK 單元：整列、各音節、各字元或振假名。可略過空白單元（無持續時間或僅含空白字元）。

nodes-each-unit-once-per-step = 自 `start` 至 `end`（絕對 ms）按時間步進逐一處理每個單元；未連接時使用單元本身的時間區間。

nodes-number = 數值

nodes-a-number = 一個數值。

nodes-text = 文字

nodes-a-text = 一段文字字串。

nodes-colour = 色彩

nodes-a-colour = 一個色彩。

nodes-point = 座標點

nodes-a-point-from-its-coordinates = 由座標組成的點。

nodes-choose = 選取項目

nodes-one-of-a-list-of = 依從 1 開始的索引從清單中挑選項目（超出結尾時循環）。

nodes-calculate = 運算

nodes-compare = 比較

nodes-whether-a-stands-in-that = 檢查 a 與 b 是否符合所選的比較關係。

nodes-progress = 進度

nodes-how-far-index-is-through = index 在 count 中的正規化進度（0 至 1），可套用緩動曲線。

nodes-random = 亂數

nodes-a-seeded-random-number-from = 介於 min 與 max 之間的種子亂數；當 step 大於 0 時，會以 min 為起點取 step 的倍數。只要節點圖種子、節點與作用範圍相同，在任何執行次數與平台上皆會產生相同數值。

nodes-retime = 重新計時

nodes-a-line-s-start-and = 依範本處理器的 retime(mode, start_offset, end_offset) 計算開始與結束時間。

nodes-several-tags = 多組標籤

nodes-move-after-before-with-its = 在 `before` 之後附加 \move（啟用計時時含時間參數），或在組裝節點內沿陰影路徑移動片段。

nodes-how-loud-the-audio-is = 量測單元區間（或由 Start 至 End 的 ms 區間）內的音訊響度。Level 為峰值振幅（0 至 1），Low 與 High 為最小與最大取樣值（−1 至 1）。無音訊時回傳 0。

nodes-the-units-of-the-current = 將目前列的所有單元合併為單一列：每個單元的覆寫標籤後接其文字（預設使用單元本身文字）。

nodes-one-line-per-unit-the = 每個單元輸出為一列：沿用來源列並套用指定的時間、圖層、標籤與文字（或繪圖），特效欄位設為「fx <graph name>」。未連接的時間沿用來源列。輸出順序與範本處理器相同：先列單元，再依音節，最後依 `order` 排序。

nodes-a-graph-inside-a-node = 封裝在單一節點內的子節點圖。其輸入來自「群組輸入」連接埠，輸出則來自「群組輸出」連接埠。

nodes-lua-code-run-in-the = 每列在自動化輔助程式中執行一次 Lua 程式碼（需先信任此文件的 Lua）。從全域變數讀取輸入並將輸出寫回全域變數；不提供亂數函式。

nodes-the-first-step-s-start = 第一步的開始時間（null 時沿用單元的開始時間）。

nodes-the-last-step-s-end = 最後一步的結束時間（null 時沿用單元的結束時間）。

nodes-the-values-type = 數值的資料類型。

nodes-added-to-the-graph-s-51f1fea7 = 加到節點圖種子上的偏移值。

nodes-the-templater-s-retime-mode = 範本處理器的 retime 模式。

nodes-when-it-starts-from-the = 開始時間（相對於字幕列開頭）。

nodes-the-unit-s-text-while-6ff94710 = 未連接時的備用單元文字：純文字、含標籤或無文字。

nodes-write-the-line = 是否輸出此字幕列。

nodes-its-layer = 字幕列的圖層。

nodes-the-unit-s-text-while-6fd78121 = 未連接文字或繪圖時的備用單元文字：純文字、含標籤或無文字。

nodes-stagger = 錯開時間

nodes-clip-gradient = 裁切漸層

nodes-each-unit-once-per-strip = 將每個單元的邊界框沿水平或垂直方向切分為多條區段，輸出每條區段的 \clip 矩形（整數像素、邊緣相接）以及對應漸層色彩。

nodes-array = 陣列

nodes-each-unit-once-per-copy = 將每個單元沿格線、圓周或路徑均勻複製排列。角度單位為度（與 \frz 相同）。

nodes-particles = 粒子

nodes-each-unit-once-per-particle = 以單元為中心，在矩形或橢圓範圍內隨機散佈副本。在相同種子與字幕列下，跨次執行與跨平台皆具決定性。

nodes-highlights = 高亮區段

nodes-each-syllable-or-character-once = 依範本處理器的 multi 規則，針對每個高亮區段處理一次音節或字元，輸出高亮的開始、結束與持續時間。振假名或整列單元則各自只有一個區段。

nodes-inline-fx = Inline-fx

nodes-only-the-units-whose-inline = 僅篩選 inline-fx（{"{"}\-name{"}"}，持續有效直到下一個標記）符合 `fx` 的單元，行為同範本處理器的 fx 修飾詞。字元沿用所屬音節的設定，列單元則無此屬性。

nodes-what-the-karaoke-templater-s = 提供卡拉OK 範本處理器的 $variables 對應目前單元與字幕列的數值，並採相同的四捨五入方式。音節時間以字幕列開頭為基準；line_alignment 為該列第一個 \an 或其樣式的對齊值。

nodes-source-tags = 來源標籤

nodes-the-unit-s-values-from = 取得來源列覆寫標籤的數值，未指定時退回使用其樣式設定。

nodes-works-out-a-number-from = 依所選運算子對輸入值進行數值計算。

nodes-step-times-the-place-index = 以步距乘以位置：自開頭算為 index - 1，自結尾算為 count - index，或計算距中點的距離。

nodes-tag = 標籤

nodes-one-override-tag-after-before = 在 `before` 之後附加單一覆寫標籤。

nodes-several-override-tags-after-before = 依序在 Before 之後附加多個覆寫標籤。每一列皆可使用固定值或開放為輸入連接埠。

nodes-move = 移動

nodes-fade = 淡入淡出

nodes-fad-after-before = 在 `before` 之後附加 \fad。

nodes-transform = 變形

nodes-t-over-tags-after-before = 在 `before` 之後附加包覆 `tags` 的 \t（啟用計時時包含 t1 與 t2，加速度不為 1 時包含 accel）。

nodes-gradient = 漸層

nodes-the-colour-at-progress-0 = 依進度（0 至 1）取得均勻分布色標上的色彩。

nodes-audio-peaks = 音訊峰值

nodes-shape = 形狀

nodes-a-vector-drawing = 一個向量繪圖。

nodes-join = 合併

nodes-build = 組裝

nodes-gathers-pieces-into-one-line = 將多個片段收斂為單一列，時間跨度從最早片段的開始到最晚片段的結束。未連接文字的片段將使用輸出列的單元文字。

nodes-emit = 輸出列

nodes-group = 群組

nodes-group-input = 群組輸入

nodes-inside-a-group-its-inputs = 在群組內部提供該群組的輸入連接埠。

nodes-group-output = 群組輸出

nodes-inside-a-group-its-outputs = 收集群組內部的數值作為該群組的輸出。

nodes-lua = Lua

nodes-what-one-unit-is = 單一處理單元的類型。

nodes-leave-out-units-with-no = 略過持續時間為零或僅含空白的單元。

nodes-keep-the-source-line-s = 在每個單元保留來源列的第一個標籤區塊與行內標籤；發生衝突時以節點圖產生的標籤為準。

nodes-how-many-times = 重複次數。

nodes-one-step-in-ms = 每步的時間長度（ms）。

nodes-how-many-strips = 切分條數。

nodes-strips-side-by-side-from = 由左至右並排，或由上至下堆疊。

nodes-the-gradient-s-stops-as = 漸層色標（格式為 #RRGGBB），至少需一項。

nodes-added-to-the-box-on = 在邊界框四側額外擴張的像素數。

nodes-where-the-copies-go = 副本的排列方式。

nodes-grid-copies-in-a-row = 格線：每列副本數。

nodes-grid-rows = 格線：列數。

nodes-grid-from-one-copy-to = 格線：相鄰副本間距，格式為 [across, down]。

nodes-circle-and-path-how-many = 圓形與路徑：副本總數。

nodes-circle-its-radius = 圓形：半徑。

nodes-circle-the-first-copy-s = 圓形：第一個副本的起始角度（自右側逆時針計算的度數）。

nodes-rotate-and-scale-the-copies = 以單元位置為中心旋轉並縮放各副本的位移。

nodes-degrees-counter-clockwise-to-rotate-2453e857 = 逆時針旋轉位移的角度（度），同時會加到輸出角度中。

nodes-scale-the-offsets-in-percent = 以百分比縮放位移。

nodes-how-many-particles = 粒子數量。

nodes-the-area-they-spread-over = 粒子散佈的區域形狀。

nodes-the-area-s-width = 區域寬度。

nodes-the-area-s-height = 區域高度。

nodes-one-layout-for-the-whole = 決定分佈範圍：整次執行共用、每列獨立、每單元獨立（跨重複與影格不變），或每片段獨立。

nodes-the-span-s-start-null = 區間開始時間（null 時沿用單元的開始時間）。

nodes-the-span-s-end-null = 區間結束時間（null 時沿用單元的結束時間）。

nodes-the-window-in-ms-the = 平均平滑視窗（ms，設為 0 停用平滑）。

nodes-whether-to-read-the-whole = 讀取整個區間，或僅讀取其中某個時間點。

nodes-leave-out-highlights-with-no = 略過持續時間為零的高亮區段。

nodes-the-inline-fx-name-empty = 要比對的 inline-fx 名稱（留空則比對沒有設定的單元）。

nodes-the-number = 數值。

nodes-the-text = 文字內容。

nodes-the-colour-as-rrggbb = 色彩（格式為 #RRGGBB）。

nodes-across = 水平座標。

nodes-down = 垂直座標。

nodes-the-values-at-least-one = 候選值清單，至少需一項。

nodes-the-place = 位置索引。

nodes-the-operation = 運算方式。

nodes-the-first-operand = 第一個運算元。

nodes-the-second-operand = 第二個運算元。

nodes-the-third-operand = 第三個運算元。

nodes-the-fourth-operand = 第四個運算元。

nodes-the-fifth-operand = 第五個運算元。

nodes-the-first-point = 第一個座標點。

nodes-the-second-point = 第二個座標點。

nodes-the-easing-quadratic-for-ease = 供 ease 運算使用的緩動曲線（二次方）。

nodes-the-relation = 比較關係。

nodes-the-easing-quadratic = 緩動曲線（二次方）。

nodes-the-place-from-1 = 從 1 開始的位置索引。

nodes-how-many-places = 總位置數。

nodes-the-smallest-value = 最小值。

nodes-the-largest-value = 最大值。

nodes-0-any-value = 步距（設為 0 則允許任意值）。

nodes-one-number-for-the-whole = 決定亂數範圍：整次執行共用、每列獨立、每單元獨立（跨重複與影格不變），或每片段獨立。

nodes-added-to-the-start-sylpct = 加到開始時間的偏移量（sylpct 模式為百分比）。

nodes-added-to-the-end-sylpct = 加到結束時間的偏移量（sylpct 模式為百分比）。

nodes-where-the-first-unit-is = 第一個單元的起算基準。

nodes-the-time-between-places = 相鄰位置之間的時間差。

nodes-the-tag-without-its-backslash = 不含開頭反斜線的標籤名稱。

nodes-its-number = 標籤的數值。

nodes-its-point-as-x-y = 標籤的座標點（格式為 [x, y]）。

nodes-its-second-point = 標籤的第二個座標點。

nodes-its-colour-as-rrggbb = 標籤的色彩（格式為 #RRGGBB）。

nodes-its-alpha-0-opaque-to = 標籤的透明度，0（不透明）至 255。

nodes-its-text = 標籤的文字。

nodes-vector-drawing-commands-for-clip = 供 clip 或 iclip 使用的向量繪圖指令。

nodes-seven-fade-values-a1-a2 = 七個淡入淡出參數：a1、a2、a3（0 至 255）與 t1、t2、t3、t4（ms）。

nodes-the-tag-rows-each-a = 標籤項目清單，每列包含標籤、數值及選用的輸入開關。

nodes-where-it-starts-as-x = 起始位置（格式為 [x, y]）。

nodes-where-it-ends = 結束位置。

nodes-write-t1-and-t2 = 寫入 t1 與 t2。

nodes-when-it-ends = 結束時間。

nodes-read-from-and-to-as = 將 from 與 to 視為相對於單元位置的位移，並套用旋轉與縮放。

nodes-degrees-counter-clockwise-to-rotate-e203cccf = 逆時針旋轉位移的角度（度）。

nodes-move-the-whole-line-with = 使用 \move 移動整列，或在組裝節點內沿陰影路徑移動各片段。

nodes-points-along-the-path-as = 沿路徑的座標點，格式為 x1, y1, x2, y2…

nodes-lua-expression-giving-x-y = 回傳 x, y 的 Lua 運算式，可用參數為 t（0 至 1）、index、count 與 u。

nodes-how-steps-share-the-piece = 各步驟分配片段時間的方式：依距離比例或等分。

nodes-the-fade-in-in-ms = 淡入時間（ms）。

nodes-the-fade-out-in-ms = 淡出時間（ms）。

nodes-the-acceleration = 加速度。

nodes-the-stops-as-rrggbb-at = 漸層色標（格式為 #RRGGBB），至少需一項。

nodes-how-far-along = 漸層上的位置進度。

nodes-the-drawing-commands = 繪圖指令。

nodes-the-p-scale = \p 縮放等級。

nodes-what-one-built-line-holds = 單一組裝列包含的內容：來源列的所有片段，或單一單元的片段。

nodes-what-each-piece-means-for = 定義此組裝節點下亂數與粒子節點中「每個片段」的含義。

nodes-added-to-the-graph-s-3e1738af = 加到此組裝節點下各節點所使用的節點圖種子上的偏移值。

nodes-its-place-among-the-emits = 在同一單元的各輸出列中的排序位置；相同時依節點圖順序排列。

nodes-the-inner-nodes-and-wires = 群組內部的節點與連線。

nodes-the-ports-each-a-name = 連接埠清單，每項包含名稱與連接埠類型。

nodes-its-inputs-each-a-name = 輸入清單，每項包含名稱與連接埠類型。

# A line under the Calculate node's operation in the Node panel, on what the operation "add" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-plus-b = A 加 B。

# A line under the Calculate node's operation in the Node panel, on what the operation "subtract" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-minus-b = A 減 B。

# A line under the Calculate node's operation in the Node panel, on what the operation "multiply" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-times-b = A 乘 B。

# A line under the Calculate node's operation in the Node panel, on what the operation "divide" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-divided-by-b = A 除以 B。

# A line under the Calculate node's operation in the Node panel, on what the operation "modulo" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-what-is-left-of-a = A 除以 B 的餘數。

# A line under the Calculate node's operation in the Node panel, on what the operation "power" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-to-the-power-of = A 的 B 次方。

# A line under the Calculate node's operation in the Node panel, on what the operation "minimum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-smaller-of-a-and = A 與 B 中較小的值。

# A line under the Calculate node's operation in the Node panel, on what the operation "maximum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-larger-of-a-and = A 與 B 中較大的值。

# A line under the Calculate node's operation in the Node panel, on what the operation "floor" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-down-to-a = 將 A 無條件捨去至整數。

# A line under the Calculate node's operation in the Node panel, on what the operation "ceil" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-up-to-a = 將 A 無條件進位至整數。

# A line under the Calculate node's operation in the Node panel, on what the operation "round" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-to-the-nearest = 將 A 四捨五入至最接近的整數（0.5 進位）。

# A line under the Calculate node's operation in the Node panel, on what the operation "absolute" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-without-its-sign = A 的絕對值。

# A line under the Calculate node's operation in the Node panel, on what the operation "negate" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-with-its-sign-flipped = 反轉 A 的正負號。

# A line under the Calculate node's operation in the Node panel, on what the operation "sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-sine-of-a-degrees = A 度的正弦值，四捨五入至小數點後 6 位。

# A line under the Calculate node's operation in the Node panel, on what the operation "cosine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-cosine-of-a-degrees = A 度的餘弦值，四捨五入至小數點後 6 位。

# A line under the Calculate node's operation in the Node panel, on what the operation "clamp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-value-between-low-and = 將 Value 限制在 Low 與 High 之間。

# A line under the Calculate node's operation in the Node panel, on what the operation "lerp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-point-t-of-the = 從 A 到 B 按比例 T 插值：0 為 A，1 為 B。

# A line under the Calculate node's operation in the Node panel, on what the operation "map_range" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-moves-value-from-one-range = 將 Value 從原範圍對應到目標範圍的相同相對位置。

# A line under the Calculate node's operation in the Node panel, on what the operation "snap" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-value-to-the-nearest = 將 Value 四捨五入至最接近的 Step 倍數。

# A line under the Calculate node's operation in the Node panel, on what the operation "sign" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-1-when-a-is-above = A 為正數時回傳 1，負數時回傳 −1，否則回傳 0。

# A line under the Calculate node's operation in the Node panel, on what the operation "fraction" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-part-of-a-after = A 的小數部分。

# A line under the Calculate node's operation in the Node panel, on what the operation "square_root" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-square-root-of-a = A 的平方根。小於 0 時回傳 0 並回報問題。

# A line under the Calculate node's operation in the Node panel, on what the operation "log" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-natural-log-of-a = A 的自然對數，四捨五入至小數點後 6 位。小於或等於 0 時回傳 0 並回報問題。

# A line under the Calculate node's operation in the Node panel, on what the operation "exp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-raises-e-to-the-power = 計算 e 的 A 次方，四捨五入至小數點後 6 位。

# A line under the Calculate node's operation in the Node panel, on what the operation "tangent" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-tangent-of-a-degrees = A 度的正切值，四捨五入至小數點後 6 位。

# A line under the Calculate node's operation in the Node panel, on what the operation "atan2" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-angle-of-the-point = 座標點 (X, Y) 自右側逆時針起算的角度（度），四捨五入至小數點後 6 位。

# A line under the Calculate node's operation in the Node panel, on what the operation "distance" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-how-far-it-is-from = From 到 To 之間的距離。

# A line under the Calculate node's operation in the Node panel, on what the operation "angle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-direction-from-from-to = 從 From 指向 To 的方向角度（度），與 \frz 旋轉方向一致：右上為 45。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-smoothly-from-low-to = 隨 Phase 從 0 到 1 在 Low 與 High 之間平滑往復，並週期重複。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_triangle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-e663593c = 隨 Phase 從 0 到 1 在 Low 與 High 之間直線往復，並週期重複。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_square" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-low-for-the-first-half = 隨 Phase 從 0 到 1，前半週期輸出 Low，後半週期輸出 High，並週期重複。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_saw" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-71f1ecad = 隨 Phase 從 0 到 1 由 Low 線性上升至 High，再跳回 Low。

# A line under the Calculate node's operation in the Node panel, on what the operation "ease" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-t-between-0-and = 將 T 限制於 0 至 1 之間，再套用緩動曲線。

# A Random node's scope choice in the Node panel: one value for the whole graph run
# ----------
# A Particles node's scope choice in the Node panel: one layout for the whole graph run
# ----------
# A Build node's scope choice in the Node panel: one value for the whole graph run
nodes-the-graph-s-seed = 節點圖種子

# A Random node's scope choice in the Node panel: one value per subtitle line
# ----------
# A Particles node's scope choice in the Node panel: one layout per subtitle line
# ----------
# A Build node's scope choice in the Node panel: one value per built line
nodes-each-line = 每一字幕列

# A Random node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
# ----------
# A Particles node's scope choice in the Node panel: one layout per unit (syllable, character or furigana)
# ----------
# A Build node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
nodes-each-unit = 每一單元

# A Random node's scope choice in the Node panel: one value per generated piece
# ----------
# A Particles node's scope choice in the Node panel: one layout per generated piece
# ----------
# A Build node's scope choice in the Node panel: one value per generated piece
nodes-each-piece = 每一片段

# An Audio peaks anchor choice in the Node panel: read across the whole span
nodes-span = 整個區間

# An Audio peaks anchor choice in the Node panel: read around the span's start
nodes-start = 開頭

# An Audio peaks anchor choice in the Node panel: read around the span's midpoint
nodes-middle = 中點

# An Audio peaks anchor choice in the Node panel: read around the span's end
nodes-end = 結尾

nodes-the-code = 程式碼。

nodes-its-outputs = 輸出項目。

nodes-units = 單元

nodes-values = 數值

nodes-math = 數學

nodes-time = 時間

nodes-tags = 標籤

nodes-colours = 色彩

nodes-audio = 音訊

nodes-drawings = 繪圖

nodes-output = 輸出

nodes-groups = 群組

nodes-text-to-drawing = 文字轉繪圖

nodes-the-text-unwired-the-unit = 使用該列樣式字型將文字（未連接時為單元本身文字）繪製為 \p1 向量圖形，原點位於文字左上角，方式同 Yutils 的 text_to_shape；width 與 height 為文字尺寸。

nodes-combine-drawings = 合併繪圖

nodes-a-and-b-combined-each = 對繪圖 a 與 b 進行布林運算（聯集、從 a 減去 b、交集或差集）。保留各輸入的 \p 縮放並以 \p1 輸出。

nodes-how-to-combine-them = 合併方式。

nodes-group-arithmetic = 四則運算
nodes-group-rounding = 取整與捨入
nodes-group-comparison = 比較
nodes-group-waves-trig = 波形與三角函數
nodes-group-curves-mapping = 曲線與對應
nodes-group-points = 座標點
nodes-group-retime-line = 字幕列
nodes-group-retime-syl = 音節
nodes-group-retime-absolute = 絕對時間
nodes-group-tag-position = 定位與版面
nodes-group-tag-colour = 色彩與透明度
nodes-group-tag-border = 邊框與陰影
nodes-group-tag-font = 字型與縮放
nodes-group-tag-transform = 變形與裁切
nodes-group-tag-karaoke = 卡拉OK

nodes-choice-precision-auto = 自動（依標籤）
nodes-choice-precision-0 = 整數（0）
nodes-choice-precision-1 = 小數點後 1 位
nodes-choice-precision-2 = 小數點後 2 位
nodes-choice-precision-3 = 小數點後 3 位
nodes-choice-precision-4 = 小數點後 4 位
nodes-choice-precision-5 = 小數點後 5 位
nodes-choice-precision-6 = 小數點後 6 位

nodes-choice-unit-syl = 音節
nodes-choice-unit-line = 字幕列
nodes-choice-unit-char = 字元
nodes-choice-unit-furi = 振假名
nodes-choice-direction-across = 水平（由左至右）
nodes-choice-direction-down = 垂直（由上至下）
nodes-choice-shape-grid = 格線
nodes-choice-shape-circle = 圓形
nodes-choice-shape-path = 路徑
nodes-choice-area-rectangle = 矩形
nodes-choice-area-ellipse = 橢圓
nodes-choice-noise-gradient = 梯度雜訊
nodes-choice-noise-value = 數值雜訊
nodes-choice-space-screen = 畫面空間
nodes-choice-space-unit = 單元空間
nodes-choice-pattern-stripes = 條紋
nodes-choice-pattern-checkers = 棋盤格
nodes-choice-pattern-rings = 同心圓
nodes-choice-pattern-linear = 線性漸層
nodes-choice-pattern-radial = 放射狀漸層
nodes-choice-region-line = 字幕列框
nodes-choice-region-unit = 單元框
nodes-choice-region-frame = 整個影格
nodes-choice-trace-smooth = 平滑
nodes-choice-trace-blocky = 方塊
nodes-choice-layers-stacked = 堆疊
nodes-choice-layers-banded = 分帶
nodes-choice-cells-distance = 至最近點距離
nodes-choice-cells-edge = 細胞邊界
nodes-choice-cells-cell = 每格單一數值
nodes-choice-mix-mix = 混合
nodes-choice-mix-add = 相加
nodes-choice-mix-multiply = 相乘
nodes-choice-mix-minimum = 最小值
nodes-choice-mix-maximum = 最大值
nodes-choice-image-luma = 亮度
nodes-choice-image-alpha = 透明度
nodes-choice-image-red = 紅
nodes-choice-image-green = 綠
nodes-choice-image-blue = 藍
nodes-choice-image-once = 單次
nodes-choice-image-tile = 拼貼
nodes-choice-type-number = 數值
nodes-choice-type-text = 文字
nodes-choice-type-colour = 色彩
nodes-choice-type-alpha = 透明度
nodes-choice-type-time = 時間
nodes-choice-ease-linear = 線性
nodes-choice-ease-in = 緩入
nodes-choice-ease-out = 緩出
nodes-choice-ease-in-out = 緩入緩出
nodes-choice-cmp-less = 小於（<）
nodes-choice-cmp-less-or-equal = 小於或等於（≤）
nodes-choice-cmp-equal = 等於（=）
nodes-choice-cmp-not-equal = 不等於（≠）
nodes-choice-cmp-greater-or-equal = 大於或等於（≥）
nodes-choice-cmp-greater = 大於（>）
nodes-choice-calc-add = 加（+）
nodes-choice-calc-subtract = 減（−）
nodes-choice-calc-multiply = 乘（×）
nodes-choice-calc-divide = 除（÷）
nodes-choice-calc-modulo = 取餘數
nodes-choice-calc-power = 次方
nodes-choice-calc-square-root = 平方根
nodes-choice-calc-log = 自然對數
nodes-choice-calc-exp = 指數
nodes-choice-calc-absolute = 絕對值
nodes-choice-calc-negate = 取負值
nodes-choice-calc-sign = 正負號
nodes-choice-calc-floor = 無條件捨去
nodes-choice-calc-ceil = 無條件進位
nodes-choice-calc-round = 四捨五入
nodes-choice-calc-fraction = 小數部分
nodes-choice-calc-snap = 貼齊步距
nodes-choice-calc-minimum = 最小值
nodes-choice-calc-maximum = 最大值
nodes-choice-calc-clamp = 範圍限制
nodes-choice-calc-sine = 正弦
nodes-choice-calc-cosine = 餘弦
nodes-choice-calc-tangent = 正切
nodes-choice-calc-atan2 = 角度（atan2）
nodes-choice-calc-wave-sine = 正弦波
nodes-choice-calc-wave-triangle = 三角波
nodes-choice-calc-wave-square = 方波
nodes-choice-calc-wave-saw = 鋸齒波
nodes-choice-calc-lerp = 線性插值
nodes-choice-calc-map-range = 範圍對應
nodes-choice-calc-ease = 緩動
nodes-choice-calc-distance = 兩點距離
nodes-choice-calc-angle = 兩點角度
nodes-choice-retime-line = 整列
nodes-choice-retime-preline = 字幕列前
nodes-choice-retime-postline = 字幕列後
nodes-choice-retime-syl = 音節
nodes-choice-retime-presyl = 音節前
nodes-choice-retime-postsyl = 音節後
nodes-choice-retime-start2syl = 列開頭至音節
nodes-choice-retime-syl2end = 音節至列結尾
nodes-choice-retime-sylpct = 音節百分比
nodes-choice-retime-set = 指定起訖時間
nodes-choice-stagger-centre = 中央
nodes-choice-move-line = 整列（\move）
nodes-choice-move-pieces = 片段（陰影路徑）
nodes-choice-timing-by-length = 依距離
nodes-choice-timing-even = 等分步進
nodes-choice-combine-unite = 聯集
nodes-choice-combine-subtract = 差集（相減）
nodes-choice-combine-intersect = 交集
nodes-choice-combine-exclude = 互斥聯集
nodes-choice-unit-text-stripped = 純文字
nodes-choice-unit-text-raw = 含標籤原文
nodes-choice-unit-text-none = 無文字
nodes-choice-tag-an = 對齊（\an）
nodes-choice-tag-a = 舊版對齊（\a）
nodes-choice-tag-pos = 定位（\pos）
nodes-choice-tag-org = 原點（\org）
nodes-choice-tag-q = 換行樣式（\q）
nodes-choice-tag-pbo = 繪圖基線偏移（\pbo）
nodes-choice-tag-c = 主要色彩（\c）
nodes-choice-tag-1c = 主要色彩（\1c）
nodes-choice-tag-2c = 次要色彩（\2c）
nodes-choice-tag-3c = 外框色彩（\3c）
nodes-choice-tag-4c = 陰影色彩（\4c）
nodes-choice-tag-alpha = 整體透明度（\alpha）
nodes-choice-tag-1a = 主要透明度（\1a）
nodes-choice-tag-2a = 次要透明度（\2a）
nodes-choice-tag-3a = 外框透明度（\3a）
nodes-choice-tag-4a = 陰影透明度（\4a）
nodes-choice-tag-fade = 進階淡入淡出（\fade）
nodes-choice-tag-bord = 邊框（\bord）
nodes-choice-tag-xbord = 水平邊框（\xbord）
nodes-choice-tag-ybord = 垂直邊框（\ybord）
nodes-choice-tag-shad = 陰影深度（\shad）
nodes-choice-tag-xshad = 水平陰影（\xshad）
nodes-choice-tag-yshad = 垂直陰影（\yshad）
nodes-choice-tag-be = 邊緣模糊（\be）
nodes-choice-tag-blur = 高斯模糊（\blur）
nodes-choice-tag-fn = 字型名稱（\fn）
nodes-choice-tag-fs = 字型大小（\fs）
nodes-choice-tag-fscx = 水平縮放（\fscx）
nodes-choice-tag-fscy = 垂直縮放（\fscy）
nodes-choice-tag-fsp = 字元間距（\fsp）
nodes-choice-tag-b = 粗體（\b）
nodes-choice-tag-i = 斜體（\i）
nodes-choice-tag-u = 底線（\u）
nodes-choice-tag-s = 刪除線（\s）
nodes-choice-tag-fe = 字型編碼（\fe）
nodes-choice-tag-r = 重設樣式（\r）
nodes-choice-tag-fr = 旋轉（\fr）
nodes-choice-tag-frx = X 軸旋轉（\frx）
nodes-choice-tag-fry = Y 軸旋轉（\fry）
nodes-choice-tag-frz = Z 軸旋轉（\frz）
nodes-choice-tag-fax = X 軸傾斜（\fax）
nodes-choice-tag-fay = Y 軸傾斜（\fay）
nodes-choice-tag-clip = 裁切（\clip）
nodes-choice-tag-iclip = 反向裁切（\iclip）
nodes-choice-tag-p = 繪圖縮放（\p）
nodes-choice-tag-raw = 原始標籤
nodes-choice-tag-k = 卡拉OK（\k）
nodes-choice-tag-kf = 卡拉OK 填色（\kf）
nodes-choice-tag-ko = 卡拉OK 外框（\ko）
nodes-choice-tag-K = 卡拉OK 填色（\K）
nodes-choice-tag-kt = 卡拉OK 時間（\kt）
nodes-choice-search-placeholder = 搜尋選項…
nodes-choice-no-matches = 找不到相符的選項
nodes-field-a = A
nodes-field-accel = 加速度
nodes-field-alpha = 透明度
nodes-field-amount = 比例
nodes-field-anchor = 錨點
nodes-field-angle = 角度
nodes-field-area = 區域
nodes-field-b = B
nodes-field-c = C
nodes-field-cell = 格寬
nodes-field-code = 程式碼
nodes-field-colour = 色彩
nodes-field-colours = 色彩清單
nodes-field-columns = 欄數
nodes-field-count = 數量
nodes-field-d = D
nodes-field-detail = 細節
nodes-field-direction = 方向
nodes-field-drawing = 繪圖
nodes-field-e = E
nodes-field-ease = 緩動
nodes-field-end = 結束
nodes-field-end-offset = 結束偏移
nodes-field-fade = 淡入淡出
nodes-field-fade-in = 淡入
nodes-field-fade-out = 淡出
nodes-field-from = 起點
nodes-field-fx = 特效
nodes-field-height = 高度
nodes-field-high = 上限
nodes-field-index = 索引
nodes-field-invert = 反轉
nodes-field-jitter = 抖動
nodes-field-keep-tags = 保留標籤
nodes-field-kind = 類型
nodes-field-layer = 圖層
nodes-field-layers = 層疊方式
nodes-field-levels = 階層數
nodes-field-low = 下限
nodes-field-max = 最大值
nodes-field-min = 最小值
nodes-field-mode = 模式
nodes-field-octaves = 倍頻數
nodes-field-offset = 偏移
nodes-field-op = 運算
nodes-field-order = 順序
nodes-field-channel = 色版
nodes-field-file = 檔案
nodes-field-repeat = 重複
nodes-field-output = 輸出模式
nodes-field-p = 繪圖縮放
nodes-field-padding = 內距
nodes-field-path = 路徑
nodes-field-path-expression = 路徑運算式
nodes-field-per = 單位範圍
nodes-field-period = 週期
nodes-field-point = 座標點
nodes-field-point2 = 第二點
nodes-field-precision = 精確度
nodes-field-progress = 進度
nodes-field-q = 換行樣式
nodes-field-radius = 半徑
nodes-field-ratio = 比例
nodes-field-region = 區域
nodes-field-relative = 相對模式
nodes-field-rotation = 旋轉
nodes-field-roughness = 粗糙度
nodes-field-rows = 列數
nodes-field-scale = 縮放
nodes-field-scope = 作用範圍
nodes-field-seed = 種子
nodes-field-shape = 形狀
nodes-field-size = 尺寸
nodes-field-skip-blank = 略過空白
nodes-field-smoothing = 平滑
nodes-field-space = 座標空間
nodes-field-spacing = 間距
nodes-field-start = 開始
nodes-field-start-angle = 起始角度
nodes-field-start-offset = 開始偏移
nodes-field-step = 步距
nodes-field-strips = 條數
nodes-field-t1 = 開始時間
nodes-field-t2 = 結束時間
nodes-field-tag = 標籤
nodes-field-tags = 標籤
nodes-field-text = 文字
nodes-field-threshold = 閾值
nodes-field-time = 時間
nodes-field-timed = 啟用計時
nodes-field-timing = 時間分配
nodes-field-to = 終點
nodes-field-tolerance = 容許度
nodes-field-type = 類型
nodes-field-unit = 單元
nodes-field-unit-text = 單元文字
nodes-field-value = 數值
nodes-field-values = 數值清單
nodes-field-when = 條件
nodes-field-width = 寬度
nodes-field-x = X
nodes-field-y = Y

nodes-decimal-places-for-generated-tag = 產生標籤數值的小數位數（自動則依各標籤預設值）。

nodes-texture-levels = 紋理階層
nodes-each-unit-once-per-level = 針對紋理的每個階層處理一次各單元，並在區域內描繪為向量繪圖：第 k 層涵蓋紋理值高於或等於其閾值的區域（堆疊），或僅涵蓋至下一階層閾值之間（分帶）。無面積的階層不會產生單元。繪圖採指令碼像素座標，適用於 \an7\pos(0,0)。
nodes-how-many-levels = 階層數量。
nodes-the-levels-colours-as-a = 各階層的漸層色彩（格式為 #RRGGBB），至少需一項。
nodes-what-area-is-traced-the = 描繪範圍：單元所屬字幕列框、單元本身邊界框（兩者皆會加上內距）或整個指令碼解析度。
nodes-added-to-a-line-or = 在字幕列框或單元框四側額外擴張的像素數。
nodes-the-sampling-grid-s-step = 取樣格線步距（像素）。
nodes-how-far-a-simplified-outline = 簡化外框時允許偏離的最大像素距離。
nodes-traced-outlines-or-one-rectangle = 描繪平滑外框，或為每段同階層連續格產生一個矩形。
nodes-each-level-on-top-of = 每個階層疊加在底層之上，或每個像素僅歸屬單一階層。
nodes-the-drawings-p-scale = 繪圖的 \p 縮放等級。
nodes-trace = 描邊轉換
nodes-where-a-texture-is-at = 將區域內紋理值高於或等於閾值的範圍描繪為單一向量繪圖（方式同紋理階層的單一階層），可用於合併繪圖、陣列路徑或 \clip 標籤。繪圖採指令碼像素座標。
nodes-the-value-from-which-the = 判定為紋理內部的起始數值。
nodes-noise = 雜訊
nodes-seeded-noise-from-0-to = 介於 0 至 1 的種子雜訊：改良梯度雜訊或數值雜訊，依倍頻疊加。將時間接入 time 可沿第三軸演化。只要節點圖種子、節點與作用範圍相同，跨次執行與跨平台皆產生相同紋理。
nodes-where-the-noise-is-along = 雜訊在第三軸上的位置（ms）。
nodes-moves-the-pattern-by-this = 取樣前先平移圖樣的像素量。
nodes-improved-gradient-noise-or-value = 改良梯度雜訊或數值雜訊。
nodes-pixels-per-feature = 每個特徵的像素尺寸。
nodes-octaves-summed-1-plain-noise = 要疊加的倍頻層數（1 為基本雜訊）。
nodes-each-octave-s-strength-against = 每層倍頻相較於前一層的強度比例。
nodes-each-octave-s-frequency-against = 每層倍頻相較於前一層的頻率倍率。
nodes-the-ms-one-unit-of = 雜訊演化一個單位所需的時間（ms）。
nodes-one-pattern-for-the-whole = 決定圖樣範圍：整次執行共用、每列獨立、每單元獨立或每片段獨立。
nodes-sample-at-script-pixels-so = 在指令碼空間取樣（圖樣固定不動）或在單元空間取樣（圖樣隨單元移動）。
nodes-pattern = 圖樣
nodes-an-exact-pattern-from-0 = 精確的 0 至 1 圖樣：條紋、棋盤格、同心圓，或由 `from`（0）至 `to`（1）的線性／放射狀漸層。
nodes-the-pattern = 圖樣類型。
nodes-pixels-per-repeat = 每次重複的像素週期。
nodes-degrees-counter-clockwise = 逆時針角度（度）。
nodes-the-share-of-each-repeat = 條紋、棋盤格與同心圓在每個週期中數值為 1 所佔的比例。
nodes-where-a-linear-or-radial-fc616378 = 線性或放射狀漸層為 0 的位置，以及同心圓的中心。
nodes-where-a-linear-or-radial-9360ed86 = 線性或放射狀漸層為 1 的位置。
nodes-sample = 取樣
nodes-a-texture-s-value-at = 讀取紋理在指定座標點的數值（0 至 1）。
nodes-where-to-read-the-texture = 讀取紋理的位置（指令碼像素座標）。
nodes-cells = 細胞雜訊
nodes-seeded-cell-noise-from-0 = 介於 0 至 1 的種子細胞雜訊：每格產生一個隨機抖動點，輸出至最近點的距離、細胞邊界（次近距離減去最近距離）或每格單一固定值。
nodes-pixels-per-cell = 每個細胞格的像素寬度。
nodes-how-far-each-point-may = 各點偏離格心的最大距離（設為 0 產生規則格線）。
nodes-the-distance-to-the-nearest = 輸出至最近點距離、細胞邊界，或每格單一數值。
nodes-mix = 混合
nodes-two-textures-combined-point-by = 逐點合併兩張紋理並限制於 0 至 1：依比例混合、相加、相乘，或取較小／較大值。
nodes-how-much-of-b-0 = b 所佔比例：0 為 a，1 為 b。
nodes-adjust = 調整
nodes-a-texture-s-values-with = 將紋理數值由 low–high 重新對應至 0–1 並限制範圍，可選擇反轉。
nodes-the-value-that-becomes-0 = 對應為 0 的數值。
nodes-the-value-that-becomes-1 = 對應為 1 的數值。
nodes-turn-0-into-1-and = 將 0 轉為 1、1 轉為 0。
nodes-image = 圖片
nodes-an-image-file-beside-the = 取樣位於文件旁的圖片檔案（0 至 1）以描繪為向量繪圖。無法匯出為範本列。
nodes-relative-path-to-an-image = 圖片檔案相對於此文件的路徑。
nodes-image-size-as-a-percentage = 圖片尺寸相對於其原始像素的百分比。
nodes-which-channel-of-the-image = 要取樣的圖片色版。
nodes-place-the-image-once-or = 單次放置圖片，或沿兩個方向拼貼重複。
nodes-textures = 紋理
