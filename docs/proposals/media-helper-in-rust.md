# Proposed media helper in Rust

**Draft for review, not a decision.** RF reviews it for the Rust foundation ([#1690](https://github.com/altqx/hikari/issues/1690)), and the coordinator signs it off. It plans the Rust part of PERF-7 ([#1682](https://github.com/altqx/hikari/issues/1682)): on 2026-12-05 altqx decided that the helper messages and the media helper's own code are Rust, with FFMS2 behind a thin C layer (Q1080). [ADR 0038](../adr/0038-new-and-reworked-code-is-rust.md) gives the rules this note follows, and [ADR 0016](../adr/0016-backend-values-and-isolated-ffms2.md) keeps decoding in its own process. Nothing in this note changes the media protocol: it stays version 1, and the host can't tell which helper it talks to.

## What moves, and what doesn't

Today the helper is 1,115 lines of C++ (`src/helpers/media/media_helper.cpp` 888, `frame_batch.cpp` 227) on top of the shared C++ endpoint (`src/backends/helper_endpoint.cpp`, 248 lines). The frame header codec is already Rust (`hikari-helper-framing`, #1753). The payload fields (`Writer`, `Reader` in `helper_protocol.cpp`) are still C++, and so is every host-side parser of media replies (`ffms_indexed_source.cpp`, `ffms_matroska.cpp`).

| Moves to Rust | Stays |
| --- | --- |
| The payload `Writer` and `Reader`, for every helper and the host | `helper_host.cpp` (QProcess, Qt) |
| The 18 media commands, the `Source` state, index files and the handoff file, the PCM session, display audio, chapters, subtitles, attachments | FFMS2, FFmpeg, dav1d and zlib, built by vcpkg as today |
| `FrameBatch` and its decoder threads | A thin C layer over FFMS2 and the few libavformat and libswresample calls |
| `core::shrinkFrame` (39 lines), so the helper stops linking `hikari_core` | The host's parsers in `ffms_indexed_source.cpp` and `ffms_matroska.cpp`; they move when that file is reworked |
| The endpoint loop (reader thread, cancel slot, one request at a time), for the media helper | The C++ endpoint, for the plugin and Lua helpers, until they move |

## The crates

All logic crates have `#![forbid(unsafe_code)]`. The only `unsafe` is in the FFMS2 bridge.

| Crate | Kind | Holds | Used by |
| --- | --- | --- | --- |
| `hikari-helper-messages` | logic | `Writer`, `Reader`: `u8`, `i32`, `i64`, `f64`, `str` and `bytes`, little-endian, the sticky failure | the media helper; the C++ `Writer` and `Reader` through the bridge below |
| `rust/bridges/helper-messages` | cxx bridge | the C++ `Writer` and `Reader` delegate to it, as `encode` and `Decoder` delegate to the framing bridge | `hikari_backends` |
| `hikari-helper-endpoint` | logic | the stdin reader thread, the cancel slot, the Responder (`progress`, `reply`, `finish`, `cancelled`), the 64 MiB limit per request | the media helper |
| `hikari-media-protocol` | logic | the commands as typed requests and replies, encoded and decoded with `hikari-helper-messages`; the literal `"EOF"` and `"not open"` texts the host matches | the media helper, and a Rust test client |
| `rust/bridges/ffms2` | C bridge | `extern "C"` declarations of the C layer, and safe owners: `Index`, `Indexer`, `VideoSource`, `AudioSource`, `Attachment` | `hikari-media-helper` |
| `hikari-media-helper` | logic | the command handlers, `Source`, `FrameBatch`, `shrink_frame`, the PCM session, the index file rules | `hikari_app_rs`, which exports one entry: `hikari_media_helper_main` |

None of them needs a new crates.io crate: the threads, channels and mutexes come from `std`. If a step finds it needs one, the coordinator signs it off in that PR and `cargo-deny` checks it.

## The FFMS2 C seam

The C layer is one C file, `src/helpers/media/media_c.c`, built into the helper by CMake. Rust never reads an FFMS2 or FFmpeg struct field. Every value crosses as a plain integer, a pointer and length, or an opaque handle, so a vcpkg bump that moves a field can't break the Rust side silently.

**What crosses it**

- **Handles:** opaque pointers to `FFMS_Indexer`, `FFMS_Index`, `FFMS_VideoSource`, `FFMS_AudioSource` and the subtitle demuxer. Rust holds each in an owner type whose `Drop` frees it.
- **Properties:** the C layer copies what Open, OpenAudio and Probe report into flat C structs of integers (frame count, rates, time base, size, SAR, colour fields, pixel format flags). Track names, languages, codec names and the pixel format name are copied into caller-sized byte buffers. They stay bytes, not `String`: today's code passes FFMS2's bytes through without a UTF-8 check, and so will Rust.
- **Errors:** each call takes a caller-owned 1,024-byte buffer, as `FFMS_ErrorInfo` does today. Rust passes a stack array and copies the text out.
- **Progress:** a C function pointer and a `void *` context. The bridge's trampoline runs the Rust closure inside `catch_unwind` and returns non-zero to cancel indexing. A panic in it cancels the indexing and ends the request `Failed`; it never unwinds into FFMS2.
- **Pixels and samples:** see ownership below.

**Who owns the buffers**

| Buffer | Owner | Rule at the seam |
| --- | --- | --- |
| `FFMS_Frame` | the `VideoSource` | Valid until the next call on that source. `VideoSource::frame(&mut self, n)` returns a view that borrows the source mutably, so Rust can't keep it past the next call. The helper copies rows by `Linesize[0]` straight into the outgoing reply, which keeps #1756's single copy. |
| `FFMS_Index` | Rust, `Arc<Index>` | `FrameBatch`'s decoders share it read-only. `FFMS_CreateVideoSource` keeps running under one process-wide mutex, as `frame_batch.cpp` does now. |
| `FFMS_Indexer` | Rust, until it is spent | `Indexer::index(self)` consumes it; FFMS2 frees it inside `FFMS_DoIndexing2`. `Drop` on an unspent indexer calls `FFMS_CancelIndexing`. |
| Audio and display audio samples | Rust | Rust allocates the `Vec`, and FFMS2 fills it through a pointer and a sample count. The display buffer is reused between reads, as today. |
| `FFMS_Attachment` | FFMS2 | The owner type copies the data into the reply, then calls `FFMS_FreeAttachment` in `Drop`. |
| Subtitle and chapter text | the C layer | Packets are handed to a Rust callback as a pointer and length for the duration of the call, then unreffed by C. |
| swresample output | Rust | Rust sizes the output `Vec<f32>`; the C layer converts into it. The resampler handle is an owner type, so `PcmSession` keeps its state across chunks. |

**Threads.** `VideoSource` and `AudioSource` are `Send` but not `Sync`: each decoder thread owns its own source, as each `FrameBatcher` worker does today. `Index` is `Send` and `Sync` once built. Each type's `// SAFETY:` comment cites the FFMS2 rule it relies on.

## A Rust binary, or a C++ `main` that calls Rust

**Recommended: a C++ `main` that calls Rust.** `src/helpers/media/main.cpp` keeps `FFMS_Init` and then calls `hikari_media_helper_main()` from `hikari_app_rs`. CMake still links the helper, as it does every other binary.

| | C++ `main` calling Rust (recommended) | Rust binary built by cargo |
| --- | --- | --- |
| One staticlib (`rust.one-staticlib`) | Holds: the helper links `hikari_app_rs` once, like everything else. | The binary carries its own `std`, so it can't link any C++ library that pulls `hikari_app_rs`: not `hikari_core`, not `hikari_helper_endpoint`. Both must be ported before the switch, and the oracle (below) can't share code with it. |
| `modules.helper-libraries` | Holds unchanged: the helper must carry Rust and no `hikari::api` or `hikari::application` code. | The CMake `nm` check still works, but the binary leaves the CMake link closure it inspects. |
| The static C closure (FFMS2, FFmpeg, dav1d, zlib) and `--exclude-libs,ALL` | Unchanged: `Hikari::media_deps`. | `build.rs` must re-create the vcpkg link line, its order and the Linux and MSVC flags by hand. |
| Licence lock (`media-helper-licences.json`), symbols upload, packaging, the MSVC runtime | Unchanged. | Each needs a new path for a cargo-built binary. |
| Size | The C++ helper code leaves; the same code in Rust arrives. `hikari_app_rs` gains only members the helper pulls (`--why-extract` showed one member pulled for the media helper after #1752). | About the same code, plus a second copy of the endpoint while the plugin and Lua helpers keep theirs. |

The media helper is **23,516,400 bytes** stripped on Linux at #1752's head (main before it: 23,450,232). FFMS2 and FFmpeg are most of it. The budget for each step is "within 1 % of the previous step", measured the way #1752 measured it: `strip` on each binary in one build directory, with `--why-extract` for every Rust member a helper pulls. Each step's PR gives the plugin, media and Lua helpers and `hikarisub` before and after. If a step grows the media helper by more than 1 %, it stops and the PR explains why before it goes READY. Windows sizes are measured in the switch step (step 5), not estimated.

A cargo-built binary would only make sense once the endpoint, `shrinkFrame` and every other C++ piece the helper links are gone. At that point the switch saves nothing measurable, so this note doesn't plan it.

## The C++ stays as the oracle

As with framing (#1753) and keyframes (#1766):

1. **Goldens from the C++ first.** Before the Rust helper exists, a recorder drives today's C++ helper through every command on our own fixtures: the 22 generated MKV kinds, the six `mkv-*` files, mp4, mov, ts and the checked-in webm files. It records each Reply, Progress and Terminal frame. Pixel, sample and attachment payloads are stored as their length and a SHA-256, so the goldens stay small and hold no media. The goldens are recorded after #1756 and #1757 merge, because both change the wire (#1756 sends large frames in parts; #1757 adds the decoder thread counts to Open), and the card orders the copy fix before the Rust trial so the oracle pins the better behaviour.
2. **Side by side while both exist.** The C++ helper moves unchanged to `tests/support/legacy_media_helper/` and builds as `hikari-media-helper-legacy`, for tests only; it is never packaged. `media_helper_oracle_tests` runs the same request script against both helpers over real pipes and compares their frames byte for byte. Cancel timing isn't deterministic, so cancel cases compare only the outcome.
3. **The existing suites unchanged.** `indexed_source_tests` (57), `matroska_tests` (13), `video_session_tests`, `general_player_tests`, `line_audition_tests`, `transport_tests` and the UI workflows that open video run against the Rust helper with no edits. The literal `"EOF"` and `"not open"` failure texts are part of that contract.
4. **Fuzzing.** Each parser gets a `cargo fuzz` target with a 60-second run in its merge bar: the payload `Reader`, the request decoder (`hikari-media-protocol`) and the reply decoder.
5. **Deletion.** The legacy helper is deleted after one beta ships with zero differences. The goldens stay.

The same pattern covers the smaller pieces: `legacy_helper_messages` for `Writer` and `Reader`, and `shrinkFrame`'s C++ kept beside `shrink_frame` with a golden per fixture frame.

## Step plan

Each step is one PR, fail-first where it fixes behaviour, with the three helper sizes and the `--why-extract` rows in its body.

0. **This note.** RF review, coordinator sign-off. The card says implementation waits for the owner's go; this note is the thing that go applies to.
1. **Payload messages.** `hikari-helper-messages` and its bridge; the C++ `Writer` and `Reader` delegate to it. The old C++ is kept as `tests/backends/legacy_helper_messages` with goldens and seeded random payloads, as framing did. Fuzz target for `Reader`. This touches the plugin and Lua helpers too, so `modules.helper-libraries` runs on all three.
2. **Goldens and the recorder.** Record the C++ helper's goldens on main after #1756 and #1757. No Rust helper code yet. The recorder is a Rust test client on `hikari-media-protocol`, so the protocol crate lands here with its request and reply fuzz targets.
3. **The C layer and the FFMS2 bridge.** `media_c.c`, `rust/bridges/ffms2` and its owner types, with Rust tests on the fixtures (paths from CTest, as `indexed_source_tests` gets them). The C++ helper doesn't change.
4. **The helper in Rust.** `hikari-helper-endpoint` and `hikari-media-helper`, with `shrink_frame` and its golden. Built and tested against the goldens, not yet shipped.
5. **The switch.** `hikari-media-helper` becomes `main.cpp` plus Rust; the C++ becomes `hikari-media-helper-legacy`; `media_helper_oracle_tests` runs both. Linux and Windows suites, sizes on both, and perf.seek and perf.video against step 4's numbers. This is the step that needs a VM window.
6. **After one beta with zero differences,** delete the legacy helper and `legacy_helper_messages`. The goldens stay.

#1691 and #1693 (Q1082) were fixed in the Rust framing by #1753, so no step carries them.

## Open points for review

- **The endpoint.** This note ports it for the media helper only, so two endpoints exist until the plugin and Lua helpers move. The other choice is to port it in step 1 for all three helpers behind a bridge; that is bigger, and it touches the plugin helper's sandbox start-up.
- **`docs/proposals/` or an ADR.** ADRs here record the owner's decisions. If the coordinator and RF accept this note, its decisions (crate split, C seam, C++ `main`) can become ADR 0039 with the owner's question numbers.
- **Collisions.** #1572 (MKV mux) and #1660 (MKV fonts) are beta.8 cards that may add media helper commands. If either starts before step 5, its commands go into both helpers and both goldens.
