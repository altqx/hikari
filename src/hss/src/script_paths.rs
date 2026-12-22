//! `automation:` paths as the `Automation Scripts` value of an ASS, where the character before a path says where it starts.

use crate::includes::{is_absolute_path, path_from};

const BESIDE_FILE: char = '~';
const AUTOMATION_FOLDER: char = '$';

/// The `Automation Scripts` value for `paths`, for an ASS whose folder reaches the paths' folder through `source_folder`.
pub fn script_paths_value(paths: &[String], source_folder: &str) -> String {
    let marked = paths.iter().map(|path| {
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

/// The `automation:` paths an `Automation Scripts` value holds.
pub fn script_paths_of(value: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut in_automation_folder = false;
    for part in value.split_inclusive(['|', BESIDE_FILE, AUTOMATION_FOLDER]) {
        let path = part.trim_end_matches(['|', BESIDE_FILE, AUTOMATION_FOLDER]);
        let path = path.trim().replace('\\', "/");
        if in_automation_folder && !path.is_empty() && !is_absolute_path(&path) {
            paths.push(format!("{AUTOMATION_FOLDER}{path}"));
        } else if !path.is_empty() {
            paths.push(path);
        }
        in_automation_folder = part.ends_with(AUTOMATION_FOLDER);
    }
    paths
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
    }
}
