#![forbid(unsafe_code)]

//! Package kind, AUR channel, SemVer, and codebase metadata shared by `hikari-app`
//! (`--version`), packaging scripts, and update/crash subsystems.

use std::cmp::Ordering;
use std::env;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Parsed semantic version (core + optional prerelease; build metadata is validated and ignored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Option<String>,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_semver(self, other)
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Release lineage (`0.0.x` legacy vs `>= 0.1.0` current).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codebase {
    Legacy,
    /// Wire token `"qt"` in `hikarisub-update.json` and NSIS per ADR-0021 for `>= 0.1.0`.
    Current,
}

impl Codebase {
    /// Wire token used by `hikarisub-update.json` and `make-payload-nsh.py` (ADR-0021).
    pub const fn as_wire_token(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Current => "qt",
        }
    }
}

/// How this HikariSub copy was installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PackageKind {
    #[default]
    Portable,
    NsisUser,
    NsisMachine,
    AppImage,
    Deb,
    Rpm,
    Arch,
    Flatpak,
}

impl PackageKind {
    /// Marker token as printed by `--version` and recorded in `package-kind.txt`.
    pub const fn token(self, windows: bool) -> &'static str {
        match self {
            Self::NsisUser => "nsis-user",
            Self::NsisMachine => "nsis-machine",
            Self::AppImage => "appimage",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Arch => "arch",
            Self::Flatpak => "flatpak",
            Self::Portable => {
                if windows {
                    "portable-windows"
                } else {
                    "portable-linux"
                }
            }
        }
    }

    /// Key in `hikarisub-update.json`'s `packages` object, or `""` for externally updated kinds.
    pub const fn manifest_key(self, windows: bool) -> &'static str {
        match self {
            Self::NsisUser | Self::NsisMachine => "nsis",
            Self::Arch | Self::Flatpak => "",
            _ => self.token(windows),
        }
    }

    /// Whether the in-app updater installs updates for this package kind.
    pub const fn installs_updates(self) -> bool {
        !matches!(self, Self::Portable | Self::Arch | Self::Flatpak)
    }
}

/// AUR package track written into `aur-channel.txt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AurChannel {
    Stable,
    Beta,
}

/// Detected installation metadata for a running or staged executable directory.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PackageInfo {
    pub kind: PackageKind,
    pub app_image: Option<PathBuf>,
    pub aur_channel: Option<AurChannel>,
}

fn is_identifier_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-'
}

fn is_numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn has_leading_zero(s: &str) -> bool {
    s.len() > 1 && s.starts_with('0')
}

fn parse_core_number(s: &str) -> Option<u64> {
    if !is_numeric(s) || has_leading_zero(s) || s.len() > 18 {
        return None;
    }
    s.parse().ok()
}

fn valid_identifiers(s: &str, prerelease: bool) -> bool {
    for id in s.split('.') {
        if id.is_empty() || !id.bytes().all(is_identifier_byte) {
            return false;
        }
        if prerelease && is_numeric(id) && has_leading_zero(id) {
            return false;
        }
    }
    true
}

fn compare_identifiers(a: &str, b: &str) -> Ordering {
    let a_num = is_numeric(a);
    let b_num = is_numeric(b);
    match (a_num, b_num) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (true, true) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
        (false, false) => a.cmp(b),
    }
}

/// Parses a SemVer string with optional leading `v`/`V`, prerelease, and build metadata.
pub fn parse_semver(input: &str) -> Option<SemVer> {
    let mut text = input
        .strip_prefix('v')
        .or_else(|| input.strip_prefix('V'))
        .unwrap_or(input);

    if let Some((before, build)) = text.split_once('+') {
        if !valid_identifiers(build, false) {
            return None;
        }
        text = before;
    }

    let prerelease = if let Some((before, pre)) = text.split_once('-') {
        if !valid_identifiers(pre, true) {
            return None;
        }
        text = before;
        Some(pre.to_owned())
    } else {
        None
    };

    let mut parts = text.split('.');
    let major = parse_core_number(parts.next()?)?;
    let minor = parse_core_number(parts.next()?)?;
    let patch = parse_core_number(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }

    Some(SemVer {
        major,
        minor,
        patch,
        prerelease,
    })
}

/// Orders two parsed SemVer values per SemVer 2.0.0 precedence.
pub fn compare_semver(a: &SemVer, b: &SemVer) -> Ordering {
    let core = (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch));
    if core != Ordering::Equal {
        return core;
    }
    match (a.prerelease.as_deref(), b.prerelease.as_deref()) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(left), Some(right)) => {
            let mut l_iter = left.split('.');
            let mut r_iter = right.split('.');
            loop {
                match (l_iter.next(), r_iter.next()) {
                    (Some(l), Some(r)) => {
                        let ord = compare_identifiers(l, r);
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    (Some(_), None) => return Ordering::Greater,
                    (None, Some(_)) => return Ordering::Less,
                    (None, None) => return Ordering::Equal,
                }
            }
        }
    }
}

/// Returns true when both strings parse as SemVer and `candidate` is strictly newer than `current`.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some(newer), Some(installed)) => compare_semver(&newer, &installed) == Ordering::Greater,
        _ => false,
    }
}

/// Returns true when `tag` parses as SemVer and carries a prerelease suffix.
pub fn is_prerelease_tag(tag: &str) -> bool {
    parse_semver(tag).is_some_and(|v| v.prerelease.is_some())
}

/// Classifies a version by its major/minor core (`0.0.x` is `Legacy`, `>= 0.1.0` is `Current`).
pub fn codebase_of_version(version: &str) -> Option<Codebase> {
    let v = parse_semver(version)?;
    if v.major == 0 && v.minor == 0 {
        Some(Codebase::Legacy)
    } else {
        Some(Codebase::Current)
    }
}

/// Parses a manifest/installer codebase token (`"legacy"` or `"qt"`).
pub fn parse_codebase(name: &str) -> Option<Codebase> {
    match name {
        "legacy" => Some(Codebase::Legacy),
        "qt" => Some(Codebase::Current),
        _ => None,
    }
}

fn strip_single_line_ending(text: &str) -> &str {
    text.strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text)
}

/// Parses the contents of `package-kind.txt`.
pub fn parse_package_kind(marker: &str) -> Option<PackageKind> {
    match strip_single_line_ending(marker) {
        "nsis-user" => Some(PackageKind::NsisUser),
        "nsis-machine" => Some(PackageKind::NsisMachine),
        "appimage" => Some(PackageKind::AppImage),
        "deb" => Some(PackageKind::Deb),
        "rpm" => Some(PackageKind::Rpm),
        "arch" => Some(PackageKind::Arch),
        "flatpak" => Some(PackageKind::Flatpak),
        _ => None,
    }
}

/// Parses the contents of `aur-channel.txt`.
pub fn parse_aur_channel(content: &str) -> Option<AurChannel> {
    match strip_single_line_ending(content) {
        "stable" => Some(AurChannel::Stable),
        "beta" => Some(AurChannel::Beta),
        _ => None,
    }
}

/// Effective stable-only filter: AUR channel tracks override the user toggle.
pub const fn stable_only_for(option: bool, kind: PackageKind, channel: Option<AurChannel>) -> bool {
    match (kind, channel) {
        (PackageKind::Arch, Some(ch)) => matches!(ch, AurChannel::Stable),
        _ => option,
    }
}

/// Whether the user-facing stable-only update toggle applies to this installation.
pub const fn has_stable_only_option(kind: PackageKind, channel: Option<AurChannel>) -> bool {
    !matches!((kind, channel), (PackageKind::Arch, Some(_)))
}

/// Whether an AUR channel carries a release with the given prerelease flag.
pub const fn aur_carries(prerelease: bool, channel: Option<AurChannel>) -> bool {
    !prerelease || matches!(channel, Some(AurChannel::Beta))
}

/// Formats the AUR helper update command for an Arch installation.
pub fn aur_update_command(helper: &str, channel: Option<AurChannel>) -> String {
    let base = if helper.is_empty() { "yay" } else { helper };
    match channel {
        Some(AurChannel::Beta) => format!("{base} -Syu hikarisub-beta-bin"),
        Some(AurChannel::Stable) => format!("{base} -Syu hikarisub-stable-bin"),
        None => format!("{base} -Syu"),
    }
}

fn read_marker_file(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 64];
    let n = file.read(&mut buf).ok()?;
    std::str::from_utf8(&buf[..n]).ok().map(str::to_owned)
}

/// Detects the package kind from marker files in `exe_dir` and environment hints.
pub fn detect_package_kind(
    exe_dir: &Path,
    app_image_env: Option<&str>,
    flatpak_id_env: Option<&str>,
) -> PackageInfo {
    if let Some(marker) = read_marker_file(&exe_dir.join("package-kind.txt")) {
        let Some(kind) = parse_package_kind(&marker) else {
            return PackageInfo::default();
        };
        if kind == PackageKind::AppImage {
            let Some(raw_path) = app_image_env.filter(|s| !s.is_empty()) else {
                return PackageInfo::default();
            };
            let path = Path::new(raw_path);
            if !path.is_file() {
                return PackageInfo::default();
            }
            let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
            return PackageInfo {
                kind,
                app_image: Some(resolved),
                aur_channel: None,
            };
        }
        let aur_channel = if kind == PackageKind::Arch {
            read_marker_file(&exe_dir.join("aur-channel.txt"))
                .and_then(|content| parse_aur_channel(&content))
        } else {
            None
        };
        return PackageInfo {
            kind,
            app_image: None,
            aur_channel,
        };
    }

    if flatpak_id_env.is_some_and(|s| !s.is_empty()) {
        return PackageInfo {
            kind: PackageKind::Flatpak,
            app_image: None,
            aur_channel: None,
        };
    }

    PackageInfo::default()
}

/// Detects the package kind for the currently running executable.
pub fn detect_current_package_kind() -> PackageInfo {
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let app_image = env::var("APPIMAGE").ok();
    let flatpak_id = env::var("FLATPAK_ID").ok();
    match exe_dir {
        Some(dir) => detect_package_kind(&dir, app_image.as_deref(), flatpak_id.as_deref()),
        None => PackageInfo::default(),
    }
}

/// Joins the Cargo core version with an optional prerelease suffix (e.g. `beta.7`).
pub fn format_version(core: &str, suffix: Option<&str>) -> String {
    match suffix.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => format!("{core}-{s}"),
        None => core.to_owned(),
    }
}

/// Formats the single-line `--version` output expected by packaging tests.
pub fn format_version_line(version: &str, kind: PackageKind, windows: bool) -> String {
    format!("{version} ({})", kind.token(windows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, AtomicOrdering::Relaxed);
            let dir = env::temp_dir().join(format!(
                "hikari-package-info-{}-{tag}-{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    // parity: SemVer.ParsesAndOrdersLikeLegacy
    #[test]
    fn semver_parses_and_orders_like_legacy() {
        assert!(parse_semver("v1.2.3").is_some());
        assert_eq!(
            parse_semver("1.2.3-rc.1+build.5")
                .unwrap()
                .prerelease
                .as_deref(),
            Some("rc.1")
        );
        for bad in [
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.2.3-01",
            "1.2.3-",
            "1.2.3+",
            "x1.2.3",
            "v1.2.3-a..b",
        ] {
            assert!(parse_semver(bad).is_none(), "expected failure for {bad:?}");
        }
        assert!(is_newer_version("v0.0.2", "0.0.1-rc.1"));
        assert!(is_newer_version("0.0.1", "0.0.1-rc.1"));
        assert!(is_newer_version("0.0.1-rc.2", "0.0.1-rc.1"));
        assert!(is_newer_version("1.0.0-rc.10", "1.0.0-rc.9"));
        assert!(is_newer_version("1.0.0-beta", "1.0.0-alpha.1"));
        assert!(is_newer_version("1.0.0-alpha.1", "1.0.0-alpha"));
        assert!(is_newer_version("1.0.0-a", "1.0.0-1"));
        assert!(!is_newer_version("1.0.0+other", "1.0.0"));
        assert!(!is_newer_version("1.0.0.1", "0.0.1"));
        assert!(is_prerelease_tag("v1.2.0-rc.1"));
        assert!(!is_prerelease_tag("v1.2.0"));
    }

    // parity: UpdateCheck.CodebaseFollowsTheVersionCore
    #[test]
    fn codebase_follows_the_version_core() {
        assert_eq!(codebase_of_version("0.0.1"), Some(Codebase::Legacy));
        assert_eq!(codebase_of_version("v0.0.150-rc.2"), Some(Codebase::Legacy));
        assert_eq!(codebase_of_version("0.1.0-beta.2"), Some(Codebase::Current));
        assert_eq!(codebase_of_version("1.0.0"), Some(Codebase::Current));
        assert_eq!(codebase_of_version("1.0"), None);
        assert_eq!(parse_codebase("legacy"), Some(Codebase::Legacy));
        assert_eq!(parse_codebase("qt"), Some(Codebase::Current));
        assert_eq!(parse_codebase("Qt"), None);
        assert_eq!(Codebase::Legacy.as_wire_token(), "legacy");
        assert_eq!(Codebase::Current.as_wire_token(), "qt");
    }

    // parity: UpdateCheck.PackageKindMarker
    #[test]
    fn package_kind_marker() {
        assert_eq!(parse_package_kind("nsis-user"), Some(PackageKind::NsisUser));
        assert_eq!(
            parse_package_kind("nsis-machine\n"),
            Some(PackageKind::NsisMachine)
        );
        assert_eq!(
            parse_package_kind("appimage\r\n"),
            Some(PackageKind::AppImage)
        );
        assert_eq!(parse_package_kind("deb"), Some(PackageKind::Deb));
        assert_eq!(parse_package_kind("rpm\n"), Some(PackageKind::Rpm));
        assert_eq!(parse_package_kind("arch\n"), Some(PackageKind::Arch));
        assert_eq!(parse_package_kind("flatpak\n"), Some(PackageKind::Flatpak));
        for bad in [
            "",
            "\n",
            "deb\n\n",
            " deb",
            "DEB",
            "portable-linux",
            "arch extra",
        ] {
            assert_eq!(parse_package_kind(bad), None, "expected None for {bad:?}");
        }
        assert_eq!(PackageKind::Portable.token(true), "portable-windows");
        assert_eq!(PackageKind::Portable.token(false), "portable-linux");
        assert_eq!(PackageKind::Arch.token(false), "arch");
        assert_eq!(PackageKind::Flatpak.token(false), "flatpak");
        assert_eq!(PackageKind::NsisMachine.manifest_key(true), "nsis");
        assert_eq!(PackageKind::AppImage.manifest_key(false), "appimage");
        assert_eq!(PackageKind::Arch.manifest_key(false), "");
        assert_eq!(PackageKind::Flatpak.manifest_key(false), "");
        assert!(PackageKind::Rpm.installs_updates());
        assert!(!PackageKind::Arch.installs_updates());
        assert!(!PackageKind::Flatpak.installs_updates());
        assert!(!PackageKind::Portable.installs_updates());
    }

    #[test]
    fn aur_channel_rules() {
        assert_eq!(parse_aur_channel("beta\n"), Some(AurChannel::Beta));
        assert_eq!(parse_aur_channel("stable"), Some(AurChannel::Stable));
        assert_eq!(parse_aur_channel("stable\r\n"), Some(AurChannel::Stable));
        for bad in ["", "\n", "Beta", "beta\n\n", " beta", "arch"] {
            assert_eq!(parse_aur_channel(bad), None, "expected None for {bad:?}");
        }

        assert!(!stable_only_for(
            true,
            PackageKind::Arch,
            Some(AurChannel::Beta)
        ));
        assert!(stable_only_for(
            false,
            PackageKind::Arch,
            Some(AurChannel::Stable)
        ));
        assert!(stable_only_for(true, PackageKind::Arch, None));
        assert!(!stable_only_for(false, PackageKind::Arch, None));
        assert!(stable_only_for(
            true,
            PackageKind::Deb,
            Some(AurChannel::Beta)
        ));

        assert!(!has_stable_only_option(
            PackageKind::Arch,
            Some(AurChannel::Beta)
        ));
        assert!(!has_stable_only_option(
            PackageKind::Arch,
            Some(AurChannel::Stable)
        ));
        assert!(has_stable_only_option(PackageKind::Arch, None));
        assert!(has_stable_only_option(PackageKind::AppImage, None));

        assert!(aur_carries(false, Some(AurChannel::Stable)));
        assert!(aur_carries(true, Some(AurChannel::Beta)));
        assert!(!aur_carries(true, Some(AurChannel::Stable)));
        assert!(!aur_carries(true, None));
        assert!(aur_carries(false, None));

        assert_eq!(
            aur_update_command("yay", Some(AurChannel::Beta)),
            "yay -Syu hikarisub-beta-bin"
        );
        assert_eq!(
            aur_update_command("paru", Some(AurChannel::Stable)),
            "paru -Syu hikarisub-stable-bin"
        );
        assert_eq!(
            aur_update_command("", Some(AurChannel::Stable)),
            "yay -Syu hikarisub-stable-bin"
        );
        assert_eq!(aur_update_command("paru", None), "paru -Syu");
    }

    #[test]
    fn detects_package_kind_from_markers_and_env() {
        let tmp = TempDir::new("detect");
        assert_eq!(
            detect_package_kind(&tmp.0, None, None),
            PackageInfo {
                kind: PackageKind::Portable,
                app_image: None,
                aur_channel: None,
            }
        );

        assert_eq!(
            detect_package_kind(&tmp.0, None, Some("io.github.altqx.HikariSub")),
            PackageInfo {
                kind: PackageKind::Flatpak,
                app_image: None,
                aur_channel: None,
            }
        );

        fs::write(tmp.0.join("package-kind.txt"), "deb\n").unwrap();
        assert_eq!(
            detect_package_kind(&tmp.0, None, Some("io.github.altqx.HikariSub")).kind,
            PackageKind::Deb
        );

        fs::write(tmp.0.join("package-kind.txt"), "appimage\n").unwrap();
        assert_eq!(
            detect_package_kind(&tmp.0, None, None).kind,
            PackageKind::Portable
        );
        let img = tmp.0.join("HikariSub.AppImage");
        fs::write(&img, b"fake").unwrap();
        let info = detect_package_kind(&tmp.0, img.to_str(), None);
        assert_eq!(info.kind, PackageKind::AppImage);
        assert_eq!(info.app_image, Some(img.canonicalize().unwrap()));

        fs::write(tmp.0.join("package-kind.txt"), "arch\n").unwrap();
        fs::write(tmp.0.join("aur-channel.txt"), "beta\n").unwrap();
        let arch = detect_package_kind(&tmp.0, None, None);
        assert_eq!(arch.kind, PackageKind::Arch);
        assert_eq!(arch.aur_channel, Some(AurChannel::Beta));

        fs::write(tmp.0.join("package-kind.txt"), "flatpak\n").unwrap();
        assert_eq!(
            detect_package_kind(&tmp.0, None, None).kind,
            PackageKind::Flatpak
        );
    }

    #[test]
    fn formats_version_and_cli_line() {
        assert_eq!(format_version("0.1.0", None), "0.1.0");
        assert_eq!(format_version("0.1.0", Some("")), "0.1.0");
        assert_eq!(format_version("0.1.0", Some("beta.7")), "0.1.0-beta.7");
        assert_eq!(
            format_version_line("0.1.0-beta.7", PackageKind::AppImage, false),
            "0.1.0-beta.7 (appimage)"
        );
        assert_eq!(
            format_version_line("0.1.0", PackageKind::Portable, false),
            "0.1.0 (portable-linux)"
        );
        assert_eq!(
            format_version_line("0.1.0", PackageKind::Portable, true),
            "0.1.0 (portable-windows)"
        );
    }
}
