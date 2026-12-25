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

- **`mkvmerge --split parts:`** cuts at preceding keyframes; lines starting in a skipped gap are omitted, while lines crossing a cut boundary stay in the part where they start.
- **FFmpeg `ass=` filter escaping:** Colons (`C:\`), backslashes, single quotes, and brackets in paths break filtergraphs. Always stage `sub.ass` and `fonts/` in a clean ASCII temp directory and run `ffmpeg` with that directory as `cwd` and `-vf ass=filename=sub.ass:fontsdir=fonts`.
- **VSFilterMod parity:** Check `hikari://media/active` (`video.renderer`) and scan for `\1img`–`\4img`, `\fsvp`, `\frs`, `\jitter`, `\mover`, `\moves3`, `\distort`, `\z` before choosing FFmpeg's `ass` filter.
