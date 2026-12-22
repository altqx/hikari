use crate::problem::{Problem, ProblemKind, field_line};
use hikari_hss::{HashedFile, IncludeResolver};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Reads the files that `key` fields name, checking each against its SHA-256.
pub fn load(
    file: &Path,
    source: &[u8],
    key: &str,
    wanted: &[HashedFile],
    files: &dyn IncludeResolver,
) -> Result<Vec<(String, Vec<u8>)>, Vec<Problem>> {
    let mut problems = Vec::new();
    let mut loaded = Vec::new();
    for entry in wanted {
        let kind = match files.load(&entry.path) {
            Ok(bytes) if hex(&Sha256::digest(&bytes)) == entry.sha256.to_ascii_lowercase() => {
                let name = entry.path.rsplit(['/', '\\']).next().unwrap_or(&entry.path);
                loaded.push((name.to_owned(), bytes));
                continue;
            }
            Ok(_) => ProblemKind::FileChanged(entry.path.clone()),
            Err(error) => ProblemKind::File(error),
        };
        problems.push(Problem {
            file: file.to_path_buf(),
            line: field_line(source, key, &entry.path),
            column: 1,
            kind,
        });
    }
    if problems.is_empty() {
        Ok(loaded)
    } else {
        Err(problems)
    }
}

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
