mod formats;
mod srv3_export;
mod srv3_import;

fn fixtures_root() -> std::path::PathBuf {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures").into()
}
