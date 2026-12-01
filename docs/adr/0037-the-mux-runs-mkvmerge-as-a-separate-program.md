---
status: accepted
---

# The mux runs mkvmerge as a separate program

On 2026-12-01 altqx decided, in five grilling rounds on [#1572](https://github.com/altqx/hikari/issues/1572) (Q919–Q949), that HikariSub muxes subtitles, fonts and chapters into MKV in 0.1.0-beta.7. The prior art is the [MKV muxing research](../research/mkv-muxing.md), and the surfaces are in [mkv-mux.md](../ux/mkv-mux.md). Where this record and that page differ, the page wins on detail and this record on intent.

## The engine

Q930, Q942:

- **mkvmerge writes every MKV.** HikariSub writes the plan as an options file and runs `mkvmerge --gui-mode @options.json`, reading progress and warnings from its `#GUI#` lines, as MKVToolNix's own GUI does ([research §2.6](../research/mkv-muxing.md#26-how-apps-invoke-mkvmerge)).
- **mkvmerge and mkvextract read the source.** `mkvmerge -J` gives tracks, flags, both languages, attachments and the title. `mkvextract` gives the full chapter XML and the subtitle tracks for the font check. Playback stays in the media helper.
- **mkvpropedit edits a file in place** (Q943), for header-only changes.
- **Why not FFmpeg.** It is already linked into the media helper, but its matroska muxer writes no `LanguageBCP47` or enabled flag, gives every chapter language `und`, and has one flat edition. It can't round-trip what its demuxer drops ([research §3.1–3.2](../research/mkv-muxing.md#31-ffmpegs-matroska-muxer)). Q932 and Q936 need all of those.
- **Why not libmatroska.** It reads and writes elements, and isn't a muxer: packetizing, timestamps, cues and lacing would be ours to write ([research §3.3](../research/mkv-muxing.md#33-libmatroska-and-libebml)).

## The licence boundary

Q930, Q941:

- **HikariSub is GPL-3.0. MKVToolNix is GPL-2.0, with no "or later"** ([research §2.7](../research/mkv-muxing.md#27-licence)). The two licences can't be combined in one program.
- **So mkvmerge, mkvextract and mkvpropedit are never linked in.** HikariSub runs them as separate programs and talks to them only through files, command lines, exit codes and their output. No MKVToolNix source or library is built into HikariSub or its helpers.
- **What ships.** The Windows installer and portable zip carry the three programs from the latest MKVToolNix release, unmodified, pinned by SHA-256 and moved to each new release. Beside them are MKVToolNix's `COPYING` and a notice naming the version and where its source is. Each GitHub release has that version's source tarball as an asset, so the source travels with every binary we ship.
- **The media helper's licence lock is unchanged.** Its "no GPL" rule covers its linked closure, and MKVToolNix isn't in it. The bundled programs get their own reviewed entry in the packaging's licence list.

## What it costs

- **A second toolchain to find.** macOS and Linux need a system MKVToolNix 54.0 or newer, with an install card when it is missing. Windows ships one, and prefers a system install that is new enough.
- **A dependency on mkvmerge's output.** HikariSub reads `-J` JSON from schema versions of 54.0 on, and its `#GUI#` lines. Each MKVToolNix bump runs the mux tests before it ships.
- **Byte-identical output depends on the MKVToolNix version too** (Q945). The same recipe, inputs, HikariSub and MKVToolNix give the same bytes.
- **Every mux is checked after it runs** (Q944), because a separate program can't promise its output by its API: the output is read back and compared to the plan.
