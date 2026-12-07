mod common;

use common::{Golden, dump, inputs, repository_root};

#[test]
fn the_reader_matches_the_cpp_load_goldens() {
    let mut differences = Vec::new();
    for input in inputs() {
        let bytes = std::fs::read(repository_root().join(&input)).expect("the input");
        let golden = Golden::read(&input, &bytes);
        let loaded = hikari_ass::load_ass(&bytes);
        let ours = dump(&loaded.document, &loaded.diagnostics);
        if ours != golden.entry("load") {
            differences.push(input);
        }
    }
    assert!(differences.is_empty(), "the load dump differs for {differences:#?}");
}
