# HikariSub Plugin SDK

Guest SDK (`hikari-plugin-api`) and six official WebAssembly Component Model (`wasm32-wasip2`) plugin ports built against `src/plugin-protocol/wit/hikari-plugin.wit`:

1. `examples/ass-tags` (`hikarisub.ass-tags`) — override tag completion, hover, and `strip-tags`.
2. `examples/glossary` (`hikarisub.glossary`) — glossary term consistency checks via `problems.set`.
3. `examples/ebu-stl` (`hikarisub.ebu-stl`) — EBU-STL (Tech 3264) binary subtitle export and import. Text goes out in the Latin table (ISO 6937); a file with any other letter is written as UTF-8, which the format has no table for, so other readers may not show it.
4. `examples/git-line-marks` (`hikarisub.git-line-marks`) — marks the Lines of an ASS file whose text differs from the last commit, via `vcs.show` and `marks.set`.
5. `examples/keyframe-generator` (`hikarisub.keyframe-generator`) — snaps timing to the open video's keyframes.
6. `examples/macro-chains` (`hikarisub.macro-chains`) — grouped multi-operation macro chain runner.

`examples/first-plugin` is the plugin that [the guide](../docs/plugin-guide.md) builds step by step.

This workspace is intentionally excluded from the root `Cargo.toml` so `wit-bindgen` and its `wasm-tools` crates stay out of the main app's `Cargo.lock`.

## Build and test

```bash
rustup target add wasm32-wasip2
cargo build --manifest-path plugin-sdk/Cargo.toml --workspace --target wasm32-wasip2 --release --locked
```

Run a plugin's tests with `hikarisub --test-plugin <folder> <tests.jsonl>`. In a source tree, `hikari-plugin-host` takes the same arguments, and `--wasm` names a component that isn't in the plugin's folder yet:

```bash
hikari-plugin-host --test-plugin plugin-sdk/examples/ass-tags \
  plugin-sdk/examples/ass-tags/tests/harness.jsonl \
  --document plugin-sdk/examples/ass-tags/tests/sample.ass \
  --wasm plugin-sdk/target/wasm32-wasip2/release/hikari_plugin_ass_tags.wasm
```
