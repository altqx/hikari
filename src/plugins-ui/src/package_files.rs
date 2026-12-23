use std::fs::File;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

const IMAGE_TYPES: [&str; 3] = ["png", "svg", "jpg"];

/// The file `relative` names inside a plugin's own folder. A path that leaves the folder, or goes
/// through a link, names nothing.
pub fn package_file(root: &Path, relative: &str) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(part) => path.push(part),
            Component::CurDir => continue,
            _ => return None,
        }
        if path.symlink_metadata().ok()?.is_symlink() {
            return None;
        }
    }
    path.symlink_metadata().ok()?.is_file().then_some(path)
}

/// What a file in a plugin's own folder holds, unless it's larger than `limit` bytes.
pub(crate) fn read_package_file(root: &Path, relative: &str, limit: u64) -> Option<Vec<u8>> {
    let file = File::open(package_file(root, relative)?).ok()?;
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= limit).then_some(data)
}

pub(crate) fn package_image(root: &Path, relative: &str) -> Option<Arc<Path>> {
    let kind = Path::new(relative).extension()?.to_str()?;
    if !IMAGE_TYPES.iter().any(|t| t.eq_ignore_ascii_case(kind)) {
        return None;
    }
    package_file(root, relative).map(Arc::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_path_never_leaves_the_package() {
        let dir = std::env::temp_dir().join(format!("hikari-package-files-{}", std::process::id()));
        let root = dir.join("plugin");
        std::fs::create_dir_all(root.join("img")).unwrap();
        std::fs::write(root.join("img/a.png"), "a").unwrap();
        std::fs::write(dir.join("secret.png"), "s").unwrap();
        assert_eq!(
            package_file(&root, "img/a.png"),
            Some(root.join("img/a.png"))
        );
        assert_eq!(package_file(&root, "../secret.png"), None);
        assert_eq!(
            package_file(&root, dir.join("secret.png").to_str().unwrap()),
            None
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("secret.png"), root.join("file.png")).unwrap();
            std::os::unix::fs::symlink(&dir, root.join("up")).unwrap();
            assert_eq!(package_file(&root, "file.png"), None);
            assert_eq!(package_file(&root, "up/secret.png"), None);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
