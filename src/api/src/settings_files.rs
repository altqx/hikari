use std::path::{Path, PathBuf};

use crate::folder::weakly_canonical;

const PROJECT_FOLDER: &str = ".hikari";
const PROJECT_SETTINGS_FILES: [&str; 3] =
    ["project.toml", "project.local.toml", "credentials.toml"];

/// The files a Project at `root` keeps settings, trust and keys in.
pub fn project_settings_files(root: &Path) -> impl Iterator<Item = PathBuf> {
    let folder = root.join(PROJECT_FOLDER);
    PROJECT_SETTINGS_FILES
        .map(|name| folder.join(name))
        .into_iter()
}

fn resolved(path: &Path) -> PathBuf {
    weakly_canonical(path).unwrap_or_else(|_| path.to_path_buf())
}

fn without_case(path: &Path) -> String {
    path.to_string_lossy().to_uppercase().to_lowercase()
}

/// The name to show for `target` when writing it changes settings: one of `known`, or a settings
/// file of a Project in any folder above it.
pub(crate) fn settings_file_name(target: &Path, known: &[PathBuf]) -> Option<String> {
    let real = resolved(target);
    let wanted = without_case(&real);
    let is_target = |file: PathBuf| without_case(&resolved(&file)) == wanted;
    let holds_settings = known.iter().cloned().any(is_target)
        || real
            .ancestors()
            .skip(1)
            .flat_map(project_settings_files)
            .any(is_target);
    holds_settings.then(|| {
        let folder = real.parent().and_then(Path::file_name);
        folder
            .into_iter()
            .chain(real.file_name())
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    })
}
