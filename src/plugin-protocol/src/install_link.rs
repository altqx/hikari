/// Checks whether `id` matches the reverse-DNS plugin manifest id pattern (max 100 chars).
pub fn is_plugin_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 100 {
        return false;
    }
    let mut parts = 0usize;
    for part in id.split('.') {
        parts += 1;
        if part.is_empty() {
            return false;
        }
        let bytes = part.as_bytes();
        if bytes.first() == Some(&b'-') || bytes.last() == Some(&b'-') {
            return false;
        }
        let mut prev_dash = false;
        for &b in bytes {
            if b == b'-' {
                if prev_dash {
                    return false;
                }
                prev_dash = true;
            } else if b.is_ascii_lowercase() || b.is_ascii_digit() {
                prev_dash = false;
            } else {
                return false;
            }
        }
    }
    parts >= 2
}

/// Parses a `hikarisub://plugin/install?id=<plugin-id>` link and returns the plugin id.
pub fn install_link_id(link: &str) -> Option<String> {
    const SCHEME: &str = "hikarisub://";
    const ACTION: &str = "plugin/install?id=";
    if link.len() < SCHEME.len() + ACTION.len() {
        return None;
    }
    if !link.as_bytes()[..SCHEME.len()].eq_ignore_ascii_case(SCHEME.as_bytes()) {
        return None;
    }
    let rest = &link[SCHEME.len()..];
    let id = rest.strip_prefix(ACTION)?;
    is_plugin_id(id).then(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    // parity: InstallLink.TakesThePluginIdOfAnInstallLink
    #[test]
    fn takes_the_plugin_id_of_an_install_link() {
        assert_eq!(
            install_link_id("hikarisub://plugin/install?id=com.example.hello").as_deref(),
            Some("com.example.hello")
        );
        assert_eq!(
            install_link_id("HIKARISUB://plugin/install?id=a.b-1").as_deref(),
            Some("a.b-1")
        );
    }

    // parity: InstallLink.RefusesOtherActionsAndSchemes
    #[test]
    fn refuses_other_actions_and_schemes() {
        for link in [
            "hikarisub://plugin/remove?id=com.example.hello",
            "hikarisub://plugin/open?id=com.example.hello",
            "hikarisub:///plugin/install?id=com.example.hello",
            "https://plugin/install?id=com.example.hello",
            "file:///plugin/install?id=com.example.hello",
            "hikarisub://Plugin/Install?id=com.example.hello",
            "hikarisub://plugin/install/?id=com.example.hello",
            "hikarisub://plugin/install?ID=com.example.hello",
            "hikarisub://",
            "hikarisub",
            "",
        ] {
            assert_eq!(install_link_id(link), None, "{link}");
        }
    }

    // parity: InstallLink.RefusesIdsOutsideTheManifestPattern
    #[test]
    fn refuses_ids_outside_the_manifest_pattern() {
        for link in [
            "hikarisub://plugin/install?id=",
            "hikarisub://plugin/install?id=hello",
            "hikarisub://plugin/install?id=Com.Example.Hello",
            "hikarisub://plugin/install?id=com..hello",
            "hikarisub://plugin/install?id=.com.hello",
            "hikarisub://plugin/install?id=com.hello.",
            "hikarisub://plugin/install?id=com.-hello",
            "hikarisub://plugin/install?id=com.hello-",
            "hikarisub://plugin/install?id=com.he_llo",
            "hikarisub://plugin/install?id=com.hello/x",
            "hikarisub://plugin/install?id=com.h\u{00e9}llo",
        ] {
            assert_eq!(install_link_id(link), None, "{link}");
        }
    }

    // parity: InstallLink.RefusesExtraOrEncodedParts
    #[test]
    fn refuses_extra_or_encoded_parts() {
        for link in [
            "hikarisub://plugin/install?id=com.example.hello&id=evil.plugin",
            "hikarisub://plugin/install?id=com.example.hello&url=https://evil.test/p.hikariplugin",
            "hikarisub://plugin/install?id=com.example.hello#x",
            "hikarisub://plugin/install?id=com.example.hello/",
            "hikarisub://plugin/install?id=com%2Eexample.hello",
            "hikarisub://plugin/install?id=com.example.hello%00",
            "hikarisub://plugin%2Finstall?id=com.example.hello",
            "hikarisub://user@plugin/install?id=com.example.hello",
            "hikarisub://plugin:80/install?id=com.example.hello",
            " hikarisub://plugin/install?id=com.example.hello",
            "hikarisub://plugin/install?id=com.example.hello ",
            "hikarisub://plugin/install?id=com.example.hello\n",
            "hikarisub://plugin/install?=com.example.hello",
            "hikarisub://plugin/install?id=com.example.hello?",
            "hikarisub://plugin/install?id=com.example.hello\0x",
        ] {
            assert_eq!(install_link_id(link), None, "{link}");
        }
    }

    // parity: InstallLink.RefusesOversizedLinks
    #[test]
    fn refuses_oversized_links() {
        let longest = format!("a.{}", "b".repeat(98));
        assert_eq!(
            install_link_id(&format!("hikarisub://plugin/install?id={longest}")),
            Some(longest.clone())
        );
        assert_eq!(
            install_link_id(&format!("hikarisub://plugin/install?id={longest}c")),
            None
        );
        assert_eq!(
            install_link_id(&format!(
                "hikarisub://plugin/install?id=a.{}",
                "b".repeat(100_000)
            )),
            None
        );
    }
}
