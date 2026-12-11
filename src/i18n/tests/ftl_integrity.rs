#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_i18n::verify::verify_all_locales;

fn repo_locales_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("src/i18n sits two levels under repo root")
        .join("i18n")
        .join("locales")
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-i18n-integrity-{}-{}-{n}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, content).expect("write fixture");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// parity: Qm.EveryCatalogLoadsFromTheBuild, CheckedIn.TranslationsKeepTheSourcesPlaceholders
#[test]
fn every_ftl_file_parses_and_evaluates_cleanly() {
    let locales_dir = repo_locales_dir();
    let stats = verify_all_locales(&locales_dir, hikari_i18n::LOCALES).unwrap_or_else(|errs| {
        panic!(
            "Fluent integrity check failed ({} errors):\n{}",
            errs.len(),
            errs.iter().take(25).cloned().collect::<Vec<_>>().join("\n")
        )
    });
    assert_eq!(stats.locale_count, hikari_i18n::LOCALES.len());
    assert!(stats.active_messages > 0);
    assert!(stats.evaluations > 0);
}

#[test]
fn rejects_syntax_error() {
    let dir = TempDir::new("syntax");
    dir.write("en/main.ftl", "broken = { $arg1\n");
    let errs = verify_all_locales(&dir.0, &["en"]).expect_err("must reject syntax error");
    assert!(errs.iter().any(|e| e.contains("syntax error")), "{errs:?}");
}

#[test]
fn rejects_duplicate_id_across_files() {
    let dir = TempDir::new("dup");
    dir.write("en/a.ftl", "shared-id = One\n");
    dir.write("en/b.ftl", "shared-id = Two\n");
    let errs = verify_all_locales(&dir.0, &["en"]).expect_err("must reject duplicate id");
    assert!(
        errs.iter().any(|e| e.contains("duplicate active message")),
        "{errs:?}"
    );
}

// parity: CheckedIn.TranslationsKeepTheSourcesPlaceholders
#[test]
fn rejects_unknown_variable_in_translation() {
    let dir = TempDir::new("var");
    dir.write("en/main.ftl", "hello = Hello { $arg1 }\n");
    dir.write("pl/main.ftl", "hello = Cześć { $arg1 } { $arg2 }\n");
    let errs = verify_all_locales(&dir.0, &["en", "pl"]).expect_err("must reject extra variable");
    assert!(
        errs.iter().any(|e| e.contains("absent from `en`")),
        "{errs:?}"
    );
}

// parity: Qm.HikariSubCatalogsAnswerFinishedEntriesOnly
#[test]
fn rejects_active_and_pending_overlap() {
    let dir = TempDir::new("overlap");
    dir.write("en/main.ftl", "hello = Hello\n");
    dir.write("en/pending/vanished.ftl", "hello = Old Hello\n");
    let errs = verify_all_locales(&dir.0, &["en"]).expect_err("must reject overlap");
    assert!(
        errs.iter().any(|e| e.contains("both active and pending")),
        "{errs:?}"
    );
}
