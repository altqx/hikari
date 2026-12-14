# Media helper goldens

What `hikari-media-helper` answered to every command on the test fixtures, one file per fixture plus `protocol.txt` for requests that need no file.

- Pixels, samples, attachments, long arrays and progress runs are kept as their length and a 64-bit FNV-1a digest. Committed WebM/audio fixtures live in `tests/fixtures/webm`; all other fixtures are generated bit-exactly by `src/media-protocol/tests/media_fixtures/` (pure-Rust EBML/MPEG-TS writers plus the pinned vcpkg `ffmpeg` 7.1.2 CLI with `-fflags +bitexact -flags:v +bitexact -flags:a +bitexact`).
- `ffmpeg` and `ffprobe` are resolved from `HIKARI_FFMPEG` / `HIKARI_FFPROBE`, then `<HIKARI_VCPKG_INSTALLED>/tools/ffmpeg/`, then `PATH`. Setting `HIKARI_REQUIRE_PINNED_FFMPEG=1` or `HIKARI_REQUIRE_MEDIA_GOLDENS=1` fails loudly if the binary is not FFmpeg 7.1.2.
- Linux CI runs both the generate-twice bit-exact check (`--test fixtures`, `HIKARI_REQUIRE_BITEXACT_FIXTURES=1`, `HIKARI_REQUIRE_PINNED_FFMPEG=1`) and full helper replay (`--test conformance` and `--test goldens`, `HIKARI_REQUIRE_MEDIA_GOLDENS=1`) against the vcpkg-linked `hikari-media-helper`.
- Re-recording after a vcpkg FFmpeg/FFMS2 bump runs from the Ubuntu 26.04 CI image (`HIKARI_RECORD_GOLDENS=1 HIKARI_REQUIRE_MEDIA_GOLDENS=1 HIKARI_MEDIA_HELPER=... cargo nextest run -p hikari-media-protocol --test goldens`).
- A failing golden run writes what the helper answered to `hikari-media-golden-<fixture>.txt` in the temporary folder.
