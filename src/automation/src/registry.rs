pub const BUILTIN_KARAOKE_TEMPLATER: &str = "builtin:karaoke-templater";

pub fn is_builtin_script(path: &str) -> bool {
    path == BUILTIN_KARAOKE_TEMPLATER
}

pub fn script_file_name(path: &str) -> &str {
    if is_builtin_script(path) {
        return "kara-templater.lua";
    }
    match path.rfind(['/', '\\']) {
        Some(slash) => &path[slash + 1..],
        None => path,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroIdentity {
    pub script_path: String,
    pub script_sha256: String,
    pub ordinal: i32,
    pub name: String,
}

impl MacroIdentity {
    pub fn legacy_alias(&self) -> String {
        format!("{}:{}", script_file_name(&self.script_path), self.ordinal)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasProblem {
    MalformedAlias,
    MissingScript,
    BasenameCollision,
    OrdinalOutOfRange,
    RegistrationChanged,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AliasResolution {
    pub identity: Option<MacroIdentity>,
    pub problem: Option<AliasProblem>,
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegisteredScript {
    pub path: String,
    pub sha256: String,
    pub macros: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AutomationRegistry {
    scripts: Vec<RegisteredScript>,
}

impl AutomationRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_script(&mut self, script: RegisteredScript) {
        if let Some(existing) = self.scripts.iter_mut().find(|s| s.path == script.path) {
            *existing = script;
        } else {
            self.scripts.push(script);
        }
    }

    pub fn remove_script(&mut self, path: &str) {
        self.scripts.retain(|s| s.path != path);
    }

    pub fn replace(&mut self, scripts: Vec<RegisteredScript>) {
        self.scripts = scripts;
    }

    pub fn macros(&self) -> Vec<MacroIdentity> {
        let mut out = Vec::new();
        for script in &self.scripts {
            for (ordinal, name) in script.macros.iter().enumerate() {
                out.push(MacroIdentity {
                    script_path: script.path.clone(),
                    script_sha256: script.sha256.clone(),
                    ordinal: ordinal as i32,
                    name: name.clone(),
                });
            }
        }
        out
    }

    pub fn resolve(&self, alias: &str, recorded: Option<&MacroIdentity>) -> AliasResolution {
        let mut result = AliasResolution::default();
        let Some(colon) = alias.rfind(':') else {
            result.problem = Some(AliasProblem::MalformedAlias);
            return result;
        };
        if colon == 0 {
            result.problem = Some(AliasProblem::MalformedAlias);
            return result;
        }
        let ordinal_text = &alias[colon + 1..];
        let ordinal = if ordinal_text.bytes().all(|b| b.is_ascii_digit()) {
            ordinal_text.parse::<i32>().ok()
        } else {
            None
        };
        let Some(ordinal) = ordinal.filter(|&n| n >= 0) else {
            result.problem = Some(AliasProblem::MalformedAlias);
            return result;
        };

        let file = &alias[..colon];
        let mut matches = Vec::new();
        for script in &self.scripts {
            if script_file_name(&script.path) == file {
                matches.push(script);
                result.candidates.push(script.path.clone());
            }
        }
        if matches.is_empty() {
            result.problem = Some(AliasProblem::MissingScript);
            return result;
        }
        if matches.len() > 1 {
            result.problem = Some(AliasProblem::BasenameCollision);
            return result;
        }
        let script = matches[0];
        let Some(macro_name) = script.macros.get(ordinal as usize) else {
            result.problem = Some(AliasProblem::OrdinalOutOfRange);
            return result;
        };
        let identity = MacroIdentity {
            script_path: script.path.clone(),
            script_sha256: script.sha256.clone(),
            ordinal,
            name: macro_name.clone(),
        };
        if let Some(rec) = recorded
            && (rec.name != identity.name
                || (!rec.script_sha256.is_empty() && rec.script_sha256 != identity.script_sha256))
        {
            result.problem = Some(AliasProblem::RegistrationChanged);
            return result;
        }
        result.identity = Some(identity);
        result
    }
}
