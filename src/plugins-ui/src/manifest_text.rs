use std::path::Path;

use hikari_i18n::{FluentArgs, I18n};
use hikari_minisign::Refusal;
use hikari_plugin_protocol::manifest::{
    Confinement, Manifest, ManifestProblem, ManifestProblemKind, Program, ProgramDownload,
    permission_increase,
};
use hikari_plugin_runtime::installer::{InstallRefusal, InstallRefusalKind};
use hikari_plugin_runtime::package::{
    MAX_PACKAGE_FILES, PackageProblem, PackageProblemKind, this_platform,
};
use hikari_plugin_runtime::package_file::PackageReadError;

use crate::coordination::parse_url_authority;
use crate::wiring::PLUGIN_API_VERSION;

/// The text `id` with `args` as its `$arg1`, `$arg2`, ….
pub(crate) fn say(i18n: &I18n, id: &str, args: &[&str]) -> String {
    let mut fluent = FluentArgs::new();
    for (index, arg) in args.iter().enumerate() {
        fluent.set(format!("arg{}", index + 1), (*arg).to_owned());
    }
    i18n.format(id, &fluent)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PermissionLine {
    pub text: String,
    /// The installed version doesn't have it.
    pub added: bool,
}

fn download_here(program: &Program) -> Option<&ProgramDownload> {
    program.platforms.get(this_platform())?.download.as_ref()
}

fn host_of(url: &str) -> &str {
    url.split_once("://")
        .and_then(|(_, rest)| parse_url_authority(rest))
        .map_or(url, |(host, _)| host)
}

fn data_size(bytes: i64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.2} {}", UNITS[unit])
}

fn titles<'a>(titles: impl Iterator<Item = &'a String>) -> String {
    titles.map(String::as_str).collect::<Vec<_>>().join(", ")
}

/// What `next` may do, in qt-final's order, and which of it `current` may not.
pub(crate) fn permission_lines(
    next: &Manifest,
    current: Option<&Manifest>,
    i18n: &I18n,
) -> Vec<PermissionLine> {
    let more = current
        .map(|current| permission_increase(current, next))
        .unwrap_or_default();
    let asks_more = |uses: fn(&Program) -> bool| {
        next.programs
            .iter()
            .any(|p| uses(p) && more.program_ids.contains(&p.id))
    };
    let mut lines = Vec::new();
    let mut line = |added: bool, id: &str, args: &[&str]| {
        lines.push(PermissionLine {
            text: say(i18n, id, args),
            added,
        });
    };
    let asked = &next.permissions;
    if next.tier.is_full_trust() {
        line(more.unrestricted, "plugins-full-trust-it-may-show", &[]);
        if next.has_qml_panels() {
            line(
                more.unrestricted,
                "plugins-shows-its-own-panels-inside",
                &[],
            );
        }
    }
    if let Some(reason) = &asked.all_documents {
        line(
            more.all_documents,
            "plugins-read-and-edit-every-open",
            &[reason],
        );
    }
    if !asked.network_hosts.is_empty() {
        line(
            !more.network_hosts.is_empty(),
            "plugins-connect-to",
            &[&asked.network_hosts.join(", "), &asked.network_reason],
        );
    }
    if let Some(reason) = &asked.vcs_read {
        line(
            more.vcs_read,
            "plugins-read-the-branches-tags-and",
            &[reason],
        );
    }
    if let Some(reason) = &asked.vcs_write {
        line(more.vcs_write, "plugins-change-git-repositories", &[reason]);
    }
    if let Some(reason) = &asked.hosts {
        line(more.hosts, "plugins-use-git-sites", &[reason]);
    }
    if let Some(reason) = &asked.background {
        line(
            more.background,
            "plugins-works-in-the-background-while",
            &[reason],
        );
    }
    if let Some(reason) = &asked.programs {
        let added = more.programs || !more.program_ids.is_empty();
        if next.programs.is_empty() {
            let id = "plugins-runs-programs-that-come-with-253dd197";
            line(added, id, &[reason]);
        } else {
            let id = "plugins-runs-programs-that-come-with-0586728c";
            let programs = titles(next.programs.iter().map(|p| &p.title));
            line(added, id, &[&programs, reason]);
        }
    }
    for program in &next.programs {
        if let Some(download) = download_here(program) {
            let before = current
                .and_then(|current| current.program(&program.id))
                .and_then(download_here);
            let same = before.is_some_and(|b| b.url == download.url && b.sha256 == download.sha256);
            line(
                current.is_some() && !same,
                "plugins-downloads-from",
                &[
                    &program.title,
                    host_of(&download.url),
                    &data_size(download.size),
                ],
            );
        }
    }
    if next.programs.iter().any(|p| p.network) {
        line(
            asks_more(|p| p.network),
            "plugins-connects-to-the-internet",
            &[],
        );
    }
    let reads_files = |p: &Program| p.confinement == Confinement::LowIntegrity;
    if next.programs.iter().any(reads_files) {
        line(asks_more(reads_files), "plugins-can-read-your-files", &[]);
    }
    if let Some(reason) = &asked.presence {
        line(more.presence, "plugins-set-text-in-your-discord", &[reason]);
    }
    if !next.mcp_servers.is_empty() {
        line(
            !more.mcp_servers.is_empty(),
            "plugins-offers-mcp-servers-in-settings",
            &[&titles(next.mcp_servers.iter().map(|s| &s.title))],
        );
    }
    for folder in &asked.files {
        let id = if folder.writable {
            "plugins-ask-you-for-a-folder-e5a4d263"
        } else {
            "plugins-ask-you-for-a-folder-4e2cf5f0"
        };
        let added = more.files.contains(&folder.id);
        line(added, id, &[&folder.title, &folder.reason]);
    }
    lines
}

/// What the plugin adds to HikariSub.
pub(crate) fn contribution_lines(manifest: &Manifest, i18n: &I18n) -> Vec<String> {
    let command_title = |id: &str| {
        let command = manifest.commands.iter().find(|c| c.id == id);
        command.map_or(id, |c| c.title.as_str()).to_owned()
    };
    let titled = |id: &str, title: &String| say(i18n, id, &[title]);
    let commands = manifest
        .commands
        .iter()
        .map(|c| ("plugins-command", &c.title));
    let panels = manifest.panels.iter().map(|p| ("plugins-panel", &p.title));
    let items = manifest
        .status_items
        .iter()
        .map(|i| ("plugins-status-bar-item", &i.title));
    let themes = manifest
        .themes
        .iter()
        .map(|t| ("plugins-colour-theme", &t.title));
    let icon_themes = manifest
        .icon_themes
        .iter()
        .map(|t| ("plugins-icon-theme", &t.title));
    let shortcuts = manifest.keybindings.iter().map(|b| {
        let command = command_title(&b.command);
        say(i18n, "plugins-shortcut-for", &[&b.key, &command])
    });
    commands
        .chain(panels)
        .chain(items)
        .chain(themes)
        .chain(icon_themes)
        .map(|(id, title)| titled(id, title))
        .chain(shortcuts)
        .collect()
}

fn manifest_problem_text(problem: &ManifestProblem, i18n: &I18n) -> String {
    let at = if problem.at.is_empty() {
        "/"
    } else {
        &problem.at
    };
    let detail = problem.detail.as_str();
    match problem.kind {
        ManifestProblemKind::NotJson => say(i18n, "plugins-hikari-plugin-json-is-not", &[detail]),
        ManifestProblemKind::DuplicateId => say(
            i18n,
            "plugins-hikari-plugin-json-repeats-the",
            &[detail, at],
        ),
        ManifestProblemKind::NeedsNewerApi => say(
            i18n,
            "plugins-this-plugin-needs-hikari-api",
            &[
                &problem.needed_api.to_string(),
                &PLUGIN_API_VERSION.to_string(),
            ],
        ),
        ManifestProblemKind::NeedsNewerHikari => {
            let needed = problem.needed_hikari.map(|v| v.to_string());
            let needed = needed.unwrap_or_default();
            say(i18n, "plugins-it-needs-hikarisub-or-later", &[&needed])
        }
        ManifestProblemKind::UnknownCommand => {
            say(i18n, "plugins-hikari-plugin-json-names-the", &[detail, at])
        }
        ManifestProblemKind::DuplicateKey => say(
            i18n,
            "plugins-hikari-plugin-json-binds-twice",
            &[detail, at],
        ),
        ManifestProblemKind::Schema
        | ManifestProblemKind::BadDefault
        | ManifestProblemKind::QmlNeedsFullTrust => {
            say(i18n, "plugins-hikari-plugin-json-fails-the", &[at, detail])
        }
    }
}

pub(crate) fn package_problem_text(problem: &PackageProblem, i18n: &I18n) -> String {
    let (path, detail) = (problem.path.as_str(), problem.detail.as_str());
    match problem.kind {
        PackageProblemKind::NotAPackage => say(i18n, "plugins-the-file-is-not-a", &[]),
        PackageProblemKind::Link => say(i18n, "plugins-the-package-holds-a-link", &[path]),
        PackageProblemKind::TooLarge => say(
            i18n,
            "plugins-the-package-is-too-large",
            &[
                &MAX_PACKAGE_FILES.to_string(),
                &(problem.limit / (1024 * 1024)).to_string(),
            ],
        ),
        PackageProblemKind::BadPath => say(i18n, "plugins-the-package-holds-a-file", &[path]),
        PackageProblemKind::NoManifest => say(i18n, "plugins-the-package-has-no-hikari", &[]),
        PackageProblemKind::Manifest => match &problem.manifest {
            Some(manifest) => manifest_problem_text(manifest, i18n),
            None => say(i18n, "plugins-hikari-plugin-json-is-not", &[detail]),
        },
        PackageProblemKind::MissingMain => say(i18n, "plugins-the-package-lacks-its-main", &[path]),
        PackageProblemKind::MissingProgram => {
            say(i18n, "plugins-the-package-lacks-its-program", &[path])
        }
        PackageProblemKind::MainProgramUnavailable => {
            say(i18n, "plugins-the-plugin-is-the-program", &[path])
        }
        PackageProblemKind::Media => say(
            i18n,
            "plugins-the-package-breaks-the-media",
            &[path, detail],
        ),
        PackageProblemKind::MissingPanel => {
            say(i18n, "plugins-the-package-lacks-its-panel", &[path])
        }
        PackageProblemKind::QmlImport => say(
            i18n,
            "plugins-imports-which-plugin-panels-can",
            &[path, detail],
        ),
        PackageProblemKind::MissingContent => {
            say(i18n, "plugins-the-package-lacks-its-content", &[path])
        }
        PackageProblemKind::BadContent => {
            say(i18n, "plugins-the-package-s-content-file", &[path, detail])
        }
        PackageProblemKind::MissingText => say(
            i18n,
            "plugins-names-the-text-at-and",
            &[path, &format!("%{detail}%"), &problem.at],
        ),
    }
}

/// Why a package can't be installed.
pub fn refusal_text(refusal: &InstallRefusal, i18n: &I18n) -> String {
    match refusal.kind {
        InstallRefusalKind::Package => match &refusal.package {
            Some(problem) => package_problem_text(problem, i18n),
            None => say(i18n, "plugins-the-file-is-not-a", &[]),
        },
        InstallRefusalKind::Signature => {
            let id = match refusal.signature {
                Some(Refusal::UntrustedKey) => "plugins-the-package-is-signed-by",
                Some(Refusal::BadSignature) => "plugins-the-signature-doesn-t-match",
                _ => "plugins-the-minisig-file-beside-the",
            };
            say(i18n, id, &[])
        }
        InstallRefusalKind::SignedWithoutKey => {
            say(i18n, "plugins-the-package-has-a-signature", &[])
        }
        InstallRefusalKind::Registry => {
            say(i18n, "plugins-plugins-json-in-the-user", &[&refusal.detail])
        }
        InstallRefusalKind::Listing => {
            say(i18n, "plugins-the-download-isn-t-the", &[&refusal.detail])
        }
        InstallRefusalKind::NeedsNewerHikari => {
            let needed = refusal.needed_hikari.map(|v| v.to_string());
            let needed = needed.unwrap_or_default();
            say(i18n, "plugins-it-needs-hikarisub-or-later", &[&needed])
        }
        InstallRefusalKind::OldCode => say(i18n, "plugins-made-for-an-older-hikarisub", &[]),
    }
}

/// Why a package file can't be read.
pub fn package_read_text(file: &Path, error: &PackageReadError, i18n: &I18n) -> String {
    match error {
        PackageReadError::Unreadable => say(
            i18n,
            "plugins-hikarisub-can-t-read",
            &[&file.display().to_string()],
        ),
        PackageReadError::Package(problem) => package_problem_text(problem, i18n),
    }
}
