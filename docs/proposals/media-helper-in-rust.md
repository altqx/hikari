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

Logic crates have `#![forbid(unsafe_code)]` and never depend on a bridge. Bridges depend on logic crates, as the framing and keyframes bridges do.

| Crate | Kind | Holds | Depends on |
| --- | --- | --- | --- |
| `hikari-helper-messages` | logic | `Writer`, `Reader`: `u8`, `i32`, `i64`, `f64`, `str` and `bytes`, little-endian, the sticky failure | – |
| `hikari-helper-messages-bridge` (`rust/bridges/helper-messages`) | cxx bridge | the C++ `Writer` and `Reader` delegate to it, as `encode` and `Decoder` delegate to the framing bridge | `hikari-helper-messages` |
| `hikari-helper-endpoint` | logic | the stdin reader thread, the cancel slot, the Responder (`progress`, `reply`, `finish`, `cancelled`), the 64 MiB limit per request, behind a generic `Handler` trait with no media types | `hikari-helper-framing`, `hikari-helper-messages` |
| `hikari-media-protocol` | logic | the commands as typed requests and replies; the literal `"EOF"` and `"not open"` texts the host matches | `hikari-helper-messages` |
| `hikari-media-helper` | logic | the `MediaBackend` trait (the seam), the command handlers, `Source`, `FrameBatch`, `shrink_frame`, the PCM session, the index file rules | the three above |
| `hikari-ffms2-bridge` (`rust/bridges/ffms2`) | C and cxx bridge | the `extern "C"` declarations of the C layer, the owner types, `MediaBackend` for FFMS2, and the helper's entry `media_helper_main` as a cxx `extern "Rust"` fn | `hikari-media-helper` |

`hikari_app_rs` only re-exports `hikari-ffms2-bridge` and `hikari-helper-messages-bridge`. Because cxx generates the exported symbol, no crate needs a hand-written `#[unsafe(no_mangle)]`, and `staticlibs/app` keeps `#![forbid(unsafe_code)]`. C++ gets the declaration through `hikari_rust_headers`.

None of these crates needs a new crates.io crate: the threads, channels and mutexes come from `std`. Each new workspace crate gets the coordinator's sign-off in the step PR that adds it, and `cargo-deny` checks it.

### The seam is a trait

`hikari-media-helper` defines what it needs from a decoder library as a trait, and knows nothing about FFMS2:

- open an indexer, index with progress and cancel, read and write an index file, check it belongs to a source;
- open a video source on an index with a thread count, read its properties, set the output and input formats, get a frame as a borrowed view;
- open an audio source, read its properties, read samples into a caller's buffer, resample;
- read chapters, subtitle tracks, subtitle packets and attachments.

This splits the tests in two:

- **Logic tests run in `cargo nextest`** against a fake backend that serves synthetic frames, samples, packets and failures. They cover the command handlers, `Source`, `FrameBatch` scheduling (segments, read-ahead caps, generations, idle close), the PCM session, the index-file rules and `shrink_frame`. None of them links FFMS2.
- **The real-FFMS2 tests run in CTest.** `hikari-ffms2-bridge` exports a check entry through cxx. A CMake-linked executable, `ffms2_bridge_tests`, links `hikari_app_rs`, the C layer and `Hikari::media_deps`, then runs that entry on the fixtures. This is the same "C++ `main` calls Rust" shape as the helper itself. `rust.nextest` runs with `--exclude hikari-ffms2-bridge`, because cargo can't link that crate's test binary without the vcpkg link line. `rust.clippy` doesn't link anything, so it still covers the crate. The check code sits in `hikari_app_rs` but costs nothing in shipped binaries, because only the test executable pulls it.

## The FFMS2 C seam

The C layer is `rust/bridges/ffms2/media_c.c` and `media_c.h`. They sit next to the Rust declarations, so the declaration and the definition are reviewed in one place. CMake builds them as a small static target, `hikari_media_c`, which the helper and `ffms2_bridge_tests` link. The legacy C++ helper keeps calling FFMS2 directly, as it does today.

Rust never reads an FFMS2 or FFmpeg struct field. Every value crosses as a plain integer, a pointer and length, an opaque handle, or one of our own flat structs.

**What crosses it**

- **Handles:** opaque pointers to `FFMS_Indexer`, `FFMS_Index`, `FFMS_VideoSource`, `FFMS_AudioSource`, the subtitle demuxer and the resampler. Rust holds each in an owner type whose `Drop` frees it.
- **Properties:** the C layer copies what Open, OpenAudio and Probe report into our own flat structs (frame count, rates, time base, size, SAR, colour fields, pixel format flags). The layout is still shared between C and Rust, so it is pinned on both sides:
  - only fixed-width fields (`int32_t`, `int64_t`, `uint8_t`);
  - `#[repr(C)]` on the Rust side;
  - a C `_Static_assert` on each struct's `sizeof` and every field's `offsetof`;
  - a Rust `const` assert on the same numbers.

  A drift then fails the build on both sides.
- **Names:** track names, languages, codec names and the pixel format name are copied into caller-sized byte buffers. They stay bytes, not `String`: today's code passes FFMS2's bytes through without a UTF-8 check, and so will Rust.
- **Errors:** each call takes a caller-owned 1,024-byte buffer, as `FFMS_ErrorInfo` does today. Rust passes a stack array and copies the text out.
- **Callbacks:** indexing progress, and the packet callback for subtitles and chapters. Each is a C function pointer plus a `void *` context.
- **Pixels and samples:** see ownership below.

**Who owns the buffers**

| Buffer | Owner | Rule at the seam |
| --- | --- | --- |
| `FFMS_Frame` | the `VideoSource` | Valid until the next call on that source. `VideoSource::frame(&mut self, n)` returns a view that borrows the source mutably, so Rust can't keep it past the next call. The helper copies rows by `Linesize[0]` straight into the outgoing reply, which keeps #1756's single copy. |
| `FFMS_Index` | Rust, `Arc<Index>` | `FrameBatch`'s decoders share it read-only. `FFMS_CreateVideoSource` keeps running under one process-wide mutex, as `frame_batch.cpp` does now. |
| `FFMS_Indexer` | Rust, until it is spent | `Indexer::index(self)` consumes it; FFMS2 frees it inside `FFMS_DoIndexing2`. `Drop` on an unspent indexer calls `FFMS_CancelIndexing`. |
| Index files | the C layer, for the call | `FFMS_ReadIndex`, `FFMS_IndexBelongsToFile` and `FFMS_WriteIndex` take UTF-8 paths as pointer and length, copied into a NUL-terminated buffer by C. A read returns a new `Index` owner. The age check against the source and the handoff rules are Rust, in `hikari-media-helper`. |
| Audio and display audio samples | Rust | Rust allocates the `Vec`, and FFMS2 fills it through a pointer and a sample count. The display buffer is reused between reads, as today. |
| `FFMS_Attachment` | FFMS2 | The owner type copies the data into the reply, then calls `FFMS_FreeAttachment` in `Drop`. |
| Subtitle and chapter text | the C layer | Packets are handed to the Rust callback as a pointer and length for the duration of the call, then unreffed by C. |
| swresample output | Rust | Rust sizes the output `Vec<f32>`; the C layer converts into it. The resampler handle is an owner type, so `PcmSession` keeps its state across chunks. |

**Threads.** `VideoSource` and `AudioSource` are `Send` but not `Sync`: each decoder thread owns its own source, as each `FrameBatcher` worker does today. `Index` is `Send` and `Sync` once built. Each type's `// SAFETY:` comment cites the FFMS2 rule it relies on.

## Panics

The workspace uses the default `panic = "unwind"`, so `catch_unwind` works.

- **Every Rust callback that C calls** runs its body inside `catch_unwind`. That covers indexing progress and the packet callback, and any callback added later. A panic in a callback stops the C operation: progress returns non-zero, so FFMS2 cancels the indexing, and the packet loop stops. The request then ends `Failed`. Nothing unwinds into FFMS2 or FFmpeg.
- **A panic inside a request** is caught by the endpoint. The request ends with a `Failed` terminal frame, the foundation panic hook reports it, and then the helper aborts. It doesn't take the next request: the panic may have left `Source`, `FrameBatch` or the PCM session half-updated, or poisoned a mutex. Dropping that state and answering "not open" isn't enough, because the host never reopens on "not open": `errorOf` maps it to `SourceError::NotOpen`, and only `FfmsIndexedSource::restart()` after `HelperLost` reopens the last path. Aborting is today's crash behaviour, and the host already handles it: it reports `HelperLost` and restarts the helper.
- **A panic outside a request** (the reader thread, start-up) goes through the foundation hook and aborts. The host sees the helper die, the same as a crash today, and restarts it as it does now.
- `media_helper_main` runs through `hikari_bridge_guard::guard`, as every bridge entry does.

## stdout and stdin

Rust owns the protocol channel alone, but the file-descriptor plumbing stays in C++. Safe Rust has no `dup2`, and this plan adds no libc crate.

- `main.cpp` does what `helper_endpoint.cpp:57-64` does today. It duplicates fd 1 for the protocol and points fd 1 at stderr. On Windows it does the same with `_dup` and `_dup2`, and sets binary mode.
- It then passes the protocol fd (a `HANDLE` on Windows) and stdin to `media_helper_main`.
- The bridge wraps them with `from_raw_fd` or `from_raw_handle`, under a `// SAFETY:` comment.
- `hikari-helper-endpoint` takes a generic `Read` and `Write`. The conformance script and the nextest suite drive it over in-memory pipes.
- Frames go out through that writer with an explicit flush per frame, never through Rust's line-buffered `Stdout`.
- The C layer never writes to stdout: `av_log` stays quiet or goes to stderr, as it does today.

## A Rust binary, or a C++ `main` that calls Rust

**Recommended: a C++ `main` that calls Rust.** `src/helpers/media/main.cpp` keeps `FFMS_Init` and then calls `media_helper_main()` from `hikari_app_rs`. CMake still links the helper, as it does every other binary.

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

1. **Goldens from the C++ first.** Before the Rust helper exists, a recorder drives today's C++ helper through every command on our own fixtures: the 22 generated MKV kinds, the six `mkv-*` files, mp4, mov, ts and the checked-in webm files. It records each Reply, Progress and Terminal frame.
   - Pixel, sample and attachment payloads are stored as their length and a 64-bit FNV-1a digest, so the goldens stay small and hold no media. The digest only has to show that the bytes changed, and nothing chooses the bytes to make a collision, so it needs no crate.
   - The goldens are recorded after #1756 and #1757 merge, because both change the wire: #1756 sends large frames in parts, and #1757 adds the decoder thread counts to Open. The card also orders the copy fix before the Rust trial, so the oracle pins the better behaviour.
2. **Side by side while both exist.** The C++ helper moves unchanged to `tests/support/legacy_media_helper/` and builds as `hikari-media-helper-legacy`, for tests only; it is never packaged. `media_helper_oracle_tests` runs the same request script against both helpers over real pipes and compares their frames byte for byte. Cancel timing isn't deterministic, so cancel cases compare only the outcome.
3. **One endpoint conformance script** covers cancel, the 64 MiB limit, one request at a time and stdin EOF. It runs against the C++ endpoint and the Rust endpoint for as long as both exist.
4. **The existing suites unchanged.** `indexed_source_tests` (57), `matroska_tests` (13), `video_session_tests`, `general_player_tests`, `line_audition_tests`, `transport_tests` and the UI workflows that open video run against the Rust helper with no edits. The literal `"EOF"` and `"not open"` failure texts are part of that contract.
5. **Fuzzing.** Each parser that untrusted or helper-made bytes reach gets a `cargo fuzz` target, with a 60-second run in its merge bar. That means the payload `Reader` (the host reads helper replies through it) and the request decoder in `hikari-media-protocol`. The protocol crate's reply decoder serves only the recorder and the test client, so it gets a target when the host parsers move to it, not before.
6. **Deletion.** The legacy helper is deleted after one beta ships with zero differences. The goldens stay.

The same pattern covers the smaller pieces: `legacy_helper_messages` for `Writer` and `Reader`, and `shrinkFrame`'s C++ kept beside `shrink_frame` with a golden per fixture frame.

## Step plan

Each step is one PR, fail-first where it fixes behaviour, with the three helper sizes and the `--why-extract` rows in its body.

0. **This note.** RF review, coordinator sign-off. The card says implementation waits for the owner's go; this note is the thing that go applies to.
1. **Payload messages.** `hikari-helper-messages` and its bridge; the C++ `Writer` and `Reader` delegate to it.
   - Byte fields cross the bridge as borrowed slices, never as a copied `Vec`, because the host `Reader` is on the frame path.
   - The old C++ is kept as `tests/backends/legacy_helper_messages`, with goldens and seeded random payloads, as framing did.
   - Fuzz target for `Reader`.
   - perf.seek before and after, since this step already sits on the frame path.
   - It touches the plugin and Lua helpers too, so `modules.helper-libraries` runs on all three.
2. **Goldens and the recorder.** Record the C++ helper's goldens on main after #1756 and #1757. No Rust helper code yet. The recorder is a Rust test client on `hikari-media-protocol`, so the protocol crate lands here with its request fuzz target.
3. **The C layer and the FFMS2 bridge.** `media_c.{c,h}` with their layout asserts, `hikari-ffms2-bridge` with its owner types, and `ffms2_bridge_tests` in CTest on the fixtures. The C++ helper doesn't change.
   - Linux only. `hikari_app_rs` gets the bridge through its `ffms2-bridge` cargo feature, which CMake turns on only where it builds `hikari_media_c`. Windows builds don't contain the crate at all (coordinator, 2026-12-08).
4. **The helper in Rust.**
   - `hikari-helper-endpoint`, with the conformance script running against both endpoints.
   - `hikari-media-helper`, with its nextest suite on the fake backend, and `shrink_frame` with its golden.
   - `MediaBackend` for FFMS2 in the bridge.
   - Built and tested against the goldens, not yet shipped.
5. **The switch.** `hikari-media-helper` becomes `main.cpp` plus Rust; the C++ becomes `hikari-media-helper-legacy`; `media_helper_oracle_tests` runs both. The `ffms2-bridge` feature and `hikari_media_c` come on for MSVC. Linux and Windows suites, sizes on both, and perf.seek and perf.video against step 4's numbers. This is the step that needs a VM window.
6. **After one beta with zero differences,** delete the legacy helper and `legacy_helper_messages`. The goldens stay.

#1691 and #1693 (Q1082) were fixed in the Rust framing by #1753, so no step carries them.

## Settled in review

- **The endpoint** moves for the media helper only (RF, 2026-12-08). Porting the plugin helper's sandbox start-up in step 1 would widen the change for no PERF-7 gain. Two conditions: `hikari-helper-endpoint` has no media types, and the conformance script above runs against both endpoints.
- **Where the decisions go.** Two rules here are general, not media-specific:
  - C libraries sit behind a C seam, and Rust never reads a foreign struct field.
  - A Rust program is a C++ `main` plus `hikari_app_rs`, never a cargo-built binary.

  Once this note is accepted, these two rules become an amendment to ADR 0038's Rust rules, beside the one-staticlib rule. The media helper's own decisions become ADR 0039: the crate split, the `MediaBackend` seam, the C layer in the bridge folder, the C++ as oracle and the step plan (coordinator, 2026-12-08).

## Open points

- **Collisions.** #1572 (MKV mux) and #1660 (MKV fonts) are beta.8 cards that may add media helper commands. If either starts before step 5, its commands go into both helpers and both goldens.
