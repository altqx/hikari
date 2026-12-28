# HikariSub MKV Muxing, Cut-and-Mux & Hardsub Burn-in Specification

## MKV Muxing (ADR 0037)

HikariSub muxes via external **MKVToolNix (`mkvmerge`, `mkvextract`, `mkvpropedit` ≥ v54.0)** invoked directly with argv arrays (never a shell).

- **`.hss` is never muxed raw:** Every `.hss` track (`this` or relative path) is compiled to ASS first (running templates, graphs, effects, and motion with video timing/fonts) and only the compiled ASS enters the MKV. `[mux-attachment]` rejects `.hss` files.
- **Reproducible recipes:**
  - `.hss` files hold concrete episode picks in `[mux]`, `[mux-track key]`, and `[mux-attachment name]` blocks, optionally inheriting a shared series recipe via `include: series.hss` (overridden field-by-field by track key).
  - Plain `.ass` files store picks in `.hikari/project.toml` under `[mux.files."<rel-path>"]`.
  - Reusable rule presets live in `.hikari/project.toml` (`[mux]` / `[mux.preset."<name>"]` with `[[mux.rule]]`) or `<user>/mux-presets/`.
- **Track keys:** `this` (active document compiled to ASS), `source <video|audio|subtitles> [<bcp47>] [<1-based-n>]`, or `<relative-path>[#<n>]`.
- **Languages & flags:** Canonical BCP 47 everywhere (writing both `LanguageBCP47` and legacy ISO 639-2) and all 8 Matroska track flags (`default`, `enabled`, `forced`, `hearing-impaired`, `visual-impaired`, `text-descriptions`, `original`, `commentary`).
- **Deterministic output:** Runs `mkvmerge --deterministic <seed>` seeded from SHA-256 of `.hss` `seed:` + NUL + `episode:` (or relative path for `.ass`). Writes `HIKARISUB_MUX_INPUT` global tag so **Mux changed** skips up-to-date episodes.
- **Output name tokens:** `{video}`, `{hss}`, `{episode}`, `{title}`, `{lang}`, `{height}`, `{crc32}` (default `mux/{video}.mkv`).
- **Safety & post-mux verification:**
  1. Never overwrites any input file or subtitle file.
  2. Writes `<name>.partial.mkv` first, parses `#GUI#progress N%`, supports cancellation.
  3. Verifies output with `mkvmerge -J` (track order, codecs, names, languages, flags, attachments, title), `mkvextract chapters`, and isolated font-attachment re-render.
  4. Renames atomically into place only after verification passes (exit 0 = Done, exit 1 = Done with warnings, exit 2 or mismatch = Failed, keeping `.partial.mkv` for diagnosis).

### CLI & In-Place Editing

```sh
hikarisub mux <file.hss|file.ass> [-o <out.mkv>] [--video <file>] [--preset <name>] [--force] [--dry-run] [--trust]
hikarisub mux --all [<folder>] [--jobs <1-4>] [--dry-run] [--trust]
hikarisub mux --changed [<folder>] [--jobs <1-4>] [--dry-run] [--trust]
hikarisub mux --export-recipe <file.hss|file.ass> [-o <name>]
hikarisub mux --import-mtxcfg <file.mtxcfg> -o <recipe.mux.hss>
```

- **Edit in place (`mkvpropedit`):** Header-only changes (title, track names/languages/flags, chapters, attachments) applied to a verified sibling copy before replacing the target MKV.

## Cut-and-Mux: Lossless vs Frame-Exact

| Mode | Engine | Cut Precision | Speed | Hardsub? | Notes |
|---|---|---|---|---|---|
| Lossless softsub cut | `mkvmerge --split parts:<start>-<end>` (`split:` in `[mux]`), or `ffmpeg -copyts -c copy` + `mkvmerge --sync` for FLAC BD MKVs | Keyframe-bounded (snaps to preceding IDR; up to 5–9 s early on long-GOP BDs unless exact IDR) | < 1 s | No | Preserves original video/audio bitstreams, fonts, and chapters; FLAC tracks trigger automatic `ffmpeg` cut fallback in `mux.cut` because `mkvmerge --split` rejects FLAC; lines crossing a cut appear only in the part where they start |
| Frame-exact re-encode | FFmpeg / piped renderer | Frame-exact | Seconds (clip) / minutes (episode) | Yes | Required for non-keyframe trims or burned-in subtitles |

## Hardsub Burn-in: `libass` vs `VSFilterMod`

HikariSub supports two subtitle renderers (`hikari://media/active` reports `video.renderer`):

- **`libass` (HikariSub pinned `altqx/libass`):** Default portable ASS renderer. Fast FFmpeg burn-in stages the compiled `.ass` and collected fonts into a clean ASCII working directory (`sub.ass` + `fonts/`) and invokes `ffmpeg` with `ass=filename=sub.ass:fontsdir=fonts` (no shell, eliminating filtergraph escaping bugs on `:`, `\`, `'`, `[`, `]`, or Windows drive letters).
- **`VSFilterMod` (`hikari-vsfiltermod` CSRI):** Required for scripts using VSFilterMod-exclusive tags (`\1img`–`\4img`, `\fsvp`, `\frs`, `\jitter`, `\mover`, `\moves3`, `\distort`, `\z`). FFmpeg's built-in `ass` filter **cannot** render these tags; exact-parity burn-in composites frames through HikariSub's `media-helper` (FFMS2) + `VsFilterModRenderer` (or `LibassRenderer`) with exact memory fonts and pipes raw BGRA + trimmed audio into FFmpeg.

Check `hikari://media/active` for active paths, resolution, FPS, duration, streams, and active renderer, and `hikari://fonts/active` before muxing or burning.
