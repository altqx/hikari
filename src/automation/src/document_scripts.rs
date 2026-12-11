use crate::folders::script_in_folder;
use hikari_document::SubtitleDocument;
use std::collections::HashSet;

pub const AUTOMATION_SCRIPTS_KEY: &[u8] = b"Automation Scripts";

pub fn document_scripts_value(document: &SubtitleDocument) -> Option<String> {
    let bytes = document
        .project_garbage(AUTOMATION_SCRIPTS_KEY)
        .or_else(|| {
            document
                .script_info(AUTOMATION_SCRIPTS_KEY)
                .map(ToOwned::to_owned)
        })?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn set_document_scripts_value(document: &mut SubtitleDocument, value: &str) -> bool {
    let bytes = value.as_bytes().to_vec();
    if document.script_info(AUTOMATION_SCRIPTS_KEY).is_some()
        && !document.set_script_info(AUTOMATION_SCRIPTS_KEY, bytes.clone())
    {
        return false;
    }
    document.set_project_garbage(AUTOMATION_SCRIPTS_KEY, bytes)
}

fn trim_left(s: &str) -> &str {
    s.trim_start_matches(|c: char| c == ' ' || ('\t'..='\r').contains(&c))
}

fn is_absolute_generic(path: &str) -> bool {
    if path.starts_with('/') || path.starts_with('\\') {
        return true;
    }
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
}

pub(crate) fn lexical_normalize_generic(path: &str) -> String {
    let generic = path.replace('\\', "/");
    let (prefix, rest) = if let Some(stripped) = generic.strip_prefix("//") {
        ("//", stripped)
    } else if let Some(stripped) = generic.strip_prefix('/') {
        ("/", stripped)
    } else if generic.len() >= 3
        && generic.as_bytes()[0].is_ascii_alphabetic()
        && generic.as_bytes()[1] == b':'
        && generic.as_bytes()[2] == b'/'
    {
        (&generic[..3], &generic[3..])
    } else {
        ("", generic.as_str())
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if let Some(&last) = parts.last() {
                    if last != ".." {
                        parts.pop();
                    } else if prefix.is_empty() {
                        parts.push("..");
                    }
                } else if prefix.is_empty() {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    if prefix.is_empty() && parts.is_empty() {
        ".".to_owned()
    } else {
        format!("{prefix}{}", parts.join("/"))
    }
}

fn split_root(s: &str) -> (&str, Vec<&str>) {
    let (root, rest) = if let Some(r) = s.strip_prefix("//") {
        ("//", r)
    } else if let Some(r) = s.strip_prefix('/') {
        ("/", r)
    } else if s.len() >= 3
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.as_bytes()[1] == b':'
        && s.as_bytes()[2] == b'/'
    {
        (&s[..3], &s[3..])
    } else {
        ("", s)
    };
    let parts = rest.split('/').filter(|p| !p.is_empty()).collect();
    (root, parts)
}

fn lexical_relative_generic(path: &str, base: &str) -> Option<String> {
    let norm_path = lexical_normalize_generic(path);
    let norm_base = lexical_normalize_generic(base);
    let (root_p, parts_p) = split_root(&norm_path);
    let (root_b, parts_b) = split_root(&norm_base);
    if root_p != root_b {
        return None;
    }
    let common = parts_p
        .iter()
        .zip(parts_b.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut out = vec![".."; parts_b.len() - common];
    out.extend_from_slice(&parts_p[common..]);
    if out.is_empty() {
        Some(".".to_owned())
    } else {
        Some(out.join("/"))
    }
}

pub fn script_info_script_paths(value: &str, subtitle_folder: &str) -> Vec<String> {
    let value = trim_left(value);
    let mut tokens = Vec::new();
    let mut start = 0;
    let mut beside_subtitle = false;
    loop {
        let end = value[start..].find(['|', '~', '$']).map(|rel| start + rel);
        let raw_token = match end {
            Some(pos) => &value[start..pos],
            None => &value[start..],
        };
        let mut token = trim_left(raw_token).to_owned();
        if beside_subtitle
            && !subtitle_folder.is_empty()
            && !token.is_empty()
            && !is_absolute_generic(&token)
        {
            let joined = format!("{subtitle_folder}/{token}");
            token = lexical_normalize_generic(&joined);
        }
        tokens.push(token);
        let Some(pos) = end else {
            break;
        };
        beside_subtitle = value.as_bytes()[pos] == b'~';
        start = pos + 1;
    }
    tokens
}

pub fn script_info_with_script(value: &str, path: &str) -> String {
    format!("{value}|{path}")
}

pub fn script_info_path_for(
    script: &str,
    subtitle_folder: &str,
    project_root: &str,
    windows: bool,
) -> String {
    if project_root.is_empty() || subtitle_folder.is_empty() {
        return script.to_owned();
    }
    let automation = format!(
        "{}/.hikari/automation",
        project_root.replace('\\', "/").trim_end_matches('/')
    );
    if !script_in_folder(script, &automation, windows) {
        return script.to_owned();
    }
    match lexical_relative_generic(script, subtitle_folder) {
        Some(relative) if !relative.is_empty() => format!("~{relative}"),
        _ => script.to_owned(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct DocumentScripts {
    scripts: Vec<String>,
    listed: HashSet<String>,
    last_value: String,
}

impl DocumentScripts {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn scripts(&self) -> &[String] {
        &self.scripts
    }

    pub fn is_empty(&self) -> bool {
        self.scripts.is_empty()
    }

    pub fn add(&mut self, path: impl Into<String>) -> bool {
        let path = path.into();
        if !self.listed.insert(path.clone()) {
            return false;
        }
        self.scripts.push(path);
        true
    }

    pub fn remove(&mut self, path: &str) {
        if self.listed.remove(path) {
            self.scripts.retain(|p| p != path);
        }
    }

    pub fn reads(&self, value: &str) -> bool {
        !value.is_empty() && (value != self.last_value || self.scripts.is_empty())
    }

    pub fn read_script_info<F>(
        &mut self,
        value: &str,
        mut is_file: F,
        mut added: Option<&mut Vec<String>>,
        subtitle_folder: &str,
    ) -> bool
    where
        F: FnMut(&str) -> bool,
    {
        if !self.reads(value) {
            return false;
        }
        for path in script_info_script_paths(value, subtitle_folder) {
            if !is_file(&path) {
                continue;
            }
            if self.add(path.clone())
                && let Some(out) = added.as_deref_mut()
            {
                out.push(path);
            }
        }
        self.last_value = trim_left(value).to_owned();
        true
    }
}
