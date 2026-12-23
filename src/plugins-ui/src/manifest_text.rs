use std::path::Path;

use hikari_i18n::{FluentArgs, I18n};
use hikari_minisign::Refusal;
use hikari_plugin_protocol::manifest::{ManifestProblem, ManifestProblemKind};
use hikari_plugin_runtime::installer::{InstallRefusal, InstallRefusalKind};
use hikari_plugin_runtime::package::{MAX_PACKAGE_FILES, PackageProblem, PackageProblemKind};
use hikari_plugin_runtime::package_file::PackageReadError;

use crate::wiring::PLUGIN_API_VERSION;

/// The text `id` with `args` as its `$arg1`, `$arg2`, ….
fn say(i18n: &I18n, id: &str, args: &[&str]) -> String {
    let mut fluent = FluentArgs::new();
    for (index, arg) in args.iter().enumerate() {
        fluent.set(format!("arg{}", index + 1), (*arg).to_owned());
    }
    i18n.format(id, &fluent)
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

fn package_problem_text(problem: &PackageProblem, i18n: &I18n) -> String {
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
