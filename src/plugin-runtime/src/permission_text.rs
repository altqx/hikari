use hikari_i18n::{FluentArgs, I18n};
use hikari_plugin_protocol::manifest::{
    Confinement, Manifest, Program, ProgramDownload, permission_increase,
};

use crate::package::this_platform;

fn say(i18n: &I18n, id: &str, args: &[&str]) -> String {
    let mut fluent = FluentArgs::new();
    for (index, arg) in args.iter().enumerate() {
        fluent.set(format!("arg{}", index + 1), (*arg).to_owned());
    }
    i18n.format(id, &fluent)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionLine {
    pub text: String,
    /// The installed version doesn't have it.
    pub added: bool,
}

fn download_here(program: &Program) -> Option<&ProgramDownload> {
    program.platforms.get(this_platform())?.download.as_ref()
}

fn host_of(url: &str) -> String {
    let host = url::Url::parse(url).ok();
    let host = host.and_then(|url| url.host_str().map(str::to_owned));
    host.unwrap_or_else(|| url.to_owned())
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
pub fn permission_lines(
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
                    &host_of(&download.url),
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
