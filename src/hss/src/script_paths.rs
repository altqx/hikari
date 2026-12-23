//! `automation:` paths as the `Automation Scripts` value of an ASS, where the character before a path says where it starts.

use crate::includes::{is_absolute_path, path_from};

const BESIDE_FILE: char = '~';
const AUTOMATION_FOLDER: char = '$';
const MARKS: [char; 3] = ['|', BESIDE_FILE, AUTOMATION_FOLDER];

/// Whether an `Automation Scripts` value can hold `path`; it has no escape for its marks.
pub fn script_path_fits_ass(path: &str) -> bool {
    !path
        .strip_prefix(AUTOMATION_FOLDER)
        .unwrap_or(path)
        .contains(MARKS)
}

/// The `Automation Scripts` value for the `paths` that fit one, for an ASS whose folder reaches the paths' folder through
/// `source_folder`.
pub fn script_paths_value(paths: &[String], source_folder: &str) -> String {
    let fitting = paths.iter().filter(|path| script_path_fits_ass(path));
    let marked = fitting.map(|path| {
        if path.starts_with(AUTOMATION_FOLDER) {
            return path.clone();
        }
        let path = path_from(source_folder, path);
        if is_absolute_path(&path) {
            path
        } else {
            format!("{BESIDE_FILE}{path}")
        }
    });
    marked.collect::<Vec<_>>().join("|")
}

/// Each path of an `Automation Scripts` value, with the mark before it.
fn marked_paths(value: &str) -> Vec<(char, String)> {
    let mut paths = Vec::new();
    let mut mark = '|';
    for part in value.split_inclusive(MARKS) {
        let path = part.trim_end_matches(MARKS).trim().replace('\\', "/");
        if !path.is_empty() {
            paths.push((mark, path));
        }
        mark = part.chars().next_back().unwrap_or('|');
    }
    paths
}

/// The `automation:` paths an `Automation Scripts` value holds.
pub fn script_paths_of(value: &str) -> Vec<String> {
    let paths = marked_paths(value).into_iter();
    paths
        .map(|(mark, path)| {
            if mark == AUTOMATION_FOLDER && !is_absolute_path(&path) {
                format!("{AUTOMATION_FOLDER}{path}")
            } else {
                path
            }
        })
        .collect()
}

/// The relative paths without a mark, which the app finds only once they are `automation:` paths.
pub(crate) fn unmarked_script_paths(value: &str) -> Vec<String> {
    let paths = marked_paths(value).into_iter();
    paths
        .filter(|(mark, path)| *mark == '|' && !is_absolute_path(path))
        .map(|(_, path)| path)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_paths_keep_where_they_start() {
        let paths = ["a.lua", "../b.lua", "$kara.lua", "/opt/c.lua", "C:/d.lua"];
        assert_eq!(
            script_paths_of("~a.lua|~..\\b.lua| $kara.lua|/opt/c.lua|C:\\d.lua"),
            paths
        );
        assert_eq!(script_paths_of("a.lua~b.lua|"), ["a.lua", "b.lua"]);

        let paths = paths.map(str::to_owned);
        for (folder, value) in [
            ("", "~a.lua|~../b.lua|$kara.lua|/opt/c.lua|C:/d.lua"),
            (
                "../ep",
                "~../ep/a.lua|~../b.lua|$kara.lua|/opt/c.lua|C:/d.lua",
            ),
            (
                "/subs/ep",
                "/subs/ep/a.lua|/subs/b.lua|$kara.lua|/opt/c.lua|C:/d.lua",
            ),
        ] {
            assert_eq!(script_paths_value(&paths, folder), value);
        }
        assert_eq!(script_paths_of(&script_paths_value(&paths, "")), paths);

        let unfit = ["od$d.lua", "a.lua", "x|y.lua", "~z.lua"].map(str::to_owned);
        assert_eq!(script_paths_value(&unfit, ""), "~a.lua");
        assert_eq!(
            unmarked_script_paths("a.lua|~b.lua|$c.lua|/d.lua|e/f.lua"),
            ["a.lua", "e/f.lua"]
        );
    }
}
