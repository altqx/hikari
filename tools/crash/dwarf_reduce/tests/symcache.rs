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
    let sections = dir.join("sections");
    let _ = std::fs::remove_dir_all(&sections);
    std::fs::create_dir_all(&sections).unwrap();
    run(Command::new("objcopy")
        .arg("--only-keep-debug")
        .arg("--decompress-debug-sections")
        .arg(program)
        .arg(&full));
    run(Command::new(env!("CARGO_BIN_EXE_dwarf-reduce"))
        .arg(&full)
        .arg(&sections));
    run(Command::new("objcopy")
        .args(std::fs::read_dir(&sections).unwrap().map(|section| {
            let path = section.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let change = if section_size(&full, &name) == 0 {
                "add"
            } else {
                "update"
            };
            format!("--{change}-section={name}={}", path.display())
        }))
        .args([
            "--remove-section=.debug_aranges",
            "--remove-section=.debug_loclists",
            "--remove-section=.debug_macro",
            "--remove-section=.debug_ranges",
        ])
        .arg(&full)
        .arg(&reduced));

    for name in [".debug_info", ".debug_str", ".debug_line"] {
        let (before, after) = (section_size(&full, name), section_size(&reduced, name));
        assert!(after <= before, "{name} grew from {before} to {after}");
    }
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
    for dwarf in ["-gdwarf-4", "-gdwarf-5"] {
        run(Command::new("g++")
            .args(["-std=c++17", "-O2", dwarf, "-ffunction-sections"])
            .args(["-Wl,--build-id", "-Wl,--gc-sections", "-o"])
            .arg(&program)
            .arg(&source));
        reduced_symcache_matches(&dir, &program, 50);
        let kept = std::fs::read(dir.join("reduced.debug")).unwrap();
        let is_named = |name: &[u8]| kept.windows(name.len()).any(|part| part == name);
        assert!(is_named(b"afterAFunctionWithParameters"));
        assert!(!is_named(b"droppedByTheLinker"), "{dwarf}");
    }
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
    reduced_symcache_matches(&dir, &program, 50);
}

fn reduced_pdb_matches(pdb: &Path, reduced: &Path) {
    run(Command::new(env!("CARGO_BIN_EXE_dwarf-reduce"))
        .arg(pdb)
        .arg(reduced));
    assert!(
        symcache(pdb) == symcache(reduced),
        "the symcache of the reduced {} differs",
        pdb.display()
    );
}

fn pdb_fixture() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixture.pdb")
}

#[test]
fn a_reduced_pdb_gives_the_same_symcache() {
    let reduced = fixture_dir("pdb").join("reduced.pdb");
    reduced_pdb_matches(&pdb_fixture(), &reduced);
    let cache = symcache(&reduced);
    for name in ["withArguments", "outer::Table::sum", "scaled", "scaled.inc"] {
        assert!(cache
            .windows(name.len())
            .any(|part| part == name.as_bytes()));
    }
    let kept = std::fs::read(&reduced).unwrap();
    assert!(kept.len() < std::fs::read(pdb_fixture()).unwrap().len());
}

#[test]
fn a_damaged_pdb_fails_and_writes_nothing() {
    let dir = fixture_dir("damaged-pdb");
    let (damaged, reduced) = (dir.join("damaged.pdb"), dir.join("reduced.pdb"));
    let whole = std::fs::read(pdb_fixture()).unwrap();
    let is_module = |part: &[u8]| part[..4] == [4, 0, 0, 0] && part[6..] == [0x01, 0x11];
    let mut bad_symbols = whole.clone();
    bad_symbols[whole.windows(8).position(is_module).unwrap()] = 9;
    for data in [&whole[..40], &whole[..whole.len() / 2], &bad_symbols] {
        std::fs::write(&damaged, data).unwrap();
        let _ = std::fs::remove_file(&reduced);
        let run = Command::new(env!("CARGO_BIN_EXE_dwarf-reduce"))
            .args([&damaged, &reduced])
            .output()
            .unwrap();
        assert_eq!(run.status.code(), Some(1), "{run:?}");
        assert!(run.stderr.starts_with(b"Error: "));
        assert!(!reduced.exists());
    }
}

#[test]
#[ignore = "needs HIKARI_PDBS, a list of PDBs"]
fn given_reduced_pdbs_give_the_same_symcache() {
    let reduced = fixture_dir("pdb").join("given.pdb");
    for pdb in std::env::split_paths(&std::env::var_os("HIKARI_PDBS").unwrap()) {
        reduced_pdb_matches(&pdb, &reduced);
    }
}
