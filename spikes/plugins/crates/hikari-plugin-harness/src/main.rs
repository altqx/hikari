#![forbid(unsafe_code)]

use hikari_plugin_harness::run_jsonl_script;
use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut plugin_dir: Option<PathBuf> = None;
    let mut wasm_path: Option<PathBuf> = None;
    let mut document_path: Option<PathBuf> = None;
    let mut script_path: Option<PathBuf> = None;
    let mut settings: HashMap<String, String> = HashMap::new();

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--plugin" if i + 1 < args.len() => {
                plugin_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--wasm" if i + 1 < args.len() => {
                wasm_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--document" if i + 1 < args.len() => {
                document_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--script" if i + 1 < args.len() => {
                script_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--setting" if i + 1 < args.len() => {
                if let Some((k, v)) = args[i + 1].split_once('=') {
                    settings.insert(k.to_owned(), v.to_owned());
                }
                i += 2;
            }
            _ => i += 1,
        }
    }

    let (Some(plugin_dir), Some(wasm_path), Some(script_path)) =
        (plugin_dir, wasm_path, script_path)
    else {
        eprintln!(
            "usage: hikari-plugin-harness --plugin <dir> --wasm <file.wasm> [--document <file.ass>] [--setting k=json] --script <file.jsonl>"
        );
        std::process::exit(2);
    };

    match run_jsonl_script(
        &plugin_dir,
        &wasm_path,
        document_path.as_deref(),
        &script_path,
        settings,
    ) {
        Ok(report) if report.failures.is_empty() => {
            println!("PASS ({} steps)", report.total_steps);
        }
        Ok(report) => {
            eprintln!(
                "FAIL ({} of {} steps failed):",
                report.failures.len(),
                report.total_steps
            );
            for f in &report.failures {
                eprintln!("  {f}");
            }
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("ERROR: {e}");
            std::process::exit(1);
        }
    }
}
