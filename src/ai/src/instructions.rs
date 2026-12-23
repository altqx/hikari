use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const INSTRUCTIONS_CAP: usize = 32 * 1024;

pub fn agents_file_text(folder: &Path) -> String {
    if folder.as_os_str().is_empty() {
        return String::new();
    }
    let Ok(file) = File::open(folder.join("AGENTS.md")) else {
        return String::new();
    };
    let mut bytes = Vec::new();
    if file
        .take((INSTRUCTIONS_CAP + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return String::new();
    }
    let truncated = bytes.len() > INSTRUCTIONS_CAP;
    if truncated {
        bytes.truncate(INSTRUCTIONS_CAP);
        let mut lead = bytes.len();
        while lead > 0 && (bytes[lead - 1] & 0xC0) == 0x80 {
            lead -= 1;
        }
        if lead > 0 {
            let first = bytes[lead - 1];
            let expected_len = if first >= 0xF0 {
                4
            } else if first >= 0xE0 {
                3
            } else if first >= 0xC0 {
                2
            } else {
                1
            };
            if bytes.len() - (lead - 1) < expected_len {
                bytes.truncate(lead - 1);
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The user's own AGENTS.md, then that of the Project folder `project` (empty: none).
pub fn agent_instructions(user_folder: Option<&Path>, project: &str) -> String {
    let user = user_folder.map(agents_file_text).unwrap_or_default();
    join_instructions(&user, &agents_file_text(Path::new(project)))
}

pub fn join_instructions(user: &str, project: &str) -> String {
    let mut out = String::new();
    let mut add = |heading: &str, text: &str| {
        if text.is_empty() {
            return;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(heading);
        out.push_str("\n\n");
        out.push_str(text);
    };
    add("Instructions from the user's AGENTS.md:", user);
    add("Instructions from this Project's AGENTS.md:", project);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("hikari-ai-inst-{tag}-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_agents(dir: &Path, body: &[u8]) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("AGENTS.md"), body).unwrap();
    }

    #[test]
    fn agent_instructions_user_before_project_and_empty_drop_out() {
        assert_eq!(
            join_instructions("Use Oxford commas.", "Keep honorifics."),
            "Instructions from the user's AGENTS.md:\n\nUse Oxford commas.\n\n\
             Instructions from this Project's AGENTS.md:\n\nKeep honorifics."
        );
        assert_eq!(
            join_instructions("", "Keep honorifics."),
            "Instructions from this Project's AGENTS.md:\n\nKeep honorifics."
        );
        assert_eq!(
            join_instructions("Use Oxford commas.", ""),
            "Instructions from the user's AGENTS.md:\n\nUse Oxford commas."
        );
        assert_eq!(join_instructions("", ""), "");
    }

    #[test]
    fn agent_instructions_stops_at_cap_without_splitting_character() {
        let dir = TempDir::new("cap");
        assert_eq!(agents_file_text(&dir.0), "");
        assert_eq!(agents_file_text(Path::new("")), "");

        let mut cut = vec![b'a'; INSTRUCTIONS_CAP - 1];
        cut.extend_from_slice("あtail".as_bytes());
        write_agents(&dir.0.join("cut"), &cut);
        assert_eq!(
            agents_file_text(&dir.0.join("cut")),
            "a".repeat(INSTRUCTIONS_CAP - 1)
        );

        let mut whole = vec![b'a'; INSTRUCTIONS_CAP - 3];
        whole.extend_from_slice("あtail".as_bytes());
        write_agents(&dir.0.join("whole"), &whole);
        assert_eq!(
            agents_file_text(&dir.0.join("whole")).as_bytes(),
            &whole[..INSTRUCTIONS_CAP]
        );

        write_agents(&dir.0.join("short"), b"Keep honorifics.");
        assert_eq!(agents_file_text(&dir.0.join("short")), "Keep honorifics.");
    }
}
