## Agent skills

### Issue tracker

Issues are tracked in GitHub Issues for altqx/hikari (via the `gh` CLI). See `docs/agents/issue-tracker.md`.

### Triage labels

Default vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`, plus `legacy` for issues about HikariSub legacy. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `CONTEXT.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

## Comments

Write as few comments as possible. Make the code say it instead: a better name, a smaller function, a type, a test. Inspired by Comment Sicko ([rubric](https://github.com/cursor/plugins/blob/de2dba6ffa001bc3c97acf1f58bc7ab29d5fdc7a/pstack/agents/comment-sicko.md)); the full audit was CM1 #463.

A comment may stay only if it is one of these:
- a licence header;
- non-obvious behaviour forced by an external dependency, platform, vendor or protocol we can't change;
- a doc comment that defines a public API contract;
- an issue or RFC link for a constraint the code can't express.

Everything else goes: narration, comments that restate the code, section banners, commented-out code, `} // namespace` closers, legacy file:line citations, card or ledger ids, and long justifications. If you aren't sure a comment fits the list, delete it.

- **Our own surprises:** don't explain them. Put one line, `// MUST KILL: <what is surprising>` (`# MUST KILL:` in scripts), on the exact symbol, so a later rename or refactor can make the behaviour obvious.
- **Kept comments are short,** usually one line. Never shorten a justification into a smaller excuse; reshape the code or flag it.
- **Leave these alone:** translator comments that lupdate extracts (`//:`, `//~`, `/*: */`, `//%`), tool directives (`NOLINT`, `clazy`, `clang-format`, `#pragma`, `qmllint`), shebangs and vendored third-party files. A lint suppression that hides a real correctness or safety problem gets a `MUST KILL` flag.
- **Same rules for new code:** a PR doesn't add comments outside the list above.

## Rust

New and reworked code is Rust; C++ stays only where it is necessary ([ADR 0038](docs/adr/0038-new-and-reworked-code-is-rust.md), #1311). The workspace is `rust/`; [build.md › Rust](docs/build.md#rust-1690-2026-12-05) has the layout and commands.

- **Format and lint:** `rustfmt` defaults and `clippy -D warnings`. ctest runs both (`ctest -L rust`).
- **`unsafe` only in bridge crates** (`rust/bridges/`), with a one-line `// SAFETY:` comment on every `unsafe` block. Every other crate root has `#![forbid(unsafe_code)]`. This is the one comment the Comments rules above add for Rust.
- **Panics never reach C++:** every bridge function runs its body through `hikari_bridge_guard::guard` and returns `Result`.
- **No user-facing text in Rust.** Return typed results; the text lives in QML (`qsTr`) or the thin cxx-qt layer (`QCoreApplication::translate` with a translator comment).
- **One Rust static library per final binary, and one in the repo:** `rust/staticlibs/app` (`hikari_app_rs`). A new bridge is re-exported from it, never given a second static library (`ctest -R rust.one-staticlib`). A C++ library whose code calls Rust links `PUBLIC hikari_app_rs` and `PRIVATE hikari_rust_headers`. Executables get it through those libraries. The one exception is the cxx-qt qualification crate (`TEST_ONLY_QML_STATICLIB`), and `rust.test-only-staticlib-stays-in-tests` fails if any binary outside `tests/`, or any binary that links `hikari_app_rs`, links it.
- **New crates:** the coordinator signs off in the PR, and `cargo-deny` must pass (GPL-3.0-compatible licences, one version per crate, crates.io only). Vendor them as build.md says.
- **Ports:** record the goldens from the C++ first, keep a test that runs both versions side by side while both exist, and add a `cargo fuzz` target for every parser. The C++ goes after one beta with zero differences.
- **Stays C++:** the thin C layers (FFMS2, libass, LuaJIT, PCRE2, libsodium, Hunspell, PortAudio), cxx-qt's generated code, scene-graph Qt Quick items, and QML. The AI sidecar stays TypeScript.
