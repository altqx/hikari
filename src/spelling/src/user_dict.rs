use crate::scan::legacy_is_number;
use hashbrown::HashSet;
use hikari_settings::write_in_project;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

fn is_safe_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r')
}

fn trim_right(s: &str) -> &str {
    s.trim_end_matches(is_safe_space)
}

fn non_empty_lines(content: &str) -> impl Iterator<Item = &str> {
    content.split('\n').filter(|line| !line.is_empty())
}

/// Words parsed from `UserDic.udic` content: empty and numeric lines skipped.
pub fn user_dictionary_words(content: &str) -> Vec<String> {
    non_empty_lines(content)
        .filter_map(|line| {
            let word = trim_right(line);
            if word.is_empty() || legacy_is_number(word) {
                None
            } else {
                Some(word.to_owned())
            }
        })
        .collect()
}

/// Every non-empty line in `UserDic.udic` after right-trimming ASCII whitespace.
pub fn user_dictionary_entries(content: &str) -> Vec<String> {
    non_empty_lines(content)
        .map(|line| trim_right(line).to_owned())
        .collect()
}

/// Appends `word` to existing `UserDic.udic` text (or returns `word` alone when missing/empty).
pub fn append_user_word(content: Option<&str>, word: &str) -> String {
    match content {
        Some(existing) if !existing.is_empty() => {
            let mut out = String::with_capacity(existing.len() + 1 + word.len());
            out.push_str(existing);
            out.push('\n');
            out.push_str(word);
            out
        }
        _ => word.to_owned(),
    }
}

/// Result of removing words from `UserDic.udic` content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedUserWords {
    pub content: String,
    pub removed: Vec<String>,
}

/// Removes any line matching `words`; remaining lines are each followed by CRLF.
pub fn remove_user_words<S: AsRef<str>>(content: &str, words: &[S]) -> RemovedUserWords {
    let lookup: Option<HashSet<&str>> =
        (words.len() > 8).then(|| words.iter().map(AsRef::as_ref).collect());
    let mut remaining = String::new();
    let mut removed = Vec::new();
    for line in non_empty_lines(content) {
        let current = trim_right(line);
        let matched = match &lookup {
            Some(set) => set.contains(current),
            None => words.iter().any(|w| w.as_ref() == current),
        };
        if matched {
            removed.push(current.to_owned());
        } else {
            remaining.push_str(current);
            remaining.push_str("\r\n");
        }
    }
    RemovedUserWords {
        content: remaining,
        removed,
    }
}

/// Reads `UserDic.udic` honoring platform text-mode rules, BOM detection (UTF-16/UTF-8),
/// and ISO-8859-1 fallback. Returns `None` when unreadable or empty.
pub fn read_user_dictionary(file: &Path) -> Option<String> {
    read_dictionary_text(file).ok().flatten()
}

pub(crate) fn read_dictionary_text(file: &Path) -> io::Result<Option<String>> {
    let raw = match fs::read(file) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    #[cfg(windows)]
    let bytes = {
        let mut folded = Vec::with_capacity(raw.len());
        let mut i = 0;
        while i < raw.len() {
            if raw[i] == 0x1A {
                break;
            }
            if raw[i] == b'\r' && i + 1 < raw.len() && raw[i + 1] == b'\n' {
                i += 1;
                continue;
            }
            folded.push(raw[i]);
            i += 1;
        }
        folded
    };
    #[cfg(not(windows))]
    let bytes = raw;

    let text = if bytes.len() >= 2
        && ((bytes[0] == 0xFF && bytes[1] == 0xFE) || (bytes[0] == 0xFE && bytes[1] == 0xFF))
    {
        let little = bytes[0] == 0xFF;
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[a, b]| {
                if little {
                    u16::from_le_bytes([a, b])
                } else {
                    u16::from_be_bytes([a, b])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        let slice = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            &bytes[3..]
        } else {
            &bytes[..]
        };
        match std::str::from_utf8(slice) {
            Ok(s) => s.to_owned(),
            Err(_) => slice.iter().map(|&b| char::from(b)).collect(),
        }
    };

    Ok((!text.is_empty()).then_some(text))
}

/// Writes `text` to `file` with a UTF-8 BOM, creating parent directories if needed.
pub fn write_user_dictionary(file: &Path, text: &str) -> bool {
    replace_file(file, &[b"\xEF\xBB\xBF", text.as_bytes()].concat()).is_ok()
}

pub(crate) fn replace_file(file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = file.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let target = fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let mut part = target.as_os_str().to_owned();
    part.push(format!(".{}.part", std::process::id()));
    let part = PathBuf::from(part);
    let written = File::create(&part)
        .and_then(|mut out| out.write_all(bytes).and_then(|()| out.sync_all()))
        .and_then(|()| fs::rename(&part, &target));
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    written
}

/// Reads a newline-delimited project word list (`.hikari/dictionary.txt`), trimmed and deduplicated.
pub fn read_word_list(file: &Path) -> Vec<String> {
    read_user_dictionary(file)
        .map(|content| listed_words(&content))
        .unwrap_or_default()
}

fn listed_words(content: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for raw in content.split('\n') {
        let line = raw.trim_matches(['\r', ' ', '\t']);
        if !line.is_empty() && seen.insert(line) {
            words.push(line.to_owned());
        }
    }
    words
}

/// Appends `word` to a word list if not already present, creating parent directories.
pub fn append_to_word_list(file: &Path, word: &str) -> bool {
    with_word(file, word)
        .is_ok_and(|text| text.is_none_or(|text| replace_file(file, text.as_bytes()).is_ok()))
}

/// [`append_to_word_list`] for the `.hikari/dictionary.txt` of a project. Refuses a list that a link
/// takes elsewhere, since somebody else may have made the project.
pub fn append_to_project_words(file: &Path, word: &str) -> bool {
    let Some(root) = file.ancestors().nth(2) else {
        return false;
    };
    if fs::symlink_metadata(file).is_ok_and(|meta| !meta.is_file()) {
        return false;
    }
    with_word(file, word).is_ok_and(|text| {
        text.is_none_or(|text| write_in_project(root, file, text.as_bytes()).is_ok())
    })
}

/// The text of the word list with `word` added; `None` when it is there already.
fn with_word(file: &Path, word: &str) -> io::Result<Option<String>> {
    let mut words = read_dictionary_text(file)?
        .map(|content| listed_words(&content))
        .unwrap_or_default();
    if words.iter().any(|w| w == word) {
        return Ok(None);
    }
    words.push(word.to_owned());
    Ok(Some(words.join("\n") + "\n"))
}

#[cfg(windows)]
fn is_hidden_entry(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    fs::metadata(path)
        .map(|m| (m.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0)
        .unwrap_or(false)
}

/// Dictionary symbols (`.dic` stems with a same-named `.aff`) in a single folder.
pub fn available_dictionaries(folder: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut dics = Vec::new();
    let mut affs = HashSet::new();
    for entry in entries.flatten() {
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        #[cfg(not(windows))]
        if file_name.starts_with('.') {
            continue;
        }
        let stem_kind = if let Some(stem) = file_name.strip_suffix(".dic") {
            (!stem.is_empty()).then_some((true, stem))
        } else if let Some(stem) = file_name.strip_suffix(".aff") {
            (!stem.is_empty()).then_some((false, stem))
        } else {
            None
        };
        let Some((is_dic, stem)) = stem_kind else {
            continue;
        };
        #[cfg(windows)]
        if is_hidden_entry(&entry.path()) {
            continue;
        }
        let is_dir = match entry.file_type() {
            Ok(ft) if ft.is_dir() => true,
            Ok(ft) if ft.is_file() => false,
            _ => fs::metadata(entry.path()).is_ok_and(|m| m.is_dir()),
        };
        if is_dir {
            continue;
        }
        if is_dic {
            dics.push(stem.to_owned());
        } else {
            affs.insert(stem.to_owned());
        }
    }
    dics.into_iter()
        .filter(|stem| affs.contains(stem))
        .collect()
}

/// Dictionary symbols across `folders` in search order, listed once per symbol.
pub fn available_dictionaries_in_folders(folders: &[impl AsRef<Path>]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for folder in folders {
        for symbol in available_dictionaries(folder.as_ref()) {
            if seen.insert(symbol.clone()) {
                out.push(symbol);
            }
        }
    }
    out
}

/// Validates a plugin Hunspell `.aff` payload (`ContentFileCheck` compatible).
pub fn dictionary_aff_problem(bytes: &[u8]) -> Option<String> {
    if bytes.contains(&0) {
        Some("isn\u{2019}t text".to_owned())
    } else {
        None
    }
}

/// Validates a plugin Hunspell `.dic` payload (`ContentFileCheck` compatible).
pub fn dictionary_dic_problem(bytes: &[u8]) -> Option<String> {
    let first_line = match bytes.iter().position(|&b| b == b'\n') {
        Some(pos) => &bytes[..pos],
        None => bytes,
    };
    let mut s = first_line
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(first_line);
    while let Some(&b) = s.first() {
        if b == b' ' || b == b'\t' {
            s = &s[1..];
        } else {
            break;
        }
    }
    if let Some(rest) = s.strip_prefix(b"+") {
        s = rest;
    }
    let digits_end = s
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(s.len());
    let words = std::str::from_utf8(&s[..digits_end])
        .ok()
        .and_then(|digits| digits.parse::<i32>().ok())
        .unwrap_or(0);
    if words <= 0 {
        Some("doesn\u{2019}t start with its word count".to_owned())
    } else {
        None
    }
}

#[cfg(test)]
mod plugin_content_tests {
    use super::{dictionary_aff_problem, dictionary_dic_problem};

    #[test]
    fn a_hunspell_pair_reads_as_hunspell_does() {
        assert_eq!(dictionary_aff_problem(b"SET UTF-8\nTRY abc\n"), None);
        assert_eq!(dictionary_aff_problem(b""), None);
        assert_eq!(
            dictionary_aff_problem(b"SET UTF-8\0"),
            Some("isn\u{2019}t text".to_owned())
        );
        assert_eq!(dictionary_dic_problem(b"2\nkot\nma\n"), None);
        assert_eq!(
            dictionary_dic_problem("\u{feff} 120 approximate\r\nkot\n".as_bytes()),
            None
        );
        assert_eq!(
            dictionary_dic_problem(b"kot\nma\n"),
            Some("doesn\u{2019}t start with its word count".to_owned())
        );
        assert_eq!(
            dictionary_dic_problem(b"0\n"),
            Some("doesn\u{2019}t start with its word count".to_owned())
        );
        assert_eq!(
            dictionary_dic_problem(b""),
            Some("doesn\u{2019}t start with its word count".to_owned())
        );
    }
}
