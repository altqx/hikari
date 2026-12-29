use crate::user_dict::{read_dictionary_text, replace_file, user_dictionary_entries};
use hashbrown::HashSet;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const USER_WORDS: &str = "UserDic.udic";

/// Brings the words and dictionaries of `old` into `current`, then renames `old` to
/// `<old>-merged`. Nothing is deleted or overwritten: a dictionary that differs from the one in
/// `current` stays in the renamed folder. After an error `old` keeps its name, for another try.
pub fn merge_dictionary_folder(old: &Path, current: &Path) -> io::Result<()> {
    if !old.is_dir() || leads_into(current, old) {
        return Ok(());
    }
    merge_words(&old.join(USER_WORDS), &current.join(USER_WORDS))?;
    for stem in dictionary_stems(old)? {
        copy_dictionary(&stem, old, current)?;
    }
    fs::rename(old, merged_name(old))
}

fn leads_into(folder: &Path, target: &Path) -> bool {
    let Ok(target) = fs::canonicalize(target) else {
        return false;
    };
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    std::iter::once(folder.to_path_buf())
        .chain(entries.map(|entry| entry.path()))
        .filter_map(|path| fs::canonicalize(path).ok())
        .any(|path| path.starts_with(&target))
}

fn read_if_present(file: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(file) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn merge_words(old: &Path, current: &Path) -> io::Result<()> {
    let Some(old_bytes) = read_if_present(old)? else {
        return Ok(());
    };
    if read_if_present(current)?.is_none() {
        return replace_file(current, &old_bytes);
    }
    let mut text = read_dictionary_text(current)?.unwrap_or_default();
    let mut known: HashSet<String> = user_dictionary_entries(&text).into_iter().collect();
    let mut added = false;
    for word in user_dictionary_entries(&read_dictionary_text(old)?.unwrap_or_default()) {
        if word.is_empty() || !known.insert(word.clone()) {
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&word);
        added = true;
    }
    if added {
        replace_file(current, &[b"\xEF\xBB\xBF", text.as_bytes()].concat())?;
    }
    Ok(())
}

fn dictionary_stems(folder: &Path) -> io::Result<BTreeSet<String>> {
    let mut stems = BTreeSet::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if entry.path().is_file()
            && let Some(stem) = name.strip_suffix(".aff").or(name.strip_suffix(".dic"))
        {
            stems.insert(stem.to_owned());
        }
    }
    Ok(stems)
}

fn copy_dictionary(stem: &str, old: &Path, current: &Path) -> io::Result<()> {
    let mut missing = Vec::new();
    for extension in ["aff", "dic"] {
        let name = format!("{stem}.{extension}");
        let ours = read_if_present(&old.join(&name))?;
        let theirs = read_if_present(&current.join(&name))?;
        match (ours, theirs) {
            (Some(bytes), None) => missing.push((current.join(&name), bytes)),
            (ours, Some(theirs)) if ours.as_ref() != Some(&theirs) => return Ok(()),
            _ => {}
        }
    }
    for (file, bytes) in missing {
        replace_file(&file, &bytes)?;
    }
    Ok(())
}

fn merged_name(folder: &Path) -> PathBuf {
    let named = |suffix: String| {
        let mut name = folder.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    std::iter::once(named("-merged".to_owned()))
        .chain((2..).map(|n| named(format!("-merged-{n}"))))
        .find(|path| fs::symlink_metadata(path).is_err())
        .unwrap_or_else(|| named("-merged".to_owned()))
}
