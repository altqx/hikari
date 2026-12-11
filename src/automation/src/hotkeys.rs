#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroBinding {
    pub legacy_name: String,
    pub keys: String,
    pub macro_name: String,
    pub script_sha256: String,
}

pub fn alias_of_legacy_name(name: &str) -> Option<String> {
    let rest = name.strip_prefix("Script ")?;
    let dash = rest.rfind('-')?;
    if dash == 0 || dash + 1 == rest.len() {
        return None;
    }
    let digits = &rest[dash + 1..];
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ordinal: i32 = digits.parse().ok()?;
    if ordinal < 0 {
        return None;
    }
    Some(format!("{}:{ordinal}", &rest[..dash]))
}

pub fn legacy_name_of(file_name: &str, ordinal: i32) -> String {
    format!("Script {file_name}-{ordinal}")
}

pub fn portable_keys(accel: &str) -> String {
    let mut out = String::with_capacity(accel.len());
    let mut start = 0;
    while start < accel.len() {
        match accel[start..].find('-') {
            Some(0) => {
                out.push('-');
                break;
            }
            None => {
                out.push_str(&accel[start..]);
                break;
            }
            Some(rel) if start + rel + 1 == accel.len() => {
                out.push_str(&accel[start..]);
                out.push('-');
                break;
            }
            Some(rel) => {
                out.push_str(&accel[start..start + rel]);
                out.push('+');
                start += rel + 1;
            }
        }
    }
    out
}

pub fn parse_legacy_script_hotkeys(text: &str) -> Vec<MacroBinding> {
    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if !line.starts_with("Script ") {
            continue;
        }
        let Some(equals) = line.rfind('=') else {
            continue;
        };
        if equals + 1 == line.len() {
            continue;
        }
        let legacy_name = &line[..equals];
        if alias_of_legacy_name(legacy_name).is_none() {
            continue;
        }
        out.push(MacroBinding {
            legacy_name: legacy_name.to_owned(),
            keys: portable_keys(&line[equals + 1..]),
            macro_name: String::new(),
            script_sha256: String::new(),
        });
    }
    out
}
