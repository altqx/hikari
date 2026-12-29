/// What a `GIT_ASKPASS` or `SSH_ASKPASS` prompt asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInPrompt {
    /// Git's user name for the site at `address`, such as `https://git.example.org`.
    UserName { address: String },
    /// Git's password or token for `user` at `address`.
    Password { address: String, user: String },
    /// The password of an SSH account, such as `git@example.org`.
    SshPassword { account: String },
    /// What unlocks the SSH key at `key`.
    Passphrase { key: String },
    /// Whether to trust an SSH server seen for the first time. It takes `yes`.
    NewHost { host: String, fingerprint: String },
    /// SSH waits for a touch on a security key and takes no answer.
    Touch,
    /// Anything else, as it was asked.
    Other(String),
}

impl SignInPrompt {
    pub(crate) fn read(text: &str, takes_answer: bool) -> Self {
        if !takes_answer {
            return Self::Touch;
        }
        user_name(text)
            .or_else(|| password(text))
            .or_else(|| new_host(text))
            .or_else(|| passphrase(text))
            .or_else(|| ssh_password(text))
            .unwrap_or_else(|| Self::Other(text.trim().to_owned()))
    }
}

fn quoted(text: &str) -> Option<&str> {
    let start = text.find(['\'', '"'])?;
    let quote = text[start..].chars().next()?;
    Some(text[start + 1..].rsplit_once(quote)?.0)
}

fn user_name(text: &str) -> Option<SignInPrompt> {
    let address = quoted(text.strip_prefix("Username for ")?)?;
    Some(SignInPrompt::UserName {
        address: split_user(address).1,
    })
}

fn password(text: &str) -> Option<SignInPrompt> {
    let (user, address) = split_user(quoted(text.strip_prefix("Password for ")?)?);
    Some(SignInPrompt::Password { address, user })
}

fn split_user(address: &str) -> (String, String) {
    let parts = address
        .split_once("://")
        .and_then(|(scheme, rest)| Some((scheme, rest.split_once('@')?)));
    match parts {
        Some((scheme, (user, host))) => (percent_decoded(user), format!("{scheme}://{host}")),
        None => (String::new(), address.to_owned()),
    }
}

fn percent_decoded(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = after
            .get(..2)
            .filter(|hex| first == b'%' && hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        bytes.push(code.unwrap_or(first));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn new_host(text: &str) -> Option<SignInPrompt> {
    let (_, host) = text.split_once("The authenticity of host '")?;
    let (host, _) = host.split_once('\'')?;
    let fingerprint = text
        .split_whitespace()
        .find(|word| word.starts_with("SHA256:"))?;
    Some(SignInPrompt::NewHost {
        host: host.to_owned(),
        fingerprint: fingerprint.trim_end_matches('.').to_owned(),
    })
}

fn passphrase(text: &str) -> Option<SignInPrompt> {
    let key = [
        "Enter passphrase for key ",
        "Enter passphrase for ",
        "Bad passphrase, try again for ",
    ]
    .iter()
    .find_map(|start| text.strip_prefix(start))?;
    Some(SignInPrompt::Passphrase {
        key: key
            .trim()
            .trim_end_matches(':')
            .trim_matches(['\'', '"'])
            .to_owned(),
    })
}

fn ssh_password(text: &str) -> Option<SignInPrompt> {
    let text = text.trim().trim_end_matches(':');
    let account = text
        .strip_suffix("'s password")
        .or_else(|| text.strip_prefix('(')?.strip_suffix(") Password"))?;
    Some(SignInPrompt::SshPassword {
        account: account.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_say_what_they_ask_and_for_which_site() {
        let own = str::to_owned;
        for (text, prompt) in [
            (
                "Username for 'https://git.example.org:8443': ",
                SignInPrompt::UserName {
                    address: own("https://git.example.org:8443"),
                },
            ),
            (
                "Username for \"https://git.example.org\": ",
                SignInPrompt::UserName {
                    address: own("https://git.example.org"),
                },
            ),
            (
                "Password for 'https://ana%40mail.example@git.example.org': ",
                SignInPrompt::Password {
                    address: own("https://git.example.org"),
                    user: own("ana@mail.example"),
                },
            ),
            (
                "Password for 'https://a%+5@git.example.org': ",
                SignInPrompt::Password {
                    address: own("https://git.example.org"),
                    user: own("a%+5"),
                },
            ),
            (
                "Enter passphrase for key '/home/ana/it's/id_ed25519': ",
                SignInPrompt::Passphrase {
                    key: own("/home/ana/it's/id_ed25519"),
                },
            ),
            (
                "git@example.org's password: ",
                SignInPrompt::SshPassword {
                    account: own("git@example.org"),
                },
            ),
            (
                "(ana@example.org) Password: ",
                SignInPrompt::SshPassword {
                    account: own("ana@example.org"),
                },
            ),
            (
                "The authenticity of host 'example.org (192.0.2.1)' can't be established.\n\
                 ED25519 key fingerprint is SHA256:abc/DEF+1.\n\
                 This key is not known by any other names.\n\
                 Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
                SignInPrompt::NewHost {
                    host: own("example.org (192.0.2.1)"),
                    fingerprint: own("SHA256:abc/DEF+1"),
                },
            ),
            (
                "Verification code: ",
                SignInPrompt::Other(own("Verification code:")),
            ),
        ] {
            assert_eq!(SignInPrompt::read(text, true), prompt);
        }
        assert_eq!(
            SignInPrompt::read("Confirm user presence for key", false),
            SignInPrompt::Touch
        );
    }
}
