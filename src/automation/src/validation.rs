use crate::document_scripts::lexical_normalize_generic;
use hikari_lua_protocol::{ScriptState, ScriptStatus};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroRef {
    pub path: String,
    pub ordinal: i32,
}

fn normalized_path(raw: &str) -> String {
    let path = Path::new(raw);
    let abs: PathBuf = if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    if let Ok(canon) = fs::canonicalize(&abs) {
        return lexical_normalize_generic(&canon.to_string_lossy());
    }
    lexical_normalize_generic(&abs.to_string_lossy())
}

pub fn dependency_validations(scripts: &[ScriptStatus], path: &str) -> Vec<MacroRef> {
    let Some(self_script) = scripts.iter().find(|s| s.path == path) else {
        return Vec::new();
    };
    let self_file = normalized_path(path);
    let files: Vec<String> = scripts.iter().map(|s| normalized_path(&s.path)).collect();
    let mut taken = vec![false; scripts.len()];
    let mut out = Vec::new();

    for loaded in &self_script.info.loaded_files {
        let file = normalized_path(loaded);
        if file == self_file {
            continue;
        }
        for (i, script) in scripts.iter().enumerate() {
            if taken[i]
                || script.path == path
                || files[i] != file
                || script.state != ScriptState::Ready
            {
                continue;
            }
            taken[i] = true;
            for (ordinal, macro_def) in script.info.macros.iter().enumerate() {
                if macro_def.has_validate {
                    out.push(MacroRef {
                        path: script.path.clone(),
                        ordinal: ordinal as i32,
                    });
                }
            }
        }
    }
    out
}
