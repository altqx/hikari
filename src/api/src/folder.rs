use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const MAX_FOLDER_ENTRIES: usize = 4096;
const MAX_RELATIVE_BYTES: usize = 1024;
const FORBIDDEN_CHARS: &str = "\\:*?\"<>|";

pub const AI_EXCLUDE_DEFAULTS: &[&str] = &[
    ".hikari/credentials.toml",
    ".env*",
    "*.key",
    ".git/",
    ".hikari/project.local.toml",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    pub name: String,
    pub folder: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderEntries {
    pub entries: Vec<FolderEntry>,
    pub truncated: bool,
}

pub fn reserved_on_windows(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part);
    let lower = stem.to_ascii_lowercase();
    if matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") {
        return true;
    }
    let bytes = lower.as_bytes();
    bytes.len() == 4
        && (bytes.starts_with(b"com") || bytes.starts_with(b"lpt"))
        && (b'1'..=b'9').contains(&bytes[3])
}

fn good_name(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part.len() <= 255
        && !part
            .bytes()
            .any(|b| b < 0x20 || b == 0x7F || FORBIDDEN_CHARS.as_bytes().contains(&b))
        && !part.ends_with('.')
        && !part.ends_with(' ')
        && !reserved_on_windows(part)
}

fn in_quotes(s: &str) -> String {
    format!("\u{201C}{s}\u{201D}")
}

fn within(root: &Path, real: &Path) -> bool {
    real.starts_with(root)
}

pub fn weakly_canonical(path: &Path) -> io::Result<PathBuf> {
    if let Ok(canon) = fs::canonicalize(path) {
        return Ok(canon);
    }
    let mut existing = path.to_path_buf();
    let mut missing = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        missing.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }
    let mut resolved = fs::canonicalize(&existing)?;
    for part in missing.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

/// Resolves `relative` inside `folder`, refusing traversal, Windows-reserved names, and escaping symlinks.
pub fn path_inside(folder: &Path, relative: &str) -> Result<PathBuf, String> {
    if relative.len() > MAX_RELATIVE_BYTES {
        return Err(format!(
            "the path is longer than {MAX_RELATIVE_BYTES} bytes"
        ));
    }
    let root = fs::canonicalize(folder).map_err(|_| "the folder isn't there".to_owned())?;
    let mut target = root.clone();
    let mut rest = relative;
    while !rest.is_empty() {
        let (part, next) = match rest.find('/') {
            Some(slash) => {
                let tail = &rest[slash + 1..];
                if tail.is_empty() {
                    return Err(format!("{} ends with a slash", in_quotes(relative)));
                }
                (&rest[..slash], Some(tail))
            }
            None => (rest, None),
        };
        if !good_name(part) {
            return Err(format!(
                "{} has a part HikariSub refuses: {}",
                in_quotes(relative),
                in_quotes(part)
            ));
        }
        target.push(part);
        match next {
            Some(tail) => rest = tail,
            None => break,
        }
    }
    let real = weakly_canonical(&target)
        .map_err(|_| format!("{} can't be followed", in_quotes(relative)))?;
    if !within(&root, &real) {
        return Err(format!("{} leads outside the folder", in_quotes(relative)));
    }
    Ok(real)
}

/// `*` and `?` stay inside one `/`-separated segment; `**` crosses segments, and `**/` also matches
/// no folder at all; ASCII case-insensitive.
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    match_glob(pattern.as_bytes(), text)
}

fn match_glob(pattern: &[u8], text: &str) -> bool {
    let chars = text.char_indices();
    let text = text.as_bytes();
    let tlen = text.len();
    let mut dp = vec![false; tlen + 1];
    let mut next = vec![false; tlen + 1];
    dp[0] = true;

    let mut pi = 0usize;
    while pi < pattern.len() {
        let starts_segment = pi == 0 || pattern[pi - 1] == b'/';
        if starts_segment && pattern[pi..].starts_with(b"**/") {
            pi += 3;
            let mut seen = dp[0];
            next[0] = dp[0];
            for j in 1..=tlen {
                next[j] = dp[j] || (seen && text[j - 1] == b'/');
                seen |= dp[j];
            }
        } else if pattern[pi..].starts_with(b"**") {
            pi += 2;
            let mut seen = false;
            for j in 0..=tlen {
                if dp[j] {
                    seen = true;
                }
                next[j] = seen;
            }
        } else if pattern[pi] == b'*' {
            pi += 1;
            next[0] = dp[0];
            for j in 1..=tlen {
                next[j] = dp[j] || (text[j - 1] != b'/' && next[j - 1]);
            }
        } else if pattern[pi] == b'?' {
            pi += 1;
            next.fill(false);
            for (at, c) in chars.clone() {
                next[at + c.len_utf8()] = dp[at] && c != '/';
            }
        } else {
            let b = pattern[pi];
            pi += 1;
            next[0] = false;
            for j in 1..=tlen {
                next[j] = dp[j - 1] && b.eq_ignore_ascii_case(&text[j - 1]);
            }
        }
        std::mem::swap(&mut dp, &mut next);
        if !dp.iter().any(|&matched| matched) {
            return false;
        }
    }
    dp[tlen]
}

/// Gitignore-style exclusion matching for a `/`-separated path inside a folder.
pub fn excluded_path(relative: &str, folder: bool, globs: &[String]) -> bool {
    for glob in globs {
        let folders_only = glob.ends_with('/');
        let core = if folders_only {
            &glob[..glob.len() - 1]
        } else {
            glob.as_str()
        };
        if core.is_empty() {
            continue;
        }
        let anchored = core.contains('/');
        let core = core.strip_prefix('/').unwrap_or(core);
        let bytes = relative.as_bytes();
        let mut start = 0;
        loop {
            let end = relative[start..]
                .find('/')
                .map(|off| start + off)
                .unwrap_or(bytes.len());
            let is_folder = end < bytes.len() || folder;
            if !folders_only || is_folder {
                let candidate = if anchored {
                    &relative[..end]
                } else {
                    &relative[start..end]
                };
                if glob_matches(core, candidate) {
                    return true;
                }
            }
            if end == bytes.len() {
                break;
            }
            start = end + 1;
        }
    }
    false
}

/// Lists up to `MAX_FOLDER_ENTRIES` UTF-8 entries inside `real`, omitting escaping symlinks.
pub fn folder_entries(root: &Path, real: &Path) -> Option<FolderEntries> {
    let canonical_root = fs::canonicalize(root).ok()?;
    let read_dir = fs::read_dir(real).ok()?;
    let mut out = FolderEntries::default();
    for entry_res in read_dir {
        let Ok(entry) = entry_res else {
            break;
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let is_dir = if ft.is_symlink() {
            let Ok(target) = weakly_canonical(&entry.path()) else {
                continue;
            };
            if !within(&canonical_root, &target) {
                continue;
            }
            target.is_dir()
        } else {
            ft.is_dir()
        };
        if out.entries.len() == MAX_FOLDER_ENTRIES {
            out.truncated = true;
            break;
        }
        out.entries.push(FolderEntry {
            name,
            folder: is_dir,
        });
    }
    out.entries.sort_by(|a, b| a.name.cmp(&b.name));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct Fixture {
        root: PathBuf,
        data: PathBuf,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "hikari-api-folder-{tag}-{}-{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("data/notes")).unwrap();
            fs::create_dir_all(root.join("outside")).unwrap();
            fs::write(root.join("outside/secret.txt"), "secret").unwrap();
            fs::write(root.join("data/notes/today.txt"), "today").unwrap();
            let data = fs::canonicalize(root.join("data")).unwrap();
            Self { root, data }
        }

        #[cfg(unix)]
        fn symlink(&self, target: &Path, at: &Path) -> bool {
            std::os::unix::fs::symlink(target, at).is_ok()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn named_paths_stay_inside_the_folder() {
        let f = Fixture::new("inside");
        assert_eq!(path_inside(&f.data, "").unwrap(), f.data);
        assert_eq!(
            path_inside(&f.data, "notes/today.txt").unwrap(),
            f.data.join("notes/today.txt")
        );
        assert_eq!(
            path_inside(&f.data, "notes/new/later.txt").unwrap(),
            f.data.join("notes/new/later.txt")
        );
        assert_eq!(
            path_inside(&f.data, "\u{30CE}\u{30FC}\u{30C8}.txt").unwrap(),
            f.data.join("\u{30CE}\u{30FC}\u{30C8}.txt")
        );
    }

    #[test]
    fn paths_that_climb_out_or_are_absolute_are_refused() {
        let f = Fixture::new("bad");
        for bad in [
            "..",
            "../outside/secret.txt",
            "notes/../../outside/secret.txt",
            "./notes",
            "notes/./today.txt",
            "/etc/passwd",
            "notes//today.txt",
            "notes/",
            "C:/Windows",
            "C:",
            "notes\\..\\..\\outside",
            "NUL",
            "con.txt",
            "notes/trailing.",
            "notes/trailing ",
            "a\nb",
            "what?",
        ] {
            assert!(path_inside(&f.data, bad).is_err(), "expected err for {bad}");
        }
        assert!(path_inside(&f.data, &"a".repeat(1025)).is_err());
        assert_eq!(
            path_inside(&f.data, "../outside/secret.txt").unwrap_err(),
            "\u{201C}../outside/secret.txt\u{201D} has a part HikariSub refuses: \u{201C}..\u{201D}"
        );
    }

    #[test]
    fn links_that_lead_outside_are_refused() {
        #[cfg(unix)]
        {
            let f = Fixture::new("links");
            assert!(f.symlink(&f.root.join("outside"), &f.data.join("door")));
            assert!(f.symlink(&f.root.join("outside/secret.txt"), &f.data.join("key.txt")));
            assert_eq!(
                path_inside(&f.data, "door/secret.txt").unwrap_err(),
                "\u{201C}door/secret.txt\u{201D} leads outside the folder"
            );
            assert!(path_inside(&f.data, "door").is_err());
            assert!(path_inside(&f.data, "door/new.txt").is_err());
            assert!(path_inside(&f.data, "key.txt").is_err());
            assert!(f.symlink(&f.data.join("notes"), &f.data.join("shortcut")));
            assert_eq!(
                path_inside(&f.data, "shortcut/today.txt").unwrap(),
                f.data.join("notes/today.txt")
            );
        }
    }

    #[test]
    fn a_missing_folder_is_refused() {
        let f = Fixture::new("missing");
        assert!(path_inside(&f.root.join("nowhere"), "a.txt").is_err());
    }

    #[test]
    fn entries_come_in_name_order_without_escaping_links() {
        let f = Fixture::new("entries");
        fs::write(f.data.join("b.txt"), "b").unwrap();
        fs::write(f.data.join("a.txt"), "a").unwrap();
        #[cfg(unix)]
        let linked = f.symlink(&f.root.join("outside"), &f.data.join("door"))
            && f.symlink(&f.root.join("outside/secret.txt"), &f.data.join("key.txt"))
            && f.symlink(&f.data.join("notes"), &f.data.join("shortcut"));
        #[cfg(not(unix))]
        let linked = false;

        let listed = folder_entries(&f.data, &f.data).unwrap();
        let mut expected = vec![
            FolderEntry {
                name: "a.txt".to_owned(),
                folder: false,
            },
            FolderEntry {
                name: "b.txt".to_owned(),
                folder: false,
            },
            FolderEntry {
                name: "notes".to_owned(),
                folder: true,
            },
        ];
        if linked {
            expected.push(FolderEntry {
                name: "shortcut".to_owned(),
                folder: true,
            });
        }
        assert_eq!(listed.entries, expected);
        assert!(!listed.truncated);
        assert!(folder_entries(&f.data, &f.data.join("a.txt")).is_none());
    }

    #[test]
    fn ai_exclude_globs_match_like_gitignore() {
        let globs: Vec<String> = vec![
            ".env*".to_owned(),
            "*.key".to_owned(),
            ".git/".to_owned(),
            "secrets/local.toml".to_owned(),
            "drafts/**/*.tmp".to_owned(),
            "/raws/".to_owned(),
            "/top.txt".to_owned(),
            "**/notes.txt".to_owned(),
            "kl?cz.txt".to_owned(),
        ];
        assert!(excluded_path(".env", false, &globs));
        assert!(excluded_path("sub/.ENV.local", false, &globs));
        assert!(excluded_path("certs/prod.KEY", false, &globs));
        assert!(excluded_path(".git", true, &globs));
        assert!(excluded_path(".git/config", false, &globs));
        assert!(!excluded_path(".git", false, &globs));
        assert!(excluded_path("secrets/local.toml", false, &globs));
        assert!(!excluded_path("nested/secrets/local.toml", false, &globs));
        assert!(excluded_path("drafts/a/b/c.tmp", false, &globs));
        assert!(excluded_path("drafts/c.tmp", false, &globs));
        assert!(excluded_path("raws/a.mkv", false, &globs));
        assert!(!excluded_path("raws", false, &globs));
        assert!(!excluded_path("sub/raws/a.mkv", false, &globs));
        assert!(excluded_path("top.txt", false, &globs));
        assert!(!excluded_path("sub/top.txt", false, &globs));
        assert!(excluded_path("notes.txt", false, &globs));
        assert!(excluded_path("a/b/notes.txt", false, &globs));
        assert!(!excluded_path("my-notes.txt", false, &globs));
        assert!(excluded_path("klúcz.txt", false, &globs));
        assert!(!excluded_path("klúucz.txt", false, &globs));
        assert!(!excluded_path("notes/readme.md", false, &globs));
    }

    #[test]
    fn adversarial_wildcard_globs_finish_in_polynomial_time() {
        let repeated = "a".repeat(64);
        assert!(!glob_matches(
            "a*a*a*a*a*a*a*a*a*a*a*a*a*a*a*a*b",
            &repeated
        ));
        let deep = "a/".repeat(48);
        assert!(!glob_matches("**/**/**/**/**/**/**/**/**/**b", &deep));
        assert!(glob_matches("**/**/**/**/**/**/**/**/**/**", &deep));
    }
}
