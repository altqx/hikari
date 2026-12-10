# Media helper goldens

What the C++ `hikari-media-helper` answered to every command on the test fixtures, one file per fixture plus `protocol.txt` for requests that need no file. `ctest -R rust.media-goldens` (Linux only) checks the helper against them.

- Pixels, samples, attachments, long arrays and progress runs are kept as their length and a 64-bit FNV-1a digest. The fixtures themselves are generated at build time or live in `tests/fixtures/webm`; no media is stored here.
- Decoded bytes depend on the FFmpeg and FFMS2 in the vcpkg tree. A vcpkg bump that changes either re-records the goldens in its own commit: `HIKARI_RECORD_GOLDENS=1 ctest -R rust.media-goldens`. The header of each file names the tree it was recorded from.
- A failing run writes what the helper answered to `hikari-media-golden-<fixture>.txt` in the temporary folder.
