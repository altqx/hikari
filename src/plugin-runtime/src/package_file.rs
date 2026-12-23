use std::fs::File;
use std::io::{ErrorKind, Read as _};
use std::path::Path;

use hikari_minisign::{MAX_SIGNATURE_BYTES, sha256_hex};

use crate::package::{
    MAX_PLATFORM_PACKAGE_BYTES, PackageFile, PackageProblem, PackageProblemKind, unpack_package,
};

/// A `.hikariplugin` file read into memory, not yet reviewed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageOnDisk {
    pub package: Vec<u8>,
    pub files: Vec<PackageFile>,
    /// The `.minisig` file beside the package, when there is one.
    pub signature: Option<String>,
}

impl PackageOnDisk {
    /// The package's SHA-256, hex.
    pub fn digest(&self) -> String {
        sha256_hex(&self.package)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackageReadError {
    Unreadable,
    Package(PackageProblem),
}

fn read_at_most(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)?;
    Ok(data)
}

/// Reads and unpacks a package and its signature; [`Installer::review`](crate::installer::Installer::review) checks them.
pub fn read_package(path: &Path) -> Result<PackageOnDisk, PackageReadError> {
    let package =
        read_at_most(path, MAX_PLATFORM_PACKAGE_BYTES).map_err(|_| PackageReadError::Unreadable)?;
    if package.len() > MAX_PLATFORM_PACKAGE_BYTES {
        return Err(PackageReadError::Package(PackageProblem {
            limit: MAX_PLATFORM_PACKAGE_BYTES,
            ..PackageProblem::new(PackageProblemKind::TooLarge, "", "")
        }));
    }
    let files = unpack_package(&package).map_err(PackageReadError::Package)?;
    let mut beside = path.as_os_str().to_owned();
    beside.push(".minisig");
    let signature = match read_at_most(Path::new(&beside), MAX_SIGNATURE_BYTES) {
        Ok(text) => Some(String::from_utf8_lossy(&text).into_owned()),
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(_) => return Err(PackageReadError::Unreadable),
    };
    Ok(PackageOnDisk {
        package,
        files,
        signature,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip::tests::zip_of;

    #[test]
    fn a_package_is_read_with_the_signature_beside_it() {
        let folder =
            std::env::temp_dir().join(format!("hikari-package-file-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("board.hikariplugin");
        let package = zip_of(&[("hikari-plugin.json", b"{}", 0o100644)]);
        std::fs::write(&path, &package).unwrap();
        let read = read_package(&path).unwrap();
        assert_eq!(read.signature, None);
        assert_eq!(read.digest(), sha256_hex(&package));
        assert_eq!(read.files[0].path, "hikari-plugin.json");
        assert_eq!(read.files[0].data, b"{}");

        let signature = folder.join("board.hikariplugin.minisig");
        std::fs::write(&signature, "signed").unwrap();
        let read = read_package(&path).unwrap();
        assert_eq!(read.signature.as_deref(), Some("signed"));

        std::fs::remove_file(&signature).unwrap();
        std::fs::create_dir(&signature).unwrap();
        let unreadable = Err(PackageReadError::Unreadable);
        assert_eq!(read_package(&path), unreadable);
        assert_eq!(read_package(&folder.join("missing")), unreadable);

        std::fs::write(&path, b"not a package").unwrap();
        let Err(PackageReadError::Package(problem)) = read_package(&path) else {
            panic!("a file that isn't a zip was read");
        };
        assert_eq!(problem.kind, PackageProblemKind::NotAPackage);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
