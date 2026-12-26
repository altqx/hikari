use hikari_package_info::{
    AurChannel, Codebase, PackageKind, SemVer, codebase_of_version, compare_semver,
    is_newer_version, is_prerelease_tag, parse_codebase, parse_semver,
};
use std::collections::BTreeMap;

/// Maximum number of candidate releases inspected in one update check.
pub const MAX_CANDIDATES: usize = 5;

/// Maximum number of releases shown in What's New; any remaining ones are counted.
pub const MAX_WHATS_NEW: usize = 10;

/// Filename of the signed update manifest attached to a GitHub release.
pub const MANIFEST_ASSET: &str = "hikarisub-update.json";

/// Maximum byte size accepted when reading a release manifest.
pub const MAX_MANIFEST_BYTES: i64 = 64 * 1024;

/// Maximum package download size accepted by the updater (1 GiB).
pub const MAX_PACKAGE_BYTES: i64 = 1_i64 << 30;

/// Filename of the release SHA-256 sums asset.
pub const SUMS_NAME: &str = "SHA256SUMS";

/// Maximum byte size accepted when reading `SHA256SUMS`.
pub const MAX_SUMS_BYTES: usize = 64 * 1024;

/// Exit code for a successful apply hand-off.
pub const APPLY_OK: i32 = 0;
/// Exit code when apply arguments or version checks fail.
pub const APPLY_BAD_ARGUMENTS: i32 = 2;
/// Exit code when the installer's SHA-256 does not match `SHA256SUMS`.
pub const APPLY_MISMATCH: i32 = 3;
/// Exit code when staging or launching the installer fails.
pub const APPLY_FAILED: i32 = 4;
/// Exit code when `SHA256SUMS` could not be fetched.
pub const APPLY_NO_SUMS: i32 = 6;

/// Command-line switch passed to the elevated Windows apply helper.
pub const APPLY_UPDATE_SWITCH: &str = "--hikari-apply-update";

/// Seconds in one day between automatic update checks.
pub const UPDATE_DAY_SECS: i64 = 24 * 60 * 60;

/// Seconds in one week for "Remind me in a week".
pub const UPDATE_WEEK_SECS: i64 = 7 * UPDATE_DAY_SECS;

const PACKAGE_KEYS: &[&str] = &[
    "nsis",
    "portable-windows",
    "nsis-windows-arm64",
    "portable-windows-arm64",
    "appimage",
    "deb",
    "rpm",
    "portable-linux",
    "appimage-linux-arm64",
    "deb-linux-arm64",
    "rpm-linux-arm64",
    "portable-linux-arm64",
];

const ALLOWED_DOWNLOAD_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// Window opening preference requested by `-n`/`--new-window` or `-r`/`--reuse-window`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowRequest {
    #[default]
    Default,
    New,
    Reuse,
}

/// Asset metadata parsed from a GitHub release listing.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ReleaseAsset {
    pub name: String,
    pub size: i64,
    pub digest: String,
}

/// Release metadata parsed from a GitHub release listing.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ReleaseEntry {
    pub tag: String,
    pub name: String,
    pub url: String,
    pub notes: String,
    pub draft: bool,
    pub prerelease: bool,
    pub assets: Vec<ReleaseAsset>,
    pub published: String,
}

/// Result of selecting What's New releases for display.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct WhatsNewShown {
    pub releases: Vec<ReleaseEntry>,
    pub more: usize,
}

/// Verified package metadata for one target platform/package kind.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct UpdatePackage {
    pub name: String,
    pub size: i64,
    pub sha256: String,
    pub min_os: String,
    pub min_glibc: String,
}

/// Packages available for a release, from either a signed manifest or release assets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleasePackages {
    pub codebase: Codebase,
    pub offer_to: Vec<Codebase>,
    pub packages: BTreeMap<String, UpdatePackage>,
    pub from_manifest: bool,
}

impl Default for ReleasePackages {
    fn default() -> Self {
        Self {
            codebase: Codebase::Current,
            offer_to: Vec::new(),
            packages: BTreeMap::new(),
            from_manifest: false,
        }
    }
}

/// Raw package fields extracted from a manifest JSON object.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ManifestPackageFields {
    pub name: Option<String>,
    pub sha256: Option<String>,
    pub min_os: Option<String>,
    pub min_glibc: Option<String>,
    pub size: Option<i64>,
}

/// Raw fields extracted from a manifest JSON document.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ManifestFields {
    pub schema: Option<i64>,
    pub version: Option<String>,
    pub codebase: Option<String>,
    pub offer_to: Option<Vec<String>>,
    pub packages: BTreeMap<String, ManifestPackageFields>,
    pub packages_is_object: bool,
}

/// Validation status of a parsed update manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestStatus {
    Valid,
    UnknownSchema,
    Invalid,
}

/// Output of [`read_manifest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestResult {
    pub status: ManifestStatus,
    pub packages: ReleasePackages,
}

impl Default for ManifestResult {
    fn default() -> Self {
        Self {
            status: ManifestStatus::Invalid,
            packages: ReleasePackages::default(),
        }
    }
}

/// How the updater offers a release to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OfferKind {
    Install,
    #[default]
    Notify,
    Requirement,
    Aur,
}

/// Selected offer for a release and package kind.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct UpdateOffer {
    pub kind: OfferKind,
    pub package: UpdatePackage,
    pub requirement: String,
    pub requirement_is_os: bool,
}

/// Result of checking a release version or SHA-256 against `SHA256SUMS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallCheck {
    Ok,
    BadVersion,
    NotListed,
    Mismatch,
}

/// Parsed arguments for `--hikari-apply-update`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ApplyRequest {
    pub version: String,
    pub file: String,
    pub pid: u32,
    pub relaunch: bool,
}

/// Parsed arguments for `--test-plugin`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginTestArguments {
    pub folder: String,
    pub script: String,
    pub document: String,
    pub step_timeout_ms: i32,
    pub json: bool,
    pub problem: String,
}

impl Default for PluginTestArguments {
    fn default() -> Self {
        Self {
            folder: String::new(),
            script: String::new(),
            document: String::new(),
            step_timeout_ms: 10_000,
            json: false,
            problem: String::new(),
        }
    }
}

/// Parsed application startup switches and remaining positional arguments.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct StartupArguments {
    pub print_version: bool,
    pub health_file: String,
    pub updated_from: String,
    pub export_docs: Option<String>,
    pub mcp: bool,
    pub mcp_channel: String,
    pub mcp_channel_url: String,
    pub window: WindowRequest,
    pub open_folder: bool,
    pub test_plugin: Option<PluginTestArguments>,
    pub rest: Vec<String>,
}

/// Returns whether an automatic check is due at `now`.
pub const fn automatic_check_due(auto_check: bool, now: i64, next_check: i64) -> bool {
    auto_check && now >= next_check
}

/// Returns whether `name` is a safe release asset filename.
pub fn is_valid_asset_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Returns whether `tag` is safe to embed in a release URL path segment.
pub fn is_valid_url_tag(tag: &str) -> bool {
    if tag.is_empty() || tag == "." || tag == ".." {
        return false;
    }
    tag.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'+'))
}

/// Returns the `hikarisub-update.json` `packages` key for `kind`, `windows`, and `arm64`.
pub const fn manifest_key_for_arch(kind: PackageKind, windows: bool, arm64: bool) -> &'static str {
    if !arm64 {
        return kind.manifest_key(windows);
    }
    match kind {
        PackageKind::NsisUser | PackageKind::NsisMachine => "nsis-windows-arm64",
        PackageKind::Portable => {
            if windows {
                "portable-windows-arm64"
            } else {
                "portable-linux-arm64"
            }
        }
        PackageKind::AppImage => "appimage-linux-arm64",
        PackageKind::Deb => "deb-linux-arm64",
        PackageKind::Rpm => "rpm-linux-arm64",
        PackageKind::Arch | PackageKind::Flatpak => "",
    }
}

/// Returns the expected release asset filename for `key` and `version` (without leading `v`).
pub fn asset_name_for(key: &str, version: &str) -> String {
    match key {
        "nsis" => format!("HikariSub-{version}-windows-x64-setup.exe"),
        "portable-windows" => format!("HikariSub-{version}-windows-x64.zip"),
        "nsis-windows-arm64" => format!("HikariSub-{version}-windows-arm64-setup.exe"),
        "portable-windows-arm64" => format!("HikariSub-{version}-windows-arm64.zip"),
        "appimage" => format!("HikariSub-{version}-linux-x86_64.AppImage"),
        "deb" => format!("hikarisub-{version}-linux-amd64.deb"),
        "rpm" => format!("hikarisub-{version}-linux-x86_64.rpm"),
        "portable-linux" => format!("hikarisub-{version}-linux-x86_64.tar.gz"),
        "appimage-linux-arm64" => format!("HikariSub-{version}-linux-aarch64.AppImage"),
        "deb-linux-arm64" => format!("hikarisub-{version}-linux-arm64.deb"),
        "rpm-linux-arm64" => format!("hikarisub-{version}-linux-aarch64.rpm"),
        "portable-linux-arm64" => format!("hikarisub-{version}-linux-aarch64.tar.gz"),
        _ => String::new(),
    }
}

/// Returns whether `host` is an allowed release asset download host (case-insensitive).
pub fn is_allowed_download_host(host: &str) -> bool {
    ALLOWED_DOWNLOAD_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
}

fn candidate_version(tag: &str) -> Option<SemVer> {
    if tag.len() < 2 || !tag.starts_with('v') || tag.contains('+') || !is_valid_url_tag(tag) {
        return None;
    }
    parse_semver(tag)
}

fn without_v(tag: &str) -> &str {
    tag.strip_prefix('v')
        .or_else(|| tag.strip_prefix('V'))
        .unwrap_or(tag)
}

/// Returns whether `release` is a prerelease by flag or by SemVer tag.
pub fn is_prerelease(release: &ReleaseEntry) -> bool {
    release.prerelease || is_prerelease_tag(&release.tag)
}

/// Selects non-draft releases newer than `current` matching the channel, sorted highest-first.
pub fn update_candidates(
    releases: &[ReleaseEntry],
    current: &str,
    stable_only: bool,
) -> Vec<ReleaseEntry> {
    let Some(installed) = parse_semver(current) else {
        return Vec::new();
    };
    let mut found: Vec<(SemVer, &ReleaseEntry)> = Vec::new();
    for release in releases {
        if release.draft || (stable_only && is_prerelease(release)) {
            continue;
        }
        let Some(version) = candidate_version(&release.tag) else {
            continue;
        };
        if compare_semver(&version, &installed) != std::cmp::Ordering::Greater {
            continue;
        }
        let seen = found
            .iter()
            .any(|(existing, _)| compare_semver(existing, &version) == std::cmp::Ordering::Equal);
        if !seen {
            found.push((version, release));
        }
    }
    found.sort_by(|a, b| compare_semver(&b.0, &a.0));
    found.into_iter().map(|(_, r)| r.clone()).collect()
}

/// Returns the highest update candidate newer than `current`, if any.
pub fn find_newer_release(
    releases: &[ReleaseEntry],
    current: &str,
    stable_only: bool,
) -> Option<ReleaseEntry> {
    update_candidates(releases, current, stable_only)
        .into_iter()
        .next()
}

/// Selects current-codebase releases after `since` up to `installed`, highest-first.
pub fn whats_new_releases(
    releases: &[ReleaseEntry],
    since: &str,
    installed: &str,
) -> Vec<ReleaseEntry> {
    let Some(top) = parse_semver(installed) else {
        return Vec::new();
    };
    let after = parse_semver(since).filter(|v| {
        codebase_of_version(since) == Some(Codebase::Current)
            && compare_semver(v, &top) == std::cmp::Ordering::Less
    });
    let mut found: Vec<(SemVer, &ReleaseEntry)> = Vec::new();
    for release in releases {
        if release.draft {
            continue;
        }
        let Some(version) = candidate_version(&release.tag) else {
            continue;
        };
        if codebase_of_version(without_v(&release.tag)) != Some(Codebase::Current) {
            continue;
        }
        let to_top = compare_semver(&version, &top);
        if to_top == std::cmp::Ordering::Greater {
            continue;
        }
        let in_range = match &after {
            Some(prev) => compare_semver(&version, prev) == std::cmp::Ordering::Greater,
            None => to_top == std::cmp::Ordering::Equal,
        };
        if !in_range {
            continue;
        }
        let seen = found
            .iter()
            .any(|(existing, _)| compare_semver(existing, &version) == std::cmp::Ordering::Equal);
        if !seen {
            found.push((version, release));
        }
    }
    found.sort_by(|a, b| compare_semver(&b.0, &a.0));
    found.into_iter().map(|(_, r)| r.clone()).collect()
}

/// Filters `releases` for the active update channel and caps the displayed list at [`MAX_WHATS_NEW`].
pub fn whats_new_shown(
    releases: &[ReleaseEntry],
    installed: &str,
    stable_only: bool,
) -> WhatsNewShown {
    let skip_prereleases = stable_only && !is_prerelease_tag(installed);
    let mut shown = WhatsNewShown::default();
    for release in releases {
        if skip_prereleases && is_prerelease(release) {
            continue;
        }
        if shown.releases.len() < MAX_WHATS_NEW {
            shown.releases.push(release.clone());
        } else {
            shown.more += 1;
        }
    }
    shown
}

/// Computes the previous version kept for What's New across restarts until the next update.
pub fn whats_new_since(last_run: &str, stored_since: &str, installed: &str) -> String {
    let since = if last_run == installed {
        stored_since
    } else {
        last_run
    };
    let (Some(after), Some(top)) = (parse_semver(since), parse_semver(installed)) else {
        return String::new();
    };
    if codebase_of_version(since) != Some(Codebase::Current)
        || compare_semver(&after, &top) != std::cmp::Ordering::Less
    {
        return String::new();
    }
    since.to_owned()
}

fn asset_named<'a>(release: &'a ReleaseEntry, name: &str) -> Option<&'a ReleaseAsset> {
    release.assets.iter().find(|a| a.name == name)
}

fn digest_hash(digest: &str) -> String {
    let Some(prefix) = digest.get(..7) else {
        return String::new();
    };
    if !prefix.eq_ignore_ascii_case("sha256:") {
        return String::new();
    }
    let hex = &digest[7..];
    if is_sha256_hex(hex) {
        hex.to_ascii_lowercase()
    } else {
        String::new()
    }
}

/// Validates manifest fields against `release` and cross-checks package digests with release assets.
pub fn read_manifest(fields: &ManifestFields, release: &ReleaseEntry) -> ManifestResult {
    let mut result = ManifestResult::default();
    let Some(schema) = fields.schema else {
        return result;
    };
    if schema != 1 {
        result.status = ManifestStatus::UnknownSchema;
        return result;
    }
    let version = without_v(&release.tag);
    let codebase = fields.codebase.as_deref().and_then(parse_codebase);
    if fields.version.as_deref() != Some(version)
        || codebase.is_none()
        || codebase_of_version(version) != codebase
    {
        return result;
    }
    let Some(offer_to) = &fields.offer_to else {
        return result;
    };
    if offer_to.is_empty() || !fields.packages_is_object {
        return result;
    }
    let mut out = ReleasePackages {
        codebase: codebase.unwrap(),
        offer_to: Vec::new(),
        packages: BTreeMap::new(),
        from_manifest: true,
    };
    for name in offer_to {
        let Some(target) = parse_codebase(name) else {
            return result;
        };
        if !out.offer_to.contains(&target) {
            out.offer_to.push(target);
        }
    }
    for &key in PACKAGE_KEYS {
        let Some(p) = fields.packages.get(key) else {
            continue;
        };
        let (Some(name), Some(sha), Some(size)) = (&p.name, &p.sha256, p.size) else {
            continue;
        };
        if *name != asset_name_for(key, version) || !is_sha256_hex(sha) || size <= 0 {
            continue;
        }
        let package = UpdatePackage {
            name: name.clone(),
            size,
            sha256: sha.to_ascii_lowercase(),
            min_os: p.min_os.clone().unwrap_or_default(),
            min_glibc: p.min_glibc.clone().unwrap_or_default(),
        };
        let Some(asset) = asset_named(release, &package.name) else {
            continue;
        };
        let digest = digest_hash(&asset.digest);
        if !digest.is_empty() && digest != package.sha256 {
            continue;
        }
        out.packages.insert(key.to_owned(), package);
    }
    result.packages = out;
    result.status = ManifestStatus::Valid;
    result
}

/// Builds fallback package metadata from a release's asset digests when no signed manifest is used.
pub fn fallback_packages(release: &ReleaseEntry) -> ReleasePackages {
    let version = without_v(&release.tag);
    let codebase = codebase_of_version(version).unwrap_or(Codebase::Current);
    let mut out = ReleasePackages {
        codebase,
        offer_to: vec![codebase],
        packages: BTreeMap::new(),
        from_manifest: false,
    };
    for &key in PACKAGE_KEYS {
        let expected_name = asset_name_for(key, version);
        let Some(asset) = asset_named(release, &expected_name) else {
            continue;
        };
        if asset.size <= 0 {
            continue;
        }
        let hash = digest_hash(&asset.digest);
        if hash.is_empty() {
            continue;
        }
        out.packages.insert(
            key.to_owned(),
            UpdatePackage {
                name: asset.name.clone(),
                size: asset.size,
                sha256: hash,
                min_os: String::new(),
                min_glibc: String::new(),
            },
        );
    }
    out
}

/// Returns whether `packages` is offered to `codebase`.
pub fn offered_to(packages: &ReleasePackages, codebase: Codebase) -> bool {
    packages.offer_to.contains(&codebase)
}

/// Chooses whether to install, notify, report an OS/glibc requirement, or show the AUR notice.
pub fn choose_offer(
    kind: PackageKind,
    windows: bool,
    packages: &ReleasePackages,
    os_version: &str,
    glibc_version: &str,
) -> UpdateOffer {
    choose_offer_for_arch(
        kind,
        windows,
        cfg!(target_arch = "aarch64"),
        packages,
        os_version,
        glibc_version,
    )
}

/// Chooses an update offer for the given CPU architecture (`arm64` vs x64).
pub fn choose_offer_for_arch(
    kind: PackageKind,
    windows: bool,
    arm64: bool,
    packages: &ReleasePackages,
    os_version: &str,
    glibc_version: &str,
) -> UpdateOffer {
    let mut offer = UpdateOffer::default();
    if kind == PackageKind::Arch {
        offer.kind = OfferKind::Aur;
        return offer;
    }
    if !kind.installs_updates() || !packages.from_manifest {
        return offer;
    }
    let key = manifest_key_for_arch(kind, windows, arm64);
    let Some(package) = packages.packages.get(key) else {
        return offer;
    };
    if !is_sha256_hex(&package.sha256)
        || package.size <= 0
        || package.size > MAX_PACKAGE_BYTES
        || !is_valid_asset_name(&package.name)
    {
        return offer;
    }
    offer.package = package.clone();
    let need = if windows {
        &package.min_os
    } else {
        &package.min_glibc
    };
    let have = if windows { os_version } else { glibc_version };
    if !dotted_version_at_least(have, need) {
        offer.kind = OfferKind::Requirement;
        offer.requirement = need.clone();
        offer.requirement_is_os = windows;
        return offer;
    }
    offer.kind = OfferKind::Install;
    offer
}

fn dotted_numbers(text: &str) -> Option<Vec<u64>> {
    let mut out = Vec::new();
    for part in text.split('.') {
        if part.is_empty() || part.len() > 9 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        out.push(part.parse::<u64>().ok()?);
    }
    Some(out)
}

/// Compares dotted numeric versions (`"10.0.17763"`, `"2.34"`), returning `true` when `have >= need`.
pub fn dotted_version_at_least(have: &str, need: &str) -> bool {
    if need.is_empty() {
        return true;
    }
    let (Some(a), Some(b)) = (dotted_numbers(have), dotted_numbers(need)) else {
        return false;
    };
    let len = a.len().max(b.len());
    for i in 0..len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    true
}

/// Computes the whole-download deadline in milliseconds: `max(10 min, size at 100 KiB/s)`.
pub fn download_deadline_ms(size: i64) -> i64 {
    const MINIMUM: i64 = 10 * 60 * 1000;
    let at_rate = if size > 0 {
        size / (100 * 1024) * 1000 + 1000
    } else {
        0
    };
    MINIMUM.max(at_rate)
}

/// Returns whether `text` is exactly 64 ASCII hexadecimal characters (either case).
pub fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Formats the silent NSIS installer update command line (`/D=` last and unquoted).
pub fn nsis_update_arguments(
    machine: bool,
    relaunch: bool,
    wait_pid: i64,
    install_dir: &str,
) -> String {
    let mut out = format!("/S /UPDATE /WAITPID={wait_pid}");
    if relaunch {
        out.push_str(" /RELAUNCH");
    }
    out.push_str(if machine {
        " /ALLUSERS"
    } else {
        " /CURRENTUSER"
    });
    out.push_str(" /D=");
    out.push_str(install_dir);
    out
}

/// Returns whether `version` is a release SemVer without leading `v` or build metadata (max 64 chars).
pub fn is_release_version(version: &str) -> bool {
    let bytes = version.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 64
        || !bytes[0].is_ascii_digit()
        || version.contains('+')
        || !is_valid_url_tag(version)
    {
        return false;
    }
    parse_semver(version).is_some()
}

/// Builds the fixed GitHub `SHA256SUMS` URL for `version`, or empty when `version` is invalid.
pub fn sums_url(version: &str) -> String {
    if !is_release_version(version) {
        return String::new();
    }
    format!("https://github.com/altqx/hikari/releases/download/v{version}/{SUMS_NAME}")
}

/// Extracts the unique lowercase SHA-256 digest listed for `name` in `SHA256SUMS`.
pub fn listed_sha256(sums: &str, name: &str) -> Option<String> {
    if sums.len() > MAX_SUMS_BYTES || name.is_empty() {
        return None;
    }
    let mut found: Option<&str> = None;
    let mut count = 0usize;
    for raw_line in sums.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let bytes = line.as_bytes();
        if bytes.len() < 66
            || bytes[64] != b' '
            || (bytes[65] != b' ' && bytes[65] != b'*')
            || &line[66..] != name
        {
            continue;
        }
        count += 1;
        found = Some(&line[..64]);
    }
    if count != 1 {
        return None;
    }
    let hex = found?;
    if !hex
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    Some(hex.to_owned())
}

/// Verifies that `version` is a valid release version strictly newer than `installed`.
pub fn check_install_version(version: &str, installed: &str) -> InstallCheck {
    if !is_release_version(version) || !is_newer_version(version, installed) {
        return InstallCheck::BadVersion;
    }
    InstallCheck::Ok
}

/// Compares `actual` against the unique digest listed for `name` in `sums`.
pub fn check_listed_sha256(sums: &str, name: &str, actual: &str) -> InstallCheck {
    let Some(expected) = listed_sha256(sums, name) else {
        return InstallCheck::NotListed;
    };
    if expected == actual {
        InstallCheck::Ok
    } else {
        InstallCheck::Mismatch
    }
}

/// Validates a plain absolute Windows drive path with no traversal, wildcards, streams, or trailing dots/spaces.
pub fn is_plain_windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.len() < 4
        || bytes.len() > 32_000
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || bytes[2] != b'\\'
    {
        return false;
    }
    for i in 4..=bytes.len() {
        if (i == bytes.len() || bytes[i] == b'\\') && (bytes[i - 1] == b'.' || bytes[i - 1] == b' ')
        {
            return false;
        }
    }
    for &c in &bytes[2..] {
        if c < 32 || matches!(c, b'"' | b'*' | b'?' | b'<' | b'>' | b'|' | b':' | b'/') {
            return false;
        }
    }
    true
}

/// Parses the 4 arguments following `--hikari-apply-update`: `<version> <file> <pid> <0|1>`.
pub fn parse_apply_arguments(arguments: &[&str]) -> Option<ApplyRequest> {
    if arguments.len() != 4 {
        return None;
    }
    let version = arguments[0];
    let file = arguments[1];
    if !is_release_version(version) || !is_plain_windows_path(file) {
        return None;
    }
    let pid_str = arguments[2];
    if pid_str.is_empty() || pid_str.len() > 10 || !pid_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let pid_u64: u64 = pid_str.parse().ok()?;
    if pid_u64 == 0 || pid_u64 > u64::from(u32::MAX) {
        return None;
    }
    let relaunch = match arguments[3] {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    Some(ApplyRequest {
        version: version.to_owned(),
        file: file.to_owned(),
        pid: pid_u64 as u32,
        relaunch,
    })
}

/// Computes the hidden staging path beside an AppImage, or empty when `app_image` is not an absolute file path.
pub fn appimage_staging_path(app_image: &str, version: &str) -> String {
    let Some(slash) = app_image.rfind('/') else {
        return String::new();
    };
    if !app_image.starts_with('/') || slash + 1 == app_image.len() {
        return String::new();
    }
    format!(
        "{}.{}.{}.update",
        &app_image[..=slash],
        &app_image[slash + 1..],
        version
    )
}

fn fnv1a_key(kind_token: &str, path: &str) -> String {
    let mut hash: u64 = 14_695_981_039_346_656_037;
    for byte in path.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    format!("{kind_token}-{hash:016x}")
}

/// Computes the per-copy cache key for update staging and marker files.
pub fn update_copy_key(kind_token: &str, app_image: &str) -> String {
    if kind_token != PackageKind::AppImage.token(false) {
        return kind_token.to_owned();
    }
    fnv1a_key(kind_token, app_image)
}

/// Computes the per-copy cache key for What's New history and cache files.
pub fn whats_new_copy_key(kind_token: &str, path: &str) -> String {
    if path.is_empty() {
        kind_token.to_owned()
    } else {
        fnv1a_key(kind_token, path)
    }
}

fn shell_safe(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'/' | b'.' | b'_' | b'-' | b'+' | b'~' | b',' | b':' | b'@' | b'%' | b'='
        )
}

fn shell_quote(text: &str) -> String {
    if !text.is_empty() && text.bytes().all(shell_safe) {
        return text.to_owned();
    }
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for ch in text.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

/// Formats the shell-quoted `sudo` command for installing a `.deb`/`.rpm` without `pkexec`.
pub fn manual_install_command(helper: &str, file: &str, version: &str) -> String {
    format!(
        "sudo {} install {} {}",
        shell_quote(helper),
        shell_quote(file),
        shell_quote(version)
    )
}

fn parse_plugin_test_arguments(arguments: &[&str], index: &mut usize) -> PluginTestArguments {
    let mut out = PluginTestArguments::default();
    let mut positional: Vec<&str> = Vec::new();
    while *index + 1 < arguments.len() {
        *index += 1;
        let arg = arguments[*index];
        match arg {
            "--document" => {
                if *index + 1 >= arguments.len() {
                    out.problem = "--document needs a value".to_owned();
                } else {
                    *index += 1;
                    out.document = arguments[*index].to_owned();
                }
            }
            "--timeout" => {
                if *index + 1 >= arguments.len() {
                    out.problem = "--timeout needs a value".to_owned();
                } else {
                    *index += 1;
                    let raw = arguments[*index];
                    match raw.parse::<i32>() {
                        Ok(ms) if ms > 0 => out.step_timeout_ms = ms,
                        _ => {
                            out.problem =
                                "--timeout needs a number of milliseconds above 0".to_owned();
                        }
                    }
                }
            }
            "--json" => out.json = true,
            other if other.starts_with("--") => {
                out.problem = format!("unknown option {other}");
            }
            other => positional.push(other),
        }
    }
    if positional.len() == 2 {
        out.folder = positional[0].to_owned();
        out.script = positional[1].to_owned();
    } else if out.problem.is_empty() {
        out.problem = "--test-plugin needs a plugin folder and a tests.jsonl file".to_owned();
    }
    out
}

/// Parses HikariSub's own command-line switches while leaving positional file arguments in `rest`.
pub fn parse_startup_arguments(arguments: &[&str]) -> StartupArguments {
    let mut out = StartupArguments::default();
    let mut i = 0;
    while i < arguments.len() {
        let arg = arguments[i];
        if arg == "--version" {
            out.print_version = true;
        } else if arg == "--mcp" {
            out.mcp = true;
        } else if arg == "--channel" && i + 1 < arguments.len() {
            i += 1;
            out.mcp_channel = arguments[i].to_owned();
        } else if arg == "--channel-url" && i + 1 < arguments.len() {
            i += 1;
            out.mcp_channel_url = arguments[i].to_owned();
        } else if arg == "--export-docs" {
            if i + 1 < arguments.len() {
                i += 1;
                out.export_docs = Some(arguments[i].to_owned());
            } else {
                out.export_docs = Some(String::new());
            }
        } else if let Some(dir) = arg.strip_prefix("--export-docs=") {
            out.export_docs = Some(dir.to_owned());
        } else if let Some(path) = arg.strip_prefix("--hikari-health=") {
            out.health_file = path.to_owned();
        } else if let Some(ver) = arg.strip_prefix("--hikari-updated-from=") {
            out.updated_from = ver.to_owned();
        } else if arg == "-n" || arg == "--new-window" {
            out.window = WindowRequest::New;
        } else if arg == "-r" || arg == "--reuse-window" {
            out.window = WindowRequest::Reuse;
        } else if arg == "--open-folder" {
            out.open_folder = true;
        } else if arg == "--test-plugin" {
            out.test_plugin = Some(parse_plugin_test_arguments(arguments, &mut i));
        } else {
            out.rest.push(arg.to_owned());
        }
        i += 1;
    }
    out
}

/// Human-readable package kind label shown in the About / version label.
pub const fn package_kind_label(kind: PackageKind) -> &'static str {
    match kind {
        PackageKind::Portable => "portable",
        PackageKind::NsisUser | PackageKind::NsisMachine => "installer",
        PackageKind::AppImage => "AppImage",
        PackageKind::Deb => "deb",
        PackageKind::Rpm => "rpm",
        PackageKind::Arch => "AUR",
        PackageKind::Flatpak => "Flatpak",
    }
}

/// Re-exports `AurChannel` so callers using `check` have the full package vocabulary.
pub type UpdateAurChannel = AurChannel;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arm64_manifest_entries_validate_and_select_offers() {
        let sha = "a".repeat(64);
        let version = "0.1.0-rc.1";
        let keys_and_assets = [
            (
                "nsis",
                format!("HikariSub-{version}-windows-x64-setup.exe"),
                Some("10.0.17763"),
                None,
            ),
            (
                "nsis-windows-arm64",
                format!("HikariSub-{version}-windows-arm64-setup.exe"),
                Some("10.0.22000"),
                None,
            ),
            (
                "portable-windows-arm64",
                format!("HikariSub-{version}-windows-arm64.zip"),
                Some("10.0.22000"),
                None,
            ),
            (
                "appimage-linux-arm64",
                format!("HikariSub-{version}-linux-aarch64.AppImage"),
                None,
                Some("2.34"),
            ),
            (
                "deb-linux-arm64",
                format!("hikarisub-{version}-linux-arm64.deb"),
                None,
                Some("2.34"),
            ),
            (
                "rpm-linux-arm64",
                format!("hikarisub-{version}-linux-aarch64.rpm"),
                None,
                Some("2.34"),
            ),
            (
                "portable-linux-arm64",
                format!("hikarisub-{version}-linux-aarch64.tar.gz"),
                None,
                Some("2.34"),
            ),
        ];

        let mut fields = ManifestFields {
            schema: Some(1),
            version: Some(version.to_owned()),
            codebase: Some("qt".to_owned()),
            offer_to: Some(vec!["qt".to_owned()]),
            packages: BTreeMap::new(),
            packages_is_object: true,
        };
        let mut release = ReleaseEntry {
            tag: format!("v{version}"),
            ..ReleaseEntry::default()
        };
        for (key, name, min_os, min_glibc) in &keys_and_assets {
            fields.packages.insert(
                (*key).to_owned(),
                ManifestPackageFields {
                    name: Some(name.clone()),
                    sha256: Some(sha.clone()),
                    min_os: min_os.map(str::to_owned),
                    min_glibc: min_glibc.map(str::to_owned),
                    size: Some(1024),
                },
            );
            release.assets.push(ReleaseAsset {
                name: name.clone(),
                size: 1024,
                digest: format!("sha256:{sha}"),
            });
        }

        let parsed = read_manifest(&fields, &release);
        assert_eq!(parsed.status, ManifestStatus::Valid);
        assert_eq!(parsed.packages.packages.len(), keys_and_assets.len());

        let win_arm64_ok = choose_offer_for_arch(
            PackageKind::NsisUser,
            true,
            true,
            &parsed.packages,
            "10.0.22631",
            "",
        );
        assert_eq!(win_arm64_ok.kind, OfferKind::Install);
        assert_eq!(
            win_arm64_ok.package.name,
            format!("HikariSub-{version}-windows-arm64-setup.exe")
        );

        let win_arm64_old = choose_offer_for_arch(
            PackageKind::NsisUser,
            true,
            true,
            &parsed.packages,
            "10.0.19045",
            "",
        );
        assert_eq!(win_arm64_old.kind, OfferKind::Requirement);
        assert_eq!(win_arm64_old.requirement, "10.0.22000");

        let linux_arm64_deb =
            choose_offer_for_arch(PackageKind::Deb, false, true, &parsed.packages, "", "2.39");
        assert_eq!(linux_arm64_deb.kind, OfferKind::Install);
        assert_eq!(
            linux_arm64_deb.package.name,
            format!("hikarisub-{version}-linux-arm64.deb")
        );

        let fallback = fallback_packages(&release);
        assert_eq!(fallback.packages.len(), keys_and_assets.len());
        assert_eq!(
            fallback.packages["rpm-linux-arm64"].name,
            format!("hikarisub-{version}-linux-aarch64.rpm")
        );
    }
}
