#![forbid(unsafe_code)]

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

fn list_svg_roles(dir: &Path, prefix: &str) -> Vec<(String, String)> {
    let mut icons = Vec::new();
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|e| panic!("entry in {}: {e}", dir.display()));
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("svg") {
            let file = path
                .file_name()
                .and_then(|n| n.to_str())
                .expect("UTF-8 .svg filename")
                .to_string();
            let role = path
                .file_stem()
                .and_then(|s| s.to_str())
                .expect("UTF-8 .svg stem")
                .to_string();
            icons.push((format!("{prefix}{role}"), format!("{prefix}{file}")));
        }
    }
    icons
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icons_dir = manifest_dir.join("../../assets/icons");
    println!("cargo:rerun-if-changed=../../assets/icons");
    println!("cargo:rerun-if-changed=../../assets/icons/manifest.json");

    let mut icons = list_svg_roles(&icons_dir, "");
    icons.extend(list_svg_roles(&icons_dir.join("32"), "32/"));
    icons.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::with_capacity(icons.len() * 96 + 256);
    out.push_str(
        "pub(crate) const BUNDLED_ICON_MANIFEST: &[u8] = include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../assets/icons/manifest.json\"));\n\n",
    );
    out.push_str("pub(crate) const BUNDLED_ICONS: &[(&str, &[u8])] = &[\n");
    for (role, file) in icons {
        println!("cargo:rerun-if-changed=../../assets/icons/{file}");
        let _ = writeln!(
            out,
            "    ({role:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../assets/icons/{file}\"))),"
        );
    }
    out.push_str("];\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("bundled_icons.rs"), out).expect("write bundled_icons.rs");
}
