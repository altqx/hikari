fn starts_with_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() > 1 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// The spelling a path is saved in: on Windows with `\`, and without the `\\?\` prefix of its long-path form.
pub(crate) fn native_path(path: &str, windows: bool) -> String {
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

pub(crate) fn same_path(a: &str, b: &str, windows: bool) -> bool {
    if !windows {
        return a == b;
    }
    let folded = |path: &str| -> String {
        let native = native_path(path, true);
        native.chars().flat_map(char::to_lowercase).collect()
    };
    folded(a) == folded(b)
}
