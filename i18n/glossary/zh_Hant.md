# Traditional Chinese (zh_Hant) glossary

Terms and conventions for `i18n/locales/zh-Hant/*.ftl` (Taiwan / Hong Kong
Traditional Chinese software and subtitling conventions). Domain meanings
follow `CONTEXT.md`.

> **Important:** Write genuine Traditional Chinese idioms and Taiwan software
> terminology (`檔案`, `資料夾`, `設定`, `快速鍵`, `影格`, `算繪`, `字型`,
> `預設`, `外掛程式`, `快取`, `解析度`, `專案`, `工作階段`). Never produce
> `zh-Hant` by mechanically converting characters from `zh-Hans`.

## Style and conventions

- **Register and tone:** Concise, natural Taiwan Traditional Chinese desktop
  copy. Commands, menu items, and buttons use direct verb–object phrases
  (`開啟`, `儲存`, `另存新檔…`, `刪除字幕列`, `收集字型…`). Descriptions,
  questions, and error messages use clear, natural prose (`無法儲存檔案。`,
  `要儲存變更嗎？`, `請重試。`). Use `您` only sparingly in formal prompts
  where English explicitly addresses "you"; omit the pronoun when natural.
- **Punctuation:** Use Taiwan fullwidth punctuation: `，。：；！？（）` and
  corner quotes `「」` (primary) and `『』` (nested), never curved `“”` in
  Chinese prose. Keep `…` (horizontal ellipsis) where the English source uses
  `…`. Omit trailing periods on short labels, checkboxes, and menu items; use
  `。` on complete sentence descriptions and notices.
- **Spacing:** No spaces between Chinese characters or around fullwidth
  punctuation. Insert a half-width space around standalone Latin words, numbers,
  and placeholders where it aids legibility (`第 { $arg1 } 列，共 { $arg2 } 列`,
  `已選取 { $count } 列`).
- **Placeholders:** Preserve every Fluent variable (`{ $arg1 }`, `{ $arg2 }`,
  `{ $count }`, etc.) verbatim, adjusting word order to sound natural. In
  `automation-gettext.ftl`, keep `%1`, `%d`, `%s` and HTML tags verbatim.
- **Plurals:** Traditional Chinese uses `PluralRule::Single` (one form). Do not
  add `{ $count -> }` select branches for count inflection; keep `{ $count }`
  with the right classifier (`{ $count } 列`, `{ $count } 個字詞`, `{ $count } 秒`).
- **Accelerators:** Place the source's ASCII mnemonic in half-width
  parentheses after the label: `檔案(&F)`, `儲存(&S)`, `編輯(&E)`. Keep `&&`
  for a literal `&`.
- **Keep Latin/technical tokens intact:** `HikariSub`, `Aegisub`, `ASS`, `SRT`,
  `MKV`, `HSS`, `CPS`, `FPS`, `libass`, `VSFilter`, `VSFilterMod`, `FFMS2`,
  `FFmpeg`, `Lua`, `MoonScript`, `Hunspell`, `Harper`, `MeCab`,
  `DependencyControl`, `GitHub`, `GitLab`, `Forgejo`, `MCP`, `mkvmerge`, units
  (`ms`, `cs`, `px`, `fps`, `Hz`), key names (`Ctrl`, `Shift`, `Alt`), ASS tags
  (`\k`, `\pos`, `\fax`, `\fay`), and templater keywords (`template`, `code`,
  `syl`, `pre-line`, `noblank`, `loop`).
- **Layout direction:** `main-window-layout-direction` is `LTR`.

## Terms

| English | Traditional Chinese | Notes |
|---|---|---|
| Line | 字幕列（簡稱：列） | A subtitle line; "selected lines" 已選取的字幕列 / 選取列 |
| ASS event | ASS 事件 | Dialogue or Comment record in an ASS document |
| Line group | 字幕列群組 | Nested expandable group; never 樹狀結構 |
| Line wrap | 自動換行 / 換行 | Grid column: 換行 |
| Line editor | 字幕列編輯器 | |
| Document | 文件 | Subtitle content being edited (never 檔案) |
| Document tab | 文件分頁 | |
| Tab | 分頁 | |
| Untitled | 未命名 | |
| Session | 工作階段 | Restorable set of open documents |
| Project (folder opened with Open folder…) | 專案 | "Close project" 關閉專案 |
| Project file | 專案檔 | `.hikari/project.toml` |
| Project tier / Yours | 專案 / 個人 | Two tiers for shared settings and styles |
| Workspace | 工作區 | Panel arrangement of a tab |
| Side bar | 側邊欄 | Left/right icon strip and panel column |
| Panel | 面板 | |
| Grid (subtitle grid) | 字幕清單 | Panel name; "Grid filter" 字幕清單篩選器 |
| Editing target | 編輯目標 | |
| Tool target | 工具目標 | |
| Protected reference | 受保護的參考文件 | Short form: 參考文件 |
| Style | 樣式 | Never 主題 |
| Style manager | 樣式管理員 | |
| Style catalogue | 樣式目錄 | |
| Font | 字型 | Never 字體 |
| Font catalogue | 字型目錄 | |
| Collect fonts | 收集字型 | Command and window; 正在收集字型 while running |
| Cloud style | 雲端樣式 | |
| Attachment | 附件 | |
| Script properties | 指令碼屬性 | Document-level ASS metadata |
| ASS override tag | ASS 覆寫標籤（簡稱：標籤） | |
| Override block | 標籤區塊 | |
| Visual tool | 視覺化工具 | |
| Visual tool names | 位置指標、文字定位、文字移動、文字縮放、文字 Z 軸旋轉、文字 X / Y 軸旋轉、矩形裁切、向量裁切、向量繪圖、批次位移、Hydra、透視 | Consistent across rail, toolbar, and Hotkeys |
| Clip / vector clip | 裁切 / 向量裁切 | |
| Drawing / shape | 繪圖 / 形狀 | |
| Quad (Perspective) | 四邊形 | Outer / inner quad: 外四邊形 / 內四邊形 |
| Shear (`\fax`, `\fay`) | 傾斜 | |
| Ink bounds | 算繪邊界 | Tight pixel bounds drawn by the renderer |
| Render check | 算繪檢查 | |
| Keyframe | 關鍵影格 | |
| Frame | 影格 | |
| Frame rate (FPS) | 影格率 | |
| Characters per second (CPS) | 每秒字元數（CPS） | |
| Timing (activity) | 時間軸 / 對時 | Use 時間軸 for panels/settings/tools, 調整時間軸 for actions |
| Time shift | 時間位移 | Window: 時間位移 |
| Timing postprocessor | 時間軸後處理器 | |
| Lead-in / lead-out | 前置延伸 / 後置延伸 | |
| Start time / end time / duration | 開始時間 / 結束時間 / 持續時間 | Short column headers: 開始 / 結束 / 長度 |
| Tap to time / tapping | 點擊對時 / 點擊 | "Tap latency" 點擊延遲 |
| Beep (calibration) | 提示音 | |
| Vocal onsets | 人聲起點 | |
| Karaoke | 卡拉OK | |
| Syllable | 音節 | |
| Karaoke block | 卡拉OK 區塊 | In `.hss` files |
| Karaoke line | 卡拉OK 列 | `\k` line in `.ass` |
| Karaoke templater | 卡拉OK 範本處理器 | |
| Template / Template editor | 範本 / 範本編輯器 | |
| Template line / code line | 範本列 / 程式碼列 | |
| Pre-line template | 列前範本 | |
| Modifier (template) | 修飾詞 | Keep keyword names in Latin |
| Node effect | 節點特效 | |
| Node effects mode | 節點特效模式 | |
| Effect block | 特效區塊 | In `.hss` files |
| Generated line | 產生列 | Read-only output of templates/nodes/effects |
| Rules level | 規則層級 | `engine:` header in `.hss` |
| Bake | 烘焙 | Convert generated lines into ordinary lines |
| Compile | 編譯 | Generate `.ass` or other format from `.hss` |
| HikariSub Source File | HikariSub 原始檔 | `.hss` |
| Block | 區塊 | Record in a HikariSub Source File |
| Mux / Mux recipe | 封裝 / 封裝方案 | MKV muxing via `mkvmerge` |
| Chapter | 章節 | |
| Typesetting | 特效排版 | Or 排版 in compact labels |
| Kanji / Furigana / Romaji | 漢字 / 振假名 / 羅馬字 | |
| Kanji timer | 漢字對時器 | |
| Translation mode | 翻譯模式 | |
| Original text / Translated text | 原文 / 譯文 | |
| Unconfirmed | 未確認 | Review flag on a line |
| Run (Translation mode) | 格式區段（簡稱：區段） | "Place run 1" 放置區段 1 |
| Run (macro/script) | 執行 | "Repeat last run" 重複上次執行 |
| Automation | 自動化 | |
| Automation macro / macro | 自動化巨集 / 巨集 | |
| Automation script | 自動化指令碼 | |
| Autoload | 自動載入 | |
| Export filter | 匯出篩選器 | |
| Hikari API | Hikari API | |
| Plugin | 外掛程式（簡稱：外掛） | `.hikariplugin` |
| Data-only plugin | 純資料外掛程式 | |
| Plugin marketplace | 外掛市集 | |
| Install link | 安裝連結 | `hikarisub://plugin/install?id=<id>` |
| Pinned key | 釘選金鑰 | |
| Unverified | 未驗證 | Sideloaded plugin |
| Program (plugin manifest) | 外部程式 | |
| Problem | 問題 | Finding in the problems list |
| Operation | 作業 | Hikari API entry |
| AI tool | AI 工具 | |
| Skill | 技能 | Folder with `SKILL.md` |
| Attached Document | 附加文件 | Document referenced with `@` in AI |
| MCP server | MCP 伺服器 | |
| File / Folder | 檔案 / 資料夾 | |
| User folder | 使用者資料夾 | |
| Settings / Options | 設定 / 選項 | Window/menu: 設定; choice list: 選項 |
| Hotkey / shortcut | 快速鍵 | |
| Audio | 音訊 | |
| Volume | 音量 | |
| Spectrum / waveform | 頻譜 / 波形 | |
| Video | 影片 | |
| Dummy video | 空白影片 | |
| Subtitles | 字幕 | |
| Actor | 角色 | |
| Effect (ASS field) | 特效 | |
| Layer | 圖層 | |
| Comment (line state) | 註解 | |
| Dialogue | 對話 | |
| Margin | 邊界 | |
| Alignment | 對齊 | |
| Primary / secondary / outline / shadow colour | 主要 / 次要 / 邊框 / 陰影色彩 | |
| Colour | 色彩 | |
| Border / outline | 邊框 / 外框 | |
| Scale / rotation | 縮放 / 旋轉 | |
| Resolution | 解析度 | |
| Resample (subtitles) | 重新取樣解析度 | |
| Aspect ratio | 長寬比 | |
| Encoding | 編碼 | |
| Renderer | 算繪器 | |
| Render | 算繪 | |
| Spell check / spellchecker | 拼字檢查 / 拼字檢查程式 | |
| Grammar check | 文法檢查 | |
| Dictionary | 字典 | |
| Find / replace / replace all | 尋找 / 取代 / 全部取代 | |
| Undo / redo | 復原 / 重做 | |
| Cut / copy / paste / duplicate | 剪下 / 複製 / 貼上 / 建立副本 | |
| Commit (a line edit) | 套用 | |
| Autosave / Recovery | 自動儲存 / 復原 | |
| Theme / accent colour | 主題 / 強調色 | Light / Dark / High contrast: 淺色 / 深色 / 高對比 |
| Notice / toast | 通知 | |
| Log | 記錄 | |
| Crash report / freeze report | 當機報告 / 凍結報告 | |
| Update / Pre-release | 更新 / 搶先體驗版 | |
| Release notes / What's new | 版本資訊 / 新功能 | |
| Home (page) | 首頁 | |
| Recent files | 最近開啟的檔案 | |
| Layout | 版面配置 | Built-in layouts: 編輯、時間軸、翻譯、排版、卡拉OK |
| Dock / undock / float | 停駐 / 取消停駐 / 浮動 | |
| Dismiss / Discard / Revert | 關閉 / 捨棄 / 還原 | |
| Reset / restore | 重設 / 還原 | |
| Default | 預設 | |
| Preset | 預設集 | |
| Cache | 快取 | |
| Dialog | 對話方塊 | |
| Menu / Toolbar | 功能表 / 工具列 | |
| Legacy (HikariSub legacy) | 舊版 | "Import legacy settings" 匯入舊版設定 |
| Getting started | 快速入門 | |
| Inspector bar | 屬性列 | |
| Active line | 目前列 | |
| Bookmark | 書籤 | |
| Snap | 貼齊 | |
| Zoom | 縮放 | |
| Scroll | 捲動 | |
| Regular expression | 正規運算式 | |
| Repository | 存放庫 | Git working tree |
| Host / Host instance | 託管平台 / 託管執行個體 | GitHub, GitLab, Forgejo |
| Account (Host account) | 帳戶（託管帳戶） | |
| HikariSub account | HikariSub 帳戶 | |
| Pull request | 提取要求 | On GitLab: 合併要求 |
| Check (Source control) | 檢查 | |

## Hotkeys

- Hotkey command names match their menu item without the `(&X)` accelerator:
  `Find and replace` → `尋找與取代`, `Collect fonts…` → `收集字型…`.
- Alternate bindings ending in `" alt"` append `（備用）`: `Commit alt` → `套用（備用）`.
- Grid `"Hide <column>"` commands name the column: `Hide actor` → `隱藏角色欄`.
- Hotkey scopes: `Global` 全域, `Subtitles` 字幕清單, `Editor` 編輯器, `Video` 影片, `Audio` 音訊.
