# Harper (GR1 #364)

`harper-ls` is driven by [`src/grammar/src/harper.rs`](../../src/grammar/src/harper.rs) and its curated rule groups live in [`src/grammar/src/rules_table.rs`](../../src/grammar/src/rules_table.rs). When updating to a new Harper release:

1. Update the pinned release version in `src/grammar/src/rules.rs`, and regenerate the rule table from a checkout of the tag:
   `harper-cli config > config.json`, then
   `python3 tools/harper/rule_table.py <harper>/harper-core/default_config.json config.json > src/grammar/src/rules_table.rs`
2. Regenerate the crates' notices from a checkout of the tag with `cargo-about` (built with `--features cli`):
   `cargo about generate -c tools/harper/about.toml -m <harper>/harper-ls/Cargo.toml --locked tools/harper/about.hbs -o packaging/licenses/harper/THIRD-PARTY.txt`
   Put the new version in `tools/harper/about.hbs` first.
3. Update the pinned rule count and version expectations in `src/grammar/tests/integration/` and verify with `cargo nextest run -p hikari-grammar`.
