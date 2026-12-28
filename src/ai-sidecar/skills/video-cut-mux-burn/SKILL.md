---
name: video-cut-mux-burn
description: Inspecting active video/audio streams, authoring MKV mux recipes and presets, verifying collected fonts and chapters, lossless cut-and-mux with mkvmerge, and libass vs VSFilterMod hardsub burn-in workflows in HikariSub.
---

# Video, MKV Muxing, Cut-and-Mux & Hardsub Burn-in

Read `hikari://spec/mux-and-burn` for the complete specification and [recipes & burn-in checklist](references/mux-and-burn.md) for concrete templates and commands.

## Steps

1. **Inspect active media, fonts, and diagnostics first.**
   - Read `hikari://media/active` (paths, resolution, FPS, duration, streams, keyframes, and active renderer `libass` vs `vsfiltermod`).
   - Read `hikari://fonts/active` and `hikari://documents/{id}/diagnostics` to ensure zero missing fonts, fallback warnings, or `.hss` compile errors before muxing or burning.
2. **Author or verify the MKV mux recipe.**
   - For `.hss` episodes, put episode-specific picks in `[mux]`, `[mux-track key]` (`this`, `source <type> [<lang>] [<n>]`, `<rel-path>`), `[mux-attachment name]`, and `[chapter]`/`[edition]` blocks; put shared series rules in an included `series.hss` or `.hikari/project.toml` `[mux]`.
   - Never mux a raw `.hss` file — HikariSub always compiles `.hss` to ASS before handing tracks to `mkvmerge` (≥ v54.0).
   - Set canonical BCP 47 language tags and explicit track flags (`default`, `forced`, `enabled`, `hearing-impaired`, etc.).
3. **Choose lossless cut-and-mux vs re-encode / hardsub burn-in:**
   - **Lossless cut-and-mux:** `mux_cut` / `mkvmerge --split parts:<start>-<end>` (fast, keyframe-bounded, softsubs + fonts + chapters intact).
   - **BD MKVs with FLAC audio:** `mkvmerge --split` rejects FLAC tracks (`The track ID <n> (FLAC) cannot be split`). `mux_cut` automatically detects kept FLAC tracks and cuts the segment with `ffmpeg` stream copy (`-copyts -c copy`) before muxing subtitles, fonts, and chapters with `mkvmerge` (using `--sync` to keep A/V and subtitles aligned to the actual cut start).
   - **Keyframe-snapping gotcha (`-ss` before `-i` + `-c:v copy`):** Input seeking with video stream copy snaps to the preceding IDR keyframe, which on anime BD encodes (240-frame GOPs) can land **5–9 seconds early** unless the start boundary is an exact IDR keyframe. Check `keyframes` in `hikari://media/active` (or `ffprobe`) before cutting OP/ED clips, align subtitle/chapter offsets to the cut's actual start timestamp (`minimum_timestamp`), or re-encode when frame-exact non-IDR cuts are required.
   - **Frame-exact hardsub burn-in:**
     - If the script uses standard ASS (`libass`): stage compiled `.ass` and collected fonts in a clean ASCII temp folder (`sub.ass` + `fonts/`) and burn with `ffmpeg` `ass=filename=sub.ass:fontsdir=fonts`.
     - If the script uses VSFilterMod-exclusive tags (`\1img`–`\4img`, `\jitter`, `\distort`, `\fsvp`, `\frs`, `\mover`, `\moves3`, `\z`): use HikariSub's `VSFilterMod` renderer parity path — FFmpeg's `ass` filter cannot render VSFilterMod tags.
4. **Verify output safety & playback parity.** Confirm output never overwrites any input or subtitle file, verify tracks/chapters/fonts with `mkvmerge -J` + isolated font re-render, and spot-check rendered frames.

## Rules

- Never overwrite a source video or subtitle file as mux/burn output.
- Always use argv arrays (no shell string concatenation) when invoking `mkvmerge` or `ffmpeg`, and avoid raw user file paths directly inside FFmpeg filtergraph strings.
- Keep `subset-fonts` off unless the user asks for subsetting; respect `fsType` Restricted License and No-Subsetting (bit 8) flags.
- Use `hikarisub mux --dry-run` before batch muxing (`--all` / `--changed`) to confirm resolved tracks and output names.
