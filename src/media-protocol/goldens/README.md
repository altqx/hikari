# Media helper goldens

What `hikari-media-helper` answered to every command on the test fixtures, one file per fixture plus `protocol.txt` for requests that need no file.

- Pixels, samples, attachments, long arrays and progress runs are kept as their length and a 64-bit FNV-1a digest. Committed WebM/audio fixtures live in `tests/fixtures/webm`; all other fixtures are generated bit-exactly by `tests/media_fixtures/` (pure-Rust EBML/MPEG-TS writers plus the system `ffmpeg` CLI with `-fflags +bitexact -flags:v +bitexact -flags:a +bitexact`).
- `cargo nextest run -p hikari-media-protocol --test fixtures` (enforced in Linux CI with `HIKARI_REQUIRE_BITEXACT_FIXTURES=1`) generates every fixture twice and asserts identical byte lengths and FNV-1a hashes.
- Replaying the full helper goldens (`HIKARI_REQUIRE_MEDIA_GOLDENS=1 HIKARI_MEDIA_HELPER=... cargo nextest run -p hikari-media-protocol --test goldens`) runs once vcpkg FFMS2 is wired into Rust CI (#1926).
- `HIKARI_UPDATE_FIXTURE_LINES=1 cargo test -p hikari-media-protocol --test fixtures` updates line 1 (`fixture <name> <len fnv1a:...>`) after a generator or FFmpeg version change; `HIKARI_RECORD_GOLDENS=1` re-records the full helper transcripts.
- A failing golden run writes what the helper answered to `hikari-media-golden-<fixture>.txt` in the temporary folder.
