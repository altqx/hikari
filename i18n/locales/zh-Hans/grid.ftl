grid-grid = 字幕列表

grid-editing = 正在编辑：{ $arg1 }

grid-no-document-open = 未打开文档

grid-bake-animations = 烘焙动画

grid-show-subtitles-preview = 显示字幕预览

grid-filtering = 筛选

grid-filter-after-loading-subtitles = 加载字幕后自动筛选

grid-reverse-filtering = 反向筛选

grid-do-not-reset-previous-filtering = 不重置先前的筛选条件

grid-hide-lines-with-styles = 按样式隐藏字幕行

grid-start-time = 开始时间

grid-style = 样式

grid-filter-hides-selected-lines = 筛选时隐藏已选行

grid-hide-comments = 隐藏注释行

grid-show-unconfirmed = 仅显示未确认行

grid-show-untranslated = 仅显示未翻译行

grid-filter = 筛选

grid-turn-off-filtering = 关闭筛选

grid-ignore-filtering-in-some-actions = 部分操作中忽略筛选

grid-hide-empty-columns = 隐藏空白列

grid-reset-column-widths = 重置列宽

grid-copy-columns = 复制列

grid-paste-columns = 粘贴列

grid-select-a-line-first = 请先选择至少一行

grid-the-clipboard-has-no-text = 剪贴板中没有可粘贴的文本

grid-delete-text = 删除文本

grid-before = 之前

grid-after = 之后

grid-before-at-video-time = 之前（按视频时间）

grid-after-at-video-time = 之后（按视频时间）

grid-before-at-video-frame-time = 之前（按视频帧时间）

grid-after-at-video-frame-time = 之后（按视频帧时间）

grid-duplicate-line-s = 复制 { $count } 行

grid-paste-special = 选择性粘贴

grid-paste-translation-from-a-file = 从文件粘贴译文…

grid-join = 合并

grid-keep-first = 保留首行文本

grid-keep-last = 保留末行文本

grid-split = 拆分

grid-at-video-time = 按视频时间

grid-into-frames = 逐帧拆分

grid-into-characters = 逐字拆分

grid-into-words = 按词拆分

grid-by-wraps = 按换行拆分

grid-typesetting = 特效排版

grid-interpolate-across-lines = 跨行插值…

grid-select-at-least-three-lines = 请至少选择三行：首行、末行以及中间的过渡行。

grid-fills-the-lines-between-the = 在首尾两行之间对中间已选行的标签值进行插值

grid-swap-lines = 交换字幕行

grid-make-times-continuous = 使时间轴连续

grid-with-the-previous-line = 与上一行衔接

grid-with-the-next-line = 与下一行衔接

grid-convert-aegisub-folds-to-line = 将 Aegisub 折叠转换为行分组

grid-select-lines-visible-on-video = 选中当前视频画面可见的行

grid-translation-matching = 译文匹配

grid-delete-line-s = 删除 { $count } 行

grid-no-lines-match-the-filter = 没有符合筛选条件的字幕行

# %1 is the translated lines; %n all the lines that aren't comments.
grid-of-line-s-translated = 已翻译 { $arg1 } / { $count } 行

grid-line-group-description = 行分组说明

grid-rename = 重命名

grid-add-description = 添加说明

grid-aegisub-folds = Aegisub 折叠

grid-this-file-has-aegisub-folds = 此文件包含 { $count } 处 Aegisub 折叠。

grid-convert-to-line-groups = 转换为行分组

grid-aegisub-folds-became-line-groups = 已将 { $count } 处 Aegisub 折叠转换为行分组。

grid-folds-were-skipped-they-overlap = 已跳过 { $count } 处折叠，因为它们与现有行分组重叠或未成对匹配。

grid-this-would-leave-lines-outside = 此操作会使部分字幕行脱离其所在行分组

grid-nothing-was-changed = 未作任何更改。

grid-this-would-break-the-line = 此操作会破坏行分组“{ $arg1 }”。

grid-nothing-was-changed-remove-the = 未作任何更改。移除行分组会同时删除其说明行。请先移除分组再重试，或取消操作。

grid-cancel = 取消

grid-line-group = 行分组

grid-columns = 列

grid-add-selected-line-s = 添加 { $count } 个已选行

grid-copy-line-group = 复制行分组

grid-select-the-group-s-lines = 选中该分组的所有行

grid-change-description = 修改说明…

grid-ungroup = 取消分组

grid-insert = 插入

grid-make-line-group = 创建行分组

grid-cut = 剪切

grid-remove-group = 移除分组

grid-subtitle-lines = 字幕行

grid-line = 第 { $arg1 } 行

# disambiguation: A plugin's mark on a Grid row: the plugin's name, then what the mark means
grid-text-9c9b054a = { $arg1 }：{ $arg2 }

grid-layer = 图层

grid-end-time = 结束时间

grid-actor = 说话人

grid-speaker = 发言人

grid-left-margin = 左边距

grid-right-margin = 右边距

grid-vertical-margin = 垂直边距

grid-effect = 特效

# A Line's place in the work, a column of .hss files with the five values below
grid-status = 状态

grid-status-draft = 草稿

grid-status-translated = 已翻译

grid-status-edited = 已润色

grid-status-checked = 已校对

grid-status-final = 定稿

# The menu with a line's speaker, status, forced and sound description marks, in .hss files
grid-line-details = 行详情

grid-set-style = 设置样式

grid-set-style-ask = 设置样式…

grid-show-notes = 显示备注

grid-speaker-ask = 发言人…

grid-line-speaker = 所选字幕行的发言人

grid-new-speaker = 新建发言人…

grid-uses-the-actor = 使用说话人字段

# A subtitle that is shown even with subtitles turned off
grid-forced = 强制字幕

# A line that describes a sound, for viewers who can't hear it
grid-sound-description = 声音描述

grid-show-only = 仅显示

grid-show-all-lines = 显示所有行

# $values: the statuses that are shown, such as "Draft, Edited"
grid-shown-statuses = 状态：{ $values }

# $values: the speakers whose lines are shown
grid-shown-speakers = 发言人：{ $values }

# $filter: one of the two texts above
grid-stop-showing-only = 关闭“{ $filter }”

# The kanji line of a karaoke block, before its style's name
grid-karaoke-kanji = 汉字

grid-text-de40cea7 = 文本

grid-text-without-tags = 纯文本（不含标签）

grid-text-into-original = 文本粘贴到原文

grid-text-into-translation = 文本粘贴到译文

grid-start-tag-block = 起始标签块

grid-clip-clip-or-iclip = 裁剪（\clip 或 \iclip）

grid-only-these-tags = 仅包含以下标签

grid-changed = 已修改

grid-changed-saved = 已修改并保存

grid-unconfirmed = 未确认

grid-bookmarked = 已加书签

grid-qc-note-s = { $count } 条 QC 备注

grid-note-s = { $count } 条备注

# Said for a line that belongs to an included file
grid-read-only = 只读

grid-marked-by = 由 { $arg1 } 标记

grid-uncommitted = 未提交

grid-runs-not-placed = 有未放置的片段

grid-selected-hidden = 已选 { $count } 行，隐藏 { $arg1 } 行

grid-selected = 已选 { $count } 行

grid-original-text = 原文

grid-l = 层

grid-start = 开始

grid-end = 结束

grid-left = 左

grid-right = 右

grid-vert = 垂直

grid-cps = CPS

grid-wraps = 换行

grid-translation = 译文

grid-characters-per-second = 每秒字符数（CPS）

grid-line-wraps = 换行数

grid-fold-generated-lines = 折叠生成行

# A switch in the Grid's header, on while the lines that templates, graphs and effects make are shown
grid-show-generated-lines = 显示生成行

grid-generated-lines = { $count } 条生成行

# In the Text cell of a generated line that has no words
grid-drawing = 绘图

grid-folded = 已折叠

grid-unfolded = 已展开

grid-paste-the-clipboard-into-these-a30b0dbe = 将剪贴板内容粘贴到当前选中行的以下列

grid-paste-the-clipboard-into-these-bf955ccc = 将剪贴板内容粘贴到已选 { $arg1 } 行的以下列

grid-columns-to-copy-from-the-e239d240 = 从当前选中行复制以下列

grid-columns-to-copy-from-the-3dde3264 = 从已选 { $arg1 } 行复制以下列

grid-tags = 标签

grid-paste-puts-each-tag-into = 粘贴时会将各标签放入起始标签块，并替换已有的同类标签。

grid-select-all = 全选

grid-none = 无

grid-paste = 粘贴

grid-copy = 复制

grid-at-tag-blocks = 按标签块拆分

grid-every-n-frames-or-seconds = 按固定帧数或秒数拆分…

grid-split-every = 按间隔拆分

grid-every = 每隔

grid-piece-length = 分段长度

grid-frames = 帧

grid-seconds = 秒

grid-unit = 单位

grid-frames-need-a-video = 需要先打开视频。

grid-no-line-is-longer-than-a-piece = 所选字幕行均不长于一个分段。

grid-save-audio-of-selected-lines = 导出已选行音频…

grid-snap-to-the-scene = 吸附到场景边界

grid-error-s = { $count } 个错误

grid-warning-s = { $count } 个警告

grid-info = { $count } 条信息

grid-hint-s = { $count } 条提示

# disambiguation: A Grid row's problems: how many, then of each severity
grid-problem-s-cd0372f4 = { $count } 个问题：{ $arg1 }

grid-filter-the-grid = 筛选字幕列表

grid-move-lines-up = 上移字幕行

grid-move-lines-down = 下移字幕行

grid-delete-text-keep-tags = 删除文本并保留标签

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-show = 字幕列表标签显示：显示

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-replace = 字幕列表标签显示：替换为符号

# Status bar after the Cycle tags in the Grid shortcut; the mode is View › Tags in the Grid's row
grid-tags-in-the-grid-hide = 字幕列表标签显示：隐藏

grid-as-karaoke = 作为卡拉OK

grid-by-karaoke-syllables = 按卡拉OK 音节

grid-keep-layout = 保持排版位置

grid-open-a-subtitle-file-to-start = 打开字幕文件即可开始编辑。

grid-clear-or-adjust-the-active-filter = 清除或调整当前筛选条件以显示字幕行。

# $name is a branch, a tag or a commit
grid-marks-since = 变更标记：{ $name }
grid-stop-marks-since = 改回标记自上次提交以来的变更（不再对比 { $name }）

# At the end of a line in a .hss while its template, graph or effect runs
grid-making-lines = 生成中…

# At the end of a line in a .hss after the user stopped its template, graph or effect
grid-stopped-making-lines = 已停止

# At the end of a line in a .hss: how many lines were made from it, and what made them, as in “52 · template syl”
grid-made-lines = { $count } · { $by }

# At the end of a line in a .hss when no lines could be made from it. $reason is a short sentence
grid-couldnt-make-lines = ! { $reason }

# Tooltip of a line's generated lines after their eye was closed
grid-hidden-in-the-preview = 已在预览中隐藏，导出时仍会包含

# In the menu of a generated line that was changed by hand
grid-undo-this-change = 撤销此修改

# What made lines, after their number. $class is a template keyword such as “syl”
grid-made-by-template = 模板 { $class }

grid-made-by-graph = 节点图 { $name }

grid-made-by-gradient = 渐变

grid-made-by-layers = 图层

grid-made-by-frames = 逐帧

grid-made-by-motion = 运动

grid-ask-ai-about-selection = 向 AI 询问选中内容…
