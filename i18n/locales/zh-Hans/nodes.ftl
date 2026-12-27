nodes-for-each = 遍历

nodes-repeat = 重复

nodes-each-unit-count-times-j = 将每个单元重复 `count` 次，j 从 1 递增至 count。

nodes-frames = 按帧

nodes-unit-info = 单元信息

nodes-each-unit-of-every-karaoke = 遍历节点图所作用的每一行卡拉OK 字幕的各个单元：整行、音节、字符或假名注音。可跳过空白单元（零时长或仅含空格）。

nodes-each-unit-once-per-step = 从 `start` 到 `end`（绝对 ms）按时间步长逐次遍历每个单元；若未指定，则使用单元自身的时间范围。

nodes-number = 数值

nodes-a-number = 一个数值。

nodes-text = 文本

nodes-a-text = 一段文本字符串。

nodes-colour = 颜色

nodes-a-colour = 一个颜色值。

nodes-point = 坐标点

nodes-a-point-from-its-coordinates = 由坐标构成的点。

nodes-choose = 选择

nodes-one-of-a-list-of = 按从 1 开始的索引从列表中取值（超出末尾时循环）。

nodes-calculate = 计算

nodes-compare = 比较

nodes-whether-a-stands-in-that = 检查 a 与 b 是否满足选定的比较关系。

nodes-progress = 进度

nodes-how-far-index-is-through = 计算 index 在 count 中的归一化位置（0 到 1），支持缓动。

nodes-random = 随机数

nodes-a-seeded-random-number-from = 在 min 到 max 之间生成带种子的随机数；当 step 大于 0 时，按从 min 起的 step 倍数取值。相同的图种子、节点与作用域在每次运行和各平台上都会得到相同结果。

nodes-retime = 重设时间

nodes-a-line-s-start-and = 参照模板处理器的 retime(mode, start_offset, end_offset) 计算开始和结束时间。

nodes-several-tags = 多个标签

nodes-move-after-before-with-its = 在 `before` 之后附加 \move（启用计时时附带时间参数），或在“构建”节点内通过投影移动各个片段。

nodes-how-loud-the-audio-is = 测量单元范围内（或从 Start 到 End，单位 ms）的音频响度。Level 为峰值振幅（0 到 1），Low 与 High 为最小和最大采样值（−1 到 1）。无音频时返回 0。

nodes-the-units-of-the-current = 将当前行的各单元拼接为一行：每个单元先输出其标签，再输出其文本（未连线时默认使用单元自身文本）。

nodes-one-line-per-unit-the = 每个单元输出一行：沿用原行并应用此处的起止时间、图层、标签和文本（或绘图），特效字段设为“fx <图名称>”。未连线的时间沿用原行。输出顺序与模板处理器一致：先整行单元，再按音节，最后按 `order`。

nodes-a-graph-inside-a-node = 封装在单个节点内的子节点图。其输入对应“组输入”端口，输出对应“组输出”端口。

nodes-lua-code-run-in-the = 在自动化辅助进程中为每行运行一次 Lua 代码（需先信任文档的 Lua）。从全局变量读取输入，向全局变量写入输出；不提供随机数。

nodes-the-first-step-s-start = 第一步的开始时间（为 null 时使用单元开始时间）。

nodes-the-last-step-s-end = 最后一步的结束时间（为 null 时使用单元结束时间）。

nodes-the-values-type = 值的类型。

nodes-added-to-the-graph-s-51f1fea7 = 叠加到节点图种子上的偏移值。

nodes-the-templater-s-retime-mode = 模板处理器的 retime 模式。

nodes-when-it-starts-from-the = 相对于字幕行开始的起始时间。

nodes-the-unit-s-text-while-6ff94710 = 未连线时的后备单元文本：纯文本、带标签原文或无文本。

nodes-write-the-line = 是否输出该行。

nodes-its-layer = 该行的图层。

nodes-the-unit-s-text-while-6fd78121 = 未连接文本或绘图时的后备单元文本：纯文本、带标签原文或无文本。

nodes-stagger = 交错延迟

nodes-clip-gradient = 裁剪渐变

nodes-each-unit-once-per-strip = 将每个单元的包围盒按水平并排或垂直堆叠切成多条，逐条输出：\clip 矩形（整数像素，边缘紧邻）及沿渐变采样的颜色。

nodes-array = 阵列

nodes-each-unit-once-per-copy = 将每个单元按网格、圆形或沿路径均匀复制排布。角度单位为度（与 \frz 相同）。

nodes-particles = 粒子

nodes-each-unit-once-per-particle = 以每个单元为中心，在矩形或椭圆区域内随机散布副本。给定种子和字幕行时，跨运行和跨平台结果完全一致。

nodes-highlights = 高亮

nodes-each-syllable-or-character-once = 按模板处理器的 multi 规则，为每个音节或字符的每次高亮输出一次，提供高亮的开始、结束与时长。假名注音或整行单元仅有自身一次。

nodes-inline-fx = Inline-fx

nodes-only-the-units-whose-inline = 仅保留 inline-fx（{"{"}\-name{"}"}，持续至下一个声明）等于 `fx` 的单元，行为与模板处理器的 fx 修饰符一致。字符继承所属音节的值；整行单元没有 inline-fx。

nodes-what-the-karaoke-templater-s = 提供卡拉OK 模板处理器中各项 $variables 对当前单元及所在行的值，舍入方式与模板处理器相同。音节时间均相对于行起点计算。line_alignment 取该行首个 \an，若无则取其样式对齐。

nodes-source-tags = 源标签

nodes-the-unit-s-values-from = 读取原行特效标签中该单元的对应值，未设置时回退到其样式默认值。

nodes-works-out-a-number-from = 根据选定的运算，由输入计算出数值。

nodes-step-times-the-place-index = step 乘以位置序号：从开头算为 index - 1，从末尾算为 count - index，或距中点的距离。

nodes-tag = 标签

nodes-one-override-tag-after-before = 在 `before` 之后附加一个特效标签。

nodes-several-override-tags-after-before = 在 Before 之后按顺序附加多个特效标签。每一行可使用固定值，也可公开为输入端口。

nodes-move = 移动

nodes-fade = 淡入淡出

nodes-fad-after-before = 在 `before` 之后附加 \fad。

nodes-transform = 变换

nodes-t-over-tags-after-before = 在 `before` 之后附加作用于 `tags` 的 \t（启用计时时包含 t1 与 t2，加速度不为 1 时包含 accel）。

nodes-gradient = 渐变

nodes-the-colour-at-progress-0 = 沿均匀分布的色标计算进度（0 到 1）处的颜色。

nodes-audio-peaks = 音频峰值

nodes-shape = 图形

nodes-a-vector-drawing = 一段矢量绘图。

nodes-join = 拼接

nodes-build = 构建

nodes-gathers-pieces-into-one-line = 将多个片段合并为一行，时间跨度从最早片段的开始到最晚片段的结束。未连线的片段文本沿用“输出”节点的单元文本。

nodes-emit = 输出

nodes-group = 节点组

nodes-group-input = 组输入

nodes-inside-a-group-its-inputs = 在节点组内部提供该组的输入端口。

nodes-group-output = 组输出

nodes-inside-a-group-its-outputs = 在节点组内部收集数值并作为该组的输出端口。

nodes-lua = Lua

nodes-what-one-unit-is = 单个单元的粒度。

nodes-leave-out-units-with-no = 跳过时长为零或仅包含空白字符的单元。

nodes-keep-the-source-line-s = 在每个单元上保留原行首个标签块和行内标签；冲突时以节点图生成的标签为准。

nodes-how-many-times = 重复次数。

nodes-one-step-in-ms = 单步时长，单位 ms。

nodes-how-many-strips = 条带数量。

nodes-strips-side-by-side-from = 条带从左到右并排，或从上到下堆叠。

nodes-the-gradient-s-stops-as = 渐变色标，格式为 #RRGGBB，至少一个。

nodes-added-to-the-box-on = 在包围盒四边额外扩展的像素值。

nodes-where-the-copies-go = 副本的排布方式。

nodes-grid-copies-in-a-row = 网格：每行的副本数。

nodes-grid-rows = 网格：行数。

nodes-grid-from-one-copy-to = 网格：相邻副本间距，格式为 [水平, 垂直]。

nodes-circle-and-path-how-many = 圆形与路径：副本数量。

nodes-circle-its-radius = 圆形：半径。

nodes-circle-the-first-copy-s = 圆形：首个副本的角度（从右侧逆时针计，单位为度）。

nodes-rotate-and-scale-the-copies = 围绕单元位置旋转并缩放各副本的偏移量。

nodes-degrees-counter-clockwise-to-rotate-2453e857 = 逆时针旋转偏移量并叠加到角度上的度数。

nodes-scale-the-offsets-in-percent = 偏移量的缩放百分比。

nodes-how-many-particles = 粒子数量。

nodes-the-area-they-spread-over = 粒子散布区域的形状。

nodes-the-area-s-width = 区域宽度。

nodes-the-area-s-height = 区域高度。

nodes-one-layout-for-the-whole = 随机布局的作用范围：整次运行共用、按行、按单元（跨重复与跨帧保持一致）或按片段。

nodes-the-span-s-start-null = 时间段起点（为 null 时使用单元开始时间）。

nodes-the-span-s-end-null = 时间段终点（为 null 时使用单元结束时间）。

nodes-the-window-in-ms-the = 平滑平均窗口，单位 ms（0 表示关闭平滑）。

nodes-whether-to-read-the-whole = 读取整段区间，还是读取其中某一时刻附近。

nodes-leave-out-highlights-with-no = 跳过时长为零的高亮。

nodes-the-inline-fx-name-empty = 要匹配的 inline-fx 名称（留空则匹配无 inline-fx 的单元）。

nodes-the-number = 数值。

nodes-the-text = 文本内容。

nodes-the-colour-as-rrggbb = 颜色值，格式为 #RRGGBB。

nodes-across = 水平坐标。

nodes-down = 垂直坐标。

nodes-the-values-at-least-one = 候选值列表，至少包含一项。

nodes-the-place = 位置序号。

nodes-the-operation = 运算类型。

nodes-the-first-operand = 第一个操作数。

nodes-the-second-operand = 第二个操作数。

nodes-the-third-operand = 第三个操作数。

nodes-the-fourth-operand = 第四个操作数。

nodes-the-fifth-operand = 第五个操作数。

nodes-the-first-point = 第一个点。

nodes-the-second-point = 第二个点。

nodes-the-easing-quadratic-for-ease = 缓动曲线（二次方），用于 ease 运算。

nodes-the-relation = 比较关系。

nodes-the-easing-quadratic = 缓动曲线（二次方）。

nodes-the-place-from-1 = 当前序号（从 1 开始）。

nodes-how-many-places = 总数。

nodes-the-smallest-value = 最小值。

nodes-the-largest-value = 最大值。

nodes-0-any-value = 步长（0 表示允许任意值）。

nodes-one-number-for-the-whole = 随机数的作用范围：整次运行共用、按行、按单元（跨重复与跨帧保持一致）或按片段。

nodes-added-to-the-start-sylpct = 叠加到开始时间的偏移（sylpct 模式下为百分比）。

nodes-added-to-the-end-sylpct = 叠加到结束时间的偏移（sylpct 模式下为百分比）。

nodes-where-the-first-unit-is = 起始基准位置。

nodes-the-time-between-places = 相邻位置之间的时间间隔。

nodes-the-tag-without-its-backslash = 不含前导反斜杠的标签名。

nodes-its-number = 标签数值。

nodes-its-point-as-x-y = 坐标点，格式为 [x, y]。

nodes-its-second-point = 第二个坐标点。

nodes-its-colour-as-rrggbb = 颜色值，格式为 #RRGGBB。

nodes-its-alpha-0-opaque-to = 透明度，0（不透明）到 255。

nodes-its-text = 文本值。

nodes-vector-drawing-commands-for-clip = 用于 clip 或 iclip 的矢量绘图命令。

nodes-seven-fade-values-a1-a2 = 七个淡入淡出参数：a1、a2、a3（0 到 255）及 t1、t2、t3、t4（ms）。

nodes-the-tag-rows-each-a = 标签行列表，每行包含一个标签、对应值及可选输入端口标记。

nodes-where-it-starts-as-x = 起点坐标，格式为 [x, y]。

nodes-where-it-ends = 终点坐标。

nodes-write-t1-and-t2 = 写入 t1 和 t2。

nodes-when-it-ends = 结束时间。

nodes-read-from-and-to-as = 将起点和终点视为相对于单元位置的偏移，并应用旋转和缩放。

nodes-degrees-counter-clockwise-to-rotate-e203cccf = 逆时针旋转偏移量的度数。

nodes-move-the-whole-line-with = 用 \move 移动整行，或在“构建”节点内通过投影移动各个片段。

nodes-points-along-the-path-as = 路径上的坐标点，格式为 x1, y1, x2, y2…。

nodes-lua-expression-giving-x-y = 根据 t（0 到 1）、index、count 和 u 计算 x, y 的 Lua 表达式。

nodes-how-steps-share-the-piece = 各步分配片段时长的方式：按距离或等时长。

nodes-the-fade-in-in-ms = 淡入时长，单位 ms。

nodes-the-fade-out-in-ms = 淡出时长，单位 ms。

nodes-the-acceleration = 加速度。

nodes-the-stops-as-rrggbb-at = 色标列表，格式为 #RRGGBB，至少一个。

nodes-how-far-along = 沿渐变的进度位置。

nodes-the-drawing-commands = 绘图命令。

nodes-the-p-scale = \p 缩放级别。

nodes-what-one-built-line-holds = 单条构建行的内容范围：原行的全部片段，或单个单元的片段。

nodes-what-each-piece-means-for = 在此“构建”节点下，“随机数”和“粒子”节点中“每个片段”的含义。

nodes-added-to-the-graph-s-3e1738af = 叠加到此“构建”节点下各节点图种子上的偏移值。

nodes-its-place-among-the-emits = 在同一单元的多个“输出”节点中的排序位置；相同时按节点图顺序。

nodes-the-inner-nodes-and-wires = 内部节点与连线。

nodes-the-ports-each-a-name = 端口列表，每项包含名称和端口类型。

nodes-its-inputs-each-a-name = 输入列表，每项包含名称和端口类型。

# A line under the Calculate node's operation in the Node panel, on what the operation "add" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-plus-b = A 加 B。

# A line under the Calculate node's operation in the Node panel, on what the operation "subtract" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-minus-b = A 减 B。

# A line under the Calculate node's operation in the Node panel, on what the operation "multiply" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-times-b = A 乘 B。

# A line under the Calculate node's operation in the Node panel, on what the operation "divide" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-divided-by-b = A 除以 B。

# A line under the Calculate node's operation in the Node panel, on what the operation "modulo" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-what-is-left-of-a = A 除以 B 的余数。

# A line under the Calculate node's operation in the Node panel, on what the operation "power" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-to-the-power-of = A 的 B 次幂。

# A line under the Calculate node's operation in the Node panel, on what the operation "minimum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-smaller-of-a-and = A 与 B 中较小的值。

# A line under the Calculate node's operation in the Node panel, on what the operation "maximum" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-larger-of-a-and = A 与 B 中较大的值。

# A line under the Calculate node's operation in the Node panel, on what the operation "floor" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-down-to-a = 将 A 向下取整为整数。

# A line under the Calculate node's operation in the Node panel, on what the operation "ceil" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-up-to-a = 将 A 向上取整为整数。

# A line under the Calculate node's operation in the Node panel, on what the operation "round" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-a-to-the-nearest = 将 A 四舍五入到最近整数（半值向上进位）。

# A line under the Calculate node's operation in the Node panel, on what the operation "absolute" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-without-its-sign = A 的绝对值（去除符号）。

# A line under the Calculate node's operation in the Node panel, on what the operation "negate" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-a-with-its-sign-flipped = 对 A 取反。

# A line under the Calculate node's operation in the Node panel, on what the operation "sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-sine-of-a-degrees = A（角度）的正弦值，保留 6 位小数。

# A line under the Calculate node's operation in the Node panel, on what the operation "cosine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-cosine-of-a-degrees = A（角度）的余弦值，保留 6 位小数。

# A line under the Calculate node's operation in the Node panel, on what the operation "clamp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-value-between-low-and = 将 Value 限制在 Low 与 High 之间。

# A line under the Calculate node's operation in the Node panel, on what the operation "lerp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-point-t-of-the = 从 A 到 B 进度为 T 的插值点：0 返回 A，1 返回 B。

# A line under the Calculate node's operation in the Node panel, on what the operation "map_range" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-moves-value-from-one-range = 将 Value 从一个区间按比例映射到另一个区间。

# A line under the Calculate node's operation in the Node panel, on what the operation "snap" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rounds-value-to-the-nearest = 将 Value 吸附到最接近的 Step 倍数。

# A line under the Calculate node's operation in the Node panel, on what the operation "sign" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-1-when-a-is-above = A 为正时返回 1，为负时返回 −1，否则返回 0。

# A line under the Calculate node's operation in the Node panel, on what the operation "fraction" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-part-of-a-after = A 的小数部分。

# A line under the Calculate node's operation in the Node panel, on what the operation "square_root" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-square-root-of-a = A 的平方根。小于 0 时返回 0 并报告问题。

# A line under the Calculate node's operation in the Node panel, on what the operation "log" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-natural-log-of-a = A 的自然对数，保留 6 位小数。小于等于 0 时返回 0 并报告问题。

# A line under the Calculate node's operation in the Node panel, on what the operation "exp" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-raises-e-to-the-power = e 的 A 次幂，保留 6 位小数。

# A line under the Calculate node's operation in the Node panel, on what the operation "tangent" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-tangent-of-a-degrees = A（角度）的正切值，保留 6 位小数。

# A line under the Calculate node's operation in the Node panel, on what the operation "atan2" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-angle-of-the-point = 点 (X, Y) 相对右方向逆时针的角度，保留 6 位小数。

# A line under the Calculate node's operation in the Node panel, on what the operation "distance" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-how-far-it-is-from = From 到 To 之间的距离。

# A line under the Calculate node's operation in the Node panel, on what the operation "angle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-the-direction-from-from-to = 从 From 指向 To 的方向角度（与 \frz 一致：右上为 45）。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_sine" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-smoothly-from-low-to = 当 Phase 从 0 增至 1 时，从 Low 平滑上升至 High 再回落，并循环往复。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_triangle" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-e663593c = 当 Phase 从 0 增至 1 时，从 Low 线性上升至 High 再线性回落，并循环往复。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_square" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-low-for-the-first-half = 当 Phase 从 0 增至 1 时，前半周期输出 Low，后半周期输出 High，并循环往复。

# A line under the Calculate node's operation in the Node panel, on what the operation "wave_saw" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-rises-straight-from-low-to-71f1ecad = 当 Phase 从 0 增至 1 时，从 Low 线性上升至 High，然后跳回 Low。

# A line under the Calculate node's operation in the Node panel, on what the operation "ease" does. Input names (A, B, Value, T…) are the panel's untranslated labels; keep them as written
nodes-keeps-t-between-0-and = 将 T 限制在 0 到 1 之间，再按选定曲线应用缓动。

# A Random node's scope choice in the Node panel: one value for the whole graph run
# ----------
# A Particles node's scope choice in the Node panel: one layout for the whole graph run
# ----------
# A Build node's scope choice in the Node panel: one value for the whole graph run
nodes-the-graph-s-seed = 节点图种子

# A Random node's scope choice in the Node panel: one value per subtitle line
# ----------
# A Particles node's scope choice in the Node panel: one layout per subtitle line
# ----------
# A Build node's scope choice in the Node panel: one value per built line
nodes-each-line = 每行

# A Random node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
# ----------
# A Particles node's scope choice in the Node panel: one layout per unit (syllable, character or furigana)
# ----------
# A Build node's scope choice in the Node panel: one value per unit (syllable, character or furigana)
nodes-each-unit = 每个单元

# A Random node's scope choice in the Node panel: one value per generated piece
# ----------
# A Particles node's scope choice in the Node panel: one layout per generated piece
# ----------
# A Build node's scope choice in the Node panel: one value per generated piece
nodes-each-piece = 每个片段

# An Audio peaks anchor choice in the Node panel: read across the whole span
nodes-span = 整个区间

# An Audio peaks anchor choice in the Node panel: read around the span's start
nodes-start = 开始

# An Audio peaks anchor choice in the Node panel: read around the span's midpoint
nodes-middle = 中点

# An Audio peaks anchor choice in the Node panel: read around the span's end
nodes-end = 结束

nodes-the-code = 代码内容。

nodes-its-outputs = 输出列表。

nodes-units = 单元

nodes-values = 数值与常量

nodes-math = 数学

nodes-time = 时间

nodes-tags = 标签

nodes-colours = 颜色

nodes-audio = 音频

nodes-drawings = 绘图

nodes-output = 输出

nodes-groups = 节点组

nodes-text-to-drawing = 文本转绘图

nodes-the-text-unwired-the-unit = 使用原行样式的字体，将文本（未连线时取单元自身文本）按 \p1 从左上角转为矢量绘图，效果与 Yutils 的 text_to_shape 一致。width 和 height 为文本尺寸。

nodes-combine-drawings = 布尔运算绘图

nodes-a-and-b-combined-each = 对绘图 a 和 b 执行合并、相减（a 减 b）、相交或异或运算。保留各输入的 \p 缩放比例，并以 \p1 输出。

nodes-how-to-combine-them = 布尔组合方式。

nodes-group-arithmetic = 算术
nodes-group-rounding = 取整
nodes-group-comparison = 比较
nodes-group-waves-trig = 波形与三角函数
nodes-group-curves-mapping = 曲线与映射
nodes-group-points = 坐标点
nodes-group-retime-line = 字幕行
nodes-group-retime-syl = 音节
nodes-group-retime-absolute = 绝对时间
nodes-group-tag-position = 位置与布局
nodes-group-tag-colour = 颜色与透明度
nodes-group-tag-border = 边框与阴影
nodes-group-tag-font = 字体与缩放
nodes-group-tag-transform = 变换与裁剪
nodes-group-tag-karaoke = 卡拉OK

nodes-choice-precision-auto = 自动（按标签）
nodes-choice-precision-0 = 整数（0）
nodes-choice-precision-1 = 1 位小数
nodes-choice-precision-2 = 2 位小数
nodes-choice-precision-3 = 3 位小数
nodes-choice-precision-4 = 4 位小数
nodes-choice-precision-5 = 5 位小数
nodes-choice-precision-6 = 6 位小数

nodes-choice-unit-syl = 音节
nodes-choice-unit-line = 字幕行
nodes-choice-unit-char = 字符
nodes-choice-unit-furi = 假名注音
nodes-choice-direction-across = 横向（从左到右）
nodes-choice-direction-down = 纵向（从上到下）
nodes-choice-shape-grid = 网格
nodes-choice-shape-circle = 圆形
nodes-choice-shape-path = 路径
nodes-choice-area-rectangle = 矩形
nodes-choice-area-ellipse = 椭圆
nodes-choice-noise-gradient = 梯度噪声
nodes-choice-noise-value = 值噪声
nodes-choice-space-screen = 画面空间
nodes-choice-space-unit = 单元空间
nodes-choice-pattern-stripes = 条纹
nodes-choice-pattern-checkers = 棋盘格
nodes-choice-pattern-rings = 同心圆环
nodes-choice-pattern-linear = 线性渐变
nodes-choice-pattern-radial = 径向渐变
nodes-choice-region-line = 整行包围盒
nodes-choice-region-unit = 单元包围盒
nodes-choice-region-frame = 整个画面
nodes-choice-trace-smooth = 平滑轮廓
nodes-choice-trace-blocky = 像素块
nodes-choice-layers-stacked = 堆叠层
nodes-choice-layers-banded = 分带层
nodes-choice-cells-distance = 到最近点的距离
nodes-choice-cells-edge = 单元间边缘
nodes-choice-cells-cell = 每单元单值
nodes-choice-mix-mix = 混合
nodes-choice-mix-add = 相加
nodes-choice-mix-multiply = 相乘
nodes-choice-mix-minimum = 最小值
nodes-choice-mix-maximum = 最大值
nodes-choice-image-luma = 亮度
nodes-choice-image-alpha = 不透明度
nodes-choice-image-red = 红
nodes-choice-image-green = 绿
nodes-choice-image-blue = 蓝
nodes-choice-image-once = 单次放置
nodes-choice-image-tile = 平铺
nodes-choice-type-number = 数值
nodes-choice-type-text = 文本
nodes-choice-type-colour = 颜色
nodes-choice-type-alpha = 透明度
nodes-choice-type-time = 时间
nodes-choice-ease-linear = 线性
nodes-choice-ease-in = 缓入
nodes-choice-ease-out = 缓出
nodes-choice-ease-in-out = 缓入缓出
nodes-choice-cmp-less = 小于（<）
nodes-choice-cmp-less-or-equal = 小于等于（≤）
nodes-choice-cmp-equal = 等于（=）
nodes-choice-cmp-not-equal = 不等于（≠）
nodes-choice-cmp-greater-or-equal = 大于等于（≥）
nodes-choice-cmp-greater = 大于（>）
nodes-choice-calc-add = 加（+）
nodes-choice-calc-subtract = 减（−）
nodes-choice-calc-multiply = 乘（×）
nodes-choice-calc-divide = 除（÷）
nodes-choice-calc-modulo = 取余
nodes-choice-calc-power = 乘方
nodes-choice-calc-square-root = 平方根
nodes-choice-calc-log = 自然对数
nodes-choice-calc-exp = 指数
nodes-choice-calc-absolute = 绝对值
nodes-choice-calc-negate = 取反
nodes-choice-calc-sign = 符号函数
nodes-choice-calc-floor = 向下取整
nodes-choice-calc-ceil = 向上取整
nodes-choice-calc-round = 四舍五入
nodes-choice-calc-fraction = 小数部分
nodes-choice-calc-snap = 吸附到步长
nodes-choice-calc-minimum = 最小值
nodes-choice-calc-maximum = 最大值
nodes-choice-calc-clamp = 钳制范围
nodes-choice-calc-sine = 正弦
nodes-choice-calc-cosine = 余弦
nodes-choice-calc-tangent = 正切
nodes-choice-calc-atan2 = 角度（atan2）
nodes-choice-calc-wave-sine = 正弦波
nodes-choice-calc-wave-triangle = 三角波
nodes-choice-calc-wave-square = 方波
nodes-choice-calc-wave-saw = 锯齿波
nodes-choice-calc-lerp = 线性插值
nodes-choice-calc-map-range = 范围映射
nodes-choice-calc-ease = 缓动
nodes-choice-calc-distance = 两点距离
nodes-choice-calc-angle = 两点角度
nodes-choice-retime-line = 整行
nodes-choice-retime-preline = 行前
nodes-choice-retime-postline = 行后
nodes-choice-retime-syl = 音节
nodes-choice-retime-presyl = 音节前
nodes-choice-retime-postsyl = 音节后
nodes-choice-retime-start2syl = 行首至音节
nodes-choice-retime-syl2end = 音节至行尾
nodes-choice-retime-sylpct = 音节百分比
nodes-choice-retime-set = 指定起止时间
nodes-choice-stagger-centre = 居中
nodes-choice-move-line = 整行（\move）
nodes-choice-move-pieces = 片段（投影路径）
nodes-choice-timing-by-length = 按距离
nodes-choice-timing-even = 等时长步进
nodes-choice-combine-unite = 合并
nodes-choice-combine-subtract = 相减
nodes-choice-combine-intersect = 相交
nodes-choice-combine-exclude = 异或
nodes-choice-unit-text-stripped = 纯文本
nodes-choice-unit-text-raw = 带标签原文
nodes-choice-unit-text-none = 无文本
nodes-choice-tag-an = 对齐（\an）
nodes-choice-tag-a = 旧版对齐（\a）
nodes-choice-tag-pos = 位置（\pos）
nodes-choice-tag-org = 原点（\org）
nodes-choice-tag-q = 换行样式（\q）
nodes-choice-tag-pbo = 绘图基线偏移（\pbo）
nodes-choice-tag-c = 主色（\c）
nodes-choice-tag-1c = 主色（\1c）
nodes-choice-tag-2c = 次色（\2c）
nodes-choice-tag-3c = 边框色（\3c）
nodes-choice-tag-4c = 阴影色（\4c）
nodes-choice-tag-alpha = 整体透明度（\alpha）
nodes-choice-tag-1a = 主色透明度（\1a）
nodes-choice-tag-2a = 次色透明度（\2a）
nodes-choice-tag-3a = 边框透明度（\3a）
nodes-choice-tag-4a = 阴影透明度（\4a）
nodes-choice-tag-fade = 复杂淡入淡出（\fade）
nodes-choice-tag-bord = 边框（\bord）
nodes-choice-tag-xbord = 水平边框（\xbord）
nodes-choice-tag-ybord = 垂直边框（\ybord）
nodes-choice-tag-shad = 阴影深度（\shad）
nodes-choice-tag-xshad = 水平阴影（\xshad）
nodes-choice-tag-yshad = 垂直阴影（\yshad）
nodes-choice-tag-be = 边缘模糊（\be）
nodes-choice-tag-blur = 高斯模糊（\blur）
nodes-choice-tag-fn = 字体名称（\fn）
nodes-choice-tag-fs = 字号（\fs）
nodes-choice-tag-fscx = 水平缩放（\fscx）
nodes-choice-tag-fscy = 垂直缩放（\fscy）
nodes-choice-tag-fsp = 字间距（\fsp）
nodes-choice-tag-b = 粗体（\b）
nodes-choice-tag-i = 斜体（\i）
nodes-choice-tag-u = 下划线（\u）
nodes-choice-tag-s = 删除线（\s）
nodes-choice-tag-fe = 字体编码（\fe）
nodes-choice-tag-r = 重置样式（\r）
nodes-choice-tag-fr = 旋转（\fr）
nodes-choice-tag-frx = X 轴旋转（\frx）
nodes-choice-tag-fry = Y 轴旋转（\fry）
nodes-choice-tag-frz = Z 轴旋转（\frz）
nodes-choice-tag-fax = X 轴切变（\fax）
nodes-choice-tag-fay = Y 轴切变（\fay）
nodes-choice-tag-clip = 裁剪（\clip）
nodes-choice-tag-iclip = 反向裁剪（\iclip）
nodes-choice-tag-p = 绘图缩放（\p）
nodes-choice-tag-raw = 原始标签
nodes-choice-tag-k = 卡拉OK（\k）
nodes-choice-tag-kf = 卡拉OK 填充（\kf）
nodes-choice-tag-ko = 卡拉OK 描边（\ko）
nodes-choice-tag-K = 卡拉OK 填充（\K）
nodes-choice-tag-kt = 卡拉OK 时间（\kt）
nodes-choice-search-placeholder = 搜索选项…
nodes-choice-no-matches = 无匹配选项
nodes-field-a = A
nodes-field-accel = 加速度
nodes-field-alpha = 透明度
nodes-field-amount = 比例
nodes-field-anchor = 锚点
nodes-field-angle = 角度
nodes-field-area = 区域
nodes-field-b = B
nodes-field-c = C
nodes-field-cell = 单元格
nodes-field-code = 代码
nodes-field-colour = 颜色
nodes-field-colours = 颜色列表
nodes-field-columns = 列数
nodes-field-count = 数量
nodes-field-d = D
nodes-field-detail = 细节
nodes-field-direction = 方向
nodes-field-drawing = 绘图
nodes-field-e = E
nodes-field-ease = 缓动
nodes-field-end = 结束
nodes-field-end-offset = 结束偏移
nodes-field-fade = 淡入淡出
nodes-field-fade-in = 淡入
nodes-field-fade-out = 淡出
nodes-field-from = 起点
nodes-field-fx = 特效名
nodes-field-height = 高度
nodes-field-high = 上限
nodes-field-index = 索引
nodes-field-invert = 反转
nodes-field-jitter = 抖动
nodes-field-keep-tags = 保留标签
nodes-field-kind = 类型
nodes-field-layer = 图层
nodes-field-layers = 层模式
nodes-field-levels = 层级数
nodes-field-low = 下限
nodes-field-max = 最大值
nodes-field-min = 最小值
nodes-field-mode = 模式
nodes-field-octaves = 倍频层数
nodes-field-offset = 偏移
nodes-field-op = 运算
nodes-field-order = 顺序
nodes-field-channel = 通道
nodes-field-file = 文件
nodes-field-repeat = 重复方式
nodes-field-output = 输出
nodes-field-p = 绘图缩放
nodes-field-padding = 边距扩展
nodes-field-path = 路径
nodes-field-path-expression = 路径表达式
nodes-field-per = 分组粒度
nodes-field-period = 周期
nodes-field-point = 坐标点
nodes-field-point2 = 第二坐标点
nodes-field-precision = 精度
nodes-field-progress = 进度
nodes-field-q = 换行样式
nodes-field-radius = 半径
nodes-field-ratio = 占空比
nodes-field-region = 区域
nodes-field-relative = 相对坐标
nodes-field-rotation = 旋转
nodes-field-roughness = 粗糙度
nodes-field-rows = 行数
nodes-field-scale = 缩放
nodes-field-scope = 作用域
nodes-field-seed = 种子
nodes-field-shape = 形状
nodes-field-size = 尺寸
nodes-field-skip-blank = 跳过空白
nodes-field-smoothing = 平滑
nodes-field-space = 坐标空间
nodes-field-spacing = 间距
nodes-field-start = 开始
nodes-field-start-angle = 起始角度
nodes-field-start-offset = 开始偏移
nodes-field-step = 步长
nodes-field-strips = 条带数
nodes-field-t1 = 开始时间
nodes-field-t2 = 结束时间
nodes-field-tag = 标签
nodes-field-tags = 标签
nodes-field-text = 文本
nodes-field-threshold = 阈值
nodes-field-time = 时间
nodes-field-timed = 启用计时
nodes-field-timing = 计时方式
nodes-field-to = 终点
nodes-field-tolerance = 容差
nodes-field-type = 类型
nodes-field-unit = 单元
nodes-field-unit-text = 单元文本
nodes-field-value = 值
nodes-field-values = 值列表
nodes-field-when = 触发条件
nodes-field-width = 宽度
nodes-field-x = X
nodes-field-y = Y

nodes-decimal-places-for-generated-tag = 生成标签数值的小数位数（自动模式按各标签默认值处理）。

nodes-texture-levels = 纹理分层
nodes-each-unit-once-per-level = 针对纹理的每个层级，为每个单元在指定区域内追踪生成矢量绘图：第 k 层覆盖纹理值大于等于阈值的区域（堆叠层）或仅到下一阈值之前（分带层）。面积为空的层级不输出单元。绘图采用脚本像素坐标，配合 \an7\pos(0,0) 使用。
nodes-how-many-levels = 层级数量。
nodes-the-levels-colours-as-a = 各层级的渐变颜色，格式为 #RRGGBB，至少一个。
nodes-what-area-is-traced-the = 追踪区域：单元所在行的包围盒、单元自身包围盒（均向外扩展边距）或整个脚本分辨率。
nodes-added-to-a-line-or = 在行或单元包围盒四边额外扩展的像素值。
nodes-the-sampling-grid-s-step = 采样网格步长，单位像素。
nodes-how-far-a-simplified-outline = 简化轮廓允许偏离的最大距离，单位像素。
nodes-traced-outlines-or-one-rectangle = 追踪平滑轮廓，或为每段同层级像素生成矩形块。
nodes-each-level-on-top-of = 各层逐层叠加，或每个像素仅归属单一层级。
nodes-the-drawings-p-scale = 绘图的 \p 缩放级别。
nodes-trace = 轮廓追踪
nodes-where-a-texture-is-at = 将纹理值大于等于阈值的区域追踪为单个矢量绘图（方式同“纹理分层”的单层）：可用于“布尔运算绘图”、“阵列”路径或 \clip 标签。绘图采用脚本像素坐标。
nodes-the-value-from-which-the = 判定纹理处于内部的阈值。
nodes-noise = 噪声
nodes-seeded-noise-from-0-to = 带种子的 0 到 1 噪声：改进型梯度噪声或值噪声，支持多倍频叠加。向 time 接入时间值可沿第三轴演化。相同的图种子、节点与作用域在每次运行和各平台上都会生成相同纹理。
nodes-where-the-noise-is-along = 噪声沿第三轴的位置，单位 ms。
nodes-moves-the-pattern-by-this = 采样前将图案平移的像素距离。
nodes-improved-gradient-noise-or-value = 改进型梯度噪声或值噪声。
nodes-pixels-per-feature = 每个噪声特征所占像素数。
nodes-octaves-summed-1-plain-noise = 叠加的倍频层数（1 为单层普通噪声）。
nodes-each-octave-s-strength-against = 每一层倍频相对上一层的振幅比例。
nodes-each-octave-s-frequency-against = 每一层倍频相对上一层的频率比例。
nodes-the-ms-one-unit-of = 噪声演化一个单位对应的时长，单位 ms。
nodes-one-pattern-for-the-whole = 纹理的作用范围：整次运行共用、按行、按单元或按片段。
nodes-sample-at-script-pixels-so = 在脚本画面空间采样（图案固定不动）或在单元空间采样（图案随单元移动）。
nodes-pattern = 图案
nodes-an-exact-pattern-from-0 = 精确的 0 到 1 数学图案：条纹、棋盘格、同心圆环，或从 `from`（0）到 `to`（1）的线性/径向渐变。
nodes-the-pattern = 图案类型。
nodes-pixels-per-repeat = 每个重复周期的像素数。
nodes-degrees-counter-clockwise = 逆时针旋转角度。
nodes-the-share-of-each-repeat = 每个周期中取值为 1 的占比（用于条纹、棋盘格和同心圆环）。
nodes-where-a-linear-or-radial-fc616378 = 线性或径向渐变为 0 的位置，也是同心圆环的圆心。
nodes-where-a-linear-or-radial-9360ed86 = 线性或径向渐变为 1 的位置。
nodes-sample = 纹理采样
nodes-a-texture-s-value-at = 读取纹理在指定坐标点处的值（0 到 1）。
nodes-where-to-read-the-texture = 读取纹理的脚本像素坐标。
nodes-cells = 细胞噪声
nodes-seeded-cell-noise-from-0 = 带种子的 0 到 1 细胞噪声：每个单元格内随机放置一个抖动特征点，可输出到最近点的距离、单元格间边缘（次近距离减最近距离）或每格单一常值。
nodes-pixels-per-cell = 每个单元格的像素尺寸。
nodes-how-far-each-point-may = 特征点偏离单元格中心的最大幅度（0 表示规则网格）。
nodes-the-distance-to-the-nearest = 输出到最近点的距离、单元格间边缘，或每格单一值。
nodes-mix = 纹理混合
nodes-two-textures-combined-point-by = 逐点组合两张纹理并钳制到 0–1：按比例混合、相加、相乘，或取较小/较大值。
nodes-how-much-of-b-0 = 纹理 b 的占比：0 为纯 a，1 为纯 b。
nodes-adjust = 纹理调整
nodes-a-texture-s-values-with = 将纹理值从 low–high 重映射到 0–1 并钳制，支持反相。
nodes-the-value-that-becomes-0 = 映射为 0 的输入值。
nodes-the-value-that-becomes-1 = 映射为 1 的输入值。
nodes-turn-0-into-1-and = 将 0 转为 1、1 转为 0。
nodes-image = 图像
nodes-an-image-file-beside-the = 对文档同目录下的图像文件进行采样（0 到 1），用于追踪生成矢量绘图。无法导出为模板行。
nodes-relative-path-to-an-image = 相对于文档位置的图像文件路径。
nodes-image-size-as-a-percentage = 图像尺寸相对原始像素的百分比。
nodes-which-channel-of-the-image = 要采样的图像通道。
nodes-place-the-image-once-or = 仅放置一次图像，或在两个方向上平铺。
nodes-textures = 纹理
