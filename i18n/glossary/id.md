# Indonesian (id) glossary

Terms and conventions for `i18n/locales/id/*.ftl` (standard KBBI + Indonesian
desktop software and subtitling terminology). Domain meanings follow
`CONTEXT.md`.

> **Core term choice:** Use **`subtitel`** consistently for "Subtitles" /
> "Subtitle" across the entire catalog (do not mix with `takarir` or `teks film`).
> `subtitel` is unambiguous across fansubbing, ASS tooling, and desktop media
> workflows.

## Style and conventions

- **Register and tone:** Clear, natural, neutral Indonesian following KBBI
  spelling without stiff word-for-word English calques. Commands, menu items,
  and buttons use direct imperative verbs (`Buka`, `Simpan`, `Simpan sebagai…`,
  `Hapus baris`, `Kumpulkan fon…`). Descriptions, tooltips, and dialogs use
  natural active sentences (`Tidak dapat menyimpan berkas.`, `Simpan perubahan?`).
  Use `Anda` only when English explicitly addresses "you" and omitting it feels
  abrupt.
- **Sentence case:** Capitalize only the first word and proper nouns, matching
  the English source.
- **Punctuation:** Use straight double quotes (`"{ $arg1 }"`) matching the
  source. Keep `…` where the English source uses `…`. Keep trailing colons only
  when the source has them.
- **Placeholders:** Preserve every Fluent variable (`{ $arg1 }`, `{ $count }`,
  etc.) verbatim. In `automation-gettext.ftl`, preserve `%1`, `%d`, `%s` and
  HTML tags verbatim.
- **Plurals:** Indonesian uses `PluralRule::Single` (one form). Do not use
  `{ $count -> }` select blocks for count inflection, and never reduplicate a
  noun after a number (`{ $count } baris`, `{ $count } kata`, `{ $count } detik`
  — never `{ $count } baris-baris`).
- **Accelerators:** Place `&` before a natural letter of the Indonesian label,
  preferring the first letter when unique (`&Berkas`, `&Sunting`, `&Simpan`).
  Use `&&` for a literal `&`.
- **Keep Latin/technical tokens intact:** `HikariSub`, `Aegisub`, `ASS`, `SRT`,
  `MKV`, `HSS`, `CPS`, `FPS`, `libass`, `VSFilter`, `VSFilterMod`, `FFMS2`,
  `FFmpeg`, `Lua`, `MoonScript`, `Hunspell`, `Harper`, `MeCab`,
  `DependencyControl`, `GitHub`, `GitLab`, `Forgejo`, `MCP`, `mkvmerge`, units
  (`ms`, `cs`, `px`, `fps`, `Hz`), key names (`Ctrl`, `Shift`, `Alt`), ASS tags
  (`\k`, `\pos`, `\fax`, `\fay`), and templater keywords (`template`, `code`,
  `syl`, `pre-line`, `noblank`, `loop`).
- **Layout direction:** `main-window-layout-direction` is `LTR`.

## Terms

| English | Indonesian | Notes |
|---|---|---|
| Line | baris | A subtitle line; "selected lines" baris terpilih |
| ASS event | entri ASS | Dialogue or Comment record in an ASS document |
| Line group | grup baris | Nested expandable group; never pohon |
| Line wrap | bungkus baris | Grid column: Bungkus |
| Line editor | penyunting baris | |
| Document | dokumen | Subtitle content being edited |
| Document tab | tab dokumen | |
| Tab | tab | |
| Untitled | Tanpa judul | |
| Session | sesi | Restorable set of open documents |
| Project (folder opened with Open folder…) | proyek | "Close project" Tutup proyek |
| Project file | berkas proyek | `.hikari/project.toml` |
| Project tier / Yours | Proyek / Pribadi | Two tiers for shared settings and styles |
| Workspace | ruang kerja | Panel arrangement of a tab |
| Side bar | bilah sisi | Left/right icon strip and panel column |
| Panel | panel | |
| Grid (subtitle grid) | daftar subtitel | Panel name; "Grid filter" Filter daftar subtitel |
| Editing target | target suntingan | |
| Tool target | target alat | |
| Protected reference | referensi terlindungi | Short form: referensi |
| Style | gaya | Never tema |
| Style manager | pengelola gaya | |
| Style catalogue | katalog gaya | |
| Font | fon | KBBI standard |
| Font catalogue | katalog fon | |
| Collect fonts | kumpulkan fon | Command and window; Mengumpulkan fon while running |
| Cloud style | gaya awan | |
| Attachment | lampiran | |
| Script properties | properti skrip | Document-level ASS metadata |
| ASS override tag | tag ASS (singkat: tag) | |
| Override block | blok tag | |
| Visual tool | alat visual | |
| Visual tool names | Penunjuk posisi, Pemosisian teks, Pemindahan teks, Penskalaan teks, Rotasi Z teks, Rotasi X / Y teks, Klip persegi panjang, Klip vektor, Gambar vektor, Penggeser posisi, Hydra, Perspektif | Consistent across rail, toolbar, and Hotkeys |
| Clip / vector clip | klip / klip vektor | |
| Drawing / shape | gambar / bentuk | |
| Quad (Perspective) | segi empat | Outer / inner quad: segi empat luar / dalam |
| Shear (`\fax`, `\fay`) | kemiringan | |
| Ink bounds | batas render | Tight pixel bounds drawn by the renderer |
| Render check | pemeriksaan render | |
| Keyframe | bingkai kunci | |
| Frame | bingkai | |
| Frame rate (FPS) | laju bingkai | |
| Characters per second (CPS) | karakter per detik (CPS) | |
| Timing (activity) | pengaturan waktu | Short labels: Waktu |
| Time shift | geser waktu | Window: Geser waktu |
| Timing postprocessor | pascaproses waktu | |
| Lead-in / lead-out | awalan / akhiran | |
| Start time / end time / duration | waktu mulai / waktu selesai / durasi | Short columns: Mulai / Selesai / Durasi |
| Tap to time / tapping | ketuk untuk atur waktu / mengetuk | "Tap latency" Latensi ketukan |
| Beep (calibration) | bunyi bip | |
| Vocal onsets | awal vokal | |
| Karaoke | karaoke | |
| Syllable | suku kata | |
| Karaoke block | blok karaoke | In `.hss` files |
| Karaoke line | baris karaoke | `\k` line in `.ass` |
| Karaoke templater | pemroses templat karaoke | |
| Template / Template editor | templat / penyunting templat | |
| Template line / code line | baris templat / baris kode | |
| Pre-line template | templat pra-baris | |
| Modifier (template) | pengubah | Keep keyword names in Latin |
| Node effect | efek simpul | |
| Node effects mode | mode efek simpul | |
| Effect block | blok efek | In `.hss` files |
| Generated line | baris hasil generasi | Short: baris terhasil |
| Rules level | tingkat aturan | `engine:` header in `.hss` |
| Bake | bekukan ke baris biasa (singkat: patenkan) | Use `Patenkan` consistently for Bake |
| Compile | kompilasi | Generate `.ass` or other format from `.hss` |
| HikariSub Source File | Berkas Sumber HikariSub | `.hss` |
| Block | blok | Record in a HikariSub Source File |
| Mux / Mux recipe | mux / resep mux | MKV muxing via `mkvmerge` |
| Chapter | bab | |
| Typesetting | typesetting | Widely used in Indonesian fansubbing; or tata huruf in prose |
| Kanji / Furigana / Romaji | kanji / furigana / romaji | |
| Kanji timer | pengatur waktu kanji | |
| Translation mode | mode terjemahan | |
| Original text / Translated text | teks asli / terjemahan | |
| Unconfirmed | belum dikonfirmasi | Review flag on a line |
| Run (Translation mode) | segmen | "Place run 1" Tempatkan segmen 1 |
| Run (macro/script) | jalankan / eksekusi | "Repeat last run" Ulangi eksekusi terakhir |
| Automation | otomatisasi | |
| Automation macro / macro | makro otomatisasi / makro | |
| Automation script | skrip otomatisasi | |
| Autoload | muat otomatis | |
| Export filter | filter ekspor | |
| Hikari API | Hikari API | |
| Plugin | plugin | `.hikariplugin` |
| Data-only plugin | plugin khusus data | |
| Plugin marketplace | bursa plugin | |
| Install link | tautan pemasangan | `hikarisub://plugin/install?id=<id>` |
| Pinned key | kunci tersemat | |
| Unverified | belum terverifikasi | Sideloaded plugin |
| Program (plugin manifest) | program | |
| Problem | masalah | Finding in the problems list |
| Operation | operasi | Hikari API entry |
| AI tool | alat AI | |
| Skill | keahlian | Folder with `SKILL.md` |
| Attached Document | dokumen terlampir | Document referenced with `@` in AI |
| MCP server | server MCP | |
| File / Folder | berkas / folder | |
| User folder | folder pengguna | |
| Settings / Options | pengaturan / opsi | Window/menu: Pengaturan; choice list: Opsi |
| Hotkey / shortcut | pintasan | |
| Audio | audio | |
| Volume | volume | |
| Spectrum / waveform | spektrum / bentuk gelombang | |
| Video | video | |
| Dummy video | video kosong | |
| Subtitles | subtitel | Consistent everywhere; never takarir |
| Actor | pemeran | |
| Effect (ASS field) | efek | |
| Layer | lapisan | |
| Comment (line state) | komentar | |
| Dialogue | dialog | |
| Margin | margin | |
| Alignment | perataan | |
| Primary / secondary / outline / shadow colour | warna utama / sekunder / garis tepi / bayangan | |
| Colour | warna | |
| Border / outline | tepi / garis tepi | |
| Scale / rotation | skala / rotasi | |
| Resolution | resolusi | |
| Resample (subtitles) | sesuaikan ulang resolusi | |
| Aspect ratio | rasio aspek | |
| Encoding | pengodean | |
| Renderer | perender | |
| Render | render | Verb: merender |
| Spell check / spellchecker | periksa ejaan / pemeriksa ejaan | |
| Grammar check | periksa tata bahasa | |
| Dictionary | kamus | |
| Find / replace / replace all | cari / ganti / ganti semua | |
| Undo / redo | urungkan / ulangi | |
| Cut / copy / paste / duplicate | potong / salin / tempel / duplikat | |
| Commit (a line edit) | terapkan | |
| Autosave / Recovery | simpan otomatis / pemulihan | |
| Theme / accent colour | tema / warna aksen | Light / Dark / High contrast: Terang / Gelap / Kontras tinggi |
| Notice / toast | pemberitahuan | |
| Log | log | |
| Crash report / freeze report | laporan eror fatal / laporan macet | |
| Update / Pre-release | pembaruan / prarilis | |
| Release notes / What's new | catatan rilis / yang baru | |
| Home (page) | beranda | |
| Recent files | berkas terbaru | |
| Layout | tata letak | Built-in layouts: Penyuntingan, Pengaturan waktu, Terjemahan, Typesetting, Karaoke |
| Dock / undock / float | sematkan / lepas sematan / apungkan | |
| Dismiss / Discard / Revert | tutup / buang / kembalikan | |
| Reset / restore | atur ulang / pulihkan | |
| Default | bawaan | |
| Preset | prasetel | |
| Cache | singgahan (atau tembolok) | Use `tembolok` consistently |
| Dialog | dialog | |
| Legacy (HikariSub legacy) | versi lama | "Import legacy settings" Impor pengaturan versi lama |
| Getting started | mulai cepat | |
| Inspector bar | bilah inspektor | |
| Active line | baris aktif | |
| Bookmark | markah | |
| Snap | tempel otomatis | |
| Zoom | perbesar/perkecil | Short: Zum |
| Regular expression | ekspresi reguler | |
| Repository | repositori | Git working tree |
| Host / Host instance | host / instans host | GitHub, GitLab, Forgejo |
| Account (Host account) | akun | |
| HikariSub account | akun HikariSub | |
| Pull request | permintaan tarik | On GitLab: permintaan gabung |
| Check (Source control) | pemeriksaan | |

## Hotkeys

- Hotkey command names match their menu item without `&`: `Find and replace` →
  `Cari dan ganti`, `Collect fonts…` → `Kumpulkan fon…`.
- Alternate bindings ending in `" alt"` append ` (alternatif)`: `Commit alt` →
  `Terapkan (alternatif)`.
- Grid `"Hide <column>"` commands name the column: `Hide actor` → `Sembunyikan kolom pemeran`.
- Hotkey scopes: `Global` Global, `Subtitles` Daftar subtitel, `Editor` Penyunting, `Video` Video, `Audio` Audio.
