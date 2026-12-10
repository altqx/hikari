use hikari_bridge_guard::{Panicked, guard};

#[cxx::bridge(namespace = "hikari::rust::agent_catalog")]
mod ffi {
    struct AgentFound {
        name: String,
        path: String,
        real_path: String,
        unresolved_shim: String,
        shim_manager: String,
    }

    extern "Rust" {
        fn scan_agents(dirs: &[&str], names: &[&str], timeout_ms: u32) -> Result<Vec<AgentFound>>;
        fn detect_shim_manager(path: &str) -> Result<String>;
        fn canonical_path(path: &str) -> Result<String>;
    }
}

fn scan_agents(
    dirs: &[&str],
    names: &[&str],
    timeout_ms: u32,
) -> Result<Vec<ffi::AgentFound>, Panicked> {
    guard(|| {
        hikari_agent_catalog::scan_agents(dirs, names, timeout_ms)
            .into_iter()
            .map(|entry| ffi::AgentFound {
                name: entry.name,
                path: entry.path,
                real_path: entry.real_path,
                unresolved_shim: entry.unresolved_shim,
                shim_manager: entry.shim_manager,
            })
            .collect()
    })
}

fn detect_shim_manager(path: &str) -> Result<String, Panicked> {
    guard(|| hikari_agent_catalog::detect_shim_manager(path).to_owned())
}

fn canonical_path(path: &str) -> Result<String, Panicked> {
    guard(|| hikari_agent_catalog::canonical_path(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_detects_shim_managers() {
        assert_eq!(
            detect_shim_manager("/home/u/.local/share/mise/shims/claude"),
            Ok("mise".to_owned())
        );
        assert_eq!(
            detect_shim_manager("/home/u/.asdf/shims/codex"),
            Ok("asdf".to_owned())
        );
        assert_eq!(detect_shim_manager("/usr/bin/claude"), Ok(String::new()));
    }
}
