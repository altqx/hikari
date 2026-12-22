use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::channel::oneshot;
use gpui::{App, AsyncApp, Global};
use hikari_api::Caller;
use hikari_api::host::{PluginFile, PluginReview};
use hikari_api::registry::ApiResult;
use hikari_plugin_protocol::manifest::{Manifest, TrustTier};
use hikari_plugin_protocol::text::{catalog_in_files, localize};
use hikari_plugin_runtime::installer::{Change, InstallRefusal, InstallReview, Installer};
use hikari_plugin_runtime::package::PackageFile;
use hikari_plugin_runtime::package_file::{PackageOnDisk, PackageReadError, read_package};
use hikari_plugin_runtime::permission_text::permission_lines;
use hikari_plugins_ui::{install_reviewed, package_read_text, plugin_installer, refusal_text};
use hikari_shell::I18nHandle;
use serde_json::Value;

use super::{PluginReach, with_i18n, with_plugin_reach};

const LARGEST_AGENT_PACKAGE: u64 = 1024 * 1024;
const SHOWN_FILES: [&str; 8] = [
    ".lua", ".json", ".md", ".txt", ".html", ".css", ".js", ".mjs",
];

/// Packages whose review said that the signing key changed, by digest.
#[derive(Default)]
struct KnownKeyChanges(BTreeSet<String>);

impl Global for KnownKeyChanges {}

struct Wanted {
    package: PathBuf,
    approved: Option<String>,
}

/// Between the call that names a package and the one that answers with what came of it.
#[derive(Default)]
pub(super) struct PackageDesk {
    wanted: Option<Wanted>,
    done: Option<Result<PluginReview, String>>,
}

impl PackageDesk {
    pub(super) fn answer(
        &mut self,
        package: &str,
        approved: Option<&str>,
    ) -> Result<PluginReview, String> {
        self.done.take().unwrap_or_else(|| {
            self.wanted = Some(Wanted {
                package: PathBuf::from(package),
                approved: approved.map(str::to_owned),
            });
            Err(String::new())
        })
    }
}

pub(crate) fn is_about_package(operation: &str) -> bool {
    matches!(operation, "plugins.review" | "plugins.install")
}

/// Calls the API twice: to learn which package is meant, and to answer once the background has dealt with it.
pub(crate) async fn call_about_package(
    caller: Caller,
    operation: String,
    params: Value,
    cx: &mut AsyncApp,
) -> ApiResult {
    let mut desk = PackageDesk::default();
    let call = |desk: &mut PackageDesk, cx: &mut AsyncApp| {
        let reach = PluginReach {
            packages: Some(desk),
            ..PluginReach::default()
        };
        cx.update(|cx| {
            with_plugin_reach(cx, reach, |api, host| {
                api.call(host, &caller, &operation, &params)
            })
        })
    };
    let answer = call(&mut desk, cx);
    let Some(wanted) = desk.wanted.take() else {
        return answer;
    };
    desk.done = Some(carry_out(wanted, cx).await);
    call(&mut desk, cx)
}

enum Problem {
    TooLarge,
    Changed,
    Unreadable(PackageReadError),
    Refused(InstallRefusal),
}

fn say(id: &str, cx: &App) -> String {
    with_i18n(cx, |i18n| i18n.get(id).into_owned())
}

fn problem_text(problem: &Problem, package: &Path, cx: &App) -> String {
    match problem {
        Problem::TooLarge => say("plugins-the-package-is-larger-than", cx),
        Problem::Changed => say("plugins-the-package-changed-after-the", cx),
        Problem::Unreadable(error) => with_i18n(cx, |i18n| package_read_text(package, error, i18n)),
        Problem::Refused(refusal) => with_i18n(cx, |i18n| refusal_text(refusal, i18n)),
    }
}

fn read_and_review(
    installer: &Installer,
    wanted: &Wanted,
) -> Result<(PackageOnDisk, InstallReview), Problem> {
    if fs::metadata(&wanted.package).is_ok_and(|file| file.len() > LARGEST_AGENT_PACKAGE) {
        return Err(Problem::TooLarge);
    }
    let read = read_package(&wanted.package).map_err(Problem::Unreadable)?;
    if read.package.len() as u64 > LARGEST_AGENT_PACKAGE {
        return Err(Problem::TooLarge);
    }
    if wanted
        .approved
        .as_ref()
        .is_some_and(|digest| *digest != read.digest())
    {
        return Err(Problem::Changed);
    }
    let review = installer
        .review(&read.package, read.files.clone(), read.signature.as_deref())
        .map_err(Problem::Refused)?;
    Ok((read, review))
}

async fn carry_out(wanted: Wanted, cx: &mut AsyncApp) -> Result<PluginReview, String> {
    let installer = cx.update(|cx| {
        plugin_installer(cx).ok_or_else(|| say("plugins-plugins-need-a-user-folder", cx))
    })?;
    let (wanted, read) = cx
        .background_executor()
        .spawn(async move {
            let read = read_and_review(&installer, &wanted);
            (wanted, read)
        })
        .await;
    let (read, review) =
        read.map_err(|problem| cx.update(|cx| problem_text(&problem, &wanted.package, cx)))?;
    let told = cx.update(|cx| told(&review, &read, cx));
    let Some(approved) = wanted.approved else {
        if review.needs_retrust {
            let digest = told.digest.clone();
            cx.update(|cx| cx.default_global::<KnownKeyChanges>().0.insert(digest));
        }
        return Ok(told);
    };
    let (done, installed) = oneshot::channel();
    cx.update(|cx| {
        let retrusted = cx.default_global::<KnownKeyChanges>().0.contains(&approved);
        let tell = move |result, _: &mut App| {
            let _ = done.send(result);
        };
        install_reviewed(Arc::new(review), retrusted, tell, cx);
    });
    installed
        .await
        .unwrap_or_else(|_| Err("HikariSub is closing.".to_owned()))
        .map(|()| told)
}

fn change_name(change: Change) -> &'static str {
    match change {
        Change::Install => "install",
        Change::Update => "update",
        Change::Reinstall => "reinstall",
        Change::Downgrade => "downgrade",
    }
}

fn localized(manifest: &Manifest, files: &[PackageFile], cx: &App) -> Manifest {
    let mut manifest = manifest.clone();
    let locale = cx
        .try_global::<I18nHandle>()
        .map(|i18n| i18n.0.read(cx).locale().to_string())
        .unwrap_or_default();
    let texts: Vec<(String, Vec<u8>)> = files
        .iter()
        .filter(|file| file.path.starts_with("i18n/"))
        .map(|file| (file.path.clone(), file.data.clone()))
        .collect();
    if let (Ok(catalog), Ok(english)) = (
        catalog_in_files(&texts, &locale),
        catalog_in_files(&texts, ""),
    ) {
        localize(&mut manifest, &catalog, &english);
    }
    manifest
}

fn told(review: &InstallReview, read: &PackageOnDisk, cx: &App) -> PluginReview {
    let manifest = localized(&review.package.manifest, &read.files, cx);
    let permissions = with_i18n(cx, |i18n| permission_lines(&manifest, None, i18n));
    PluginReview {
        change: change_name(review.change).to_owned(),
        installed_version: review.installed_version.clone(),
        full_trust: manifest.tier == TrustTier::Unrestricted,
        needs_retrust: review.needs_retrust,
        key_id: review.signer.map(|key| key.id_text()).unwrap_or_default(),
        pinned_key_id: review.pinned.map(|key| key.id_text()).unwrap_or_default(),
        permissions: permissions.into_iter().map(|line| line.text).collect(),
        commands: manifest.commands.into_iter().map(|c| c.title).collect(),
        files: read
            .files
            .iter()
            .filter(|file| SHOWN_FILES.iter().any(|end| file.path.ends_with(end)))
            .map(|file| PluginFile {
                path: file.path.clone(),
                content: String::from_utf8_lossy(&file.data).into_owned(),
            })
            .collect(),
        digest: read.digest(),
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
    }
}
