/// `text` with the user names and passwords taken out of the web addresses in it. Other addresses
/// keep the user name, which SSH needs, and lose the password.
pub fn without_credentials(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        clean.push_str(before);
        let end = after
            .find(|c: char| c == '/' || c == '\'' || c == '"' || c.is_whitespace())
            .unwrap_or(after.len());
        let (authority, path) = after.split_at(end);
        let host = match authority.rsplit_once('@') {
            Some((user, host)) => {
                let scheme = before[..at].to_ascii_lowercase();
                let user = user.split(':').next().unwrap_or("");
                if !scheme.ends_with("http") && !scheme.ends_with("https") && !user.is_empty() {
                    clean.push_str(user);
                    clean.push('@');
                }
                host
            }
            None => authority,
        };
        clean.push_str(host);
        rest = path;
    }
    clean.push_str(rest);
    clean
}

/// The name `git clone` gives the folder for `address`, or an empty one when it has none.
pub fn clone_folder_name(address: &str) -> String {
    let address = address.trim().trim_end_matches(['/', '\\']);
    let address = address.strip_suffix("/.git").unwrap_or(address);
    let is_only_host = address
        .split_once("://")
        .is_some_and(|(_, rest)| !rest.contains('/'));
    if is_only_host {
        return String::new();
    }
    let name = address.rsplit(['/', '\\', ':']).next().unwrap_or("");
    let name = name.strip_suffix(".git").unwrap_or(name);
    if is_folder_name(name) {
        name.to_owned()
    } else {
        String::new()
    }
}

/// Whether `name` names one new folder on every system.
pub fn is_folder_name(name: &str) -> bool {
    const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "com", "lpt"];
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    let is_device = DEVICES.iter().any(|device| {
        let number = stem.strip_prefix(device);
        number.is_some_and(|number| match *device {
            "com" | "lpt" => number.len() == 1 && number.as_bytes()[0].is_ascii_digit(),
            _ => number.is_empty(),
        })
    });
    !name.is_empty()
        && !is_device
        && !name.ends_with(['.', ' '])
        && !name.starts_with(' ')
        && !name.contains(|c: char| c.is_control() || "/\\:*?\"<>|".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_gets_the_repository_name_and_never_leaves_its_parent_folder() {
        for (address, name) in [
            ("https://git.example.org/group/signs.git/", "signs"),
            ("git@example.org:signs.git", "signs"),
            ("/srv/repositories/signs/.git", "signs"),
            (r"C:\work\signs", "signs"),
            ("https://git.example.org", ""),
            ("https://git.example.org/group/..", ""),
            ("https://git.example.org/group/nul.git", ""),
        ] {
            assert_eq!(clone_folder_name(address), name, "{address}");
        }
    }

    #[test]
    fn credentials_leave_every_address_and_the_rest_stays() {
        for (text, clean) in [
            (
                "Authentication failed for 'https://ana:s3cret@git.example.org:8443/a/b.git/'",
                "Authentication failed for 'https://git.example.org:8443/a/b.git/'",
            ),
            (
                "http://token@one.example/x HTTPS://a:p@ss@two.example",
                "http://one.example/x HTTPS://two.example",
            ),
            (
                "ssh://git:pw@example.org/a.git",
                "ssh://git@example.org/a.git",
            ),
            ("git@example.org:a/b@v2.git", "git@example.org:a/b@v2.git"),
            (
                "https://example.org/@scope/a",
                "https://example.org/@scope/a",
            ),
        ] {
            assert_eq!(without_credentials(text), clean);
        }
    }
}
