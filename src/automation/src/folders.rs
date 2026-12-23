/// A path with its drive replaced by what the drive stands for, if one of the folders can be there.
pub type BehindDrive = fn(path: &str, folders: &[String]) -> Option<String>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationFolders {
    pub autoload: Vec<String>,
    pub include: Vec<String>,
    pub made: Vec<String>,
}

pub(crate) fn fold_path(text: &str, windows: bool) -> String {
    if windows {
        text.bytes()
            .map(|b| match b {
                b'/' => '\\',
                b => b.to_ascii_lowercase() as char,
            })
            .collect()
    } else {
        text.to_owned()
    }
}

pub(crate) fn join_all(dir: &str, names: &[&str], windows: bool) -> String {
    let sep = if windows { '\\' } else { '/' };
    let mut out = dir.to_owned();
    for name in names {
        if !out.is_empty() && !out.ends_with(sep) {
            out.push(sep);
        }
        out.push_str(name);
    }
    out
}

fn add_unique(folders: &mut Vec<String>, folder: String, windows: bool) {
    let target = fold_path(&folder, windows);
    if folders
        .iter()
        .any(|have| fold_path(have, windows) == target)
    {
        return;
    }
    folders.push(folder);
}

pub fn script_in_folder(script: &str, folder: &str, windows: bool) -> bool {
    let is_sep = |c: char| c == '/' || (windows && c == '\\');
    let mut dir = fold_path(folder, windows);
    while dir.chars().last().is_some_and(is_sep) {
        dir.pop();
    }
    let path = fold_path(script, windows);
    if dir.is_empty() || path.len() <= dir.len() + 1 || !path.starts_with(&dir) {
        return false;
    }
    let Some(next) = path[dir.len()..].chars().next() else {
        return false;
    };
    if !is_sep(next) {
        return false;
    }
    let rest = &path[dir.len() + next.len_utf8()..];
    for part in rest.split(is_sep) {
        if part == "." || part == ".." {
            return false;
        }
    }
    true
}

/// Which of `folders` holds `script`, also when the script is named through a mapped drive.
pub fn folder_holding(
    script: &str,
    folders: &[String],
    windows: bool,
    behind_drive: Option<BehindDrive>,
) -> Option<usize> {
    let holding = |path: &str| {
        folders
            .iter()
            .position(|folder| script_in_folder(path, folder, windows))
    };
    holding(script).or_else(|| {
        let behind_drive = behind_drive.filter(|_| windows)?;
        holding(&behind_drive(script, folders)?)
    })
}

pub fn automation_folders(shipped: &str, user: &str, windows: bool) -> AutomationFolders {
    let mut folders = AutomationFolders::default();
    folders
        .autoload
        .push(join_all(shipped, &["automation", "Autoload"], windows));
    let installed = !user.is_empty() && fold_path(user, windows) != fold_path(shipped, windows);
    if installed {
        add_unique(
            &mut folders.autoload,
            join_all(user, &["automation", "Autoload"], windows),
            windows,
        );
        add_unique(
            &mut folders.autoload,
            join_all(user, &["automation", "autoload"], windows),
            windows,
        );
        add_unique(
            &mut folders.include,
            join_all(user, &["automation", "Include"], windows),
            windows,
        );
        add_unique(
            &mut folders.include,
            join_all(user, &["automation", "include"], windows),
            windows,
        );
        for sub in ["log", "temp", "autosave"] {
            folders.made.push(join_all(user, &[sub], windows));
        }
        folders
            .made
            .push(join_all(user, &["automation", "autoload"], windows));
        folders
            .made
            .push(join_all(user, &["automation", "include"], windows));
    }
    add_unique(
        &mut folders.include,
        join_all(shipped, &["automation", "Include"], windows),
        windows,
    );
    folders
}

pub fn choose_autoload_scripts(folders: &[(String, Vec<String>)], windows: bool) -> Vec<String> {
    let mut chosen: Vec<(String, String)> = Vec::new();
    for (folder, names) in folders {
        for name in names {
            let ext = name
                .rfind('.')
                .map(|dot| fold_path(&name[dot + 1..], true))
                .unwrap_or_default();
            if ext != "lua" && ext != "moon" {
                continue;
            }
            let key = fold_path(name, windows);
            let path = join_all(folder, &[name.as_str()], windows);
            if let Some(existing) = chosen.iter_mut().find(|(k, _)| *k == key) {
                existing.1 = path;
            } else {
                chosen.push((key, path));
            }
        }
    }
    chosen.into_iter().map(|(_, path)| path).collect()
}
