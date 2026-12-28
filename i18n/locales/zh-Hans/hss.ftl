hss-not-saved = 未保存：.hss 格式无法表示此文档中的全部内容，磁盘上的文件未改动。

hss-not-saved-read-only = 未保存：文件为只读。

hss-not-saved-other-format = 未保存：.hss 文档只能保存为 .hss 格式，请使用“导出”转换为其他格式。

hss-not-saved-file = 未保存：无法写入 { $file }，磁盘上的文件未改动。

hss-not-saved-unreadable = 未保存：无法校验生成的 .hss 输出，磁盘上的文件未改动。

hss-not-saved-no-ids = 未保存：无法为新行生成 ID，磁盘上的文件未改动。

hss-path-not-in-file = 以下路径无法保存到 .hss 中，不会随文件保留：

hss-files-out-of-reach = 从新文件夹无法访问以下链接文件，重新打开时其内容将缺失：

hss-lost-included-line = 第 { $line } 行来自引入的文件，无法在此修改或删除。

hss-lost-karaoke-line = 第 { $line } 行属于卡拉OK 块，无法在此修改。

hss-lost-group = 第 { $line } 行的分组结构无法用 .hss 表示。

hss-lost-line = 第 { $line } 行在重新加载后会发生变化。

hss-lost-included-order = 引入文件中的行顺序发生了移动。

hss-lost-included-style = 样式 { $name } 来自引入的文件，无法在此移除。

hss-lost-style = 样式“{ $name }”在重新加载后会发生变化。

hss-lost-twin-style = 重复样式“{ $name }”：.hss 仅允许存在一个，请重命名或删除其中一个。

hss-lost-style-order = 无法保留样式顺序。

hss-lost-property = 无法保留脚本属性“{ $name }”。

hss-lost-fonts = 无法保留附加的字体和图形。

hss-lost-section = 无法保留区段“{ $name }”。

hss-lost-record = 无法保留：{ $name }

hss-lost-more = 以及另外 { $count } 项

hss-locked-lines = 已跳过以下行（归属于引入的文件或卡拉OK 块）：

hss-saved = 已保存 { $file }

hss-players-cant-open-hss = 播放器无法直接打开 .hss 文件。

hss-export-as = 导出为…

hss-always-write-an-ass = 同时自动生成 .ass 文件

hss-saved-without-ass = 已保存 { $file }，但未生成 { $ass }

hss-ass-is-another-file = { $ass } 并非由 .hss 文件生成，因此未改动。请重命名或移走它，以便在此处写入编译后的 .ass。

hss-ass-was-changed = { $ass } 已被外部修改，因此未改动。

hss-ass-not-written = 无法写入 { $ass }，已有文件未改动。

hss-making-lines = 正在生成 { $count } 行…

hss-stop-making-lines = 取消

hss-ass-not-made = { $file } 第 { $row } 行：{ $why }

hss-convert-title = 转换为 .hss

hss-convert-makes-beside = 在 { $ass } 同目录下创建 { $hss } 并打开。

hss-convert-makes = 创建 { $hss } 并打开。

hss-convert-looks-same = 字幕渲染效果完全一致。

hss-convert-looks-same-otherwise = 除下方的注音标记外，字幕渲染效果完全一致。

hss-convert-changes = 转换变化

hss-convert-notes = { $count } 条 QC 批注将保留为批注块

hss-convert-groups = { $count } 个行分组将各自转为独立块

hss-convert-readings = { $count } 行卡拉OK 行的注音（|）和高亮标记（#）将不再作为普通文字显示在画面上

hss-convert-left-behind = 不会迁移的内容

hss-convert-everything = 所有内容均可完整迁移。

hss-convert-hidden-style = 重复样式“{ $name }”已被后面的定义覆盖

hss-convert-file = 无法读取的附件 { $name }

hss-convert-local-path = { $path }（.hss 不保存绝对路径）

hss-convert-unreachable = { $path }（从 .hss 所在文件夹无法访问）

hss-convert-unused-extradata = 未使用的 Aegisub 附加数据（extradata）

hss-convert-section = 区段 { $name }

hss-convert-project-key = 项目设置 { $name }

hss-convert-hikari-section = 旧版 HikariSub 区段数据

hss-convert-scripts = 重新打开 .hss 时加载的脚本

hss-convert-scripts-ask = 除非已获授权，否则 HikariSub 在运行脚本前会先询问。

hss-convert-delete = 转换后删除 { $ass }

hss-convert-commit = 将两项更改一同提交：“{ $message }”

hss-convert-commit-message = 将 { $ass } 转换为 { $hss }

hss-convert-commit-only = 仅提交这两个文件，其他更改保持不变。

hss-convert-not-committed = 未执行提交。

hss-convert-convert = 转换

hss-convert-other-name = 选择其他名称…

hss-converted = 已转换为 { $hss }

hss-convert-ass-stays = { $ass } 仍保留在文件夹中。

hss-convert-ass-changed = { $ass } 在读取后发生变动，因此未删除。

hss-convert-not-confirmed = 无法确认 { $hss } 已写入磁盘，因此未删除 { $ass }。

hss-file-appeared = 在此期间已有其他程序创建了该文件，未写入任何内容。

hss-convert-same-file = { $hss } 指向 { $ass }，未写入任何内容。请选择其他名称。

hss-convert-ass-not-deleted = 无法将 { $ass } 移至回收站，文件仍留在文件夹中。

hss-not-converted = 无法转换此文件，未写入任何内容。

hss-convert-is-hss = 已经是 .hss 文件

hss-convert-only-ass = 仅支持转换 .ass 文件

hss-offer = HikariSub 源文件（.hss）以适合 Git 管理的纯文本格式整洁地保存卡拉OK、特效、批注和行分组。

hss-offer-mkv = 已从 { $mkv } 导入 ASS 字幕。是否迁移到 HikariSub 源文件（.hss），以便以适合 Git 管理的方式保存卡拉OK、特效、批注和行分组？

hss-offer-convert = 转换为 .hss…

hss-offer-not-now = 暂不

hss-bar-newer = { $file } 由更新版本的 HikariSub 创建，已以只读方式打开。

hss-bar-feature = { $file } 使用了不支持的特性“{ $name }”，已以只读方式打开且无法导出。

hss-bar-errors = { $file } 存在 { $count } 个错误，已以只读方式打开。

hss-bar-show-problems = 显示问题

hss-bar-save-copy = 另存副本…

hss-bar-templates = 此文件包含 { $count } 个尚未在本机运行的模板，其生成行当前缺失。

hss-bar-graphs = 此文件包含 { $count } 个含 Lua 代码且尚未在本机运行的节点图，其生成行当前缺失。

hss-bar-templates-waiting = 此文件包含 { $count } 个需要你授权才能运行的模板。

hss-bar-graphs-waiting = 此文件包含 { $count } 个含 Lua 代码、需要你授权才能运行的节点图。

hss-bar-templates-and-graphs = 此文件包含尚未在本机运行的模板和含 Lua 代码的节点图，其生成行当前缺失。

hss-bar-templates-and-graphs-waiting = 此文件包含需要你授权才能运行的模板和含 Lua 代码的节点图。

hss-bar-run-templates = 运行模板

hss-bar-run-graphs = 运行节点图

hss-bar-run-templates-and-graphs = 运行模板和节点图

hss-run-lua-title = 是否运行此文件中的 Lua 代码？

hss-run-lua-text = 仅在信任此文件来源时运行。

hss-copy-saved = 已将副本保存为 { $file }

hss-copy-stays-open = 当前标签页仍显示 { $file }。

hss-copy-over-open = 该文件已在其他标签页中打开，未被覆盖。请选择其他名称。

hss-copy-not-written = 无法写入副本，已有文件未改动。

hss-problem-include-cycle = 文件之间存在循环引入。

hss-problem-not-utf8 = 文件不是有效的 UTF-8 编码。

hss-problem-too-large = 文件超过 .hss 最大大小限制。

hss-problem-first-line = 首行必须为“HikariSub Source 1”。

hss-problem-newer-version = 由更新版本的 HikariSub 创建。

hss-problem-unknown-feature = 需要不支持的特性“{ $name }”。

hss-problem-text-format = 不支持的文本格式“{ $name }”。

hss-problem-git-conflict = 存在未解决的 Git 冲突。

hss-problem-syntax = .hss 语法无效。

hss-problem-needs-value = “{ $key }”缺少值。

hss-problem-no-body = “{ $key }”的值必须写在同一行。

hss-problem-id = “{ $value }”不是有效的 ID。

hss-problem-same-id = 重复的 ID：{ $id }。

hss-problem-no-such-id = “{ $key }”引用了不存在的 ID：{ $id }。

hss-problem-repeated = 重复的字段“{ $key }”。

hss-problem-time = “{ $value }”不是有效的时间。

hss-problem-negative-time = 时间 { $value } 不能为负数。

hss-problem-value = “{ $key }”的值“{ $value }”无效。

hss-problem-missing = 缺少字段“{ $key }”。

hss-problem-same-style = 重复的样式“{ $name }”。

hss-problem-same-plugin = 插件“{ $name }”存在重复的块。

hss-problem-default-editions = 只能有一个默认章节版本。

hss-problem-two-effects = 已有其他块从 { $id } 生成字幕行。请先烘焙再叠加特效。

hss-problem-two-effects-on-line = 已有其他块从第 { $line } 行生成字幕行。请先烘焙再叠加特效。

hss-problem-chapter-parent = 章节不能嵌套在自身内部。

hss-problem-chapter-end = 有序版本中的章节必须设置结束时间。

hss-problem-syllable-order = 音节的开始时间早于上一音节。

hss-problem-syllable-end = 音节的开始时间晚于卡拉OK 块的结束时间。

hss-problem-empty-end = “{ $key }”以空行结尾。

hss-problem-no-text = 此行没有文本。

hss-problem-text-last = 文本字段只能出现一次，且必须位于所有其他字段之后。

hss-problem-unknown = 未知字段“{ $name }”。

hss-problem-playres = 脚本分辨率与引入它的文件不一致。

hss-problem-chapters-dropped = 已忽略来自此引入文件的章节。

hss-problem-change-without-line = 此覆写不再匹配任何生成行，已被忽略，但仍保留在文件中。

hss-problem-script-path = ASS 无法引用 { $file }，已省略该脚本。

hss-problem-script-found = 在同目录下找到了脚本 { $file }。

hss-failure-lua = 尚未允许执行 Lua 代码

hss-failure-stopped = 已停止

hss-failure-not-supported = 当前版本的 HikariSub 不支持

hss-failure-frame-times = 需要视频帧时间

hss-failure-too-many-lines = 生成的行数过多，请减少循环次数或缩小作用音节范围

hss-failure-field = “{ $key }”缺失或无效

hss-failure-too-many-frames = 字幕行跨越帧数过多或结束时间过晚

hss-failure-gradient-points = “from”和“to”不能为同一点

hss-generated-lines = 生成行

hss-bake-bar = 由第 { $line } 行生成。

hss-bake-bar-edit = 编辑第 { $line } 行

hss-bake-bar-change = 仅修改此行

hss-bake-bar-leave-out = 仅排除此行

hss-bake-bar-bake = 烘焙为普通字幕行

hss-generated-bake = 烘焙

hss-generated-bake-all = 全部烘焙

hss-generated-reroll = 重新随机

hss-generated-reroll-all = 全部重新随机

hss-reroll-previews = 重新随机…

hss-reroll-title = 重新随机

hss-reroll-choose = 选择一个变体，或按 Esc 保留当前结果。

hss-reroll-try = 方案 { $number }

hss-reroll-making = 正在生成…

hss-picture-not-drawn = 无法渲染预览。

hss-reroll-six-more = 再生成 6 个

hss-reroll-also-changes = 另有 { $count } 行共用此特效，会随之一起改变。

hss-reroll-all-alike = 所有变体外观一致，此特效未使用随机效果。

hss-gallery-open = 卡拉OK 模板…

hss-gallery-title = 卡拉OK 模板

hss-gallery-this-file = 此文件中

hss-gallery-yours = 个人模板

hss-gallery-shipped = HikariSub 内置

hss-gallery-plugins = 来自插件

hss-gallery-of-style = 样式 { $style } 的模板

hss-gallery-in-use = 使用中

hss-gallery-keeps = { $style } 当前使用这些模板。

hss-gallery-changes = 应用于样式“{ $style }”：{ $count } 行卡拉OK 行将随之更新。

hss-gallery-replaces = 将替换 { $count } 个现有模板。

hss-gallery-removes-graphs = 将移除此卡拉OK 对应的 { $count } 个节点图：{ $names }。

hss-gallery-stays = { $count } 个共享或引入的模板将保持不变。

hss-gallery-graphs-stay = { $count } 个节点图将保留并继续生成字幕行。

hss-gallery-apply = 应用

hss-gallery-loop = 循环播放此行

hss-gallery-save-ask = 保存到个人模板…

hss-gallery-save = 保存

hss-gallery-name = 名称

hss-gallery-name-empty = 请输入名称。

hss-gallery-name-taken = 同名模板已存在。

hss-gallery-not-saved = 无法保存到用户文件夹。

hss-gallery-delete-ask = 删除…

hss-gallery-delete = 删除

hss-gallery-delete-title = 删除此模板？

hss-gallery-delete-text = 将从个人模板中移除“{ $title }”。已使用该模板的文件仍保留其副本。

hss-gallery-not-deleted = 无法删除模板。

hss-gallery-holds-lua = 包含第三方 Lua 代码，尚未运行。

hss-gallery-run-ask = 运行并预览…

hss-gallery-run = 运行并预览

hss-gallery-run-title = 是否运行此模板的 Lua 代码？

hss-gallery-run-text = 仅在信任来源时运行“{ $title }”。

hss-gallery-no-karaoke = 此文件中没有卡拉OK 行

hss-gallery-step = 应用卡拉OK 模板

hss-generated-remove = 移除特效

hss-generated-undo = 撤销

hss-change-line = 仅修改此行

hss-change-line-menu = 仅修改此行…

hss-change-stays = 由第 { $line } 行生成。重新生成时将保留你的修改。

hss-change-text = 文本

hss-change-start = 开始

hss-change-end = 结束

hss-change-layer = 图层

hss-change-style = 样式

hss-change-apply = 修改

hss-change-leave-out = 排除此行

hss-change-step-leave-out = 排除一行生成行

hss-undo-this-change = 撤销此项修改

hss-undo-its-changes = 撤销其生成行中的所有修改

hss-change-not-ready = 未修改：生成行尚未就绪，请稍后重试。

hss-change-moved = 未修改：字幕行已重新生成，此索引现指向另一行，请重试。

hss-change-stale = 未修改：此行已变动，请重新打开对话框再试。

hss-change-no-place = 无法单独编辑此生成行，因为其生成器未分配稳定的键值。请先烘焙后再编辑。

hss-changes-left-out = 已丢弃生成行上的 { $count } 处覆写，撤销可恢复。

hss-edit-gradient = 编辑渐变…

hss-edit-layers = 编辑图层…

hss-edit-motion = 编辑运动…

hss-edit-graph = 编辑节点图…

hss-edit-template = 编辑模板…

hss-remove-gradient = 移除渐变

hss-remove-layers = 移除图层

hss-remove-frames = 移除逐帧

hss-remove-motion = 移除运动

hss-bar-ass-was-changed = { $ass } 已被外部编辑，重新生成将覆盖那些改动。

hss-bar-bake-the-edits = 烘焙这些编辑

hss-bar-make-them-again = 重新生成…

hss-make-the-lines-again = 重新生成字幕行？

hss-changes-in-the-ass-are-lost = { $ass } 中的外部修改将会丢失。

hss-make-them-again = 重新生成

hss-baked-lines = 已烘焙 { $count } 行

hss-baked-left = { $count } 个源块仍保持生成状态（尚未就绪或位于引入文件中）。

hss-edits-left-in-includes = 引入文件中有 { $count } 个源块未被烘焙，在 { $ass } 中对其生成行所做的外部编辑将在重新编译时丢失。

hss-hide-in-the-preview = 在预览中隐藏

hss-update-rules = 更新规则

hss-update-rules-title = 更新规则级别？

hss-update-rules-text = 生成行可能会略有变化，操作可撤销。

hss-generated-included = 未烘焙：第 { $line } 行来自引入文件，请在该文件中烘焙。

hss-generated-nothing = 无变动：第 { $line } 行没有生成行。

hss-generated-nothing-to-bake = 无变动：此文件没有生成行。

hss-generated-not-ready = 未烘焙：部分生成行尚未就绪，未做任何更改。

hss-generated-read-only = 此文件为只读。

hss-generated-no-seed = 无变动：无法生成随机种子。

hss-only-in-hss = 仅 .hss 文件支持此功能。

hss-generated-none = 此文件没有生成器。

hss-generated-none-selected = 已选行没有生成器。

hss-rules-are-newest = 已使用最新的规则级别。

hss-edits-not-baked = 无法烘焙这些编辑

hss-file-and-ass-are-unchanged = .hss 和 .ass 文件均未改动。
hss-bar-no-include = 找不到引入文件 { $file }，已省略其字幕行与样式。

hss-bar-include-unused = 无法使用引入文件 { $file }，已省略其字幕行与样式。{ $why }

hss-bar-find-file = 查找文件…

hss-bar-remove-include = 从此文件中移除

hss-include-not-changed = 未做任何更改。{ $why }

hss-include-must-be-inside = 引入的文件必须位于项目文件夹内。

hss-include-stale = 文档已变动，请重试。

hss-problem-group-split = 行分组“{ $name }”已被拆分。

hss-move-together = 合并到一起

hss-step-find-include = 查找引入文件

hss-step-remove-include = 移除引入文件

hss-problem-unreadable = 无法读取此文件。

hss-problem-no-file = 找不到文件：{ $file }。

hss-problem-full-path = { $file } 为绝对路径，请改用相对于 .hss 文件的路径。

hss-problem-outside = { $file } 位于项目文件夹之外，不会被读取。

hss-problem-not-a-file = { $file } 不是文件。

hss-problem-includes-too-large = 引入的文件过多或体积过大。

hss-problem-id-in-two-files = { $first } 和 { $second } 中存在重复的 ID：{ $id }。

hss-bar-other-frames = 当前视频共 { $now } 帧，字幕原按 { $was } 帧打轴。

hss-bar-other-rate = 当前视频帧率为 { $now } fps，字幕原按 { $was } fps 打轴。

hss-bar-other-length = 当前视频时长为 { $now }，字幕原按 { $was } 打轴。

hss-bar-use-this-video = 使用此视频

hss-bar-open-another-video = 打开其他视频…

hss-bar-local-video = { $file } 位于项目文件夹之外，仅在本机记住，不会保存到 .hss 文件中。

hss-bar-choose-another-video = 选择其他视频…

hss-compile-warning = 警告：{ $text }

hss-compile-no-format = 无法从 { $file } 推断输出格式，请传入 --format。

hss-compile-only-for-ass = { $option } 仅适用于 ASS 格式。

hss-compile-over-its-source = 输出路径与此 .hss 的源文件相同，未写入任何内容，请选择其他名称。

hss-compile-not-written = 无法写入文件，已有文件未改动。

hss-compile-names-no-video = 此块需要视频帧时间。请在 .hss 文件头设置“video: ep01.mkv”，或在 HikariSub 中导出。

hss-compile-video-unread = 无法读取 { $video } 以获取帧时间。请修正 .hss 中的“video:”头，或在 HikariSub 中导出。

hss-problem-cant-make-lines = 暂不支持为此类块生成字幕行。

hss-problem-lua-not-allowed = 此文件尚未允许执行 Lua 代码。

hss-problem-lines-stopped = 已取消生成字幕行。

hss-problem-no-frame-times = 需要视频帧时间，请打开关联的视频。

hss-problem-bad-field = 字段“{ $field }”缺失或无效。

hss-problem-script = 此块的脚本执行失败：{ $text }

hss-problem-file-changed = { $file } 在此 .hss 保存后发生过变动。

hss-problem-font-not-found = 在文件、视频和系统中均未找到字体“{ $name }”，已使用回退字体测量。

hss-problem-video-not-read = 无法读取 { $video }，未使用其附加字体，请修正“video:”头。

hss-effect-not-split = 未拆分为逐帧

hss-effect-other-generator = 此处已有其他特效或节点图在生成字幕行，请先烘焙或移除。

hss-effect-not-a-line = 无法向卡拉OK 块、引入行或分组标题添加特效。

hss-effect-not-saved = 无法向此文件添加此特效。

hss-slow-to-play = 播放较卡顿：{ $count } 行

hss-slow-menu = 播放较卡顿

hss-slow-detail = { $ms } ms/帧（预算 { $budget } ms）

hss-slow-looking = 正在寻找更快的设置…

hss-slow-nothing-quicker = 没有可进一步提速的设置

hss-slow-ignore = 不再警告此行

hss-quicker-way = { $change }：每帧节省 { $ms } ms

hss-quicker-strips = 条带宽度由 { $from } 改为 { $to }

hss-quicker-spacing = 遮罩线间距由 { $from } 改为 { $to }

hss-quicker-glows = 发光层数由 { $from } 改为 { $to }

hss-quicker-shadow = 阴影步数由 { $from } 改为 { $to }

hss-quicker-shadow-steps = 阴影步数为 { $to }

hss-quicker-loop = 模板循环次数由 { $from } 次改为 { $to } 次

hss-quicker-named-loop = 循环“{ $name }”由 { $from } 次改为 { $to } 次

hss-quicker-copies = 节点“{ $node }”的副本数由 { $from } 改为 { $to }

hss-quicker-bar = 预览：{ $change }（每帧 { $ms } ms，原为 { $before } ms）。

hss-quicker-bar-others = 同时会影响另外 { $count } 个源行。

hss-quicker-use = 采用

hss-quicker-step = 优化字幕行播放性能

hss-quicker-stale = 文档已变动，请重试。

hss-problem-row-and-column = 第 { $row } 行，第 { $column } 列

hss-problem-in-line = 位于第 { $line } 行

hss-problem-before-line = 位于第 { $line } 行之前

hss-problem-after-line = 位于第 { $line } 行之后

hss-problem-include-has-error = { $file } 在第 { $row } 行第 { $column } 列存在错误。

hss-problem-file-unreadable = 无法读取 { $file }。

hss-problem-id-missing = 缺少 ID。

hss-problem-time-missing = 缺少时间。

hss-copy-effect = 复制特效

hss-paste-effect = 粘贴特效

hss-effect-copied = 已复制第 { $line } 行的特效

hss-no-effect-copied = 请先复制某一行的特效

hss-effect-pasted = 已将特效粘贴到 { $count } 行

hss-effect-not-pasted = 未粘贴特效

hss-effect-replaced = 已替换 { $count } 行上的现有特效。

hss-effect-outside-track = 运动数据未覆盖 { $count } 行。

hss-effect-unfit = 已跳过 { $count } 行不兼容的行（特效用于普通行，模板用于卡拉OK 行）。

hss-effect-is-there = 这些行已应用此特效。
