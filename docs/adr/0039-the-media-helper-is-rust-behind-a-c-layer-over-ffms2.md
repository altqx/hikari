---
status: accepted
---

# The media helper is Rust, behind a C layer over FFMS2

On 2026-12-05 altqx decided that the helper messages and the media helper's own code are Rust, with FFMS2 behind a thin C layer ([#1682](https://github.com/altqx/hikari/issues/1682), Q1080). The design was accepted on 2026-12-08 after RF's review for the Rust foundation ([#1690](https://github.com/altqx/hikari/issues/1690)) and the coordinator's sign-off. The detail is in [the media helper in Rust](../proposals/media-helper-in-rust.md). Where that page and this record differ, the page wins on detail and this record on intent. The general Rust rules this follows are in [ADR 0038](0038-new-and-reworked-code-is-rust.md).

## What stays the same

- The helper is still its own process ([ADR 0016](0016-backend-values-and-isolated-ffms2.md)), and is still called `hikari-media-helper`.
- The media protocol stays version 1. The host can't tell which helper it talks to.
- FFMS2, FFmpeg, dav1d and zlib still come from vcpkg, and the helper still links them through `Hikari::media_deps`.
- The host side stays C++: `helper_host.cpp`, and the reply parsers in `ffms_indexed_source.cpp` and `ffms_matroska.cpp` until that file is reworked.

## The crates

- **The seam is a trait in a logic crate.** `hikari-media-helper` defines `MediaBackend` and holds:
  - the command handlers;
  - the open display audio (`Source`, `FrameBatch` and the PCM session went once the app decoded in its own process, [ADR 0040](0040-the-app-is-rust-on-gpui.md));
  - the index-file rules;
  - `shrink_frame`.

  It doesn't depend on any bridge. Its tests run in `cargo nextest` against a fake backend.
- **`hikari-ffms2-bridge` implements the trait** and holds all the helper's `unsafe`. Its real-FFMS2 tests run in CTest, from a CMake-linked executable. `rust.nextest` excludes the crate, and `rust.clippy` still covers it.
- **The helper's endpoint is Rust for the media helper only.** `hikari-helper-endpoint` has no media types and takes a generic `Read` and `Write`. The plugin and Lua helpers keep the C++ endpoint until they move. One conformance script runs against both endpoints for as long as both exist.
- **`hikari-helper-messages`** replaces the C++ `Writer` and `Reader` for every helper and the host. Byte fields cross the bridge as borrowed slices.
- **`hikari-media-protocol`** types the commands for the helper and its test client.
- Each new crate gets the coordinator's sign-off in the PR that adds it. No new crates.io crate is planned.

## The C layer

- It lives in `rust/bridges/ffms2/` (`media_c.c`, `media_c.h`), beside the Rust declarations. CMake builds it as `hikari_media_c`.
- Only opaque handles, integers, pointer-and-length pairs and our own flat structs cross the layer. Rust never reads an FFMS2 or FFmpeg struct field.
- The flat structs use fixed-width fields. Their sizes and offsets are asserted in C and in Rust.
- FFMS2 frames are borrowed views that can't outlive the next call on their source. Owner types free each handle in `Drop`.

## Panics, stdout and the binary

- Every Rust callback that C calls runs under `catch_unwind` and stops the C operation.
- A panic inside a request ends that request `Failed`, and then the helper aborts. The host already handles that like a crash: it reports `HelperLost` and restarts the helper.
- `main.cpp` keeps the file-descriptor plumbing and `FFMS_Init`, then calls `media_helper_main`, a cxx export from the bridge. Rust owns the protocol channel alone, and the C layer never writes to stdout.

## How the port is checked

This follows ADR 0038's safety net:

- Goldens are recorded from today's C++ helper after #1756 and #1757 merge.
- The C++ helper is built as `hikari-media-helper-legacy`, for tests only, and compared frame for frame with the Rust helper.
- The existing suites run unchanged against the Rust helper.
- The payload `Reader` and the request decoder get fuzz targets.
- The legacy helper is deleted after one beta ships with zero differences.

## What it costs

- **Two helpers and two endpoints** for one beta, and the tests that compare them.
- **A CTest-only path for the bridge's tests**, because cargo can't link FFMS2 without the vcpkg link line.
- **A size budget at every step:** within 1 % of the previous step for the media helper. It was 23,516,400 bytes stripped on Linux before the port. Each step's PR reports the plugin, media and Lua helpers and `hikarisub`.
