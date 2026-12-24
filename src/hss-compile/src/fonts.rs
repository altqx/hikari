use crate::SourceFiles;
use crate::problem::{Problem, ProblemKind, field_line};
use hikari_hss::{HashedFile, IncludeResolver, parse_hss};
use sha2::{Digest, Sha256};
use std::path::Path;

type Named = (String, Vec<u8>);

/// The fonts that the `.hss` in `source` brings, as an open one has them: also when a file isn't the one that it was
/// saved with. The problems say which are missing or changed.
pub fn own_fonts(file: &Path, project: Option<&Path>, source: &[u8]) -> (Vec<Named>, Vec<Problem>) {
    let wanted = parse_hss(source).document.header.font_files;
    let files = SourceFiles::new(file, project, &[]);
    read(file, source, "font-file", &wanted, &files)
}

/// Reads the files that `key` fields name, checking each against its SHA-256.
pub fn load(
    file: &Path,
    source: &[u8],
    key: &str,
    wanted: &[HashedFile],
    files: &dyn IncludeResolver,
) -> Result<Vec<Named>, Vec<Problem>> {
    let (loaded, problems) = read(file, source, key, wanted, files);
    if problems.is_empty() {
        Ok(loaded)
    } else {
        Err(problems)
    }
}

fn read(
    file: &Path,
    source: &[u8],
    key: &str,
    wanted: &[HashedFile],
    files: &dyn IncludeResolver,
) -> (Vec<Named>, Vec<Problem>) {
    let mut problems = Vec::new();
    let mut loaded = Vec::new();
    for entry in wanted {
        let kind = match files.load(&entry.path) {
            Ok(bytes) => {
                let is_same = hex(&Sha256::digest(&bytes)) == entry.sha256.to_ascii_lowercase();
                let name = entry.path.rsplit(['/', '\\']).next().unwrap_or(&entry.path);
                loaded.push((name.to_owned(), bytes));
                if is_same {
                    continue;
                }
                ProblemKind::FileChanged(entry.path.clone())
            }
            Err(error) => ProblemKind::File(error),
        };
        problems.push(Problem {
            file: file.to_path_buf(),
            line: field_line(source, key, &entry.path),
            column: 1,
            kind,
        });
    }
    (loaded, problems)
}

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
