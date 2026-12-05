# MKV muxing: Matroska, MKVToolNix, FFmpeg and a mux wizard

Researched 2026-12-01 for [#1572](https://github.com/altqx/hikari/issues/1572), an MKV muxing wizard in HikariSub. The wizard collects fonts by itself and muxes the video with the compiled ASS into a final MKV. Users can add, remove and edit the source MKV's tracks, subtitles, attachments and chapters. `.hss` files will also hold chapters. This file covers the Matroska model, MKVToolNix, the alternatives to running mkvmerge, font collection, chapters, what HikariSub already reads, and UI prior art. It ends with the open choices. It does not make them.

Sources. Source links pin these commits. Each prefix stands for the URL after it.

- `M/` MKVToolNix tag `release-104.0` at `2836ac01a` (2026-11-22), the official repository: `https://codeberg.org/mbunkus/mkvtoolnix/src/commit/2836ac01aa18cabf13fb37b9d2fc1afc5fb5408a/`
- `S/` Matroska specification sources `master` at `d67d438ae` (2026-12-01): `https://github.com/Matroska-Org/matroska-specification/blob/d67d438aeed3b8942862869072eeaccbdad7027f/`
- `RFC 9559` (Matroska, Proposed Standard, October 2024): `https://www.rfc-editor.org/rfc/rfc9559.html`
- `F/` FFmpeg tag `n9.1` at `74e439359` (2026-11-19): `https://github.com/FFmpeg/FFmpeg/blob/74e4393595cf2b5857f0da925c4e0dd74ea306e5/`
- `F7/` FFmpeg tag `n7.1.2` at `f893221c8`, the version HikariSub pins: `https://github.com/FFmpeg/FFmpeg/blob/f893221c8d89cb798b829bebe71d55e1a3f242fd/`
- `LM/` libmatroska tag `release-1.7.2` at `280281a8a`: `https://github.com/Matroska-Org/libmatroska/blob/280281a8aeb69881f70ee3d6ff26aa6d964365a3/`; `master` at `68e939111` (2026-10-27)
- `LE/` libebml tag `release-1.4.7` at `3e72a85de`: `https://github.com/Matroska-Org/libebml/blob/3e72a85de45cbb385d225a0a60eb3c9114743dd8/`
- `MPV/` mpv tag `v0.42.0` at `b0841e8c4` (2026-11-05): `https://github.com/mpv-player/mpv/blob/b0841e8c4d156b8403dc1876c4cbd9011eb583f3/`
- `LA/` libass tag `0.17.5` at `4a05d8127` (2026-06-24): `https://github.com/libass/libass/blob/4a05d8127f525943ebf45fdc6497c9e665947f0d/`
- `MT/` muxtools `main` at `42f8aaa3d` (2026-11-27): `https://github.com/Jaded-Encoding-Thaumaturgy/muxtools/blob/42f8aaa3df0756c6c6d23d1d8908fa858d1ba584/`
- `VMT/` vs-muxtools `main` at `dad252ab5` (2026-11-10): `https://github.com/Jaded-Encoding-Thaumaturgy/vs-muxtools/blob/dad252ab58f35e1d075a807b65955e3819689463/`
- `VLC/` VLC `master` at `e5aa32788`: `https://github.com/videolan/vlc/blob/e5aa327883e2724560d20680789ddeb3422468b1/`
- `V/` vcpkg at HikariSub's `builtin-baseline` `ee6a47dac`: `https://github.com/microsoft/vcpkg/blob/ee6a47dac031930715bea2e6dfb9ad60caaa5d83/`
- HikariSub paths without a prefix are `origin/main` at `f1f67479b`.
- Vendor docs (mkvtoolnix.download, datatracker.ietf.org, subtitleedit.github.io, handbrake.fr, learn.microsoft.com, openfontlicense.org) were fetched on 2026-12-01.

No binaries from the clones were run.

---

## 0. Summary

- **Matroska has everything the wizard needs.** Tracks carry a name, two language elements, and eight flags. Attachments carry a name, media type, description and UID. Chapters are editions of nested atoms with per-language display strings (RFC 9559 §5, §18, §20, §21).
- **Languages come in two forms.** The legacy `Language` holds ISO 639-2. `LanguageBCP47` holds an RFC 5646 tag. When both exist, readers must ignore the legacy one (RFC 9559 §12). mkvmerge has written both since 50.0.0 (2020-09-06).
- **Font media types are split.** RFC 9559 names `font/ttf`, `font/otf`, `font/collection` and others, and recommends players also accept the legacy `application/x-truetype-font` (§21.2). mkvmerge writes the current types by default and can write legacy ones. mpv accepts both. FFmpeg's demuxer only maps the legacy types to font codecs. HikariSub's own reader accepts four types and misses `font/collection`.
- **mkvmerge is the complete tool.** It covers track selection, per-track flags, languages, names, order, sync, default duration, attachments, chapters (XML, OGM, generated), tags, title, splitting, appending and segment linking. `mkvmerge -J` reports files as JSON (schema v20). `mkvpropedit` edits headers, chapters, tags and attachments in place.
- **The MKVToolNix GUI itself runs mkvmerge as a separate process.** It writes a JSON option file and runs `mkvmerge --gui-mode @file`. It reads `#GUI#progress N%` lines. MKVToolNix is GPL v2.
- **FFmpeg's matroska muxer is thinner.** It writes no `LanguageBCP47`, chapter languages are always `und`, it keeps no nested chapters or editions on read, and attachments need a `mimetype` tag. HikariSub already links FFmpeg 7.1.2 with `avformat`; the same limits are in 7.1.2.
- **libmatroska and libebml are LGPL-2.1-or-later C++ libraries.** MKVToolNix and VLC use them. Releases are 1.7.2 and 1.4.7; a 2.0.0 with API breaks is unreleased on `master`. vcpkg has both as `matroska` and `ebml`.
- **Fansub tools mux with mkvmerge.** muxtools collects fonts from ASS, warns on missing glyphs, subsets and renames fonts, reads chapters from ASS lines whose Effect is `chapter` or `chptr`, and runs mkvmerge. Subtitle Edit muxes with FFmpeg and has a separate chapter tool.
- **HikariSub already reads much of this.** It lists subtitle tracks, reads attachments and chapters through its FFMS2/FFmpeg media helper, and its Collect fonts already finds every face libass uses, dedupes by hash, checks glyphs, checks `fsType`, and re-renders from the collected set.

---

## 1. The Matroska model

### 1.1 Segment, Info and the standards

- A file is an EBML header and a `Segment`. The Segment holds `Info`, `Tracks`, `Cues`, `Chapters`, `Attachments`, `Tags` and Clusters (RFC 9559 §5, §6).
- `Info\Title` is the segment title, a UTF-8 string (`S/ebml_matroska.xml#L102`). `Info` also holds `MuxingApp` and `WritingApp`, both required (`#L106`, `#L111`). `SegmentUUID` is 16 bytes (`#L30`).
- Cues are the seek index (RFC 9559 §22). mkvmerge writes them by default and has `--cues TID:none|iframes|all` and `--no-cues` (`M/doc/man/mkvmerge.xml#L1460`, `#L512`).
- **Standards status** ([CELLAR documents](https://datatracker.ietf.org/wg/cellar/documents/)):
  - RFC 9559 (Matroska) is a Proposed Standard, published 2024-10.
  - `draft-ietf-cellar-tags-25` is in the RFC Editor queue.
  - `draft-ietf-cellar-codec-21` is in IESG evaluation.
  - `draft-ietf-cellar-chapter-codecs-05` (chapter commands, menus) has expired.
  - There is no separate chapters draft. Chapters are inside RFC 9559 §20.
- The spec repository's text has moved on since the RFC. It marks some elements `update="1"`, such as `EditionDisplay` (`S/ebml_matroska.xml#L1422-L1425`).

### 1.2 TrackEntry fields users see

| Element | Type, default | Notes |
| --- | --- | --- |
| `TrackNumber` | uint, not 0, required | The number blocks use (`S/ebml_matroska.xml#L282`) |
| `TrackUID` | uint, not 0, required | Stable id; chapters and tags refer to it (`#L286`) |
| `TrackType` | uint, required | Video, audio, subtitle and others (`#L291`) |
| `CodecID` | string, required | e.g. `S_TEXT/ASS` (`#L442`) |
| `Name` | UTF-8 | The track name (`#L424`) |
| `Language` | string, default `eng`, required | ISO 639-2 (`#L429`) |
| `LanguageBCP47` | string, Matroska v4 | RFC 5646 tag (`#L436`) |
| `FlagEnabled` | 0–1, default 1, v2 | "Set to 1 if the track is usable" (`#L324-L325`) |
| `FlagDefault` | 0–1, default 1 | Eligible for automatic selection (`#L329-L330`) |
| `FlagForced` | 0–1, default 0 | (`#L334`) |
| `FlagHearingImpaired` | 0–1, v4 | (`#L342`) |
| `FlagVisualImpaired` | 0–1, v4 | (`#L345`) |
| `FlagTextDescriptions` | 0–1, v4 | (`#L348`) |
| `FlagOriginal` | 0–1, v4 | (`#L351`) |
| `FlagCommentary` | 0–1, v4 | (`#L354`) |

- **FlagDefault defaults to 1.** A track without the element is a default track. FFmpeg writes `FlagDefault 0` explicitly for this reason (`F/libavformat/matroskaenc.c#L1970-L1973`).
- **Flag meanings** (RFC 9559 §18; `S/cellar-matroska/notes.md#L1009-L1067`):
  - Default: the track "SHOULD be eligible to be automatically selected as the default track for a given language". If no track in a language has it, all are eligible.
  - Forced: the player "SHOULD display this subtitle track, even if user preferences usually would not call for any subtitles".
  - Hearing-impaired and visual-impaired: preferred for users with those needs.
  - Descriptions: suitable for text-to-speech; not auto-selected for other users.
  - Original: in the content's original language.
  - Commentary: contains commentary.
- **Default track selection** for audio and subtitles is RFC 9559 §19.
- **`AttachmentLink`** ties a track to an attachment's `FileUID`. It is `maxver="3"`, so it is gone in Matroska v4 (`S/ebml_matroska.xml#L457-L461`). RFC 9559 §21.2 says a player MAY restrict a subtitle track to its linked fonts.

### 1.3 Languages

- Matroska v1–v3 use ISO 639-2 bibliographic codes, optionally with a country ("fre-ca"). From v4, RFC 5646 is RECOMMENDED. The BCP 47 elements are `LanguageBCP47`, `TagLanguageBCP47` and `ChapLanguageBCP47` (RFC 9559 §12; `S/cellar-matroska/notes.md#L703-L718`).
- "If both an ISO639-2 Language element and an RFC5646 Language element are used within the same Parent Element, then the Language element in the ISO639-2 form MUST be ignored" (same).
- MKVToolNix calls them `LanguageIETF` and `ChapLanguageIETF` in its own names. mkvmerge always writes the BCP 47 element and also the legacy element, set to the ISO 639-2 part. `sr-Cyrl-RS` gives `LanguageIETF` `sr-Cyrl-RS` and `Language` `srp` (`M/doc/man/mkvmerge.xml#L2754-L2792`).
- `--disable-language-ietf` writes only the legacy elements. `--normalize-language-ietf canonical|extlang|off` defaults to canonical, e.g. `zh-yue-jyutping` becomes `yue-jyutping` (`#L571-L603`).

### 1.4 Attachments and font media types

- `AttachedFile` holds `FileDescription` (UTF-8, optional), `FileName` (UTF-8, required), `FileMediaType` (string, required), `FileData` (binary, required) and `FileUID` (uint, not 0, required) (`S/ebml_matroska.xml#L1364-L1379`).
- **Fonts** (RFC 9559 §21.2; `S/cellar-matroska/attachments.md#L51-L110`):
  - A font's Font Name can differ from its `FileName`. ASS refers to fonts by Font Name. A player "SHOULD consider both".
  - If no attachment matches, the player SHOULD try a system font.
  - Players usually load all font attachments before playback.
  - Official types a player SHOULD handle: `font/sfnt`, `font/ttf`, `font/otf`, `font/collection`, `font/woff`, `font/woff2`.
  - Legacy types it is RECOMMENDED to support: `application/x-truetype-font` ("equivalent to font/ttf and sometimes font/otf"), `application/x-font-ttf`, `application/vnd.ms-opentype`, `application/font-sfnt`, `application/font-woff`.
  - With `application/octet-stream` a player MAY guess from `.ttf`, `.otf` or `.ttc`.
- **What players and tools accept:**

| Reader | Accepts | Source |
| --- | --- | --- |
| mpv 0.42.0 | `application/x-truetype-font`, `application/vnd.ms-opentype`, `application/x-font-otf`, `application/x-font-ttf`, `application/x-font`, `application/font-sfnt`, `font/collection`, `font/otf`, `font/sfnt`, `font/ttf`; otherwise by extension `.ttf .ttc .otf .otc` with a warning | `MPV/sub/sd_ass.c#L143-L175` |
| FFmpeg demuxer (n7.1.2 and n9.1) | Maps only `application/x-truetype-font`, `application/x-font` to TTF and `application/vnd.ms-opentype` to OTF. Other types stay codec `NONE`, but the `mimetype` tag is kept | `F/libavformat/matroskadec.c#L826-L831`, `#L3535-L3565` |
| HikariSub (`matroskaFonts`) | `font/ttf`, `font/otf`, `application/x-truetype-font`, `application/vnd.ms-opentype` | `src/application/matroska.cpp:39-43` |
| VSFilter-based players (MPC-HC, LAV Splitter) | Not researched. No primary source was checked | — |

- So a file with `font/collection` or `font/sfnt` fonts loads in mpv but not in HikariSub's Fonts from MKV. An FFmpeg-based player that checks the codec id rather than the `mimetype` tag would miss `font/ttf`. That last point is an inference from the demuxer code, not a tested player.
- **mkvmerge's choice:**
  - Without `--attachment-mime-type`, the type "will be detected automatically" (`M/doc/man/mkvmerge.xml#L1146-L1162`).
  - Since 58.0.0 (2021-06-13) the Windows build detects current types such as `font/sfnt` or `font/ttf`. Other builds already did. The GUI got an option for legacy types because of "older players that only support the legacy MIME type" (`M/NEWS.md#L2194-L2205`, `#L2129-L2131`).
  - `--enable-legacy-font-mime-types` maps `font/sfnt`, `font/ttf` and `font/collection` to `application/x-truetype-font`, and `font/otf` to `application/vnd.ms-opentype`. It applies to new attachments and remaps existing ones (`M/doc/man/mkvmerge.xml#L1193-L1214`; the man page writes `application/x-truetype-fonts` and `fonts/ttf` there, which look like typos).
  - Since 89.0 (2024-12-27) it forces `font/ttf`/`font/otf` or the legacy pair even when Qt's MIME database returns `application/x-font-ttf`. Qt 6.7.3 on Windows had done that (`M/NEWS.md#L571-L578`).
  - mkvmerge's SSA/ASS reader turns `[Fonts]` and `[Graphics]` entries into Matroska attachments. It decodes the uuencoded data, sets the description "Imported font from <file>", detects the type, and keeps those lines out of the track header (`M/src/input/subtitles.cpp#L464-L478`, `#L546-L598`).
- **FFmpeg's choice:** `-attach` needs `-metadata:s:N mimetype=application/x-truetype-font` for Matroska (`F/doc/ffmpeg.texi#L1514-L1527`). Without a `mimetype` tag or a codec with a MIME type, the muxer fails: "Attachment stream %d has no mimetype tag and it cannot be deduced from the codec id" (`F/libavformat/matroskaenc.c#L3614-L3617`). The TTF codec's MIME types are `application/x-truetype-font` and `application/x-font` (`F/libavcodec/codec_desc.c#L3802`).

### 1.5 Chapters

- `Chapters` holds one or more `EditionEntry`. Each edition MUST hold at least one `ChapterAtom` (RFC 9559 §20.1; `S/cellar-matroska/chapters.md#L9-L14`).
- **Editions:**
  - `EditionFlagDefault`: only one edition SHOULD have it. The first with it set is the default; with none set, the first edition is (§20.1.1–20.1.2).
  - `EditionFlagOrdered` makes the edition a virtual timeline of ordered chapters, not markers (§20.1.3).
  - `EditionFlagHidden` and `EditionUID` exist (`M/doc/man/mkvmerge.xml#L3137-L3141`).
  - `EditionDisplay\EditionString` names an edition; it is new in the spec repo (`S/ebml_matroska.xml#L1422-L1425`).
- **Atoms:**
  - `ChapterUID` (uint, not 0, required) and optional `ChapterStringUID` (`S/ebml_matroska.xml#L1436`, `#L1441`).
  - `ChapterTimeStart` has "nanosecond accuracy and is not scaled by TimestampScale" (§20.2.1).
  - `ChapterTimeEnd` is not part of the chapter and MUST be ≥ the start. Equal start and end makes a zero-length marker (§20.2.2).
  - `ChapterFlagHidden` defaults to 0. Each atom's flag is independent of its parent (§20.2.5; `S/ebml_matroska.xml#L1458`).
  - `ChapterFlagEnabled` defaults to 1 (`#L1463`).
- **Nested chapters:** an atom can hold atoms. A nested start MUST be ≥ the parent's start and ≤ the parent's end if set. In ordered editions the lowest level MUST have an end, and a parent's end SHOULD NOT be set (§20.2.3–20.2.4).
- **Display:** `ChapterDisplay` holds `ChapString` (UTF-8, required), `ChapLanguage` (default `eng`, may repeat) and `ChapLanguageBCP47` (v4) (`S/ebml_matroska.xml#L1532-L1544`). One atom can have one display per language.
- `ChapterTrack\ChapterTrackNumber` limits a chapter to tracks, by `TrackUID`. mkvmerge's simple format sets none, so chapters apply to all tracks (`M/doc/man/mkvmerge.xml#L3063-L3080`).
- Linked segments (hard and medium linking, RFC 9559 §17) and chapter codecs (DVD menus, expired draft) are the advanced part.

### 1.6 Tags

- Tags have a scope: whole segment, a track, an edition, a chapter or an attachment, chosen by `Targets` (RFC 9559 §24; `M/doc/man/mkvmerge.xml#L3214-L3338`).
- Tag names are defined in `draft-ietf-cellar-tags` and the spec repo's `matroska_tags.xml`.
- mkvmerge writes "track statistics" tags by default (`BPS`, `DURATION`, `NUMBER_OF_FRAMES`, …). `--disable-track-statistics-tags` turns them off (`M/doc/man/mkvmerge.xml#L556-L570`). mkvpropedit can add or delete them (`M/doc/man/mkvpropedit.xml#L179-L196`).

---

## 2. MKVToolNix

MKVToolNix 104.0 was released 2026-11-22 (`M/NEWS.md#L1`). Its programs are mkvmerge, mkvinfo, mkvextract, mkvpropedit and the Qt GUI (`M/README.md#L41-L50`).

### 2.1 mkvmerge as a feature list

Option names and lines are from `M/doc/man/mkvmerge.xml`.

- **Global output:**
  - `-o`, `--webm`, `--title` (`#L97-L126`);
  - `--default-language`, default `und` (`#L127-L139`);
  - `--track-order FID:TID,…`: without it, tracks sort by type then source, video first (`#L424-L440`);
  - `--timestamp-scale`: default 1 000 000, i.e. 1 ms precision (`#L482-L502`);
  - `--no-date`, `--date`, `--disable-lacing`, `--stop-after-video-ends`, `--cluster-length`, `--no-cues` (`#L441-L614`).
- **Per input file:**
  - Track selection: `-a/-d/-s/-b` with `!` to invert, and `-A/-D/-S/-B` to drop a type (`#L1220-L1381`).
  - `--track-tags`, `-T/--no-track-tags`, `--no-global-tags` (`#L1308`, `#L1382`, `#L1409`).
  - `-m/--attachments ID:all|first` and `-M/--no-attachments`. The default copies all attachments (`#L1324-L1345`, `#L1400`).
  - `--no-chapters` (`#L1391`).
  - `--regenerate-track-uids`. It is automatic for MakeMKV files, which use 1, 2, 3 as UIDs (`#L1418-L1433`).
- **Per track (`TID:`):**
  - `--sync TID:d,o/p` shifts by d ms and stretches by o/p (`#L1434-L1459`).
  - `--cues`.
  - `--default-track-flag`, `--track-enabled-flag`, `--forced-display-flag` (`#L1482-L1535`).
  - `--hearing-impaired-flag`, `--visual-impaired-flag`, `--text-descriptions-flag`, `--original-flag`, `--commentary-flag` (`#L1536-L1611`).
  - `--track-name`, `--language` (BCP 47), `-t/--tags` (`#L1612-L1647`).
  - `--timestamps TID:file` (timestamp files v1–v4) and `--default-duration TID:x` with units `s`, `ms`, `us`, `ns`, `fps`, `p`, `i` (`#L1715-L1748`).
  - `--compression`, `--fix-bitstream-timing-information`, audio options (`--aac-is-sbr`, `--reduce-to-core`, …) and many video options: display size, aspect, cropping, colour, HDR mastering, projection, field order, stereo mode (`#L1648-L2115`).
  - `--sub-charset` for text subtitles (`#L2120-L2137`).
- **Special track IDs:** `-1` means all tracks of a file. `-2` means the file's chapters, for `--sync` (`#L2735-L2753`).
- **Attachments:** `--attachment-description`, `--attachment-mime-type`, `--attachment-name`, then `--attach-file` (all split files) or `--attach-file-once` (first only) (`#L1131-L1192`). `--enable-legacy-font-mime-types` (§1.4).
- **Chapters:**
  - `--chapters file` reads the simple OGM format, XML, Blu-ray MPLS or DVD (`#L398-L407`, `#L3046-L3194`).
  - `--chapter-language` (ISO 639-2 in the text, default `eng`) and `--chapter-charset` for simple files and for MP4/OGM chapters (`#L185-L220`).
  - `--chapter-sync` (`#L221-L246`).
  - `--generate-chapters when-appending|interval:time` and `--generate-chapters-name-template` (`#L247-L360`).
  - `--cue-chapter-name-format` (`#L361`).
  - Chapters from different sources go into separate editions unless they share edition UIDs (`#L3195-L3212`).
- **Tags and segment info:** `--global-tags file` (`#L408`), `--segmentinfo file.xml` (`#L144-L158`), `--segment-uid` with `=file` to copy a file's UID (`#L159-L180`).
- **Splitting and linking:**
  - `--split` modes: `size:`, `duration:`, `timestamps:`, `parts:`, `parts-frames:`, `frames:`, `chapters:` (`#L619-L946`). Splits land "right before a key frame".
  - `--link`, `--link-to-previous`, `--link-to-next` (`#L947-L984`).
- **Appending:** `+file` or `[ file1 file2 ]`, `--append-mode file|track`, `--append-to` (`#L985-L1130`).
- **Language options:** `--disable-language-ietf`, `--normalize-language-ietf` (§1.3).
- **Control:** `@options.json` takes a JSON array of strings in UTF-8. It avoids command-line length limits (`#L2410-L2426`, `#L2926-L2966`). `--gui-mode` prints `#GUI#…` lines that "are never translated" (`#L2398-L2409`). `--abort-on-warnings`, `--ui-language`, `--deterministic seed` (`#L2325-L2378`).
- **Exit codes:** 0 success, 1 warnings ("the resulting file might be ok or not"), 2 error (`#L3497-L3527`).

### 2.2 `mkvmerge -J` identification

- `-J file` is short for `--identification-format json --identify file`. The output follows `mkvmerge-identification-output-schema-v20.json`. The text format "is not meant to be parsed" and is translated (`M/doc/man/mkvmerge.xml#L2142-L2197`).
- The schema version is `ID_JSON_FORMAT_VERSION = 20` (`M/src/merge/id_result.h#L37`). It went to 19 in 82.0 (2024-01-02) (`M/NEWS.md#L769-L770`). The bump to 20 is commit `895bb91` of 2024-06-13, "allow all `tag_…` properties"; 86.0 (2024-07-13) is the first release after it and adds track statistics tags as `tag_…` properties (`M/NEWS.md#L635-L641`).
- **What it reports** (`M/doc/json-schema/mkvmerge-identification-output-schema-v20.json`):
  - Top level: `file_name`, `identification_format_version`, `container`, `tracks`, `attachments`, `chapters`, `global_tags`, `track_tags`, `errors`, `warnings`.
  - `container.properties`: `title`, `duration` (ns), `segment_uid`, `previous_segment_uid`, `next_segment_uid`, `muxing_application`, `writing_application`, `date_utc`, `date_local`, `timestamp_scale`, playlist and program data.
  - Per track: `id` (the TID for options), `type`, `codec`, and `properties` with `uid`, `number`, `codec_id`, `codec_private_data`, `track_name`, `language` (ISO 639-2), `language_ietf` (BCP 47), `default_track`, `forced_track`, `enabled_track`, `flag_hearing_impaired`, `flag_visual_impaired`, `flag_text_descriptions`, `flag_original`, `flag_commentary`, `default_duration`, `pixel_dimensions`, `display_dimensions`, `audio_channels`, `audio_sampling_frequency`, `encoding`, `text_subtitles`, `num_index_entries`, `minimum_timestamp`, and `tag_*` entries.
  - Per attachment: `id`, `file_name`, `content_type`, `description`, `size`, `properties.uid`.
  - Chapters: only `num_entries` per chapter list. Titles and times are not in the JSON. mkvextract gives them (§2.4).
- `language_ietf` has been reported since 50.0.0 (`M/NEWS.md#L2615-L2629`). The accessibility flags arrived in 54.0.0 (2021-02-26) (`#L2411-L2413`).

### 2.3 mkvpropedit: edits without a remux

- "Modify properties of existing Matroska files without a complete remux". It changes segment info (e.g. the title) and track headers (language, default flag, name) (`M/doc/man/mkvpropedit.xml#L40-L70`).
- **Actions:**
  - `--edit info|track:n|track:a1|track:=uid|track:@number` with `--set`, `--add`, `--delete` (`#L101-L155`, `#L589-L672`);
  - `-t/--tags`, add or delete track statistics tags (`#L156-L196`);
  - `-c/--chapters file` replaces chapters; an empty name removes them (`#L197-L212`);
  - `--add-attachment`, `--replace-attachment`, `--update-attachment`, `--delete-attachment` with name, MIME, description and UID options (`#L213-L359`);
  - `--enable-legacy-font-mime-types`, `--disable-language-ietf`, `--normalize-language-ietf` (`#L360-L456`).
- It does not clear other tracks' default flag when setting one, "unlike mkvmerge" (`#L766-L768`).
- `--parse-mode fast` uses the meta seek elements; `full` reads the whole file (`#L82-L100`).
- **When the edit does not fit:** it can write the changed element at the end of the file. If the segment size cannot then be updated, it aborts with "The file has been changed!" (`M/src/propedit/propedit.cpp#L31-L39`). Whether an edit fits depends on free space (Void elements) around the original element. That is inferred from these messages; the man page does not explain it.

### 2.4 mkvextract

- Modes: tracks (`TID:out`), attachments (`AID:out`), chapters (XML, or `-s` simple with `--simple-language`), tags, cue sheet, timestamps (v2), cues (`M/doc/man/mkvextract.xml#L248-L545`).
- Since 72.0.0 it prefers the BCP 47 language elements when writing (`M/NEWS.md`, version 72.0.0 entry).

### 2.5 The MKVToolNix GUI

- "A GUI for mkvmerge including a chapter and a header editor". It also does mkvinfo's and mkvpropedit's work. All settings save to `.mtxcfg` files (`M/doc/man/mkvtoolnix-gui.xml`).
- **Multiplexer tab** (`M/src/mkvtoolnix-gui/forms/merge/tab.ui`):
  - **Input:** a "Source files" list and a "Tracks, chapters and tags" list (`#L27-L155`). Both lists use `InternalMove` drag-and-drop to reorder (`#L79-L80`, `#L178-L179`).
  - A property panel for the selected item, in groups (`#L255-L1304`):
    - General options: copy this item, language, track name, tags, compression, flags.
    - Timestamps and default duration: delay, stretch, default duration/FPS, timestamp file.
    - Video, colour, mastering, projection, audio.
    - Subtitle and chapter properties: character set.
    - Miscellaneous: cues, additional options.
  - **Output:** destination, file title, global tags, segment info, splitting, WebM, file and segment linking, and chapters (file, language, character set, delay, generated chapters with name template and interval) (`#L1425-L1979`).
  - **Attachments:** "Attachments from source files" and "Attachments to add", each with name, description, MIME type and "Attach to" all or first file (`#L2017-L2244`).
  - Buttons: "Add source files", "Start multiplexing", "Add to job queue" (`#L2281-L2315`).
- **Other tools:** a chapter editor (edition default/hidden/ordered, chapter enabled/hidden, names per language, generate and renumber sub-chapters, mass modification), a header editor (track pages, attachment pages), an info tool, a job queue and a job output view (`M/src/mkvtoolnix-gui/forms/`).
- **Job queue:** jobs are `PendingManual`, `PendingAuto`, `Running`, `DoneOk`, `DoneWarnings`, `Failed`, `Aborted` or `Disabled` (`M/src/mkvtoolnix-gui/jobs/job.h#L40-L49`). Concurrent jobs default to 1 (`M/src/mkvtoolnix-gui/util/settings.cpp#L624`). Jobs are saved and loaded (`jobs/model.cpp#L728`).

### 2.6 How apps invoke mkvmerge

- **The GUI runs mkvmerge as a child process.** It writes a temporary JSON option file and starts `mkvmerge --gui-mode @file` with `QProcess` (`M/src/mkvtoolnix-gui/jobs/mux_job.cpp#L72-L77`).
- It parses stdout lines: `#GUI#warning`, `#GUI#error`, `#GUI#begin_scanning_playlists`, `#GUI#end_scanning_playlists`, and `#GUI#progress N%` (`#L101-L137`). mkvmerge prints the progress line in `M/src/merge/mkvmerge.cpp#L3011`.
- The executable is a setting, `actualMkvmergeExe()` (`mux_job.cpp#L77`).
- muxtools also runs the `mkvmerge` executable. It treats an exit code above 1 as failure and warns below version 77 (`MT/muxtools/muxing/muxer.py#L45-L97`, `#L241-L251`).
- No public C or C++ API of mkvmerge exists. Its code is a program over libmatroska.

### 2.7 Licence

- The README says "This code comes under the GPL v2" (`M/README.md#L55-L56`). Source files say "Distributed under the GPL v2" and link the GPL 2.0 text (`M/src/merge/mkvmerge.cpp#L1-L15`). No file found says "or later". `COPYING` is the standard GPL v2 text.
- So it is GPL-2.0, and "or later" is not stated. Running mkvmerge as a separate program is how the GUI and muxtools use it. Whether shipping a GPL binary next to HikariSub raises other duties (source offer, notices) is a licensing question this file does not answer.

### 2.8 Distribution and versions

- From the [downloads page](https://mkvtoolnix.download/downloads.html):
  - **Windows:** installer and portable 7-Zip, 64- and 32-bit; "Windows 10/Windows Server 2016 and newer". A paid Microsoft Store edition cannot run the command-line tools. Chocolatey has a package.
  - **macOS:** DMG for macOS 13 and newer (since 90.0). Homebrew's `mkvtoolnix` formula is the CLI only; the `mkvtoolnix-app` cask fetches the DMG. MacPorts has it too.
  - **Linux:** an x86_64 AppImage (glibc 2.28+; symlink it to a tool's name to run the CLI), Flatpak `org.bunkus.mkvtoolnix-gui` (CLI works), author repos for AlmaLinux, CentOS Stream, Fedora, Debian, Ubuntu, Mint, and distro packages (Arch `mkvtoolnix-cli`).
- Building needs C++20, Qt 6.2+, libEBML 1.4.7 and libMatroska 1.7.2 (`M/README.md#L85`, `#L129-L140`).
- **Versions for the features above:**
  - BCP 47 languages and `language_ietf` in `-J`: 50.0.0 (2020-09-06) (`M/NEWS.md#L2615-L2629`).
  - The five new track flags: 54.0.0 (2021-02-26) (`#L2411-L2413`).
  - Legacy font MIME option on the command line: 67.0.0 (2022-04-10) (`#L1567` section).
  - JSON schema v19: 82.0 (2024-01-02). v20: 86.0 (2024-07-13).
  - Forced current font types despite Qt: 89.0 (2024-12-27).

---

## 3. Alternatives to running mkvmerge

### 3.1 FFmpeg's matroska muxer

Cited at n9.1. The same code is in n7.1.2, which HikariSub pins: the language, chapter-language and mimetype lines match (`F7/libavformat/matroskaenc.c#L1948`, `#L2390`, `#L3477`).

- **Track fields:**
  - `title` metadata becomes `Name`. `language` becomes `Language`, or `und` (`F/libavformat/matroskaenc.c#L1964-L1968`).
  - The docs say `language` is "the 3 letters bibliographic ISO-639-2 (ISO 639-2/B) form" or with a country (`F/doc/muxers.texi#L2940-L2947`).
  - **No `LanguageBCP47` is written or read.** Neither `matroskaenc.c` nor `matroskadec.c` mentions it, in 7.1.2 or 9.1.
- **Flags from `-disposition`:**
  - `default` controls `FlagDefault`, with `default_mode infer|infer_no_subs|passthrough` (passthrough is the default) (`F/doc/muxers.texi#L3058-L3077`).
  - `forced` → `FlagForced`.
  - `comment` → `FlagCommentary`, `hearing_impaired`, `visual_impaired`, `original` (or `dub` → 0), `descriptions` → `FlagTextDescriptions` (`F/libavformat/matroskaenc.c#L1975-L2022`, `#L2156-L2157`).
  - **`FlagEnabled` is never written** (no `FLAGENABLED` in the muxer).
- **Chapters:** one edition with `EditionFlagDefault 1`. Each `AVChapter` becomes an atom with UID, start, end and, if titled, one `ChapterDisplay` whose `ChapLanguage` is always `und` (`#L2410-L2475`). Chapter metadata becomes tags. Nested chapters, more editions, hidden flags and languages cannot be expressed through `AVChapter`.
- **Attachments:** a stream of type attachment needs a `filename` tag ("has no filename tag" is an error) and a `mimetype` tag or a codec with a MIME type. The `title` tag becomes `FileDescription` (`#L2495-L2548`, `#L3614-L3617`). WebM drops attachments with a warning.
- **Stream copy:** `-map` picks streams, `-c copy` copies them, and data or attachment streams "are not automatically selected and can only be included" with `-map` (`F/doc/ffmpeg.texi#L605`).

### 3.2 FFmpeg's matroska demuxer (what a FFmpeg-based reader sees)

- **Chapters:** the syntax table skips `ChapLanguage`, `ChapCountry`, `ChapterFlagHidden`, `ChapterFlagEnabled`, nested `ChapterAtom`, `EditionUID`, `EditionFlagHidden`, `EditionFlagDefault` and `EditionFlagOrdered` (`EBML_NONE`) (`F/libavformat/matroskadec.c#L665-L694`).
- So a FFmpeg read gives a flat list of top-level chapters with one title each. Languages, nesting, hidden flags and editions are lost.
- **Tracks:** `Language` is read with default `eng` (`#L618`). `LanguageBCP47` is not read.
- **Attachments:** each becomes a stream with `filename`, `mimetype` and `title` metadata and the bytes as extradata (`#L3535-L3565`).

### 3.3 libmatroska and libebml

- Both are LGPL-2.1-or-later. libmatroska's `LICENSE.LGPL` is the LGPL 2.1 text and headers say "version 2.1 of the License, or (at your option) any later version". libebml uses `SPDX-License-Identifier: LGPL-2.1-or-later` (`LM/LICENSE.LGPL`; `LE/src/EbmlElement.cpp`).
- **Releases:** libmatroska 1.7.2 (SOVERSION 7) and libebml 1.4.7 (`LM/CMakeLists.txt#L3`, `#L117-L118`; `LE/CMakeLists.txt#L3`).
- **API state:** `master` of both says version 2.0.0. libmatroska's NEWS has "Version 2.0.0 2023-??-??" with API breaks, a new soname 8, and a need for libebml 2.0.0. It is unreleased.
- They are C++ class libraries, one class per element (`KaxSegment`, `KaxTrackEntry`, …). They read and write elements. They are not muxers: packetizing, timestamps, cues and lacing are the caller's job. mkvmerge is that caller.
- **Users:** MKVToolNix (README requirement above). VLC builds libmatroska 1.7.2 in its contribs and includes libebml headers in its MKV demuxer (`VLC/contrib/src/matroska/rules.mak#L3`; `VLC/modules/demux/mkv/mkv.hpp#L54-L57`).
- **vcpkg:** ports `matroska` 1.7.2 ("LGPL-2.1-or-later") and `ebml` 1.4.7 exist at HikariSub's baseline (`V/ports/matroska/vcpkg.json`, `V/ports/ebml/vcpkg.json`).

### 3.4 FFmpeg in HikariSub today

- `vcpkg.json` on `origin/main` depends on `ffmpeg` with `default-features: false` and features `avcodec`, `avformat`, `dav1d`, `swresample`, `swscale`, `zlib`, overridden to 7.1.2 port-version 5. It also uses `hikari-ffms2` and `libass`.
- CMake links `${FFMPEG_LIBRARIES}` into `hikari_media_deps` (`cmake/HikariDependencies.cmake:6`, `:54-55`).
- The licence lock says "no GPL or nonfree components. Statically linked: shipping it carries LGPL relinking obligations" (`cmake/locks/media-helper-licences.json:10`).
- FFmpeg runs in a separate media helper process: "Read here so FFmpeg stays out of the application" (`src/helpers/media/media_helper.cpp:642`).
- Whether the port's `avformat` feature includes the matroska muxer was not checked. vcpkg's FFmpeg port may build all muxers by default; that is not verified here.
- Qt Multimedia brings its own FFmpeg (n9.0.1 in Qt 6.12) for playback (`docs/media.md:9`).

### 3.5 What subtitle tools do

- **Aegisub** has no mux feature. Its Fonts Collector copies, zips or attaches fonts into the script's `[Fonts]` section. Its online manual page did not load on 2026-12-01 (HTTP 404), so this is not cited from a primary source.
- **Subtitle Edit 5:**
  - "Add/remove embedded subtitles" edits the subtitle tracks of MKV/WebM (and MP4 as `mov_text`). It lists tracks, adds the open subtitle or a file, deletes, and edits language, title, default and forced. It writes a new file on Generate. "FFmpeg is required." Fonts and chapters are not on that page ([Embedded subtitles](https://subtitleedit.github.io/subtitleedit/features/embedded-subtitles.html)).
  - "Remux video" adds audio and subtitle files with FFmpeg. It switches to MKV for `.ass` or several tracks. It does not mention attachments, chapters or flags ([Remux video](https://subtitleedit.github.io/subtitleedit/features/remux-video.html)).
  - "Chapters" belong "to the video, not to the subtitle". It imports Matroska XML, `.ffmeta`, OGM `.txt` and `.ini`. It exports XML, `.ffmeta`, OGM and YouTube chapters. It writes chapters into "a copy of the video file". The sidecar "is plain Matroska chapter XML, so it can be handed straight to mkvmerge" ([Chapters](https://subtitleedit.github.io/subtitleedit/features/chapters.html)).
- **muxtools** (MPL-2.0, Python; `MT/LICENSE`) is a fansub release library:
  - `mux(*tracks, tmdb=…, outfile=…)` builds an mkvmerge command from track objects and a `Chapters` object (`MT/muxtools/muxing/muxer.py#L29-L97`).
  - Tracks set `--track-name`, `--language` (normalised), `--default-track-flag` and `--forced-display-flag` per file. Defaults: video and audio `ja`, subtitles `en` (`MT/muxtools/muxing/tracks.py#L76-L113`, `#L124`, `#L177`, `#L206`).
  - Attachments default to MIME `application/x-truetype-font`. Other files must give a type (`#L76-L86`).
  - Output names come from a template, with optional TMDB titles (`muxer.py#L175`; `MT/muxtools/muxing/tmdb.py`).
  - Fonts: §4.4. Chapters: §5.
- **vs-muxtools** (MPL-2.0) adds VapourSynth encoding to muxtools, including a `Chapters` subclass that can use a clip as the time source (`VMT/README.md`; `VMT/vsmuxtools/extension/chapters.py#L10-L19`).

---

## 4. Font collection for muxing

### 4.1 Which fonts a release needs

- Every face that the renderer actually picks for every line: each style's `Fontname`, Bold and Italic, plus each `\fn`, `\b` and `\i` override in the text. Drawings (`\p`) also use a font for metrics. muxtools has `collect_draw_fonts`, "usually Arial" (`MT/muxtools/subtitle/sub.py#L575-L596`).
- **libass fallback order** (`LA/libass/ass_fontselect.c#L884-L935`):
  1. the requested family, bold and italic;
  2. the renderer's default family, with a warning;
  3. the font provider's glyph fallback for the code point, searching "Arial" when no family is named;
  4. the default font file, with a warning.
- So a missing font does not fail. It renders with another face. A collector must check the face libass used, not only the family name.
- libass reads attached fonts through `ass_add_font(library, name, data, size)`. "A valid font directory is not needed to support embedded fonts" (`LA/libass/ass.h#L304-L318`, `#L805-L814`).
- VSFilter's matching rules were not researched from source here.
- Bold and italic: if no real bold or italic face exists, libass simulates it. muxtools warns on "Faux bold" and on mismatched weight or italic (`MT/muxtools/subtitle/font.py#L545-L555`).

### 4.2 Collections, duplicates and names

- `.ttc`/`.otc` hold several faces. RFC 9559 maps `.ttc` to `font/collection` (§21.2). mkvmerge's legacy mapping turns `font/collection` into `application/x-truetype-font` (§1.4).
- muxtools reuses one copy when two faces come from the same TTC. It also turns a variable font into a `.ttc` collection (`MT/muxtools/subtitle/font.py#L520-L540`).
- **Duplicates across ASS files:** muxtools collects once for many subtitles and numbers clashing file names, "A different font file may already be in the workdir under the same name" (`#L530-L537`). It has an option for NTFS-safe names (`sub.py#L600-L601`).
- RFC 9559 says a Font Name can differ from the `FileName` (§21.2). Attachment file names need only be unique enough for extraction; players match by Font Name.

### 4.3 Glyph coverage

- muxtools asks each chosen face for the characters the lines use and reports "missing the following glyphs" (`MT/muxtools/subtitle/font.py#L557-L559`).
- HikariSub's collector goes further (§4.5): it renders and records missing and fallback glyphs from libass itself.

### 4.4 Subsetting and licences

- **muxtools subsets** with fontTools. By default it keeps the used glyphs plus a common set. "aggressive" keeps only used glyphs (`MT/muxtools/subtitle/font.py#L84-L126`).
  - It **renames** subset faces. Name IDs 1, 4 and 6 become `<16-char hash>_<name>`, kept to 31 characters because "GDI doesnt distinguish after 31 characters". Name ID 3 is marked `muxtools-subset;…` (`#L74-L81`, `#L232-L243`).
  - It rewrites the ASS: style `Fontname` and `\fn` overrides get the new names (`#L296-L320`).
  - It does not read `fsType` (no match in the file).
- **OpenType `fsType`** ([OS/2 table](https://learn.microsoft.com/en-us/typography/opentype/spec/os2#fstype)):
  - It "Indicates font embedding licensing rights for the font".
  - 0 installable; 2 Restricted License: "must not be modified, embedded or exchanged in any manner without first obtaining explicit permission"; 4 Preview & Print; 8 Editable.
  - Bit 8 (0x0100) No subsetting: "the font must not be subsetted prior to embedding". Bit 9 (0x0200) bitmap embedding only.
  - "Applications that implement support for font embedding must not embed fonts which are not licensed to permit embedding."
  - The table speaks of documents. Whether an MKV attachment counts as embedding in a document is not settled by any primary source found.
- **SIL OFL 1.1** ([official text](https://openfontlicense.org/open-font-license-official-text/)): a "Modified Version" includes "adding to, deleting, or substituting" components, so a subset is one. "No Modified Version … may use the Reserved Font Name(s)" without permission. That is a reason tools rename subsets. Bundling with software is allowed with the copyright notice and licence.
- **Players and subset fonts:** no primary source says any player rejects a subset font. A subset is a valid font with fewer glyphs. The risk is a later edit using a glyph that was dropped, which then falls back (§4.1).

### 4.5 HikariSub's Collect fonts today

- **Actions:** Check, Copy to folder, Zip, Link to folder, Attach (`src/application/include/hikari/application/font_collector.h:23`). Attach writes into the ASS `[Fonts]` section through a hook (`src/app/font_collector_controller.cpp:930-936`).
- **Identity is what libass used:** "Font identity is what libass actually used, never a family-name lookup; anything unresolved is reported, never counted as complete" (`src/application/include/hikari/application/font_service.h:3-4`). The report holds the provider, libass version, resolved faces, synthetic bold/italic, missing and substituted families, and missing and fallback glyphs (same file, `:41-84`).
- Each document is rendered and its fonts are pooled, deduplicated by SHA-256 across tabs (`src/application/font_collector.cpp:524-559`).
- **Faces:** per family, weight and italic, with status Found, Missing or Simulated, the file, and line counts (`font_collector.h:85-95`).
- **Collections:** a collected file records the collection faces the renderer opened (`font_collector.h:127`).
- **Name clashes:** files that share a name ignoring case, "as Windows compares them", are reported (`font_collector.h:168-170`; `font_collector.cpp:740-747`).
- **Verification:** in copy modes, each document is rendered again from the collected set alone, and differing frames are recorded (`font_collector.cpp:755-781`). `complete()` needs no missing family, all glyphs, a complete render and no name clashes (`font_collector.h:172-175`).
- **Fonts from MKV:** fonts can come from a video's attachments, read through the Matroska port (`src/app/font_collector_controller.cpp:1029-1045`).
- **Embedding permission:** `embeddingRestricted()` is true when OS/2 `fsType` has bit 1 and neither Preview & Print nor Editable (`src/core/include/hikari/core/ass_attachments.h:39-41`; `src/core/ass_attachments.cpp:289-290`).
- **Not there today:** subsetting, writing to an MKV, and a font MIME type choice.

---

## 5. Chapters from subtitle tools

- **ASS lines as chapters.** muxtools' `Chapters.from_sub` reads lines whose Effect (or, optionally, Actor) contains a marker, default `chapter` or `chptr`. The name is the text after the marker or the line's text. A line without a name gets a warning (`MT/muxtools/misc/chapters.py#L207-L258`). No Aegisub-hosted chapter script or official Aegisub doc for this was found.
- **Chapter sources in muxtools:** OGM `.txt`, XML, an MKV, or a list of (time or frame, name) (`#L29-L62`, `#L278`). It can trim, rename, add, and shift by frames using a time source (`#L67-L165`).
- **OGM simple format:** pairs of `CHAPTERxx=HH:MM:SS.mmm` and `CHAPTERxxNAME=…`. mkvmerge makes one atom per pair, with no track numbers (`M/doc/man/mkvmerge.xml#L3063-L3089`). Its character set comes from `--chapter-charset`, and the language from `--chapter-language`.
- **XML format:** the full model. `<Chapters><EditionEntry><ChapterAtom><ChapterTimeStart>…<ChapterDisplay><ChapterString>…<ChapterLanguage>…`, with nested atoms. Times are `HH:MM:SS.nnnnnnnnn` (`#L3090-L3165`). mkvextract writes the same format, and mkvpropedit reads it (§2.3–2.4). Subtitle Edit's sidecar is this format (§3.5).
- **Frames and times:**
  - Chapter times are nanoseconds, not frames (RFC 9559 §20.2.1).
  - mkvmerge's block timestamps default to 1 ms precision (`M/doc/man/mkvmerge.xml#L482-L502`). So a frame's time in the file is its time rounded to the millisecond. HikariSub already models how mkvmerge rounds timecodes (`docs/compatibility-decisions.md:35-47`).
  - A chapter at a frame start is exact only if it uses that rounded time.
  - muxtools writes OGM chapters 1 ms early by default, "to avoid issues with some players" (`MT/muxtools/misc/chapters.py#L178-L203`). No primary source explains the player issue.
  - For VFR video, frame numbers map to times only through the timecodes. muxtools takes a "timesource" (timestamps file or clip) for that (`#L67-L95`, `#L207-L225`).

---

## 6. HikariSub's MKV reading today

- **Media helper commands** (`src/backends/include/hikari/backends/media_protocol.h`, `src/helpers/media/media_helper.cpp`):
  - `SubtitleTracks`: per subtitle track, the FFMS2 track index, name, language and format (`media_helper.cpp:761-784`).
  - `Subtitles`: every packet of one track plus its codec private (`:787-811`).
  - `Attachments`: per attachment, index, whether it has a filename, filename, mimetype and bytes (`:813-842`).
  - `Chapters`: through `avformat_open_input`, per chapter start µs, end µs and title (`:643-662`; protocol `media_protocol.h:50-52`).
  - `Probe`: audio tracks with name, language and codec (`media_protocol.h:56-60`).
- **Application types:**
  - `MatroskaTrack {track, name, language, codec}` and `MatroskaAttachment {track, filename, mimetype, data}` (`src/application/include/hikari/application/matroska.h:22-40`).
  - `MatroskaPort` with `subtitleTracks`, `subtitles`, `attachments`, `cancel` (`:54-67`).
  - `matroskaFonts()` filters font attachments (`:77-85`).
  - `Chapter {startUs, endUs, title}` and `ChapterPort` (`src/application/include/hikari/application/general_player.h:90-101`).
  - Chapter navigation on ms starts: `nextChapter`, `previousChapter`, `currentChapter` (`src/application/include/hikari/application/video_sources.h:146-151`).
- **Y9** (legacy MKV extraction, `git log --grep Y9`) is the subtitle import path: `matroskaLine` and `matroskaDocument` rebuild an ASS from blocks and codec private (`src/core/include/hikari/core/matroska.h:21-30`).
- **What a mux UI could reuse:** the subtitle track list, attachment bytes and types, the flat chapter list, and the font scan.
- **What is missing for a full editor:**
  - non-subtitle tracks (video, audio) in one list;
  - track UIDs, numbers and all flags;
  - `LanguageBCP47` (FFmpeg does not read it, §3.2);
  - attachment description and UID;
  - chapter editions, nesting, languages and hidden/enabled flags (FFmpeg drops them, §3.2);
  - tags and segment title.
- `mkvmerge -J` covers tracks, flags, both languages, attachments and title (§2.2). Chapters in full would need `mkvextract chapters` (XML) or a Matroska reader.
- The explorer already recognises chapter files: a `.xml` or `.txt` whose name says "chapter" is `FileKind::Chapters` (`src/application/explorer.cpp:113-128`).
- The `.hss` spec has no chapter block yet. It has `font-file:` header entries with a SHA-256, and `[Fonts]` on compile with Embed fonts (`docs/formats/hss.md:162`, `:514`).

---

## 7. UI prior art

- **MKVToolNix GUI** (§2.5):
  - Existing and added items share one tree: source files, then their tracks, chapters and tags. Each row has a checkbox ("Copy this item") and drag-to-reorder.
  - One property panel edits the selected row.
  - Output and Attachments are separate tabs. Attachments from sources and added attachments are two lists.
  - "Start multiplexing" or "Add to job queue". The queue runs one job at a time by default and survives restarts.
  - Header editor and chapter editor are separate tools that work in place.
  - No official screenshots were checked; the layout is from the `.ui` forms.
- **HandBrake:**
  - Queue: "Add to Queue", the Queue window lists pending jobs, delete with ╳, and Edit moves a job back to the main window and removes it from the queue. Several titles can be queued at once ([Queue](https://handbrake.fr/docs/en/latest/advanced/queue.html)).
  - Presets are grouped (General, Web, Devices, Matroska, Hardware, Production), and one is the default ([Official presets](https://handbrake.fr/docs/en/latest/technical/official-presets.html)).
  - Custom presets save the current settings, can be made the default, and import or export; they are stored as JSON. "The preset does not store selected audio and subtitle tracks". It stores selection rules applied to each new source ([Custom presets](https://handbrake.fr/docs/en/latest/advanced/custom-presets.html)).
- **Subtitle Edit:** a single dialog with a track list, Add, Delete (a toggle mark), metadata edit, and Generate to a new file. "The original video is not overwritten unless you explicitly choose the same output file name" (§3.5).
- **Wizard-style mux tools:** none with official docs was found.

---

## What this means for the design

These are open choices for the owner. Each lists the facts above that bear on it.

1. **Mux engine: mkvmerge process, FFmpeg, or libmatroska?**
   - mkvmerge covers the whole model: BCP 47, all flags, nested chapters and editions, attachments with types, tags, splitting and linking (§2.1). It reports progress and warnings in a stable, untranslated form (§2.6). Its exit code 1 means warnings, not failure.
   - FFmpeg is already linked, in a helper process (§3.4). But it writes no `LanguageBCP47` or `FlagEnabled`, gives every chapter language `und`, has one flat edition, and cannot round-trip what its demuxer drops (§3.1–3.2). Whether the vcpkg build has the matroska muxer is unverified.
   - libmatroska is LGPL and in vcpkg, but it is an element library. The app would write its own muxer (§3.3). Its 2.0 API break is pending.
2. **Bundle MKVToolNix, or require it?**
   - It is GPL v2 (§2.7). The GUI and muxtools both run it as a separate program (§2.6).
   - Official builds exist for Windows (installer, portable), macOS 13+ and Linux (AppImage, Flatpak, distros) (§2.8). The Microsoft Store edition cannot run the CLI.
   - Version floors to check if required: 50.0.0 for BCP 47, 54.0.0 for the new flags, 86.0 for schema v20, 89.0 for stable font types (§2.8).
3. **Wizard vs advanced view.**
   - Easy: SE's single list with Generate (§3.5), and muxtools' "fonts + chapters + named tracks" defaults (§3.5, §4, §5).
   - Complete: the MKVToolNix tree with a property panel, output tab and attachments tab (§2.5).
   - Which mkvmerge options the advanced view shows is open: the full list is in §2.1.
4. **Font MIME types and subsetting.**
   - Current types are the standard; legacy types are what FFmpeg maps and what older players expect (§1.4).
   - HikariSub's own reader misses `font/collection` and `font/sfnt` (§1.4).
   - Subsetting changes the font, so OFL Reserved Font Names apply, and `fsType` bit 8 forbids it. muxtools renames and rewrites the ASS, and does not check `fsType` (§4.4). HikariSub already reads `fsType` bit 1 (§4.5).
5. **Chapter sources.**
   - `.hss` chapters (no block yet, §6).
   - Chapters already in the video: FFmpeg gives a flat list only; `mkvextract` gives full XML (§2.4, §3.2).
   - ASS lines with a marker in Effect or Actor (§5).
   - XML or OGM import (§5).
   - Generated by interval or per appended file (§2.1).
   - Where several sources meet: mkvmerge puts each in its own edition unless edition UIDs match (§2.1).
   - Frame snapping: chapter times are ns; muxed frames are ms-rounded; VFR needs timecodes (§5).
6. **Presets.** HandBrake stores rules, not tracks (§7). muxtools' defaults are per track type: language, name, default and forced (§3.5). What a HikariSub preset holds (track naming, languages, flags, font types, chapter source, output name) is open.
7. **The queue.** MKVToolNix: states including "done with warnings", one at a time by default, saved across restarts (§2.5). HandBrake: edit takes a job back out (§7). The project's build machines run heavy jobs; concurrency is a choice.
8. **Verification after the mux.**
   - `mkvmerge -J` on the output confirms tracks, flags, languages, attachments and title (§2.2).
   - Exit code 1 output must be shown, since "the resulting file might be ok or not" (§2.1).
   - Fonts: the app can re-run its render check against the attachments read back from the MKV (§4.5, §6).
   - Chapter count is in `-J`; titles and times need `mkvextract` (§2.2, §2.4).
9. **In-place edits (mkvpropedit) vs remux.**
   - mkvpropedit edits title, track headers, chapters, tags and attachments without a remux (§2.3). It is fast on large files.
   - It may need space in the file. If it writes at the end and fails to update the segment size, the file is already changed (§2.3).
   - It does not clear other default flags (§2.3).
   - Track add, remove or reorder always need a remux.
10. **Language tags.**
    - BCP 47 is RECOMMENDED and wins when both exist (§1.3).
    - mkvmerge writes both and normalises to canonical by default (§1.3). FFmpeg writes only ISO 639-2 (§3.1).
    - HikariSub reads only the FFMS2/FFmpeg language today, which is the legacy element (§3.2, §6).
    - Chapter display languages follow the same rules (`ChapLanguageBCP47`, §1.5).
