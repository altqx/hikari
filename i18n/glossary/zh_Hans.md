# Simplified Chinese (zh_Hans) glossary

Terms and conventions for `i18n/locales/zh-Hans/*.ftl` (Mainland China
Simplified Chinese). Domain meanings follow `CONTEXT.md`.

## Style and conventions

- **Register and tone:** Concise, natural Mainland China desktop software
  Chinese. Commands, menu items, and buttons use short verb–object phrases
  (`打开`, `保存`, `另存为…`, `删除行`, `收集字体…`). Dialog messages,
  descriptions, and tooltips use clear, neutral prose without stiff English
  calques or superfluous polite padding (`无法保存文件。`, `是否保存更改？`).
  Address the user as `你` only when English directly says "you" and omitting
  the pronoun would be ambiguous.
- **Punctuation:** Use fullwidth Chinese punctuation inside Chinese sentences:
  `，。：；！？（）` and curved quotes `“”` / `‘’` (for quoted UI labels or
  names inside prose). Keep `…` (horizontal ellipsis) whenever the English
  source uses `…` to mark a command that opens a dialog. Omit trailing periods
  on single-clause labels, checkboxes, and menu items; keep `。` on complete
  multi-sentence or full-sentence descriptions.
- **Spacing:** No spaces between Chinese characters. Leave no extra spaces
  around fullwidth punctuation. A single half-width space between Chinese text
  and Latin words/numbers is optional, but stay consistent within a file
  (prefer a space around standalone Latin tokens and placeholders when it
  improves readability: `第 { $arg1 } 行，共 { $arg2 } 行`, `已选择 { $count } 行`).
- **Placeholders:** Preserve every Fluent variable (`{ $arg1 }`, `{ $arg2 }`,
  `{ $count }`, etc.) verbatim, adjusting word order for natural Chinese. In
  `automation-gettext.ftl`, preserve legacy `%1`, `%d`, `%s` placeholders and
  HTML tags verbatim.
- **Plurals:** Simplified Chinese uses `PluralRule::Single` (one form). Do not
  use `{ $count -> }` select expressions for ordinary count inflections; keep
  `{ $count }` with a natural measure word (`{ $count } 行`, `{ $count } 个词`,
  `{ $count } 秒`).
- **Accelerators:** Place the source's ASCII mnemonic in half-width
  parentheses after the Chinese text: `文件(&F)`, `保存(&S)`, `编辑(&E)`.
  Keep `&&` for a literal `&`.
- **Keep Latin/technical tokens intact:** Product names, formats, engines,
  units, keys, tags, and code keywords stay in Latin script: `HikariSub`,
  `Aegisub`, `ASS`, `SRT`, `MKV`, `HSS`, `CPS`, `FPS`, `libass`, `VSFilter`,
  `VSFilterMod`, `FFMS2`, `FFmpeg`, `Lua`, `MoonScript`, `Hunspell`, `Harper`,
  `MeCab`, `DependencyControl`, `GitHub`, `GitLab`, `Forgejo`, `MCP`,
  `mkvmerge`, `ms`, `cs`, `px`, `fps`, `Hz`, `Ctrl`, `Shift`, `Alt`, `\k`,
  `\pos`, `\fax`, `\fay`, `template`, `code`, `syl`, `pre-line`, `noblank`,
  `loop`.
- **Layout direction:** `main-window-layout-direction` is `LTR`.

## Terms

| English | Simplified Chinese | Notes |
|---|---|---|
| Line | 字幕行（简称：行） | A subtitle line; "selected lines" 已选行 / 选中的字幕行 |
| ASS event | ASS 事件 | Dialogue or Comment record in an ASS document |
| Line group | 行分组 | Nested expandable group; never 树 |
| Line wrap | 自动换行 / 换行 | Grid column: 换行 |
| Line editor | 行编辑器 | |
| Document | 文档 | Subtitle content being edited |
| Document tab | 文档标签页 | |
| Tab | 标签页 | |
| Untitled | 未命名 | |
| Session | 会话 | Restorable set of open documents |
| Project (folder opened with Open folder…) | 项目 | "Close project" 关闭项目 |
| Project file | 项目文件 | `.hikari/project.toml` |
| Project tier / Yours | 项目 / 个人 | Two tiers for shared settings and styles |
| Workspace | 工作区 | Panel arrangement of a tab |
| Side bar | 侧边栏 | Left/right icon strip and panel column |
| Panel | 面板 | |
| Grid (subtitle grid) | 字幕列表 | Panel name; "Grid filter" 字幕列表筛选器 |
| Editing target | 编辑目标 | |
| Tool target | 工具目标 | |
| Protected reference | 受保护的参考文档 | Short form: 参考文档 |
| Style | 样式 | Never 主题 |
| Style manager | 样式管理器 | |
| Style catalogue | 样式库 | |
| Font | 字体 | |
| Font catalogue | 字体库 | |
| Collect fonts | 收集字体 | Command and window; 正在收集字体 while running |
| Cloud style | 云端样式 | |
| Attachment | 附件 | |
| Script properties | 脚本属性 | Document-level ASS metadata |
| ASS override tag | ASS 特效标签（简称：标签） | |
| Override block | 标签块 | |
| Visual tool | 可视化工具 | |
| Visual tool names | 位置指针、文本定位、文本移动、文本缩放、文本 Z 轴旋转、文本 X / Y 轴旋转、矩形裁剪、矢量裁剪、矢量绘图、批量位移、Hydra、透视 | Consistent across rail, toolbar, and Hotkeys |
| Clip / vector clip | 裁剪 / 矢量裁剪 | |
| Drawing / shape | 绘图 / 图形 | |
| Quad (Perspective) | 四边形 | Outer / inner quad: 外四边形 / 内四边形 |
| Shear (`\fax`, `\fay`) | 切变 | |
| Ink bounds | 渲染边界 | Tight pixel bounds drawn by the renderer |
| Render check | 渲染检查 | |
| Keyframe | 关键帧 | |
| Frame | 帧 | |
| Frame rate (FPS) | 帧率 | |
| Characters per second (CPS) | 每秒字符数（CPS） | |
| Timing (activity) | 时间轴 / 打轴 | Use 时间轴 for panels/settings/tools, 调整时间轴 for actions |
| Time shift | 时间平移 | Window: 时间平移 |
| Timing postprocessor | 时间轴后处理器 | |
| Lead-in / lead-out | 前置延展 / 后置延展 | |
| Start time / end time / duration | 开始时间 / 结束时间 / 持续时间 | Short column headers: 开始 / 结束 / 时长 |
| Tap to time / tapping | 敲击打轴 / 敲击 | "Tap latency" 敲击延迟 |
| Beep (calibration) | 提示音 | |
| Vocal onsets | 人声起音 | |
| Karaoke | 卡拉OK | |
| Syllable | 音节 | |
| Karaoke block | 卡拉OK 块 | In `.hss` files |
| Karaoke line | 卡拉OK 行 | `\k` line in `.ass` |
| Karaoke templater | 卡拉OK 模板处理器 | |
| Template / Template editor | 模板 / 模板编辑器 | |
| Template line / code line | 模板行 / 代码行 | |
| Pre-line template | 行前模板 | |
| Modifier (template) | 修饰符 | Keep keyword names in Latin |
| Node effect | 节点特效 | |
| Node effects mode | 节点特效模式 | |
| Effect block | 特效块 | In `.hss` files |
| Generated line | 生成行 | Read-only output of templates/nodes/effects |
| Rules level | 规则级别 | `engine:` header in `.hss` |
| Bake | 烘焙 | Convert generated lines into ordinary lines |
| Compile | 编译 | Generate `.ass` or other format from `.hss` |
| HikariSub Source File | HikariSub 源文件 | `.hss` |
| Block | 块 | Record in a HikariSub Source File |
| Mux / Mux recipe | 封装 / 封装方案 | MKV muxing via `mkvmerge` |
| Chapter | 章节 | |
| Typesetting | 特效排版 | Or 排版 in compact labels |
| Kanji / Furigana / Romaji | 汉字 / 假名注音 / 罗马音 | |
| Kanji timer | 汉字打轴器 | |
| Translation mode | 翻译模式 | |
| Original text / Translated text | 原文 / 译文 | |
| Unconfirmed | 未确认 | Review flag on a line |
| Run (Translation mode) | 格式片段（简称：片段） | "Place run 1" 放置片段 1 |
| Run (macro/script) | 运行 | "Repeat last run" 重复上次运行 |
| Automation | 自动化 | |
| Automation macro / macro | 自动化宏 / 宏 | |
| Automation script | 自动化脚本 | |
| Autoload | 自动加载 | |
| Export filter | 导出筛选器 | |
| Hikari API | Hikari API | |
| Plugin | 插件 | `.hikariplugin` |
| Data-only plugin | 纯数据插件 | |
| Plugin marketplace | 插件市场 | |
| Install link | 安装链接 | `hikarisub://plugin/install?id=<id>` |
| Pinned key | 固定公钥 | |
| Unverified | 未验证 | Sideloaded plugin |
| Program (plugin manifest) | 外部程序 | |
| Problem | 问题 | Finding in the problems list |
| Operation | 操作 | Hikari API entry |
| AI tool | AI 工具 | |
| Skill | 技能 | Folder with `SKILL.md` |
| Attached Document | 附加文档 | Document referenced with `@` in AI |
| MCP server | MCP 服务器 | |
| User folder | 用户文件夹 | |
| Settings / Options | 设置 / 选项 | Window/menu: 设置; choice list: 选项 |
| Hotkey / shortcut | 快捷键 | |
| Audio | 音频 | |
| Volume | 音量 | |
| Spectrum / waveform | 频谱 / 波形 | |
| Video | 视频 | |
| Dummy video | 空白视频 | |
| Subtitles | 字幕 | |
| Actor | 说话人 | |
| Effect (ASS field) | 特效 | |
| Layer | 图层 | |
| Comment (line state) | 注释 | |
| Dialogue | 对白 | |
| Margin | 边距 | |
| Alignment | 对齐 | |
| Primary / secondary / outline / shadow colour | 主色 / 次色 / 边框色 / 阴影色 | |
| Colour | 颜色 | |
| Border / outline | 边框 / 描边 | |
| Scale / rotation | 缩放 / 旋转 | |
| Resolution | 分辨率 | |
| Resample (subtitles) | 重采样分辨率 | |
| Aspect ratio | 宽高比 | |
| Encoding | 编码 | |
| Renderer | 渲染器 | |
| Render | 渲染 | |
| Spell check / spellchecker | 拼写检查 / 拼写检查器 | |
| Grammar check | 语法检查 | |
| Dictionary | 词典 | |
| Find / replace / replace all | 查找 / 替换 / 全部替换 | |
| Undo / redo | 撤销 / 重做 | |
| Cut / copy / paste / duplicate | 剪切 / 复制 / 粘贴 / 复制行 | "Duplicate" lines: 创建副本 / 复制 |
| Commit (a line edit) | 提交 | |
| Autosave / Recovery | 自动保存 / 恢复 | |
| Theme / accent colour | 主题 / 强调色 | Light / Dark / High contrast: 浅色 / 深色 / 高对比度 |
| Notice / toast | 通知 | |
| Log | 日志 | |
| Crash report / freeze report | 崩溃报告 / 卡死报告 | |
| Update / Pre-release | 更新 / 预发布版 | |
| Release notes / What's new | 发行说明 / 新增功能 | |
| Home (page) | 主页 | |
| Recent files | 最近文件 | |
| Layout | 布局 | Built-in layouts: 编辑、时间轴、翻译、排版、卡拉OK |
| Dock / undock / float | 停靠 / 取消停靠 / 浮动 | |
| Dismiss / Discard / Revert | 忽略 / 放弃 / 还原 | |
| Reset / restore | 重置 / 恢复 | |
| Legacy (HikariSub legacy) | 旧版 | "Import legacy settings" 导入旧版设置 |
| Getting started | 快速入门 | |
| Inspector bar | 检查器栏 | |
| Active line | 当前行 | |
| Bookmark | 书签 | |
| Snap | 吸附 | |
| Zoom | 缩放 | |
| Regular expression | 正则表达式 | |
| Repository | 仓库 | Git working tree |
| Host / Host instance | 托管平台 / 托管实例 | GitHub, GitLab, Forgejo |
| Account (Host account) | 账号（托管账号） | |
| HikariSub account | HikariSub 账号 | |
| Pull request | 拉取请求 | On GitLab: 合并请求 |
| Check (Source control) | 检查 | |

## Hotkeys

- Hotkey command names match their menu item without the `(&X)` accelerator:
  `Find and replace` → `查找和替换`, `Collect fonts…` → `收集字体…`.
- Alternate bindings ending in `" alt"` append `（备用）`: `Commit alt` → `提交（备用）`.
- Grid `"Hide <column>"` commands name the column: `Hide actor` → `隐藏说话人列`.
- Hotkey scopes: `Global` 全局, `Subtitles` 字幕列表, `Editor` 编辑器, `Video` 视频, `Audio` 音频.
