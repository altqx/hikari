use std::path::PathBuf;

use hikari_i18n::I18n;
use hikari_plugin_protocol::manifest::{Manifest, permission_increase};
use hikari_plugin_protocol::registry::Source;
use hikari_plugin_runtime::installer::{Change, InstallReview};
use hikari_shell::{MessageBoxSpec, MessageChoice, MessageChoiceRole, NoticeSeverity};

use crate::manifest_text::{contribution_lines, permission_lines, say};

pub(crate) const INSTALL: &str = "install";
pub(crate) const KEEP: &str = "keepInstalled";
pub(crate) const UNINSTALL: &str = "remove";
pub(crate) const UNINSTALL_KEEP_DATA: &str = "keep";
const CANCEL: &str = "cancel";

fn cancel(is_default: bool, i18n: &I18n) -> MessageChoice {
    MessageChoice::new(
        CANCEL,
        say(i18n, "plugins-cancel", &[]),
        MessageChoiceRole::Reject,
        is_default,
    )
}

fn bullets(heading: String, items: &[String]) -> String {
    let mut out = heading;
    for item in items {
        out.push_str("\n• ");
        out.push_str(item);
    }
    out
}

/// Where a reviewed plugin comes from.
pub(crate) enum Origin {
    File,
    Folder(PathBuf),
    Marketplace {
        signed_by: String,
        changelog: String,
    },
}

/// What the user is asked before a reviewed package or folder is installed.
pub(crate) struct InstallQuestion<'a> {
    pub review: &'a InstallReview,
    /// The reviewed manifest in the user's language.
    pub manifest: &'a Manifest,
    /// The manifest the user said yes to before.
    pub current: Option<&'a Manifest>,
    pub origin: &'a Origin,
    /// It is the update that waits for the user.
    pub held: bool,
}

impl InstallQuestion<'_> {
    fn is_dev(&self) -> bool {
        self.review.source == Source::Dev
    }

    fn title(&self) -> &'static str {
        match (self.is_dev(), self.review.change) {
            (true, Change::Install) => "plugins-load-dev-plugin",
            (true, _) => "plugins-reload-dev-plugin",
            (false, Change::Install) => "plugins-install-plugin",
            (false, Change::Update) => "plugins-update-plugin",
            (false, Change::Reinstall) => "plugins-reinstall-plugin",
            (false, Change::Downgrade) => "plugins-downgrade-plugin",
        }
    }

    fn text(&self, i18n: &I18n) -> String {
        let (name, version) = (self.manifest.name.as_str(), self.manifest.version.as_str());
        let installed = self.review.installed_version.as_str();
        match (self.is_dev(), self.review.change) {
            (true, Change::Install) => say(i18n, "plugins-load-from-its-folder", &[name, version]),
            (true, _) => say(i18n, "plugins-reload-from-its-folder", &[name, version]),
            (false, Change::Install) => say(i18n, "plugins-install-3654a168", &[name, version]),
            (false, Change::Update) => {
                say(i18n, "plugins-update-from-to", &[name, installed, version])
            }
            (false, Change::Reinstall) => say(i18n, "plugins-reinstall", &[name, version]),
            (false, Change::Downgrade) => {
                let id = "plugins-replace-with-the-older";
                say(i18n, id, &[name, installed, version])
            }
        }
    }

    fn shows_full_trust_warning(&self) -> bool {
        matches!(self.origin, Origin::Marketplace { .. }) && self.manifest.tier.is_full_trust()
    }

    fn trust(&self, i18n: &I18n) -> String {
        match self.origin {
            Origin::Folder(folder) => {
                let folder = folder.display().to_string();
                return say(i18n, "plugins-a-dev-plugin-runs-from", &[&folder]);
            }
            Origin::Marketplace { signed_by, .. } => {
                let checked = say(i18n, "plugins-signed-by-and-checked-against", &[signed_by]);
                if !self.shows_full_trust_warning() {
                    return checked;
                }
                let warning = say(i18n, "plugins-install-it-only-if-trusted", &[signed_by]);
                return format!("{warning}\n\n{checked}");
            }
            Origin::File => {}
        }
        let key = |key: Option<hikari_minisign::PublicKey>| key.map(|k| k.id_text());
        let signer = key(self.review.signer);
        let pinned = key(self.review.pinned).unwrap_or_default();
        match (self.review.needs_retrust, signer) {
            (true, Some(signer)) => {
                let id = "plugins-the-signing-key-changed-the";
                say(i18n, id, &[&pinned, &signer])
            }
            (true, None) => say(i18n, "plugins-this-package-isn-t-signed", &[&pinned]),
            (false, Some(signer)) => {
                say(i18n, "plugins-unverified-source-signed-by-key", &[&signer])
            }
            (false, None) => say(i18n, "plugins-unverified-the-package-isn-t", &[]),
        }
    }

    fn asks(&self, data_only: bool, i18n: &I18n) -> String {
        if data_only {
            let adds = contribution_lines(self.manifest, i18n);
            return if adds.is_empty() {
                String::new()
            } else {
                bullets(say(i18n, "plugins-what-it-adds", &[]), &adds)
            };
        }
        let lines = permission_lines(self.manifest, self.current, i18n);
        if lines.is_empty() {
            return say(i18n, "plugins-it-asks-for-no-permissions", &[]);
        }
        let asks_more = self
            .current
            .is_some_and(|current| permission_increase(current, self.manifest).any());
        if !asks_more {
            let lines: Vec<String> = lines.into_iter().map(|line| line.text).collect();
            return bullets(
                say(i18n, "plugins-it-asks-for-these-permissions", &[]),
                &lines,
            );
        }
        let heading = if self.is_dev() {
            say(i18n, "plugins-it-asks-for-more-than-29bb32b3", &[])
        } else {
            let id = "plugins-it-asks-for-more-than-8839cfad";
            say(i18n, id, &[&self.review.installed_version])
        };
        let lines: Vec<String> = lines
            .into_iter()
            .map(|line| {
                let tag = if line.added {
                    "plugins-new"
                } else {
                    "plugins-allowed-now"
                };
                format!("{} ({})", line.text, say(i18n, tag, &[]))
            })
            .collect();
        bullets(heading, &lines)
    }

    pub fn message(&self, i18n: &I18n) -> MessageBoxSpec {
        let retrust = self.review.needs_retrust;
        let data_only = self.manifest.data_only() && self.manifest.programs.is_empty();
        let warn = retrust || self.shows_full_trust_warning();
        let mut detail = vec![self.trust(i18n), self.asks(data_only, i18n)];
        if let Origin::Marketplace { changelog, .. } = self.origin
            && !changelog.is_empty()
        {
            let version = &self.manifest.version;
            let heading = say(i18n, "plugins-changes-in", &[version]);
            detail.push(format!("{heading}\n{changelog}"));
        }
        if !data_only {
            detail.push(say(i18n, "plugins-every-plugin-can-read-and", &[]));
        }
        detail.retain(|part| !part.is_empty());
        let title = say(i18n, self.title(), &[]);
        let accept = if retrust {
            say(i18n, "plugins-trust-and-install", &[])
        } else if self.shows_full_trust_warning() {
            say(i18n, "plugins-install-with-full-trust", &[])
        } else {
            title.clone()
        };
        let role = if warn {
            MessageChoiceRole::Destructive
        } else {
            MessageChoiceRole::Accept
        };
        let mut choices = vec![MessageChoice::new(INSTALL, accept, role, !warn)];
        if self.held {
            choices.push(MessageChoice::new(
                KEEP,
                say(i18n, "plugins-keep", &[&self.review.installed_version]),
                MessageChoiceRole::Accept,
                false,
            ));
        }
        choices.push(cancel(warn, i18n));
        MessageBoxSpec {
            title,
            text: self.text(i18n),
            detail: Some(detail.join("\n\n")),
            severity: if warn || self.manifest.tier.is_full_trust() {
                NoticeSeverity::Warning
            } else {
                NoticeSeverity::Question
            },
            choices,
            ..Default::default()
        }
    }
}

/// Asks whether to uninstall a plugin, and to keep its data when `has_data`.
pub(crate) fn uninstall_question(name: &str, has_data: bool, i18n: &I18n) -> MessageBoxSpec {
    let choice =
        |id: &str, label: &str, role| MessageChoice::new(id, say(i18n, label, &[]), role, false);
    let mut choices = Vec::new();
    if has_data {
        choices.push(choice(
            UNINSTALL,
            "plugins-uninstall-and-remove-its-data",
            MessageChoiceRole::Destructive,
        ));
        choices.push(choice(
            UNINSTALL_KEEP_DATA,
            "plugins-uninstall-keep-its-data",
            MessageChoiceRole::Accept,
        ));
    } else {
        choices.push(choice(
            UNINSTALL,
            "plugins-uninstall-65596b44",
            MessageChoiceRole::Destructive,
        ));
    }
    choices.push(cancel(true, i18n));
    MessageBoxSpec {
        title: say(i18n, "plugins-uninstall-plugin", &[]),
        text: say(i18n, "plugins-uninstall-75389a99", &[name]),
        detail: has_data.then(|| say(i18n, "plugins-it-has-saved-data-in", &[])),
        severity: NoticeSeverity::Warning,
        choices,
        ..Default::default()
    }
}

/// Asks whether to stop running a dev plugin. `overridden` is the installed version that runs again.
pub(crate) fn unload_question(
    name: &str,
    overridden: Option<&str>,
    has_data: bool,
    i18n: &I18n,
) -> MessageBoxSpec {
    let mut detail = overridden
        .map(|version| say(i18n, "plugins-the-installed-runs-again", &[version]) + " ")
        .unwrap_or_default();
    detail.push_str(&say(i18n, "plugins-its-folder-stays-as-it", &[]));
    let mut choices = vec![MessageChoice::new(
        UNINSTALL_KEEP_DATA,
        say(i18n, "plugins-unload-b54e1656", &[]),
        MessageChoiceRole::Accept,
        true,
    )];
    if has_data {
        choices.push(MessageChoice::new(
            UNINSTALL,
            say(i18n, "plugins-unload-and-remove-its-data", &[]),
            MessageChoiceRole::Destructive,
            false,
        ));
    }
    choices.push(cancel(false, i18n));
    MessageBoxSpec {
        title: say(i18n, "plugins-unload-dev-plugin", &[]),
        text: say(i18n, "plugins-unload-a440ee98", &[name]),
        detail: Some(detail),
        severity: NoticeSeverity::Question,
        choices,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use hikari_minisign::PublicKey;
    use hikari_plugin_protocol::manifest::parse_manifest;
    use hikari_plugin_runtime::package::Package;

    use super::*;

    fn manifest(version: &str, extra: &str) -> Manifest {
        let text = format!(
            r#"{{"id": "com.example.hello", "name": "Hello", "version": "{version}", "api": 1,
                "wasm": "plugin.wasm", "authors": ["Ana"]{extra}}}"#
        );
        parse_manifest(&text, 1).expect("a manifest")
    }

    fn review(manifest: &Manifest, signers: Option<(u8, u8)>) -> InstallReview {
        let key = |n: u8| PublicKey {
            id: [n; 8],
            key: [n; 32],
        };
        InstallReview {
            package: Package {
                manifest: manifest.clone(),
                files: Vec::new(),
            },
            change: Change::Update,
            installed_version: "1.0.0".to_owned(),
            signer: signers.map(|(signer, _)| key(signer)),
            pinned: signers.map(|(_, pinned)| key(pinned)),
            needs_retrust: signers.is_some_and(|(signer, pinned)| signer != pinned),
            source: Source::File,
        }
    }

    fn asked(next: &Manifest, current: &Manifest, signers: Option<(u8, u8)>) -> MessageBoxSpec {
        InstallQuestion {
            review: &review(next, signers),
            manifest: next,
            current: Some(current),
            origin: &Origin::File,
            held: false,
        }
        .message(&I18n::bundled())
    }

    #[test]
    fn an_update_says_what_is_new_and_a_changed_key_is_never_the_default() {
        let old = manifest("1.0.0", r#", "permissions": {"vcs.read": "To compare"}"#);
        let more = r#", "permissions": {"vcs.read": "To compare",
            "network": {"hosts": ["example.com"], "reason": "To look words up"}}"#;
        let next = manifest("1.1.0", more);

        let spec = asked(&next, &old, Some((1, 1)));
        assert_eq!(spec.text, "Update “Hello” from 1.0.0 to 1.1.0?");
        let detail = spec.detail.unwrap();
        assert!(detail.contains("Requests more permissions than 1.0.0\n"));
        assert!(detail.contains("• Connect to example.com: To look words up (New)"));
        assert!(detail.contains("To compare (allowed now)"));
        assert!(spec.choices[0].is_default);

        let spec = asked(&next, &next, Some((2, 1)));
        let detail = spec.detail.unwrap();
        assert!(detail.contains("Signing key changed from "));
        assert!(detail.contains("0101010101010101") && detail.contains("0202020202020202"));
        assert!(!detail.contains("(New)"));
        assert_eq!(spec.severity, NoticeSeverity::Warning);
        assert!(!spec.choices[0].is_default && spec.choices[0].is_danger_button());
        assert!(spec.choices[1].is_default);
    }

    #[test]
    fn a_plugin_without_code_still_shows_what_its_programs_may_do() {
        let text = r#"{"id": "com.example.typos", "name": "Typos", "version": "1.0.0", "api": 1,
            "authors": ["Ana"], "permissions": {"programs": "Finds typos"},
            "contributes": {"programs": [{"id": "typos", "title": "typos-lsp", "network": true,
                "platforms": {"linux-x64": {"path": "bin/typos"}}}]}}"#;
        let typos = parse_manifest(text, 1).expect("a manifest");
        let detail = asked(&typos, &typos, None).detail.unwrap();
        assert!(detail.contains("• Runs programs that come with it: typos-lsp: Finds typos"));
        assert!(detail.contains("• Connects to the internet"));
    }
}
