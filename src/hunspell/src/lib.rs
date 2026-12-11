mod encoding;
#[cfg(feature = "vcpkg")]
mod ffi;
mod path;

pub use encoding::lookup_encoding;
#[cfg(feature = "vcpkg")]
pub use ffi::{HunspellBackend, hunspell_spelling_loader};
pub use path::{normalize_lexical, windows_long_path};

/// Returns a no-op loader when `hikari-hunspell` is compiled without the `vcpkg` feature.
#[cfg(not(feature = "vcpkg"))]
pub fn hunspell_spelling_loader() -> hikari_spelling::SpellingBackendLoader {
    std::sync::Arc::new(|_, _| None)
}

#[cfg(test)]
mod tests {
    use super::*;

    // parity: HunspellSpelling.WindowsLongPathForm
    #[test]
    fn windows_long_path_form() {
        assert_eq!(
            windows_long_path(r"C:\Users\a\Dictionary\en_US.aff"),
            r"\\?\C:\Users\a\Dictionary\en_US.aff"
        );
        assert_eq!(
            windows_long_path(r"\\server\share\AppData\Dictionary\en_US.dic"),
            r"\\?\UNC\server\share\AppData\Dictionary\en_US.dic"
        );
        assert_eq!(windows_long_path(r"\\?\C:\a.aff"), r"\\?\C:\a.aff");
        assert_eq!(
            windows_long_path(r"\\?\UNC\server\share\a.aff"),
            r"\\?\UNC\server\share\a.aff"
        );
        assert_eq!(windows_long_path(r"\\.\C:\a.aff"), r"\\.\C:\a.aff");
    }

    #[test]
    fn lookup_encoding_handles_hunspell_aliases() {
        assert_eq!(lookup_encoding("UTF-8"), encoding_rs::UTF_8);
        assert_eq!(lookup_encoding("ISO8859-2"), encoding_rs::ISO_8859_2);
        assert_eq!(
            lookup_encoding("microsoft-cp1251"),
            encoding_rs::WINDOWS_1251
        );
        assert_eq!(lookup_encoding("TIS620-2533"), encoding_rs::WINDOWS_874);
    }
}
