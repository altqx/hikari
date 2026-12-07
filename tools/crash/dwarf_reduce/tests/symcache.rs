use std::path::Path;
use std::process::Command;
use symbolic::common::ByteView;
use symbolic::debuginfo::Object;
use symbolic::symcache::SymCacheConverter;

fn run(command: &mut Command) {
    let status = command
        .status()
        .unwrap_or_else(|e| panic!("{command:?}: {e}"));
    assert!(status.success(), "{command:?}: {status}");
}

fn symcache(path: &Path) -> Vec<u8> {
    let view = ByteView::open(path).unwrap();
    let object = Object::parse(&view).unwrap();
    let mut converter = SymCacheConverter::new();
    converter.process_object(&object).unwrap();
    let mut out = Vec::new();
    converter
        .serialize(&mut std::io::Cursor::new(&mut out))
        .unwrap();
    out
}

fn section_size(path: &Path, name: &str) -> u64 {
    let data = std::fs::read(path).unwrap();
    let file = object::File::parse(&*data).unwrap();
    use object::{Object as _, ObjectSection as _};
    file.section_by_name(name).map_or(0, |s| s.size())
}

fn reduced_symcache_matches(dir: &Path, program: &Path, at_most_percent: u64) {
    let full = dir.join("full.debug");
    let reduced = dir.join("reduced.debug");
    let (info, abbrev) = (dir.join("info.bin"), dir.join("abbrev.bin"));
    run(Command::new("objcopy")
        .arg("--only-keep-debug")
        .arg("--decompress-debug-sections")
        .arg(program)
        .arg(&full));
    run(Command::new(env!("CARGO_BIN_EXE_dwarf-reduce"))
        .arg(&full)
        .arg(&info)
        .arg(&abbrev));
    run(Command::new("objcopy")
        .arg(format!("--update-section=.debug_info={}", info.display()))
        .arg(format!(
            "--update-section=.debug_abbrev={}",
            abbrev.display()
        ))
        .args([
            "--remove-section=.debug_aranges",
            "--remove-section=.debug_loclists",
        ])
        .arg(&full)
        .arg(&reduced));

    assert!(
        section_size(&reduced, ".debug_info") * 100
            <= section_size(&full, ".debug_info") * at_most_percent
    );
    let expected = symcache(&full);
    assert!(expected.len() > 1000);
    assert!(
        expected == symcache(&reduced),
        "the reduced file's symcache differs from the full file's"
    );
}

fn fixture_dir(name: &str) -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn reduced_debug_info_gives_the_same_symcache() {
    let dir = fixture_dir("symcache");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixture.cpp");
    let program = dir.join("program");
    run(Command::new("g++")
        .args(["-std=c++17", "-O2", "-g", "-Wl,--build-id", "-o"])
        .arg(&program)
        .arg(&source));
    reduced_symcache_matches(&dir, &program, 50);
}

#[test]
fn reduced_rust_debug_info_gives_the_same_symcache() {
    let dir = fixture_dir("symcache-rust");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixture.rs");
    let program = dir.join("program");
    run(
        Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args([
                "--edition=2024",
                "-Copt-level=2",
                "-Cdebuginfo=2",
                "-Clink-arg=-Wl,--build-id",
                "-o",
            ])
            .arg(&program)
            .arg(&source),
    );
    reduced_symcache_matches(&dir, &program, 90);
}
