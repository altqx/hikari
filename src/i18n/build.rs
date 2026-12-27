#![forbid(unsafe_code)]

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const LOCALES: &[&str] = &[
    "en", "id", "ja", "ko-KR", "pl", "pt", "ru", "ta", "th-TH", "vi", "zh-Hans", "zh-Hant",
];
const GETTEXT_FILE: &str = "automation-gettext.ftl";

fn list_ftl_names(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|e| panic!("entry in {}: {e}", dir.display()));
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("ftl") {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .expect("UTF-8 .ftl filename")
                .to_string();
            names.push(name);
        }
    }
    names.sort();
    names
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let locales_root = manifest_dir.join("../../i18n/locales");
    println!("cargo:rerun-if-changed=../../i18n/locales");

    let mut out = String::with_capacity(32 * 1024);
    out.push_str("pub(crate) const BUNDLED_UI: &[(&str, &[(&str, &str)])] = &[\n");

    let mut gettext_entries = Vec::new();

    for &locale in LOCALES {
        let locale_dir = locales_root.join(locale);
        println!("cargo:rerun-if-changed=../../i18n/locales/{locale}");
        let files = list_ftl_names(&locale_dir);
        let _ = writeln!(out, "    ({locale:?}, &[");
        for file in files {
            println!("cargo:rerun-if-changed=../../i18n/locales/{locale}/{file}");
            if file == GETTEXT_FILE {
                gettext_entries.push(locale);
                continue;
            }
            let _ = writeln!(
                out,
                "        ({file:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../i18n/locales/{locale}/{file}\"))),"
            );
        }
        out.push_str("    ]),\n");
    }
    out.push_str("];\n\n");

    out.push_str("pub(crate) const BUNDLED_GETTEXT: &[(&str, &str)] = &[\n");
    for locale in gettext_entries {
        let _ = writeln!(
            out,
            "    ({locale:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../i18n/locales/{locale}/{GETTEXT_FILE}\"))),"
        );
    }
    out.push_str("];\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("bundled_locales.rs"), out).expect("write bundled_locales.rs");
}
