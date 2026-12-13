#![forbid(unsafe_code)]

//! L0 update checks, release signature verification, update installation hand-off, and What's New.

pub mod about;
pub mod apply;
pub mod check;
pub mod checker;
pub mod dialogs;
pub mod installer;
pub mod markdown;
pub mod signature;
pub mod whats_new;

pub use about::{AboutModel, CreditColumnMetrics, CreditPerson, CreditRow, CreditsModel};
pub use apply::{
    ApplyEnv, DELETE, FILE_ADD_SUBDIRECTORY, FILE_APPEND_DATA, FILE_DELETE_CHILD,
    FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_WRITE_DATA, TreeEntry, WRITE_DAC, WRITE_OWNER,
    apply, command_line, is_protected, parse_windows_command_line, quote_windows_arg,
};
pub use check::{
    APPLY_BAD_ARGUMENTS, APPLY_FAILED, APPLY_MISMATCH, APPLY_NO_SUMS, APPLY_OK,
    APPLY_UPDATE_SWITCH, ApplyRequest, InstallCheck, MANIFEST_ASSET, MAX_CANDIDATES,
    MAX_MANIFEST_BYTES, MAX_PACKAGE_BYTES, MAX_SUMS_BYTES, MAX_WHATS_NEW, ManifestFields,
    ManifestPackageFields, ManifestResult, ManifestStatus, OfferKind, PluginTestArguments,
    ReleaseAsset, ReleaseEntry, ReleasePackages, SUMS_NAME, StartupArguments, UPDATE_DAY_SECS,
    UPDATE_WEEK_SECS, UpdateOffer, UpdatePackage, WhatsNewShown, WindowRequest,
    appimage_staging_path, asset_name_for, automatic_check_due, check_install_version,
    check_listed_sha256, choose_offer, dotted_version_at_least, download_deadline_ms,
    fallback_packages, find_newer_release, is_allowed_download_host, is_plain_windows_path,
    is_prerelease, is_release_version, is_sha256_hex, is_valid_asset_name, is_valid_url_tag,
    listed_sha256, manual_install_command, nsis_update_arguments, offered_to, package_kind_label,
    parse_apply_arguments, parse_startup_arguments, read_manifest, sums_url, update_candidates,
    update_copy_key, whats_new_copy_key, whats_new_releases, whats_new_shown, whats_new_since,
};
pub use checker::{BoxedStorage, CheckEvent, OfferInfo, UpdateChecker, UpdateFeed};
pub use dialogs::{
    SettingsUpdatesPageModel, UpdateAvailableDialogModel, UpdateDefaultAction,
    UpdateNoticeSeverity, UpdateToast, WhatsNewDialogModel, WhatsNewHomeLayout,
};
pub use installer::{
    DownloadOutcome, ExitAction, FetchError, InstallerState, LocalFileTransport, OpenUrlCallback,
    RevealCallback, UpdateEnvironment, UpdateInstaller, UpdateTransport,
};
pub use markdown::{is_web_link, render_markdown};
pub use signature::{
    MANIFEST_SIGNATURE_ASSET, RELEASE_KEYS, SignatureProblem, release_keys,
    release_signature_problem, release_trusted_comment, signature_problem_text,
};
pub use whats_new::{MAX_WHATS_NEW_CACHE_BYTES, ShownRelease, WhatsNew, WhatsNewState};

pub use hikari_package_info::{
    AurChannel, Codebase, PackageInfo, PackageKind, SemVer, aur_carries, aur_update_command,
    codebase_of_version, compare_semver, has_stable_only_option, is_newer_version,
    is_prerelease_tag, parse_aur_channel, parse_codebase, parse_package_kind, parse_semver,
    stable_only_for,
};
