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

## Tests

Write few, high-signal tests. Every test must earn its compile, link, and CI time by catching a real regression that users or downstream code would feel; the #2253 audit cut 61% of the suite for this reason.

A test earns its place if it verifies one of these:
- a data-integrity invariant (parser/encoder roundtrip, encoding/BOM fidelity, undo/redo atomicity, crash recovery, or wire-protocol framing);
- a security, sandbox, confinement, path-traversal, signature, or secret-scrubbing boundary;
- real native FFI or subprocess behavior (FFMS2, libass, fontconfig, Hunspell, MeCab, PCRE2, LuaJIT, plugin host, media helper);
- non-trivial domain math, timing, or layout geometry, or a genuine end-to-end app workflow.

Do not add:
- zero-assertion smoke tests, `is_some()`/`is_ok()`-only checks, or `renders_cleanly`/`screenshots` smokes;
- `#[gpui::test]` functions that never use `cx` (write a plain unit test instead);
- cosmetic UI chrome assertions (labels, tooltips, icon names, hex colors, pixel constants, menu lists, or trivial setter-getter roundtrips);
- mock/fake-world parity tests that only exercise synthetic controllers or stubs, or anything dropped in `docs/rewrite/parity-drops.toml`;
- 1-to-1 micro-variant padding where one table-driven or multi-assertion test covers the contract;
- wall-clock `sleep` / `Instant::now` races or timing-sensitive subprocess cancellation tests (use deterministic channels, barriers, or virtual clocks).

- **Don't fragment binaries:** put new unit tests in `#[cfg(test)]` inside `src/`, and put integration tests into the crate's existing `tests/integration/` module tree (`tests/integration/main.rs`) rather than creating new top-level `tests/*.rs` binaries (especially in GPUI crates, where each binary pays a full link). Only `#[global_allocator]` or `current_exe()` tests get their own binary.
- **Check before opening a PR:** run `python3 -B tools/rewrite/audit_low_value_tests.py --threshold 50` and ensure new tests are not flagged.

## Rust

HikariSub is a Rust workspace at the repository root (`Cargo.toml`, crates under `src/`, GPUI UI per [ADR 0040](docs/adr/0040-the-app-is-rust-on-gpui.md) and [ADR 0038](docs/adr/0038-new-and-reworked-code-is-rust.md)).

- **Format and lint:** `rustfmt` defaults (`cargo fmt --all --check`) and `cargo clippy --workspace --all-targets -- -D warnings`.
- **Tests:** `cargo nextest run --workspace` (or `cargo test --workspace`). Parser crates carry `cargo fuzz` targets under `fuzz/`.
- **`unsafe` only in FFI crates** (`src/ffms2` and `src/*-sys`), with a one-line `// SAFETY:` comment on every `unsafe` block. Every other crate root has `#![forbid(unsafe_code)]`, checked by `python3 tools/rust/check-unsafe.py`. This is the one comment the Comments rules above add for Rust.
- **User-facing text:** Fluent `.ftl` files under `i18n/`; logic crates return typed results rather than English prose.
- **Dependencies:** `cargo-deny` (`deny.toml` and `benches/deny.toml`) must pass (GPL-3.0-compatible licences, crates.io only, no duplicate versions outside the reviewed exception list).
- **Non-Rust code:** thin C shims only where a kept third-party C library needs one (FFMS2, libass, LuaJIT, MeCab, PCRE2, fontconfig). The AI sidecar (`src/ai-sidecar/`) stays TypeScript/Bun.
