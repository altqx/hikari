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

#[cfg(test)]
mod tests {
    use super::*;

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
