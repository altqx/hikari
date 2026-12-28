# MKV Mux Recipes, Cut-and-Mux & Burn-in Reference

## `.hss` Mux Recipe Example

```hss
[mux]
source: ../raws/ep04.mkv
output: mux/{video}.mkv
title: {title} – {episode}
chapters: hss

[mux-track source video]
default: yes

[mux-track source audio ja]
name: Japanese
default: yes

[mux-track this]
name: English (Dialogue & Signs)
language: en
default: yes

[mux-track source subtitles en]
drop
```

## Reusable `.hikari/project.toml` Mux Preset

```toml
version = 1

[mux]
output = "mux/{video}.mkv"
title = "{title} – {episode}"
chapters = "hss"
legacy-font-types = false
subset-fonts = false

[[mux.rule]]
type = "audio"
language = "ja"
keep = true
name = "Japanese"
default = true

[[mux.rule]]
type = "subtitles"
from = "source"
keep = false
```

## CLI Quick Reference

- Single episode dry-run: `hikarisub mux ep04.hss --dry-run`
- Single episode mux: `hikarisub mux ep04.hss --trust`
- Batch changed episodes: `hikarisub mux --changed --jobs 2 --trust`
- Export standalone recipe (`*.mux.hss`, `*.options.json`, `*.command.txt`): `hikarisub mux --export-recipe ep04.hss -o ep04`
- Import MKVToolNix GUI config: `hikarisub mux --import-mtxcfg mux.mtxcfg -o series.mux.hss`

## Cut-and-Mux & Burn-in Pitfalls

- **`mkvmerge --split parts:`** cuts at keyframe boundaries; lines starting in a skipped gap are omitted, while lines crossing a cut boundary stay in the part where they start.
- **FLAC audio on BD MKVs (`mkvmerge --split` limitation):** `mkvmerge --split parts:<start>-<end>` fails with `Error: The track ID <n> (FLAC) cannot be split. Splitting tracks of this type is not supported.`
  - `mux_cut` handles this automatically by cutting kept source tracks with `ffmpeg -ss <start> -i <src> -to <end> -copyts -map ... -map_chapters -1 -dn -c copy -f matroska`, reading the cut segment's actual `minimum_timestamp`, and muxing subtitles, fonts, and trimmed chapters via `mkvmerge` (without `--split`) with `--sync <id>:-<offset_ms>` on every track.
  - When cutting manually from CLI, preserve source PTS with `-copyts` during the `ffmpeg` stream-copy cut and shift all tracks (including `.ass`) by the same negative `offset_ms` in `mkvmerge` so video, FLAC audio, and subtitles stay in exact sync.
- **`-ss` before `-i` + `-c:v copy` keyframe snapping:** Placing `-ss` before `-i` with `-c:v copy` seeks to the preceding IDR keyframe. On anime BD encodes with 240-frame GOPs (10 s at 23.976 fps), an arbitrary `startMs` can snap **5–9 seconds early** — shifting only subtitles by `-startMs` instead of the actual cut start makes OP/ED clips badly out of sync.
  - Check keyframes first via `hikari://media/active` (`keyframes`) or `ffprobe -v error -select_streams v:0 -skip_frame nokey -show_entries packet=pts_time -of csv=p=0 <input>`.
  - Inspect `mkvmerge -J <cut.mkv>` (`properties.minimum_timestamp`) to confirm the actual snapped start timestamp before applying subtitle `--sync`, or use `media_burn_clip` / full video re-encode when a non-IDR frame-exact boundary is required.
- **FFmpeg `ass=` filter escaping:** Colons (`C:\`), backslashes, single quotes, and brackets in paths break filtergraphs. Always stage `sub.ass` and `fonts/` in a clean ASCII temp directory and run `ffmpeg` with that directory as `cwd` and `-vf ass=filename=sub.ass:fontsdir=fonts`.
- **VSFilterMod parity:** Check `hikari://media/active` (`video.renderer`) and scan for `\1img`–`\4img`, `\fsvp`, `\frs`, `\jitter`, `\mover`, `\moves3`, `\distort`, `\z` before choosing FFmpeg's `ass` filter.
