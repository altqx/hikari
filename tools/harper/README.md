# Harper (GR1 #364)

`harper-ls` is driven by [`src/grammar/src/harper.rs`](../../src/grammar/src/harper.rs) and its curated rule groups live in [`src/grammar/src/rules_table.rs`](../../src/grammar/src/rules_table.rs). When updating to a new Harper release:

1. Update the pinned release version and rule table in `src/grammar/src/rules.rs` and `src/grammar/src/rules_table.rs` (reference generator: `tools/harper/rule_table.py`).
2. Regenerate the crates' notices from a checkout of the tag with `cargo-about` (built with `--features cli`):
   `cargo about generate -c tools/harper/about.toml -m <harper>/harper-ls/Cargo.toml --locked tools/harper/about.hbs -o packaging/licenses/harper/THIRD-PARTY.txt`
   Put the new version in `tools/harper/about.hbs` first.
3. Update the pinned rule count and version expectations in `src/grammar/tests/integration/` and verify with `cargo nextest run -p hikari-grammar`.
