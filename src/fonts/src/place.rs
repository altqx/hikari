use std::path::{Path, PathBuf, is_separator};

/// Where the Font collector is asked to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectorPlace<'a> {
    /// The path typed in "Save to".
    Typed(&'a str),
    /// A folder called `folder_name` beside `file`, which is `None` when it has never been saved.
    Beside {
        file: Option<&'a Path>,
        folder_name: &'a str,
    },
}

/// Why a [`CollectorPlace`] can't be written to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceProblem {
    NoPath,
    NotAbsolute,
    ArchiveIsFolder,
    NoFileToWriteBeside,
}

impl CollectorPlace<'_> {
    /// The folder of a Copy or Link run, or with `zip` the archive file.
    pub fn resolve(self, zip: bool) -> Result<PathBuf, PlaceProblem> {
        let place = match self {
            Self::Beside { file, folder_name } => {
                let file = file.ok_or(PlaceProblem::NoFileToWriteBeside)?;
                let folder = file.with_file_name(folder_name);
                match file.file_stem() {
                    Some(stem) if zip => folder.join(with_zip(PathBuf::from(stem))),
                    _ => folder,
                }
            }
            Self::Typed(text) => {
                let text = text.trim();
                let path = PathBuf::from(text);
                if text.is_empty() {
                    return Err(PlaceProblem::NoPath);
                } else if !path.is_absolute() {
                    return Err(PlaceProblem::NotAbsolute);
                } else if !zip {
                    match path.parent() {
                        Some(parent) if is_zip(&path) => parent.to_path_buf(),
                        _ => path,
                    }
                } else if text.ends_with(is_separator) || path.is_dir() {
                    return Err(PlaceProblem::ArchiveIsFolder);
                } else {
                    archive_path(path)
                }
            }
        };
        if zip && place.is_dir() {
            return Err(PlaceProblem::ArchiveIsFolder);
        }
        Ok(place)
    }
}

/// `path` with ".zip" added when it doesn't end in it.
pub fn archive_path(path: PathBuf) -> PathBuf {
    if is_zip(&path) { path } else { with_zip(path) }
}

fn is_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
}

fn with_zip(path: PathBuf) -> PathBuf {
    let mut name = path.into_os_string();
    name.push(".zip");
    name.into()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_collection_goes_where_the_dialog_says() {
        let folder = std::env::temp_dir();
        let typed = |text: &str, zip| CollectorPlace::Typed(text).resolve(zip);
        assert_eq!(typed(" /a/fonts ", false), Ok("/a/fonts".into()));
        assert_eq!(typed("/a/fonts.zip", false), Ok("/a".into()));
        assert_eq!(typed("/a/fonts", true), Ok("/a/fonts.zip".into()));
        assert_eq!(typed("/a/fonts.ZIP", true), Ok("/a/fonts.ZIP".into()));
        assert_eq!(typed("/a/v1.2", true), Ok("/a/v1.2.zip".into()));
        assert_eq!(typed("  ", false), Err(PlaceProblem::NoPath));
        assert_eq!(typed("fonts", false), Err(PlaceProblem::NotAbsolute));
        assert_eq!(typed("/a/new/", true), Err(PlaceProblem::ArchiveIsFolder));
        assert_eq!(
            typed(&folder.to_string_lossy(), true),
            Err(PlaceProblem::ArchiveIsFolder)
        );

        let beside = |file: Option<&str>, zip| {
            CollectorPlace::Beside {
                file: file.map(Path::new),
                folder_name: "Fonts",
            }
            .resolve(zip)
        };
        assert_eq!(beside(Some("/a/ep 1.v2.ass"), false), Ok("/a/Fonts".into()));
        assert_eq!(
            beside(Some("/a/ep 1.v2.ass"), true),
            Ok("/a/Fonts/ep 1.v2.zip".into())
        );
        assert_eq!(beside(None, true), Err(PlaceProblem::NoFileToWriteBeside));
    }
}
