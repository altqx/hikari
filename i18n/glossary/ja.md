# Japanese (ja) glossary

Terms and conventions for `i18n/locales/ja/*.ftl`. Domain meanings follow
`CONTEXT.md`.

## Style and conventions

- **Register and tone:** Clear, natural Japanese desktop software UI.
  - Complete explanatory sentences, confirmation prompts, error messages, and
    full-sentence tooltips use polite `です・ます` form (`ファイルを保存できませんでした。`,
    `変更を保存しますか？`, `もう一度お試しください。`).
  - Menu items, buttons, headings, field labels, column headers, and
    noun-phrase tooltips use concise noun phrases or plain dictionary forms
    without sentence endings (`開く`, `保存`, `名前を付けて保存…`, `行を削除`,
    `フォントを収集…`).
  - Progress and status lines use `〜中…` (`フォントを検索中…`, `書き出し中…`).
  - Keep prose direct and idiomatic. Avoid literal English calques, unnecessary
    nominalizations (`〜を行う`, `〜することが可能です`, `〜を実施する` → use
    plain verbs such as `〜する`, `〜できます`), pause commas right after short
    subjects or objects (`は、`, `が、`, `を、`), and kanji auxiliary verbs or
    formal nouns (`下さい` → `ください`, `事` → `こと`, `為` → `ため`,
    `出来る` → `できる`).
  - Omit second-person pronouns (`あなた`) unless omitting them makes the
    actor ambiguous.
- **Typography and punctuation:**
  - Use full-width Japanese punctuation in Japanese prose: `。`, `、`, `「」`,
    `（）`, `？`, `！`, and `…`. Keep `…` (horizontal ellipsis) whenever the
    English source uses `…` to mark a command that opens a dialog. Omit
    trailing `。` on single-clause labels, checkboxes, headings, and menu
    items; keep `。` on complete full-sentence or multi-sentence messages and
    descriptions.
  - Use half-width ASCII for keyboard shortcuts (`Ctrl+S`, `Shift`, `Alt`),
    ASS tags (`\pos`, `\move`, `\k`, `\fax`, `\fay`), file extensions (`.ass`,
    `.hss`, `.mkv`, `.srt`), Arabic numerals, and units (`px`, `pt`, `ms`,
    `cs`, `fps`, `Hz`, `CPS`).
  - No spaces between Japanese characters or around full-width punctuation.
    Use a single half-width space around standalone Latin tokens, numbers, or
    placeholders when it aids readability, staying consistent within each file
    (`{ $count } 行`, `{ $arg1 } / { $arg2 }`).
- **Placeholders:** Preserve every Fluent variable (`{ $arg1 }`, `{ $arg2 }`,
  `{ $count }`, etc.) verbatim, adjusting word order for natural Japanese. In
  `automation-gettext.ftl`, preserve legacy `%1`, `%d`, `%s` placeholders and
  HTML tags verbatim.
- **Plurals:** Japanese uses `PluralRule::Single` (one form). Do not add
  `[one]`, `[few]`, or `[many]` branches for ordinary counts; keep `{ $count }`
  with a concise counter (`{ $count } 行`, `{ $count } 件`, `{ $count } 個のファイル`,
  `{ $count } 語`, `{ $count } 秒`).
  - Preserve explicit numeric branches when zero or singular carries distinct
    meaning: keep `[0]` and `*[other]` for the three `$conflicts` messages in
    `source-control.ftl` (`source-control-merge-in-progress`,
    `source-control-unnamed-merge-in-progress`,
    `source-control-rebase-in-progress`), and keep `[1]` / `*[other]` in
    `matroska-mux-cli-exists` where single vs. multiple files differ.
- **Menu accelerators:** Append the ASCII mnemonic in half-width parentheses
  after the Japanese label: `ファイル(&F)`, `編集(&E)`, `保存(&S)`. Keep `&&`
  for a literal `&`. Every top-level menu and every submenu must use unique
  ASCII letters. Top-level menus:
  - `&File` → `ファイル(&F)`
  - `&Edit` → `編集(&E)`
  - `&Subtitles` → `字幕(&S)`
  - `&Video` → `動画(&V)`
  - `A&udio` → `音声(&U)`
  - `&Automation` → `自動化(&A)`
  - `Vie&w` → `表示(&W)`
  - `&Help` → `ヘルプ(&H)`
- **Untranslated names and technical tokens:** Keep product, brand, format,
  engine, protocol, and keyword names in Latin script: `HikariSub`,
  `Hikari AI`, `Aegisub`, `ASS`, `SSA`, `SRT`, `.hss`, `MKV`, `Matroska`,
  `libass`, `VSFilter`, `VSFilterMod`, `FFMS2`, `FFmpeg`, `HarfBuzz`,
  `Hunspell`, `Harper`, `MeCab`, `LuaJIT`, `Lua`, `MoonScript`,
  `DependencyControl`, `mkvmerge`, `Git`, `Git LFS`, `GitHub`, `GitLab`,
  `Forgejo`, `MCP`, `ACP`, `Discord`, `PostHog`, plus template modifier
  keywords (`template`, `code`, `syl`, `pre-line`, `noblank`, `loop`).
- **Date, calendar, and spellchecking:** Short dates use `yyyy/M/d` with a
  Sunday-first calendar week. Japanese has no bundled Hunspell dictionary;
  bundled `MeCab` handles Japanese reading and syllable splitting.
- **Layout direction:** `main-window-layout-direction` is `LTR`.

## Terms

| English | Japanese | Notes |
|---|---|---|
| Subtitle / Subtitles | 字幕 | |
| Line | 行 | Subtitle line; "selected lines" 選択した行 / 選択行, "active line" 現在の行 |
| ASS event | ASS イベント | Dialogue or Comment record in an ASS document |
| Dialogue | セリフ | ASS Dialogue line; avoids collision with UI ダイアログ |
| Comment (line state) | コメント | |
| Line group | 行グループ | Nested expandable group; never ツリー |
| Line wrap | 折り返し | Grid column: 折り返し |
| Line editor | 行エディター | |
| Document | ドキュメント | Subtitle content being edited |
| Document tab | ドキュメントタブ | |
| Tab | タブ | |
| Untitled | 無題 | |
| Session | セッション | Restorable set of open documents |
| Project (opened folder) | プロジェクト | "Close project" プロジェクトを閉じる |
| Project file | プロジェクトファイル | `.hikari/project.toml` |
| Project tier / Yours | プロジェクト / 個人 | Two tiers for shared settings and styles |
| Workspace | ワークスペース | Panel arrangement of a tab |
| Layout | レイアウト | Built-in layouts: 編集、タイミング、翻訳、タイプセット、カラオケ |
| Side bar | サイドバー | Left/right icon strip and panel column |
| Panel | パネル | |
| Grid (subtitle grid) | 字幕グリッド | Compact: グリッド; "Grid filter" グリッドフィルター |
| Inspector bar | インスペクターバー | |
| Editing target | 編集対象 | |
| Tool target | ツール対象 | |
| Protected reference | 保護された参照ドキュメント | Short form: 参照ドキュメント |
| Script properties | スクリプトプロパティ | Document-level ASS metadata |
| Style | スタイル | Never テーマ |
| Style manager | スタイルマネージャー | |
| Style catalogue | スタイルカタログ | |
| Cloud style / Cloud styles | クラウドスタイル | |
| Font | フォント | |
| Font catalogue | フォントカタログ | |
| Collect fonts | フォントを収集 | Command and window; フォントを収集中… while running |
| Attachment | 添付ファイル | |
| ASS override tag | ASS オーバーライドタグ | Short form: タグ |
| Override block | タグブロック | |
| Layer | レイヤー | |
| Actor | アクター | ASS Name/Actor field; distinct from Speaker (話者) |
| Speaker | 話者 | `.hss` speaker field; falls back to Actor when empty |
| Effect (ASS field) | エフェクト | |
| Margin | 余白 | |
| Alignment | 配置 | |
| Colour | 色 | |
| Primary / secondary / outline / shadow colour | 基本色 / 補助色 / 縁取り色 / 影色 | |
| Border / outline | 縁取り / 輪郭 | |
| Scale / rotation | 拡大縮小 / 回転 | |
| Shear (`\fax`, `\fay`) | シアー | |
| Resolution | 解像度 | |
| Resample (subtitles) | 解像度のリサンプル | |
| Aspect ratio | アスペクト比 | |
| Encoding | 文字エンコーディング | Compact: エンコーディング |
| Renderer / Render | レンダラー / レンダリング | |
| Ink bounds | 描画範囲 | Tight pixel bounds drawn by the renderer |
| Render check | 描画チェック | |
| Typesetting | タイプセット | |
| Visual tool | ビジュアルツール | |
| Position pointer | 位置ポインター | Visual tool 1 of 12 |
| Text positioning | テキスト位置 | Visual tool 2 of 12 |
| Text moving | テキスト移動 | Visual tool 3 of 12 |
| Text scaling | テキスト拡大縮小 | Visual tool 4 of 12 |
| Text Z rotation | テキスト Z 軸回転 | Visual tool 5 of 12 |
| Text X / Y rotation | テキスト X / Y 軸回転 | Visual tool 6 of 12 |
| Rectangle clipping | 矩形クリップ | Visual tool 7 of 12 |
| Vector clipping | ベクタークリップ | Visual tool 8 of 12 |
| Vector drawing | ベクター描画 | Visual tool 9 of 12 |
| Position shifter | 一括位置移動 | Visual tool 10 of 12 |
| Hydra | Hydra | Visual tool 11 of 12 |
| Perspective | パースペクティブ | Visual tool 12 of 12 |
| Clip / vector clip | クリップ / ベクタークリップ | |
| Drawing / shape | 描画 / 図形 | |
| Quad (Perspective) | 四角形 | Outer / inner quad: 外側四角形 / 内側四角形 |
| Point / B-spline / Bézier curve | 制御点 / B-スプライン / ベジェ曲線 | Drawing and clip tools |
| Video | 動画 | |
| Dummy video | ダミー動画 | |
| Audio | 音声 | |
| Volume | 音量 | |
| Waveform | 波形 | |
| Spectrum | スペクトラム | |
| Keyframe | キーフレーム | |
| Frame | フレーム | |
| Frame rate (FPS) | フレームレート（FPS） | |
| Timecode | タイムコード | |
| Characters per second (CPS) | 1 秒あたりの文字数（CPS） | Compact: CPS |
| Timing (activity) | タイミング | Action: タイミング調整 |
| Time shift | 時間シフト | |
| Timing postprocessor | タイミング後処理 | |
| Lead-in / lead-out | リードイン / リードアウト | |
| Start time / end time / duration | 開始時刻 / 終了時刻 / 長さ | Short column headers: 開始 / 終了 / 長さ |
| Tap to time / tapping | タップでタイミング設定 / タップ入力 | "Tap latency" タップ遅延 |
| Beep (calibration) | ビープ音 | |
| Vocal onsets | ボーカル開始点 | |
| Snap | スナップ | |
| Zoom | ズーム | |
| Karaoke | カラオケ | |
| Syllable | 音節 | |
| Kanji / Furigana / Romaji | 漢字 / ふりがな / ローマ字 | |
| Kanji timer | 漢字タイマー | |
| Karaoke block | カラオケブロック | In `.hss` files |
| Karaoke line | カラオケ行 | `\k` line in `.ass` |
| Karaoke templater | カラオケテンプレーター | |
| Template / Template editor | テンプレート / テンプレートエディター | |
| Template line / code line | テンプレート行 / コード行 | |
| Pre-line template | 行前テンプレート | |
| Modifier (template) | 修飾子 | Keep keyword names in Latin |
| Node effect / Node effects | ノードエフェクト | |
| Node effects mode | ノードエフェクトモード | |
| Effect block | エフェクトブロック | In `.hss` files |
| Generated line | 生成行 | Read-only output of templates/nodes/effects |
| Rules level | ルールレベル | `engine:` header in `.hss` |
| Bake | ベイク | Convert generated lines into ordinary lines |
| Reroll | リロール | Generate a new randomized effect variant |
| Compile | コンパイル | Generate `.ass` or other format from `.hss` |
| HikariSub Source File | HikariSub ソースファイル | `.hss` |
| Block | ブロック | Record in a HikariSub Source File |
| Chapter | チャプター | |
| Edition | エディション | Matroska chapter edition; ordered: 順序付きエディション |
| Mux | Mux | MKV muxing via `mkvmerge` ("Mux to MKV…" MKV に Mux…) |
| Mux recipe | Mux レシピ | |
| Translation mode | 翻訳モード | |
| Original text / Translated text | 原文 / 訳文 | |
| Unconfirmed | 未確認 | Review flag on a line |
| Run (Translation mode) | 書式ラン | Short form: ラン ("Place run 1" ラン 1 を配置) |
| QC note | QC メモ | |
| Problem | 問題 | Finding in the problems list |
| Spell check / spellchecker | スペルチェック / スペルチェッカー | |
| Grammar / grammar check | 文法 / 文法チェック | |
| Dictionary | 辞書 | |
| Proofreading | 校正 | Script properties |
| Source control | ソース管理 | |
| Repository | リポジトリ | Git working tree |
| Branch | ブランチ | |
| Stash | スタッシュ | |
| Commit (Git) | コミット | Distinct from committing a line edit (確定) |
| Pull request | プルリクエスト | On GitLab: マージリクエスト |
| Merge conflict | マージ競合 | Short form: 競合 |
| Check (Source control) | チェック | |
| Host / Host instance | ホスト / ホストインスタンス | GitHub, GitLab, Forgejo |
| Account (Host account) | アカウント（ホストアカウント） | |
| HikariSub account | HikariSub アカウント | |
| Automation | 自動化 | |
| Automation macro / macro | 自動化マクロ / マクロ | |
| Automation script | 自動化スクリプト | |
| Autoload | 自動読み込み | |
| Export filter | 書き出しフィルター | |
| Run (macro/script) | 実行 | "Repeat last run" 前回の実行を繰り返す |
| Hikari API | Hikari API | |
| Operation | オペレーション | Hikari API entry |
| AI tool | AI ツール | |
| Hook | フック | |
| Skill | スキル | Folder with `SKILL.md` |
| Swarm | スウォーム | Multi-agent workflow in Hikari AI |
| Review panel | レビューパネル | |
| Checkpoint | チェックポイント | |
| Rewind | 巻き戻し | Action: 巻き戻す; "Rewind checkpoint" チェックポイントへ巻き戻す |
| Attached Document | 添付ドキュメント | Document referenced with `@` in AI |
| MCP server | MCP サーバー | |
| Plugin | プラグイン | `.hikariplugin` |
| Data-only plugin | データ専用プラグイン | |
| Plugin marketplace / Marketplace | プラグインマーケットプレイス / マーケットプレイス | |
| Install link | インストールリンク | `hikarisub://plugin/install?id=<id>` |
| Trust / Full trust | 信頼 / 完全な信頼 | |
| Pinned key | 固定公開鍵 | |
| Unverified | 未検証 | Sideloaded plugin |
| Program (plugin manifest) | 外部プログラム | |
| Preset | プリセット | |
| Snippet | スニペット | |
| Hotkey / shortcut | ショートカット | |
| Settings / Options | 設定 / オプション | Window/menu: 設定; choice list: オプション |
| Settings Sync | 設定同期 | |
| Getting started | はじめに | |
| Command palette | コマンドパレット | |
| User folder | ユーザーフォルダー | |
| Find / replace / replace all | 検索 / 置換 / すべて置換 | |
| Regular expression | 正規表現 | |
| Undo / redo | 元に戻す / やり直す | |
| Cut / copy / paste / duplicate | 切り取り / コピー / 貼り付け / 複製 | |
| Commit (a line edit) | 確定 | |
| Autosave / Recovery | 自動保存 / 復元 | |
| Theme / accent colour | テーマ / アクセントカラー | Light / Dark / High contrast: ライト / ダーク / ハイコントラスト |
| Notice / toast | 通知 | |
| Log | ログ | |
| Crash report / freeze report | クラッシュレポート / フリーズレポート | |
| Update / Pre-release | アップデート / プレリリース版 | |
| Release notes / What's new | リリースノート / 新機能 | |
| Home (page) | ホーム | |
| Recent files | 最近使ったファイル | |
| Dock / undock / float | ドッキング / ドッキング解除 / フローティング | |
| Dismiss / Discard / Revert | 閉じる / 破棄 / 元に戻す | |
| Reset / restore | リセット / 復元 | |
| Legacy (HikariSub legacy) | 旧版 | "Import legacy settings" 旧版の設定をインポート |
| Bookmark | ブックマーク | |

## Hotkeys

- Hotkey command names match their menu item without the `(&X)` accelerator:
  `Find and replace` → `検索と置換`, `Collect fonts…` → `フォントを収集…`.
- Alternate bindings ending in `" alt"` append `（代替）`: `Commit alt` →
  `確定（代替）`.
- Grid `"Hide <column>"` commands name the column: `Hide actor` →
  `アクター列を隠す`.
- Hotkey scopes: `Global` グローバル, `Subtitles` 字幕グリッド, `Editor`
  エディター, `Video` 動画, `Audio` 音声.
