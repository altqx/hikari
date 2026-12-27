# Vietnamese (vi) glossary

Terms and conventions for `i18n/locales/vi/*.ftl` (modern Vietnamese software
and fansubbing terminology). Domain meanings follow `CONTEXT.md`.

## Style and conventions

- **Orthography (modern tone placement — `vi-DauMoi`):** Always use modern tone
  placement (`oà`, `oá`, `oả`, `oã`, `oạ`, `uỳ`, `uý`, `uỷ`, `uỹ`, `uỵ`),
  matching HikariSub's bundled `vi-DauMoi` Hunspell dictionary: write `hoà`,
  `khoá`, `xoá`, `toàn`, `tuỳ`, `thuỷ`, `quý` (not `hòa`, `khóa`, `xóa`,
  `tùy`, `thủy`).
- **Register and tone:** Concise, natural Vietnamese desktop UI copy. Commands,
  menu items, and buttons use direct verbs (`Mở`, `Lưu`, `Lưu thành…`, `Xoá
  dòng`, `Thu thập phông chữ…`). Descriptions, tooltips, and error messages use
  clear, direct sentences (`Không thể lưu tệp.`, `Lưu các thay đổi?`). Use `bạn`
  only when English directly says "you"; avoid bureaucratic phrasing (`quý khách`,
  `tiến hành thực hiện`).
- **Sentence case:** Capitalize only the first word and proper nouns, matching
  the English source.
- **Punctuation:** Use straight double quotes (`"{ $arg1 }"`) matching the
  source, and `…` where the English source has `…`. Keep colons only where the
  source has them.
- **Placeholders:** Preserve every Fluent variable (`{ $arg1 }`, `{ $count }`,
  etc.) verbatim, adjusting word order for natural Vietnamese. In
  `automation-gettext.ftl`, preserve `%1`, `%d`, `%s` and HTML tags verbatim.
- **Plurals:** Vietnamese uses `PluralRule::Single` (one form). Do not write
  `{ $count -> }` select blocks for count inflection; keep `{ $count }` directly
  before the noun (`{ $count } dòng`, `{ $count } từ`, `{ $count } giây`).
- **Accelerators:** Place `&` before a clear letter of the Vietnamese label,
  preferring a base letter (without complex stacked diacritics when an easy
  choice exists) and never splitting a character from a combining mark
  (`&Tệp`, `&Lưu`, `&Chỉnh sửa`). Use `&&` for a literal `&`.
- **Keep Latin/technical tokens intact:** `HikariSub`, `Aegisub`, `ASS`, `SRT`,
  `MKV`, `HSS`, `CPS`, `FPS`, `libass`, `VSFilter`, `VSFilterMod`, `FFMS2`,
  `FFmpeg`, `Lua`, `MoonScript`, `Hunspell`, `Harper`, `MeCab`,
  `DependencyControl`, `GitHub`, `GitLab`, `Forgejo`, `MCP`, `mkvmerge`, units
  (`ms`, `cs`, `px`, `fps`, `Hz`), key names (`Ctrl`, `Shift`, `Alt`), ASS tags
  (`\k`, `\pos`, `\fax`, `\fay`), and templater keywords (`template`, `code`,
  `syl`, `pre-line`, `noblank`, `loop`).
- **Layout direction:** `main-window-layout-direction` is `LTR`.

## Terms

| English | Vietnamese | Notes |
|---|---|---|
| Line | dòng | A subtitle line; "selected lines" các dòng đã chọn |
| ASS event | sự kiện ASS | Dialogue or Comment record in an ASS document |
| Line group | nhóm dòng | Nested expandable group; never cây |
| Line wrap | xuống dòng | Grid column: Xuống dòng |
| Line editor | trình chỉnh sửa dòng | |
| Document | tài liệu | Subtitle content being edited |
| Document tab | thẻ tài liệu | |
| Tab | thẻ | |
| Untitled | Chưa đặt tên | |
| Session | phiên làm việc | Short: phiên |
| Project (folder opened with Open folder…) | dự án | "Close project" Đóng dự án |
| Project file | tệp dự án | `.hikari/project.toml` |
| Project tier / Yours | Dự án / Của bạn | Two tiers for shared settings and styles |
| Workspace | không gian làm việc | Panel arrangement of a tab |
| Side bar | thanh bên | Left/right icon strip and panel column |
| Panel | bảng điều khiển (ngắn: bảng) | |
| Grid (subtitle grid) | bảng phụ đề | "Grid filter" Bộ lọc bảng phụ đề |
| Editing target | mục tiêu chỉnh sửa | |
| Tool target | mục tiêu công cụ | |
| Protected reference | tài liệu tham chiếu được bảo vệ | Short form: tham chiếu |
| Style | kiểu chữ | Never giao diện / chủ đề |
| Style manager | trình quản lý kiểu chữ | |
| Style catalogue | danh mục kiểu chữ | |
| Font | phông chữ | |
| Font catalogue | danh mục phông chữ | |
| Collect fonts | thu thập phông chữ | Command and window; Đang thu thập phông chữ while running |
| Cloud style | kiểu chữ đám mây | |
| Attachment | tệp đính kèm | |
| Script properties | thuộc tính kịch bản | Document-level ASS metadata |
| ASS override tag | thẻ ASS (ngắn: thẻ định dạng) | Avoid colliding with Tab (`thẻ`); use `thẻ ASS` or `thẻ lệnh` when ambiguous |
| Override block | khối thẻ lệnh | |
| Visual tool | công cụ trực quan | |
| Visual tool names | Con trỏ vị trí, Định vị văn bản, Di chuyển văn bản, Co giãn văn bản, Xoay văn bản trục Z, Xoay văn bản trục X / Y, Cắt hình chữ nhật, Cắt vectơ, Vẽ vectơ, Dịch chuyển vị trí, Hydra, Phối cảnh | Consistent across rail, toolbar, and Hotkeys |
| Clip / vector clip | cắt vùng / cắt vectơ | |
| Drawing / shape | nét vẽ / hình dạng | |
| Quad (Perspective) | tứ giác | Outer / inner quad: tứ giác ngoài / trong |
| Shear (`\fax`, `\fay`) | nghiêng xiên | |
| Ink bounds | vùng mực kết xuất | Tight pixel bounds drawn by the renderer |
| Render check | kiểm tra kết xuất | |
| Keyframe | khung hình chính | |
| Frame | khung hình | |
| Frame rate (FPS) | tốc độ khung hình | |
| Characters per second (CPS) | ký tự mỗi giây (CPS) | |
| Timing (activity) | canh thời gian | |
| Time shift | dịch chuyển thời gian | Window: Dịch chuyển thời gian |
| Timing postprocessor | hậu xử lý thời gian | |
| Lead-in / lead-out | mở đầu / kéo đuôi | |
| Start time / end time / duration | thời gian bắt đầu / kết thúc / thời lượng | Short columns: Bắt đầu / Kết thúc / Thời lượng |
| Tap to time / tapping | gõ nhịp canh thời gian / gõ nhịp | "Tap latency" Độ trễ gõ nhịp |
| Beep (calibration) | tiếng bíp | |
| Vocal onsets | điểm bắt đầu giọng hát | |
| Karaoke | karaoke | |
| Syllable | âm tiết | |
| Karaoke block | khối karaoke | In `.hss` files |
| Karaoke line | dòng karaoke | `\k` line in `.ass` |
| Karaoke templater | trình xử lý mẫu karaoke | |
| Template / Template editor | mẫu / trình chỉnh sửa mẫu | |
| Template line / code line | dòng mẫu / dòng mã | |
| Pre-line template | mẫu trước dòng | |
| Modifier (template) | từ bổ trợ | Keep keyword names in Latin |
| Node effect | hiệu ứng nút | |
| Node effects mode | chế độ hiệu ứng nút | |
| Effect block | khối hiệu ứng | In `.hss` files |
| Generated line | dòng được tạo tự động | Short: dòng tạo tự động |
| Rules level | mức quy tắc | `engine:` header in `.hss` |
| Bake | cố định thành dòng thường (ngắn: nướng dòng) | Use `Cố định dòng` consistently for Bake |
| Compile | biên dịch | Generate `.ass` or other format from `.hss` |
| HikariSub Source File | Tệp nguồn HikariSub | `.hss` |
| Block | khối | Record in a HikariSub Source File |
| Mux / Mux recipe | đóng gói MKV (mux) / cấu hình đóng gói | MKV muxing via `mkvmerge` |
| Chapter | chương | |
| Typesetting | typeset | Standard Vietnamese fansub term; or dàn chữ in explanatory prose |
| Kanji / Furigana / Romaji | kanji / furigana / romaji | |
| Kanji timer | công cụ canh kanji | |
| Translation mode | chế độ dịch | |
| Original text / Translated text | văn bản gốc / bản dịch | |
| Unconfirmed | chưa xác nhận | Review flag on a line |
| Run (Translation mode) | đoạn định dạng (ngắn: đoạn) | "Place run 1" Đặt đoạn 1 |
| Run (macro/script) | lượt chạy | Verb: chạy; "Repeat last run" Chạy lại lần gần nhất |
| Automation | tự động hoá | Modern tone `hoá` |
| Automation macro / macro | macro tự động hoá / macro | |
| Automation script | tập lệnh tự động hoá | |
| Autoload | tự động tải | |
| Export filter | bộ lọc xuất | |
| Hikari API | Hikari API | |
| Plugin | tiện ích mở rộng (hoặc plugin) | Use `plugin` consistently across UI (concise, matches `CONTEXT.md`) |
| Data-only plugin | plugin chỉ dữ liệu | |
| Plugin marketplace | kho plugin | |
| Install link | liên kết cài đặt | `hikarisub://plugin/install?id=<id>` |
| Pinned key | khoá đã ghim | Modern tone `khoá` |
| Unverified | chưa xác minh | Sideloaded plugin |
| Program (plugin manifest) | chương trình | |
| Problem | sự cố | Finding in the problems list |
| Operation | thao tác | Hikari API entry |
| AI tool | công cụ AI | |
| Skill | kỹ năng | Folder with `SKILL.md` |
| Attached Document | tài liệu đính kèm | Document referenced with `@` in AI |
| MCP server | máy chủ MCP | |
| File / Folder | tệp / thư mục | |
| User folder | thư mục người dùng | |
| Settings / Options | cài đặt / tuỳ chọn | Modern tone `tuỳ`; window/menu: Cài đặt; choice list: Tuỳ chọn |
| Hotkey / shortcut | phím tắt | |
| Audio | âm thanh | |
| Volume | âm lượng | |
| Spectrum / waveform | phổ âm / dạng sóng | |
| Video | video | |
| Dummy video | video giả lập | |
| Subtitles | phụ đề | |
| Actor | nhân vật | |
| Effect (ASS field) | hiệu ứng | |
| Layer | lớp | |
| Comment (line state) | ghi chú | |
| Dialogue | hội thoại | |
| Margin | lề | |
| Alignment | căn lề | |
| Primary / secondary / outline / shadow colour | màu chính / phụ / viền / bóng | |
| Colour | màu sắc (ngắn: màu) | |
| Border / outline | viền / đường viền | |
| Scale / rotation | tỷ lệ / xoay | |
| Resolution | độ phân giải | |
| Resample (subtitles) | lấy mẫu lại độ phân giải | |
| Aspect ratio | tỷ lệ khung hình | |
| Encoding | bảng mã | |
| Renderer | trình kết xuất | |
| Render | kết xuất | |
| Spell check / spellchecker | kiểm tra chính tả / trình kiểm tra chính tả | |
| Grammar check | kiểm tra ngữ pháp | |
| Dictionary | từ điển | |
| Find / replace / replace all | tìm / thay thế / thay thế tất cả | |
| Undo / redo | hoàn tác / làm lại | |
| Cut / copy / paste / duplicate | cắt / sao chép / dán / nhân bản | |
| Commit (a line edit) | áp dụng | |
| Autosave / Recovery | tự động lưu / khôi phục | |
| Theme / accent colour | giao diện / màu nhấn | Light / Dark / High contrast: Sáng / Tối / Tương phản cao |
| Notice / toast | thông báo | |
| Log | nhật ký | |
| Crash report / freeze report | báo cáo sự cố / báo cáo treo ứng dụng | |
| Update / Pre-release | cập nhật / bản phát hành trước | |
| Release notes / What's new | ghi chú phát hành / có gì mới | |
| Home (page) | trang chủ | |
| Recent files | tệp gần đây | |
| Layout | bố cục | Built-in layouts: Chỉnh sửa, Canh thời gian, Dịch, Typeset, Karaoke |
| Dock / undock / float | gắn neo / tháo neo / nổi | |
| Dismiss / Discard / Revert | đóng / huỷ bỏ / hoàn nguyên | |
| Reset / restore | đặt lại / khôi phục | |
| Default | mặc định | |
| Preset | cấu hình sẵn | |
| Cache | bộ nhớ đệm | |
| Dialog | hộp thoại | |
| Legacy (HikariSub legacy) | phiên bản cũ | "Import legacy settings" Nhập cài đặt từ phiên bản cũ |
| Getting started | bắt đầu nhanh | |
| Inspector bar | thanh kiểm tra | |
| Active line | dòng hiện tại | |
| Bookmark | dấu trang | |
| Snap | bám dính | |
| Zoom | thu phóng | |
| Regular expression | biểu thức chính quy | |
| Repository | kho lưu trữ | Git working tree |
| Host / Host instance | máy chủ lưu trữ / phiên bản máy chủ | GitHub, GitLab, Forgejo |
| Account (Host account) | tài khoản | |
| HikariSub account | tài khoản HikariSub | |
| Pull request | yêu cầu kéo | On GitLab: yêu cầu hợp nhất |
| Check (Source control) | kiểm tra | |

## Hotkeys

- Hotkey command names match their menu item without `&`: `Find and replace` →
  `Tìm và thay thế`, `Collect fonts…` → `Thu thập phông chữ…`.
- Alternate bindings ending in `" alt"` append ` (thay thế)`: `Commit alt` →
  `Áp dụng (thay thế)`.
- Grid `"Hide <column>"` commands name the column: `Hide actor` → `Ẩn cột nhân vật`.
- Hotkey scopes: `Global` Toàn cục, `Subtitles` Bảng phụ đề, `Editor` Trình chỉnh sửa, `Video` Video, `Audio` Âm thanh.
