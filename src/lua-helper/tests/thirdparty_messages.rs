fn replace_str(haystack: &str, needle: &str, replacement: &str, case_insensitive: bool) -> String {
    if needle.is_empty() {
        return haystack.to_owned();
    }
    if !case_insensitive {
        return haystack.replace(needle, replacement);
    }
    let hay_lower = haystack.to_ascii_lowercase();
    let needle_lower = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(haystack.len());
    let mut pos = 0;
    while let Some(rel) = hay_lower[pos..].find(&needle_lower) {
        let hit = pos + rel;
        out.push_str(&haystack[pos..hit]);
        out.push_str(replacement);
        pos = hit + needle.len();
    }
    out.push_str(&haystack[pos..]);
    out
}

fn collapse_stage_slashes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if text[i..].starts_with("<stage>") {
            let start = i;
            let mut end = i + "<stage>".len();
            while end < bytes.len()
                && !matches!(
                    bytes[end],
                    b'"' | b'\'' | b'(' | b')' | b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                end += 1;
            }
            let mut prev_slash = false;
            for ch in text[start..end].chars() {
                if ch == '/' {
                    if !prev_slash {
                        out.push('/');
                        prev_slash = true;
                    }
                } else {
                    out.push(ch);
                    prev_slash = false;
                }
            }
            i = end;
        } else {
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn replace_lua_chunk_names(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    let marker = "[string \"";
    while let Some(rel) = text[pos..].find(marker) {
        let start = pos + rel;
        let name_start = start + marker.len();
        if let Some(close_rel) = text[name_start..].find("\"]") {
            out.push_str(&text[pos..start]);
            out.push_str("[string \"<chunk>\"]");
            pos = name_start + close_rel + 2;
        } else {
            break;
        }
    }
    out.push_str(&text[pos..]);
    out
}

pub(crate) fn normalized_paths(text: &str, dirs: &[&str], windows: bool) -> String {
    let mut cur = if windows {
        text.replace('\\', "/")
    } else {
        text.to_owned()
    };
    for &raw_dir in dirs {
        let dir = if windows {
            raw_dir.replace('\\', "/")
        } else {
            raw_dir.to_owned()
        };
        cur = replace_str(&cur, &dir, "<stage>", windows);
        if windows && dir.len() > 2 && dir.as_bytes()[1] == b':' {
            let spaced = format!("{} {}", &dir[..2], &dir[2..]);
            cur = replace_str(&cur, &spaced, "<stage>", true);
        }
    }
    let out = if windows {
        collapse_stage_slashes(&cur)
    } else {
        cur
    };
    replace_lua_chunk_names(&out)
}

// parity: ThirdPartyMessages.WindowsPathsReadAsStagePaths
#[test]
fn windows_paths_read_as_stage_paths() {
    let dirs = [
        "C:/Winix/work/b/stage",
        "C:/Users/winix/AppData/Local/Temp/t-YMYaJt/Automation",
    ];
    let message = "[string \"C:\\Winix\\work\\b\\...\"]: 32:  Search paths: \n\
  - \"C: /Winix/work/b/stage/Autoload/\\\\clipper2/clipper2/clipper2.dll\" (cannot load module \
'c: \\Winix\\work\\b\\stage\\Autoload\\\\clipper2\\clipper2\\clipper2.dll':  The specified module could \
not be found.  )\n\
  - \"C: /Users/winix/AppData/Local/Temp/t-YMYaJt/Automation//automation//tests/clipper2.dll\"\n\
  - \"clipper2\" (see https://example.org//clipper2)";
    assert_eq!(
        normalized_paths(message, &dirs, true),
        "[string \"<chunk>\"]: 32:  Search paths: \n\
  - \"<stage>/Autoload/clipper2/clipper2/clipper2.dll\" (cannot load module \
'<stage>/Autoload/clipper2/clipper2/clipper2.dll':  The specified module could not be found.  )\n\
  - \"<stage>/automation/tests/clipper2.dll\"\n\
  - \"clipper2\" (see https://example.org//clipper2)"
    );
}

// parity: ThirdPartyMessages.LinuxPathsReadAsStagePaths
#[test]
fn linux_paths_read_as_stage_paths() {
    let dirs = ["/home/u/b/stage"];
    let message = "  - \"/home/u/b/stage/Include/x.so\" (/home/u/b/stage/Include/x.so:  cannot open shared object file)\n\
  - \"/home/u/b/stage/Include//y.so\"\n\
  - \"/HOME/u/b/stage/x.so\" C: \\Winix";
    assert_eq!(
        normalized_paths(message, &dirs, false),
        "  - \"<stage>/Include/x.so\" (<stage>/Include/x.so:  cannot open shared object file)\n\
  - \"<stage>/Include//y.so\"\n\
  - \"/HOME/u/b/stage/x.so\" C: \\Winix"
    );
}
