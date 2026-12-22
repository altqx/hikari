use std::path::Path;

/// Returns an empty string if the private agent channel can be offered on this system,
/// or a human-readable explanation if a required helper or OS prerequisite is missing.
pub fn channel_problem(helper_path: &Path) -> String {
    if helper_path.as_os_str().is_empty() || !helper_path.exists() {
        #[cfg(windows)]
        return format!(
            "HikariSub's low-rights helper is missing ({})",
            helper_path.display()
        );
        #[cfg(not(windows))]
        return format!(
            "HikariSub's MCP bridge helper is missing ({})",
            helper_path.display()
        );
    }
    #[cfg(windows)]
    {
        if crate::user_alone::current_user_sid_string().is_none() {
            return "the user's SID can't be read".to_owned();
        }
    }
    String::new()
}
