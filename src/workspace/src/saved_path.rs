fn starts_with_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() > 1 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// The spelling a path is saved in: on Windows with `\`, and without the `\\?\` prefix of its long-path form.
pub fn native_path(path: &str, windows: bool) -> String {
    let share = path.starts_with("//") || path.starts_with(r"\\");
    if !windows || !(share || starts_with_drive(path)) {
        return path.to_owned();
    }
    let path = path.replace('/', r"\");
    if let Some(share) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{share}");
    }
    match path.strip_prefix(r"\\?\") {
        Some(rest) if starts_with_drive(rest) => rest.to_owned(),
        _ => path,
    }
}

/// `path` with its drive replaced by what the drive stands for, such as the share of a mapped drive. No link in the
/// path is followed. `None` without a drive letter, or when `drive_target` doesn't know the drive.
pub fn behind_drive(path: &str, drive_target: impl Fn(char) -> Option<String>) -> Option<String> {
    let path = native_path(path, true);
    if !starts_with_drive(&path) || !(path.len() == 2 || path[2..].starts_with('\\')) {
        return None;
    }
    let target = native_path(&drive_target(char::from(path.as_bytes()[0]))?, true);
    Some(format!("{}{}", target.trim_end_matches('\\'), &path[2..]))
}

/// Whether two saved paths are spellings of one path, without a look at the disk.
pub fn same_path(a: &str, b: &str, windows: bool) -> bool {
    if !windows {
        return a == b;
    }
    let folded = |path: &str| -> String {
        let native = native_path(path, true);
        native.chars().flat_map(char::to_lowercase).collect()
    };
    folded(a) == folded(b)
}
