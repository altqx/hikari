use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const PLUGIN_TOOL_NAME_LIMIT: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct PluginToolEntry {
    pub plugin: String,
    pub plugin_name: String,
    pub english_plugin_name: String,
    pub command: String,
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub result: Value,
    pub declared_read_only: bool,
    pub trusted: bool,
}

impl PluginToolEntry {
    pub fn read_only(&self) -> bool {
        self.declared_read_only && self.trusted
    }
}

pub fn plugin_tool_name(plugin: &str, command: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(plugin.as_bytes());
    hasher.update(b"/");
    hasher.update(command.as_bytes());
    let digest = hasher.finalize();
    let hex_prefix = format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    );
    let mut name = format!("p_{hex_prefix}_{}", command.replace('-', "_"));
    if name.len() > PLUGIN_TOOL_NAME_LIMIT {
        let mut cut = PLUGIN_TOOL_NAME_LIMIT;
        while cut > 0 && !name.is_char_boundary(cut) {
            cut -= 1;
        }
        name.truncate(cut);
    }
    name
}

pub fn plugin_tool_call_params(tool: &PluginToolEntry, arguments: Value) -> Value {
    json!({
        "plugin": tool.plugin,
        "pluginName": tool.plugin_name,
        "command": tool.command,
        "tool": tool.name,
        "arguments": arguments,
        "readOnly": tool.read_only(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // parity: PluginToolName.IsTheHashOfPluginAndCommandThenTheCommandInEveryProvidersCharacters
    #[test]
    fn plugin_tool_name_hash_and_safe_chars() {
        assert_eq!(
            plugin_tool_name("org.example.words", "count"),
            "p_d9d72246_count"
        );
        assert_eq!(
            &plugin_tool_name("org.example.words", "word-count")[11..],
            "word_count"
        );
        assert_eq!(
            plugin_tool_name("org.example.words", &"a".repeat(80)).len(),
            PLUGIN_TOOL_NAME_LIMIT
        );
    }
}
