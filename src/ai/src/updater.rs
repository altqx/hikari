use flate2::read::{DeflateDecoder, GzDecoder};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const CHANNEL_TAG: &str = "ai-channel";
pub const CHANNEL_MANIFEST: &str = "hikari-ai-update.json";
pub const CHANNEL_SIGNATURE: &str = "hikari-ai-update.json.minisig";
pub const BUNDLE_ENTRY: &str = "hikari-ai.js";
pub const MAX_CHANNEL_MANIFEST_BYTES: u64 = 256 * 1024;
pub const MAX_RUNTIME_ASSET_BYTES: u64 = 256 << 20;
pub const MAX_BUNDLE_ASSET_BYTES: u64 = 64 << 20;
const MAX_EXECUTABLE_BYTES: u64 = 512 << 20;
const MAX_BUNDLE_UNPACKED_BYTES: u64 = 256 << 20;

pub const AGENT_CLIS: &[&str] = &["claude", "codex"];
const PLATFORMS: &[&str] = &["linux-x64", "windows-x64"];
const ALLOWED_BUNDLE_FILES: &[&str] = &[
    "hikari-ai.js",
    "hikari-ai.js.jsc",
    "hikari-ai-anthropic.js",
    "hikari-ai-anthropic.js.jsc",
    "hikari-ai-gemini.js",
    "hikari-ai-gemini.js.jsc",
    "hikari-ai-openai.js",
    "hikari-ai-openai.js.jsc",
];

pub fn sidecar_platform() -> &'static str {
    #[cfg(windows)]
    {
        "windows-x64"
    }
    #[cfg(not(windows))]
    {
        "linux-x64"
    }
}

pub fn runtime_executable_name() -> &'static str {
    #[cfg(windows)]
    {
        "hikari-ai-runtime.exe"
    }
    #[cfg(not(windows))]
    {
        "hikari-ai-runtime"
    }
}

pub fn runtime_asset_name(runtime: &str, platform: &str) -> String {
    format!("hikari-ai-runtime-{runtime}-{platform}.gz")
}

pub fn bundle_asset_name(version: &str) -> String {
    format!("hikari-ai-{version}.zip")
}

pub fn channel_tag(version: &str) -> String {
    format!("ai-v{version}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<String>,
}

fn parse_semver(text: &str) -> Option<SemVer> {
    let (core, pre_str) = match text.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (text, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let mut pre = Vec::new();
    if let Some(p) = pre_str {
        if p.is_empty() {
            return None;
        }
        for ident in p.split('.') {
            if ident.is_empty()
                || !ident
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return None;
            }
            pre.push(ident.to_owned());
        }
    }
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

fn is_version(text: &str) -> bool {
    parse_semver(text).is_some()
}

fn is_runtime_id(text: &str) -> bool {
    let Some((ver, hex)) = text.rsplit_once('-') else {
        return false;
    };
    let parts: Vec<&str> = ver.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && hex.len() == 8
        && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (parse_semver(a), parse_semver(b)) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(l), Some(r)) => {
            let core = (l.major, l.minor, l.patch).cmp(&(r.major, r.minor, r.patch));
            if core != Ordering::Equal {
                return core;
            }
            match (l.pre.is_empty(), r.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (la, rb) in l.pre.iter().zip(r.pre.iter()) {
                        let cmp = match (la.parse::<u64>(), rb.parse::<u64>()) {
                            (Ok(x), Ok(y)) => x.cmp(&y),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => la.cmp(rb),
                        };
                        if cmp != Ordering::Equal {
                            return cmp;
                        }
                    }
                    l.pre.len().cmp(&r.pre.len())
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelAsset {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarRelease {
    pub version: String,
    pub protocol: i32,
    pub required_api: i32,
    pub runtime: String,
    pub bundle: ChannelAsset,
    pub packages: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentCompat {
    pub minimum: String,
    pub broken: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Channel {
    pub version: String,
    pub runtimes: BTreeMap<String, BTreeMap<String, ChannelAsset>>,
    pub releases: Vec<SidecarRelease>,
    pub blocked: Vec<String>,
    pub agents: BTreeMap<String, AgentCompat>,
}

impl Channel {
    pub fn runtime_asset(&self, runtime: &str, platform: &str) -> Option<&ChannelAsset> {
        self.runtimes.get(runtime)?.get(platform)
    }
}

fn parse_asset(val: &Value, expected_name: &str, cap: u64) -> Option<ChannelAsset> {
    let obj = val.as_object()?;
    let name = obj.get("name")?.as_str()?.to_owned();
    let size = obj.get("size")?.as_u64()?;
    let sha256 = obj.get("sha256")?.as_str()?.to_owned();
    if name != expected_name || size == 0 || size > cap || !is_sha256_hex(&sha256) {
        return None;
    }
    Some(ChannelAsset { name, size, sha256 })
}

pub fn parse_channel(manifest: &[u8]) -> Option<Channel> {
    let root: Value = serde_json::from_slice(manifest).ok()?;
    let obj = root.as_object()?;
    if obj.get("schema").and_then(Value::as_i64) != Some(1) {
        return None;
    }
    let mut channel = Channel::default();

    let runtimes = obj.get("runtimes")?.as_object()?;
    for (runtime_id, plat_val) in runtimes {
        if !is_runtime_id(runtime_id) {
            return None;
        }
        let plats = plat_val.as_object()?;
        let mut by_platform = BTreeMap::new();
        for (plat, asset_val) in plats {
            if !PLATFORMS.contains(&plat.as_str()) {
                continue;
            }
            let expected = runtime_asset_name(runtime_id, plat);
            let asset = parse_asset(asset_val, &expected, MAX_RUNTIME_ASSET_BYTES)?;
            by_platform.insert(plat.clone(), asset);
        }
        if !by_platform.is_empty() {
            channel.runtimes.insert(runtime_id.clone(), by_platform);
        }
    }

    let releases_arr = obj.get("releases")?.as_array()?;
    for item in releases_arr {
        let entry = item.as_object()?;
        let version = entry.get("version")?.as_str()?.to_owned();
        let protocol = entry.get("protocol")?.as_i64()? as i32;
        let required_api = entry.get("required_api")?.as_i64()? as i32;
        let runtime = entry.get("runtime")?.as_str()?.to_owned();
        if !is_version(&version) || protocol <= 0 || required_api <= 0 || !is_runtime_id(&runtime) {
            return None;
        }
        let bundle = parse_asset(
            entry.get("bundle")?,
            &bundle_asset_name(&version),
            MAX_BUNDLE_ASSET_BYTES,
        )?;
        let mut packages = BTreeMap::new();
        if let Some(pkgs) = entry.get("packages").and_then(Value::as_object) {
            for (k, v) in pkgs {
                if let Some(s) = v.as_str() {
                    packages.insert(k.clone(), s.to_owned());
                }
            }
        }
        channel.releases.push(SidecarRelease {
            version,
            protocol,
            required_api,
            runtime,
            bundle,
            packages,
        });
    }
    if channel.releases.is_empty() {
        return None;
    }
    channel
        .releases
        .sort_by(|a, b| compare_versions(&b.version, &a.version));
    channel.version = channel.releases[0].version.clone();

    if let Some(manifest_ver) = obj.get("version").and_then(Value::as_str)
        && manifest_ver != channel.version
    {
        return None;
    }
    if let Some(blocked) = obj.get("blocked").and_then(Value::as_array) {
        for v in blocked {
            if let Some(s) = v.as_str()
                && is_version(s)
            {
                channel.blocked.push(s.to_owned());
            }
        }
    }
    if let Some(agents) = obj.get("agents").and_then(Value::as_object) {
        for &name in AGENT_CLIS {
            if let Some(entry) = agents.get(name).and_then(Value::as_object) {
                let minimum = entry
                    .get("minimum")
                    .and_then(Value::as_str)
                    .filter(|s| is_version(s))
                    .unwrap_or("")
                    .to_owned();
                let mut broken = Vec::new();
                if let Some(arr) = entry.get("broken").and_then(Value::as_array) {
                    for v in arr {
                        if let Some(s) = v.as_str()
                            && is_version(s)
                        {
                            broken.push(s.to_owned());
                        }
                    }
                }
                if !minimum.is_empty() || !broken.is_empty() {
                    channel
                        .agents
                        .insert(name.to_owned(), AgentCompat { minimum, broken });
                }
            }
        }
    }
    Some(channel)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidecarCompat {
    pub protocol: i32,
    pub api_version: i32,
}

pub fn runs(release: &SidecarRelease, compat: SidecarCompat) -> bool {
    release.protocol == compat.protocol && release.required_api <= compat.api_version
}

pub fn choose_release<'a>(
    channel: &'a Channel,
    compat: SidecarCompat,
    skipped: &[String],
    platform: &str,
) -> Option<&'a SidecarRelease> {
    channel.releases.iter().find(|r| {
        runs(r, compat)
            && !channel.blocked.iter().any(|b| b == &r.version)
            && !skipped.iter().any(|s| s == &r.version)
            && channel.runtime_asset(&r.runtime, platform).is_some()
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarDownloadError {
    Manifest,
    Signature,
    NoAsset,
    Network,
    Mismatch,
    Unpack,
    Disk,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarInstall {
    pub version: String,
    pub runtime: PathBuf,
    pub bundle: PathBuf,
    pub packages: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarRollback {
    pub version: String,
    pub to: String,
    pub reason: String,
    pub report_sent: bool,
}

#[derive(Debug, Clone)]
pub enum FetchOutcome {
    NotModified,
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
}

/// Transport seam for fetching channel manifests, signatures, and assets.
pub trait ChannelTransport: Send + Sync {
    fn fetch(
        &self,
        asset_name: &str,
        etag: Option<&str>,
        max_bytes: u64,
    ) -> Result<FetchOutcome, String>;
}

/// Manifest signature verification seam wired to minisign at L4.
pub trait ChannelVerifier: Send + Sync {
    fn verify_manifest(
        &self,
        manifest: &[u8],
        signature: &[u8],
        expected_tag: &str,
    ) -> Result<(), String>;
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Decompresses a gzip stream up to `MAX_EXECUTABLE_BYTES`.
pub fn gunzip_file(from: &Path, to: &Path) -> bool {
    let Ok(in_bytes) = fs::read(from) else {
        return false;
    };
    let mut decoder = GzDecoder::new(&in_bytes[..]);
    let mut out = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match decoder.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len() as u64 + n as u64 > MAX_EXECUTABLE_BYTES {
                    return false;
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(_) => return false,
        }
    }
    if out.is_empty() {
        return false;
    }
    if let Some(parent) = to.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let written = fs::write(to, &out).is_ok();
    #[cfg(unix)]
    if written {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(to, fs::Permissions::from_mode(0o755));
    }
    written
}

/// Strictly validates and unpacks a sidecar bundle ZIP containing only allowed JS/JSC files.
pub fn unzip_bundle(zip_bytes: &[u8], dest_dir: &Path) -> bool {
    let Some(entries) = parse_zip_entries(zip_bytes) else {
        return false;
    };
    let mut seen = BTreeSet::new();
    let mut total_size: u64 = 0;
    for entry in &entries {
        if !ALLOWED_BUNDLE_FILES.contains(&entry.name.as_str()) {
            return false;
        }
        if !seen.insert(entry.name.clone()) {
            return false;
        }
        total_size = total_size.saturating_add(entry.data.len() as u64);
        if total_size > MAX_BUNDLE_UNPACKED_BYTES {
            return false;
        }
    }
    if !seen.contains(BUNDLE_ENTRY) {
        return false;
    }
    if fs::create_dir_all(dest_dir).is_err() {
        return false;
    }
    for entry in entries {
        if fs::write(dest_dir.join(&entry.name), &entry.data).is_err() {
            return false;
        }
    }
    true
}

struct ZipEntry {
    name: String,
    data: Vec<u8>,
}

fn le_u16(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(off..off + 2)?.try_into().ok()?))
}

fn le_u32(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(data);
    c.sum()
}

fn parse_zip_entries(bytes: &[u8]) -> Option<Vec<ZipEntry>> {
    if bytes.len() < 22 {
        return None;
    }
    let search_start = bytes.len().saturating_sub(65557);
    let mut eocd = None;
    for i in (search_start..=bytes.len() - 22).rev() {
        if bytes[i..i + 4] == [0x50, 0x4b, 0x05, 0x06] {
            eocd = Some(i);
            break;
        }
    }
    let eocd_off = eocd?;
    const MAX_ZIP_ENTRIES: usize = 4096;
    let entry_count = le_u16(bytes, eocd_off + 10)? as usize;
    let cd_size = le_u32(bytes, eocd_off + 12)? as usize;
    let cd_off = le_u32(bytes, eocd_off + 16)? as usize;
    if cd_off.checked_add(cd_size)? > eocd_off {
        return None;
    }
    if entry_count > (cd_size / 46).min(MAX_ZIP_ENTRIES) {
        return None;
    }

    let mut pos = cd_off;
    let mut total_unpacked: u64 = 0;
    let mut out = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        if bytes.get(pos..pos + 4)? != [0x50, 0x4b, 0x01, 0x02] {
            return None;
        }
        let method = le_u16(bytes, pos + 10)?;
        let expected_crc = le_u32(bytes, pos + 16)?;
        let comp_size = le_u32(bytes, pos + 20)? as usize;
        let uncomp_size = le_u32(bytes, pos + 24)? as usize;
        let name_len = le_u16(bytes, pos + 28)? as usize;
        let extra_len = le_u16(bytes, pos + 30)? as usize;
        let comment_len = le_u16(bytes, pos + 32)? as usize;
        let local_off = le_u32(bytes, pos + 42)? as usize;

        let name_bytes = bytes.get(pos + 46..pos + 46 + name_len)?;
        let name = std::str::from_utf8(name_bytes).ok()?.to_owned();
        pos = pos + 46 + name_len + extra_len + comment_len;

        if bytes.get(local_off..local_off + 4)? != [0x50, 0x4b, 0x03, 0x04] {
            return None;
        }
        let l_name_len = le_u16(bytes, local_off + 26)? as usize;
        let l_extra_len = le_u16(bytes, local_off + 28)? as usize;
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        let comp_data = bytes.get(data_start..data_start.checked_add(comp_size)?)?;

        let remaining_budget = MAX_BUNDLE_UNPACKED_BYTES.checked_sub(total_unpacked)?;
        if uncomp_size as u64 > remaining_budget {
            return None;
        }
        let data = match method {
            0 => comp_data.to_vec(),
            8 => {
                let dec = DeflateDecoder::new(comp_data);
                let mut buf = Vec::with_capacity(uncomp_size.min(64 * 1024));
                dec.take(remaining_budget.saturating_add(1))
                    .read_to_end(&mut buf)
                    .ok()?;
                buf
            }
            _ => return None,
        };
        if data.len() != uncomp_size || crc32(&data) != expected_crc {
            return None;
        }
        total_unpacked = total_unpacked.checked_add(data.len() as u64)?;
        out.push(ZipEntry { name, data });
    }
    Some(out)
}

/// Manages versioned AI sidecar installs, staged upgrades, rollbacks, and manifest verification.
pub struct AiSidecarUpdater {
    root: PathBuf,
    compat: SidecarCompat,
    platform: String,
    transport: Arc<dyn ChannelTransport>,
    verifier: Arc<dyn ChannelVerifier>,
    current: String,
    previous: String,
    staged: String,
    skipped: Vec<String>,
    blocked: Vec<String>,
    seen: String,
    available: String,
    available_bytes: u64,
    newer_needs_app: bool,
    agents: BTreeMap<String, AgentCompat>,
    rollback: Option<SidecarRollback>,
    etag: Option<String>,
    release_meta: BTreeMap<String, (String, BTreeMap<String, String>)>,
}

impl AiSidecarUpdater {
    pub fn new(
        root: impl Into<PathBuf>,
        compat: SidecarCompat,
        transport: Arc<dyn ChannelTransport>,
        verifier: Arc<dyn ChannelVerifier>,
    ) -> Self {
        let mut updater = Self {
            root: root.into(),
            compat,
            platform: sidecar_platform().to_owned(),
            transport,
            verifier,
            current: String::new(),
            previous: String::new(),
            staged: String::new(),
            skipped: Vec::new(),
            blocked: Vec::new(),
            seen: String::new(),
            available: String::new(),
            available_bytes: 0,
            newer_needs_app: false,
            agents: BTreeMap::new(),
            rollback: None,
            etag: None,
            release_meta: BTreeMap::new(),
        };
        updater.load();
        updater
    }

    pub fn current(&self) -> Option<SidecarInstall> {
        if self.usable(&self.current) {
            return self.installation(&self.current);
        }
        if self.usable(&self.previous) {
            return self.installation(&self.previous);
        }
        None
    }

    pub fn staged(&self) -> Option<SidecarInstall> {
        if self.usable(&self.staged) {
            self.installation(&self.staged)
        } else {
            None
        }
    }

    pub fn previous(&self) -> &str {
        &self.previous
    }

    pub fn available(&self) -> &str {
        &self.available
    }

    pub fn available_bytes(&self) -> u64 {
        self.available_bytes
    }

    pub fn newer_needs_app(&self) -> bool {
        self.newer_needs_app
    }

    pub fn agent_compat(&self) -> &BTreeMap<String, AgentCompat> {
        &self.agents
    }

    pub fn rollback(&self) -> Option<&SidecarRollback> {
        self.rollback.as_ref()
    }

    pub fn set_rollback(&mut self, rollback: Option<SidecarRollback>) {
        self.rollback = rollback;
        self.save();
    }

    pub fn describe(&mut self) -> Result<u64, SidecarDownloadError> {
        let channel = self.fetch_verified_channel(false)?.expect("fresh manifest");
        let chosen = choose_release(&channel, self.compat, &self.skipped, &self.platform)
            .ok_or(SidecarDownloadError::NoAsset)?;
        Ok(self.download_size_for(&channel, chosen))
    }

    pub fn install(&mut self) -> Result<SidecarInstall, SidecarDownloadError> {
        let channel = self.fetch_verified_channel(false)?.expect("fresh manifest");
        let chosen = choose_release(&channel, self.compat, &self.skipped, &self.platform)
            .ok_or(SidecarDownloadError::NoAsset)?
            .clone();
        self.download_and_unpack(&channel, &chosen)?;
        if !self.current.is_empty() && self.current != chosen.version {
            self.previous = self.current.clone();
        }
        self.current = chosen.version.clone();
        self.staged.clear();
        self.remove_legacy_layout();
        self.prune();
        self.save();
        self.installation(&chosen.version)
            .ok_or(SidecarDownloadError::Disk)
    }

    pub fn check(&mut self, download: bool) -> Result<Option<String>, SidecarDownloadError> {
        let Some(channel) = self.fetch_verified_channel(true)? else {
            return Ok(None);
        };
        let chosen = choose_release(&channel, self.compat, &self.skipped, &self.platform).cloned();
        let newest = &channel.releases[0];
        self.newer_needs_app = !runs(newest, self.compat);

        let Some(chosen) = chosen else {
            self.available.clear();
            self.available_bytes = 0;
            self.save();
            return Ok(None);
        };

        let cur_ver = self.current().map(|c| c.version).unwrap_or_default();
        if !cur_ver.is_empty()
            && compare_versions(&chosen.version, &cur_ver) <= std::cmp::Ordering::Equal
        {
            self.available.clear();
            self.available_bytes = 0;
            self.save();
            return Ok(None);
        }

        self.available = chosen.version.clone();
        self.available_bytes = self.download_size_for(&channel, &chosen);
        if !download {
            self.save();
            return Ok(None);
        }

        self.download_and_unpack(&channel, &chosen)?;
        self.staged = chosen.version.clone();
        self.prune();
        self.save();
        Ok(Some(chosen.version))
    }

    pub fn switch_to_staged(&mut self) -> bool {
        if self.staged.is_empty() || !self.usable(&self.staged) {
            return false;
        }
        if !self.current.is_empty() && self.current != self.staged {
            self.previous = self.current.clone();
        }
        self.current = std::mem::take(&mut self.staged);
        self.prune();
        self.save();
        true
    }

    pub fn reject(&mut self, version: &str) {
        if !self.skipped.iter().any(|s| s == version) {
            self.skipped.push(version.to_owned());
        }
        if self.staged == version {
            self.staged.clear();
        }
        if self.current == version {
            self.current = std::mem::take(&mut self.previous);
        }
        self.save();
    }

    fn fetch_verified_channel(
        &mut self,
        conditional: bool,
    ) -> Result<Option<Channel>, SidecarDownloadError> {
        let etag = if conditional {
            self.etag.as_deref()
        } else {
            None
        };
        let (manifest_bytes, new_etag) =
            match self
                .transport
                .fetch(CHANNEL_MANIFEST, etag, MAX_CHANNEL_MANIFEST_BYTES)
            {
                Ok(FetchOutcome::NotModified) => return Ok(None),
                Ok(FetchOutcome::Body { bytes, etag }) => (bytes, etag),
                Err(_) => return Err(SidecarDownloadError::Manifest),
            };
        let sig_bytes = match self.transport.fetch(CHANNEL_SIGNATURE, None, 16 * 1024) {
            Ok(FetchOutcome::Body { bytes, .. }) => bytes,
            _ => return Err(SidecarDownloadError::Signature),
        };
        let channel = parse_channel(&manifest_bytes).ok_or(SidecarDownloadError::Signature)?;
        if !self.seen.is_empty()
            && compare_versions(&channel.version, &self.seen) == std::cmp::Ordering::Less
        {
            return Err(SidecarDownloadError::Signature);
        }
        let expected_tag = channel_tag(&channel.version);
        self.verifier
            .verify_manifest(&manifest_bytes, &sig_bytes, &expected_tag)
            .map_err(|_| SidecarDownloadError::Signature)?;

        self.seen = channel.version.clone();
        self.blocked = channel.blocked.clone();
        self.agents = channel.agents.clone();
        self.etag = new_etag;
        self.newer_needs_app = !runs(&channel.releases[0], self.compat);
        self.save();
        Ok(Some(channel))
    }

    fn download_size_for(&self, channel: &Channel, release: &SidecarRelease) -> u64 {
        let mut total = release.bundle.size;
        if !self.runtime_exe_path(&release.runtime).is_file()
            && let Some(rt) = channel.runtime_asset(&release.runtime, &self.platform)
        {
            total += rt.size;
        }
        total
    }

    fn download_and_unpack(
        &mut self,
        channel: &Channel,
        release: &SidecarRelease,
    ) -> Result<(), SidecarDownloadError> {
        let rt_exe = self.runtime_exe_path(&release.runtime);
        if !rt_exe.is_file() {
            let rt_asset = channel
                .runtime_asset(&release.runtime, &self.platform)
                .ok_or(SidecarDownloadError::NoAsset)?;
            let bytes = self.fetch_verified_asset(rt_asset)?;
            let part = self.root.join("runtime.part");
            let _ = fs::create_dir_all(&self.root);
            if fs::write(&part, &bytes).is_err() {
                let _ = fs::remove_file(&part);
                return Err(SidecarDownloadError::Disk);
            }
            let rt_tmp = self.runtime_dir(&release.runtime).with_extension("tmp");
            let _ = fs::remove_dir_all(&rt_tmp);
            let ok = gunzip_file(&part, &rt_tmp.join(runtime_executable_name()));
            let _ = fs::remove_file(&part);
            if !ok {
                let _ = fs::remove_dir_all(&rt_tmp);
                return Err(SidecarDownloadError::Unpack);
            }
            let rt_dir = self.runtime_dir(&release.runtime);
            let _ = fs::remove_dir_all(&rt_dir);
            if let Some(p) = rt_dir.parent() {
                let _ = fs::create_dir_all(p);
            }
            if fs::rename(&rt_tmp, &rt_dir).is_err() {
                let _ = fs::remove_dir_all(&rt_tmp);
                return Err(SidecarDownloadError::Disk);
            }
        }

        let bundle_bytes = self.fetch_verified_asset(&release.bundle)?;
        let b_tmp = self.bundle_dir(&release.version).with_extension("tmp");
        let _ = fs::remove_dir_all(&b_tmp);
        if !unzip_bundle(&bundle_bytes, &b_tmp) {
            let _ = fs::remove_dir_all(&b_tmp);
            return Err(SidecarDownloadError::Unpack);
        }
        let b_dir = self.bundle_dir(&release.version);
        let _ = fs::remove_dir_all(&b_dir);
        if let Some(p) = b_dir.parent() {
            let _ = fs::create_dir_all(p);
        }
        if fs::rename(&b_tmp, &b_dir).is_err() {
            let _ = fs::remove_dir_all(&b_tmp);
            return Err(SidecarDownloadError::Disk);
        }
        self.release_meta.insert(
            release.version.clone(),
            (release.runtime.clone(), release.packages.clone()),
        );
        Ok(())
    }

    fn fetch_verified_asset(&self, asset: &ChannelAsset) -> Result<Vec<u8>, SidecarDownloadError> {
        let outcome = self
            .transport
            .fetch(&asset.name, None, asset.size.saturating_add(1))
            .map_err(|_| SidecarDownloadError::Network)?;
        let FetchOutcome::Body { bytes, .. } = outcome else {
            return Err(SidecarDownloadError::Network);
        };
        if bytes.len() as u64 != asset.size || sha256_hex(&bytes) != asset.sha256 {
            return Err(SidecarDownloadError::Mismatch);
        }
        Ok(bytes)
    }

    fn bundle_dir(&self, version: &str) -> PathBuf {
        self.root.join("bundle").join(version)
    }

    fn runtime_dir(&self, runtime: &str) -> PathBuf {
        self.root.join("runtime").join(runtime)
    }

    fn runtime_exe_path(&self, runtime: &str) -> PathBuf {
        self.runtime_dir(runtime).join(runtime_executable_name())
    }

    fn usable(&self, version: &str) -> bool {
        if version.is_empty()
            || self.blocked.iter().any(|b| b == version)
            || self.skipped.iter().any(|s| s == version)
        {
            return false;
        }
        self.installation(version).is_some()
    }

    fn installation(&self, version: &str) -> Option<SidecarInstall> {
        let (runtime_id, packages) = self.release_meta.get(version)?;
        let runtime = self.runtime_exe_path(runtime_id);
        let bundle = self.bundle_dir(version).join(BUNDLE_ENTRY);
        if !runtime.is_file() || !bundle.is_file() {
            return None;
        }
        Some(SidecarInstall {
            version: version.to_owned(),
            runtime,
            bundle,
            packages: packages.clone(),
        })
    }

    fn remove_legacy_layout(&self) {
        let _ = fs::remove_file(self.root.join(BUNDLE_ENTRY));
        let _ = fs::remove_file(self.root.join(runtime_executable_name()));
    }

    fn prune(&self) {
        let keep_versions: BTreeSet<&str> = [
            self.current.as_str(),
            self.previous.as_str(),
            self.staged.as_str(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
        let keep_runtimes: BTreeSet<&str> = keep_versions
            .iter()
            .filter_map(|v| self.release_meta.get(*v).map(|(rt, _)| rt.as_str()))
            .collect();

        if let Ok(entries) = fs::read_dir(self.root.join("bundle")) {
            for e in entries.flatten() {
                if let Some(name) = e.file_name().to_str()
                    && !keep_versions.contains(name)
                {
                    let _ = fs::remove_dir_all(e.path());
                }
            }
        }
        if let Ok(entries) = fs::read_dir(self.root.join("runtime")) {
            for e in entries.flatten() {
                if let Some(name) = e.file_name().to_str()
                    && !keep_runtimes.contains(name)
                {
                    let _ = fs::remove_dir_all(e.path());
                }
            }
        }
    }

    fn state_path(&self) -> PathBuf {
        self.root.join("state.json")
    }

    fn load(&mut self) {
        let Ok(bytes) = fs::read(self.state_path()) else {
            return;
        };
        let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
            return;
        };
        let Some(o) = v.as_object() else {
            return;
        };
        self.current = o
            .get("current")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        self.previous = o
            .get("previous")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        self.staged = o
            .get("staged")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        self.seen = o
            .get("seen")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        self.etag = o.get("etag").and_then(Value::as_str).map(str::to_owned);
        self.skipped = o
            .get("skipped")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        self.blocked = o
            .get("blocked")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(meta) = o.get("releases").and_then(Value::as_object) {
            for (ver, mv) in meta {
                let rt = mv
                    .get("runtime")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let mut pkgs = BTreeMap::new();
                if let Some(po) = mv.get("packages").and_then(Value::as_object) {
                    for (k, pv) in po {
                        if let Some(s) = pv.as_str() {
                            pkgs.insert(k.clone(), s.to_owned());
                        }
                    }
                }
                self.release_meta.insert(ver.clone(), (rt, pkgs));
            }
        }
        if let Some(rb) = o.get("rollback").and_then(Value::as_object) {
            self.rollback = Some(SidecarRollback {
                version: rb
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                to: rb
                    .get("to")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                reason: rb
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                report_sent: rb
                    .get("reportSent")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            });
        }
    }

    fn save(&self) {
        let _ = fs::create_dir_all(&self.root);
        let mut releases = Map::new();
        for (ver, (rt, pkgs)) in &self.release_meta {
            releases.insert(ver.clone(), json!({ "runtime": rt, "packages": pkgs }));
        }
        let mut root = Map::new();
        root.insert("current".to_owned(), json!(self.current));
        root.insert("previous".to_owned(), json!(self.previous));
        root.insert("staged".to_owned(), json!(self.staged));
        root.insert("seen".to_owned(), json!(self.seen));
        root.insert("skipped".to_owned(), json!(self.skipped));
        root.insert("blocked".to_owned(), json!(self.blocked));
        if let Some(etag) = &self.etag {
            root.insert("etag".to_owned(), json!(etag));
        }
        root.insert("releases".to_owned(), Value::Object(releases));
        if let Some(rb) = &self.rollback {
            root.insert(
                "rollback".to_owned(),
                json!({
                    "version": rb.version,
                    "to": rb.to,
                    "reason": rb.reason,
                    "reportSent": rb.report_sent,
                }),
            );
        }
        let path = self.state_path();
        let tmp = path.with_extension("json.tmp");
        if let Ok(bytes) = serde_json::to_vec_pretty(&Value::Object(root))
            && fs::File::create(&tmp)
                .and_then(|mut f| {
                    f.write_all(&bytes)?;
                    f.flush()
                })
                .is_ok()
            && fs::rename(&tmp, &path).is_err()
        {
            let _ = fs::remove_file(&path);
            let _ = fs::rename(&tmp, &path);
        }
    }
}

/// Returns true when the `HIKARI_AI_AUTO_UPDATE=0` environment override or the enterprise
/// `policy.json` (`{"ai_auto_update": false}`) disables automatic AI component updates.
pub fn ai_auto_update_off_by_policy(env_value: Option<&str>, policy_file: &Path) -> bool {
    if env_value == Some("0") {
        return true;
    }
    let Ok(bytes) = fs::read(policy_file) else {
        return false;
    };
    let Ok(json) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    json.get("ai_auto_update").and_then(Value::as_bool) == Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_gzip(data: &[u8]) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        enc.finish().unwrap()
    }

    fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in files {
            let local_off = out.len() as u32;
            let c = crc32(data);
            let name_b = name.as_bytes();
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // stored
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&c.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_b);
            out.extend_from_slice(data);

            central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&c.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&local_off.to_le_bytes());
            central.extend_from_slice(name_b);
        }
        let cd_off = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    type AssetMap = HashMap<String, (Vec<u8>, Option<String>)>;

    struct FakeTransport {
        files: Mutex<AssetMap>,
        fetches: AtomicUsize,
    }

    impl FakeTransport {
        fn new() -> Self {
            Self {
                files: Mutex::new(HashMap::new()),
                fetches: AtomicUsize::new(0),
            }
        }

        fn put(&self, name: &str, bytes: Vec<u8>, etag: Option<&str>) {
            self.files
                .lock()
                .unwrap()
                .insert(name.to_owned(), (bytes, etag.map(str::to_owned)));
        }

        fn remove(&self, name: &str) {
            self.files.lock().unwrap().remove(name);
        }
    }

    impl ChannelTransport for FakeTransport {
        fn fetch(
            &self,
            asset_name: &str,
            etag: Option<&str>,
            _max_bytes: u64,
        ) -> Result<FetchOutcome, String> {
            self.fetches.fetch_add(1, Ordering::SeqCst);
            let files = self.files.lock().unwrap();
            let (bytes, cur_etag) = files.get(asset_name).ok_or_else(|| "404".to_owned())?;
            if let (Some(want), Some(have)) = (etag, cur_etag.as_deref())
                && want == have
            {
                return Ok(FetchOutcome::NotModified);
            }
            Ok(FetchOutcome::Body {
                bytes: bytes.clone(),
                etag: cur_etag.clone(),
            })
        }
    }

    struct TestVerifier {
        key: String,
    }

    impl TestVerifier {
        fn sign(key: &str, manifest: &[u8], tag: &str) -> Vec<u8> {
            let mac = sha256_hex(&[key.as_bytes(), b":", tag.as_bytes(), b":", manifest].concat());
            format!("{tag}:{mac}").into_bytes()
        }
    }

    impl ChannelVerifier for TestVerifier {
        fn verify_manifest(
            &self,
            manifest: &[u8],
            signature: &[u8],
            expected_tag: &str,
        ) -> Result<(), String> {
            let expected = Self::sign(&self.key, manifest, expected_tag);
            if signature == expected {
                Ok(())
            } else {
                Err("bad signature".to_owned())
            }
        }
    }

    fn temp_root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "hikari-upd-{}-{}-{}",
            tag,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = fs::create_dir_all(&p);
        p
    }

    type ReleaseSpec<'a> = (&'a str, i32, i32, Vec<(&'a str, &'a [u8])>);

    fn publish_release(
        transport: &FakeTransport,
        key: &str,
        runtime_id: &str,
        runtime_bytes: &[u8],
        releases: &[ReleaseSpec<'_>],
        blocked: &[&str],
        etag: &str,
    ) {
        let plat = sidecar_platform();
        let rt_gz = make_gzip(runtime_bytes);
        let rt_name = runtime_asset_name(runtime_id, plat);
        let rt_sha = sha256_hex(&rt_gz);
        let rt_size = rt_gz.len() as u64;
        transport.put(&rt_name, rt_gz, None);

        let mut rel_json = Vec::new();
        let mut newest = String::new();
        for &(ver, proto, api, ref files) in releases {
            if newest.is_empty() || compare_versions(ver, &newest) == std::cmp::Ordering::Greater {
                newest = ver.to_owned();
            }
            let zip = make_zip(files);
            let b_name = bundle_asset_name(ver);
            let b_sha = sha256_hex(&zip);
            let b_size = zip.len() as u64;
            transport.put(&b_name, zip, None);
            rel_json.push(json!({
                "version": ver,
                "protocol": proto,
                "required_api": api,
                "runtime": runtime_id,
                "bundle": { "name": b_name, "size": b_size, "sha256": b_sha },
                "packages": { "sdk": "1.0.0" }
            }));
        }
        let manifest = serde_json::to_vec(&json!({
            "schema": 1,
            "version": newest,
            "runtimes": {
                runtime_id: {
                    plat: { "name": rt_name, "size": rt_size, "sha256": rt_sha }
                }
            },
            "releases": rel_json,
            "blocked": blocked,
        }))
        .unwrap();
        let sig = TestVerifier::sign(key, &manifest, &channel_tag(&newest));
        transport.put(CHANNEL_MANIFEST, manifest, Some(etag));
        transport.put(CHANNEL_SIGNATURE, sig, None);
    }

    fn base_manifest_json(runtime_id: &str, ver: &str) -> Value {
        let sha = "a".repeat(64);
        json!({
            "schema": 1,
            "runtimes": {
                runtime_id: {
                    "linux-x64": { "name": runtime_asset_name(runtime_id, "linux-x64"), "size": 100, "sha256": sha },
                    "windows-x64": { "name": runtime_asset_name(runtime_id, "windows-x64"), "size": 100, "sha256": sha }
                }
            },
            "releases": [{
                "version": ver,
                "protocol": 1,
                "required_api": 1,
                "runtime": runtime_id,
                "bundle": { "name": bundle_asset_name(ver), "size": 50, "sha256": sha }
            }]
        })
    }

    // parity: AiChannel.KeepsOnlyValidAgentLimits
    #[test]
    fn ai_channel_keeps_only_valid_agent_limits() {
        let mut m = base_manifest_json("1.2.3-abcdef01", "1.0.0");
        m["agents"] = json!({
            "claude": { "minimum": "1.0.0", "broken": ["1.0.1", "not-a-ver"] },
            "codex": { "minimum": "bad", "broken": ["0.2.0"] },
            "unknown": { "minimum": "1.0.0" }
        });
        let ch = parse_channel(&serde_json::to_vec(&m).unwrap()).unwrap();
        assert_eq!(ch.agents.len(), 2);
        assert_eq!(ch.agents["claude"].minimum, "1.0.0");
        assert_eq!(ch.agents["claude"].broken, vec!["1.0.1"]);
        assert_eq!(ch.agents["codex"].minimum, "");
        assert_eq!(ch.agents["codex"].broken, vec!["0.2.0"]);
    }

    // parity: AiChannel.ParsesTheManifestNewestFirst
    #[test]
    fn ai_channel_parses_manifest_newest_first() {
        let sha = "b".repeat(64);
        let m = json!({
            "schema": 1,
            "runtimes": {
                "1.0.0-12345678": {
                    "linux-x64": { "name": runtime_asset_name("1.0.0-12345678", "linux-x64"), "size": 10, "sha256": sha }
                }
            },
            "releases": [
                { "version": "1.0.0", "protocol": 1, "required_api": 1, "runtime": "1.0.0-12345678", "bundle": { "name": bundle_asset_name("1.0.0"), "size": 10, "sha256": sha } },
                { "version": "1.2.0", "protocol": 1, "required_api": 1, "runtime": "1.0.0-12345678", "bundle": { "name": bundle_asset_name("1.2.0"), "size": 10, "sha256": sha } },
                { "version": "1.1.0", "protocol": 1, "required_api": 1, "runtime": "1.0.0-12345678", "bundle": { "name": bundle_asset_name("1.1.0"), "size": 10, "sha256": sha } }
            ]
        });
        let ch = parse_channel(&serde_json::to_vec(&m).unwrap()).unwrap();
        assert_eq!(ch.version, "1.2.0");
        let vers: Vec<&str> = ch.releases.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(vers, vec!["1.2.0", "1.1.0", "1.0.0"]);
    }

    // parity: AiChannel.RefusesAssetsUnderTheWrongName
    #[test]
    fn ai_channel_refuses_assets_under_wrong_name() {
        let mut m = base_manifest_json("1.2.3-abcdef01", "1.0.0");
        m["releases"][0]["bundle"]["name"] = json!("wrong-name.zip");
        assert!(parse_channel(&serde_json::to_vec(&m).unwrap()).is_none());

        let mut m2 = base_manifest_json("1.2.3-abcdef01", "1.0.0");
        m2["runtimes"]["1.2.3-abcdef01"]["linux-x64"]["name"] = json!("evil.gz");
        assert!(parse_channel(&serde_json::to_vec(&m2).unwrap()).is_none());
    }

    // parity: AiChannel.ChoosesByProtocolApiBlockedAndSkipped
    #[test]
    fn ai_channel_chooses_by_protocol_api_blocked_and_skipped() {
        let sha = "c".repeat(64);
        let m = json!({
            "schema": 1,
            "runtimes": {
                "1.0.0-12345678": {
                    "linux-x64": { "name": runtime_asset_name("1.0.0-12345678", "linux-x64"), "size": 10, "sha256": sha }
                }
            },
            "releases": [
                { "version": "2.0.0", "protocol": 2, "required_api": 1, "runtime": "1.0.0-12345678", "bundle": { "name": bundle_asset_name("2.0.0"), "size": 10, "sha256": sha } },
                { "version": "1.5.0", "protocol": 1, "required_api": 2, "runtime": "1.0.0-12345678", "bundle": { "name": bundle_asset_name("1.5.0"), "size": 10, "sha256": sha } },
                { "version": "1.4.0", "protocol": 1, "required_api": 1, "runtime": "1.0.0-12345678", "bundle": { "name": bundle_asset_name("1.4.0"), "size": 10, "sha256": sha } },
                { "version": "1.3.0", "protocol": 1, "required_api": 1, "runtime": "1.0.0-12345678", "bundle": { "name": bundle_asset_name("1.3.0"), "size": 10, "sha256": sha } },
                { "version": "1.2.0", "protocol": 1, "required_api": 1, "runtime": "1.0.0-12345678", "bundle": { "name": bundle_asset_name("1.2.0"), "size": 10, "sha256": sha } }
            ],
            "blocked": ["1.4.0"]
        });
        let ch = parse_channel(&serde_json::to_vec(&m).unwrap()).unwrap();
        let chosen = choose_release(
            &ch,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            &["1.3.0".to_owned()],
            "linux-x64",
        )
        .unwrap();
        assert_eq!(chosen.version, "1.2.0");
    }

    // parity: AiChannel.ComparesVersionsBySemVer
    #[test]
    fn ai_channel_compares_versions_by_semver() {
        use std::cmp::Ordering;
        assert_eq!(compare_versions("1.2.0", "1.10.0"), Ordering::Less);
        assert_eq!(compare_versions("1.0.0-alpha.1", "1.0.0"), Ordering::Less);
        assert_eq!(
            compare_versions("1.0.0-beta.2", "1.0.0-beta.10"),
            Ordering::Less
        );
        assert_eq!(compare_versions("invalid", "0.0.1"), Ordering::Less);
        assert_eq!(compare_versions("1.0.0", "1.0.0"), Ordering::Equal);
    }

    // parity: AiSidecarUpdaterTest.InstallsTheNewestRuntimeAndBundleAndRemovesTheOldLayout
    #[test]
    fn updater_installs_newest_and_removes_old_layout() {
        let root = temp_root("install");
        fs::write(root.join(BUNDLE_ENTRY), b"old").unwrap();
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"ELF-RUNTIME",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"console.log(1)")])],
            &[],
            "e1",
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        let inst = up.install().unwrap();
        assert_eq!(inst.version, "1.0.0");
        assert!(inst.runtime.is_file());
        assert!(inst.bundle.is_file());
        assert!(!root.join(BUNDLE_ENTRY).exists());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.DescribesTheFirstDownloadsSize
    #[test]
    fn updater_describes_first_download_size() {
        let root = temp_root("describe");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RUNTIME-BYTES",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"bundle")])],
            &[],
            "e1",
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        let size = up.describe().unwrap();
        assert!(size > 0);
        assert!(up.current().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.RefusesAManifestSignedForAnotherVersion
    #[test]
    fn updater_refuses_manifest_signed_for_another_version() {
        let root = temp_root("wrong-ver-sig");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"b")])],
            &[],
            "e1",
        );
        let manifest = transport.files.lock().unwrap()[CHANNEL_MANIFEST].0.clone();
        transport.put(
            CHANNEL_SIGNATURE,
            TestVerifier::sign("k1", &manifest, "ai-v0.9.0"),
            None,
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        assert_eq!(up.install().unwrap_err(), SidecarDownloadError::Signature);
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.RefusesAManifestSignedWithAnotherKey
    #[test]
    fn updater_refuses_manifest_signed_with_another_key() {
        let root = temp_root("wrong-key");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "wrong-key",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"b")])],
            &[],
            "e1",
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "right-key".to_owned(),
            }),
        );
        assert_eq!(up.install().unwrap_err(), SidecarDownloadError::Signature);
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.RefusesAManifestWithoutASignature
    #[test]
    fn updater_refuses_manifest_without_signature() {
        let root = temp_root("no-sig");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"b")])],
            &[],
            "e1",
        );
        transport.remove(CHANNEL_SIGNATURE);
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        assert_eq!(up.install().unwrap_err(), SidecarDownloadError::Signature);
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.RefusesAMalformedManifestEvenWhenSigned
    #[test]
    fn updater_refuses_malformed_manifest_even_when_signed() {
        let root = temp_root("malformed");
        let transport = Arc::new(FakeTransport::new());
        let bad = b"{\"schema\": 99}".to_vec();
        let sig = TestVerifier::sign("k1", &bad, "ai-v1.0.0");
        transport.put(CHANNEL_MANIFEST, bad, Some("e1"));
        transport.put(CHANNEL_SIGNATURE, sig, None);
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        assert_eq!(up.install().unwrap_err(), SidecarDownloadError::Signature);
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.ABundleWithTheWrongHashIsDeletedAndNeverInstalled
    #[test]
    fn updater_bundle_wrong_hash_deleted_and_never_installed() {
        let root = temp_root("bad-hash");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"original")])],
            &[],
            "e1",
        );
        let tampered = make_zip(&[(BUNDLE_ENTRY, b"tampered")]);
        transport.put(&bundle_asset_name("1.0.0"), tampered, None);
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        assert_eq!(up.install().unwrap_err(), SidecarDownloadError::Mismatch);
        assert!(up.current().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.ARuntimeLongerThanTheManifestSaysIsDeleted
    #[test]
    fn updater_runtime_longer_than_manifest_deleted() {
        let root = temp_root("rt-long");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"ok")])],
            &[],
            "e1",
        );
        let rt_name = runtime_asset_name("1.0.0-aaaaaaaa", sidecar_platform());
        let mut longer = transport.files.lock().unwrap()[&rt_name].0.clone();
        longer.extend_from_slice(b"EXTRA-BYTES");
        transport.put(&rt_name, longer, None);
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        assert_eq!(up.install().unwrap_err(), SidecarDownloadError::Mismatch);
        assert!(!root.join("runtime.part").exists());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.UnpacksTheProviderSdkFilesNextToTheBundle
    #[test]
    fn updater_unpacks_provider_sdk_files_next_to_bundle() {
        let root = temp_root("sdk-files");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[(
                "1.0.0",
                1,
                1,
                vec![
                    (BUNDLE_ENTRY, b"main"),
                    ("hikari-ai-anthropic.js", b"anth"),
                    ("hikari-ai-openai.js", b"oa"),
                ],
            )],
            &[],
            "e1",
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        let inst = up.install().unwrap();
        let dir = inst.bundle.parent().unwrap();
        assert!(dir.join("hikari-ai-anthropic.js").is_file());
        assert!(dir.join("hikari-ai-openai.js").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.ABundleHoldingAnyOtherFileIsNeverUnpacked
    #[test]
    fn updater_bundle_with_unexpected_file_never_unpacked() {
        let root = temp_root("evil-zip");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[(
                "1.0.0",
                1,
                1,
                vec![(BUNDLE_ENTRY, b"main"), ("../evil.js", b"bad")],
            )],
            &[],
            "e1",
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        assert_eq!(up.install().unwrap_err(), SidecarDownloadError::Unpack);
        assert!(up.current().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.PicksTheNewestReleaseThisAppRuns
    #[test]
    fn updater_picks_newest_release_this_app_runs() {
        let root = temp_root("pick-compat");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[
                ("2.0.0", 1, 2, vec![(BUNDLE_ENTRY, b"v2")]),
                ("1.5.0", 1, 1, vec![(BUNDLE_ENTRY, b"v15")]),
            ],
            &[],
            "e1",
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        let inst = up.install().unwrap();
        assert_eq!(inst.version, "1.5.0");
        assert!(up.newer_needs_app());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.OffersNothingWhenNoReleaseRunsHere
    #[test]
    fn updater_offers_nothing_when_no_release_runs() {
        let root = temp_root("no-compat");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("2.0.0", 2, 1, vec![(BUNDLE_ENTRY, b"v2")])],
            &[],
            "e1",
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        assert_eq!(up.install().unwrap_err(), SidecarDownloadError::NoAsset);
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.StagesANewerReleaseAndSwitchesKeepingThePreviousOne
    #[test]
    fn updater_stages_newer_and_switches_keeping_previous() {
        let root = temp_root("stage");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"v1")])],
            &[],
            "e1",
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport.clone() as Arc<dyn ChannelTransport>,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        assert_eq!(up.install().unwrap().version, "1.0.0");

        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[
                ("1.1.0", 1, 1, vec![(BUNDLE_ENTRY, b"v11")]),
                ("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"v1")]),
            ],
            &[],
            "e2",
        );
        assert_eq!(up.check(true).unwrap().as_deref(), Some("1.1.0"));
        assert_eq!(up.current().unwrap().version, "1.0.0");
        assert_eq!(up.staged().unwrap().version, "1.1.0");
        assert!(up.switch_to_staged());
        assert_eq!(up.current().unwrap().version, "1.1.0");
        assert_eq!(up.previous(), "1.0.0");
        assert!(up.staged().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.KeepsOnlyTheCurrentAndPreviousBundles
    #[test]
    fn updater_keeps_only_current_and_previous_bundles() {
        let root = temp_root("prune");
        let transport = Arc::new(FakeTransport::new());
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport.clone() as Arc<dyn ChannelTransport>,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        for (i, ver) in ["1.0.0", "1.1.0", "1.2.0"].iter().enumerate() {
            publish_release(
                &transport,
                "k1",
                "1.0.0-aaaaaaaa",
                b"RT",
                &[(ver, 1, 1, vec![(BUNDLE_ENTRY, ver.as_bytes())])],
                &[],
                &format!("e{i}"),
            );
            up.install().unwrap();
        }
        assert!(!root.join("bundle/1.0.0").exists());
        assert!(root.join("bundle/1.1.0").exists());
        assert!(root.join("bundle/1.2.0").exists());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.RejectingTheCurrentVersionReturnsToThePreviousAndSkipsIt
    #[test]
    fn updater_rejecting_current_returns_to_previous_and_skips() {
        let root = temp_root("reject");
        let transport = Arc::new(FakeTransport::new());
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport.clone() as Arc<dyn ChannelTransport>,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"v1")])],
            &[],
            "e1",
        );
        up.install().unwrap();
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[
                ("1.1.0", 1, 1, vec![(BUNDLE_ENTRY, b"v11")]),
                ("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"v1")]),
            ],
            &[],
            "e2",
        );
        up.install().unwrap();
        up.reject("1.1.0");
        assert_eq!(up.current().unwrap().version, "1.0.0");
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[
                ("1.1.0", 1, 1, vec![(BUNDLE_ENTRY, b"v11")]),
                ("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"v1")]),
            ],
            &[],
            "e3",
        );
        assert!(up.check(true).unwrap().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.ABlockedVersionStopsRunningAndThePreviousOneTakesOver
    #[test]
    fn updater_blocked_version_stops_running_and_previous_takes_over() {
        let root = temp_root("blocked");
        let transport = Arc::new(FakeTransport::new());
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport.clone() as Arc<dyn ChannelTransport>,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"v1")])],
            &[],
            "e1",
        );
        up.install().unwrap();
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[
                ("1.1.0", 1, 1, vec![(BUNDLE_ENTRY, b"v11")]),
                ("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"v1")]),
            ],
            &[],
            "e2",
        );
        up.install().unwrap();
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[
                ("1.1.0", 1, 1, vec![(BUNDLE_ENTRY, b"v11")]),
                ("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"v1")]),
            ],
            &["1.1.0"],
            "e3",
        );
        up.check(false).unwrap();
        assert_eq!(up.current().unwrap().version, "1.0.0");
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.RefusesAManifestOlderThanOneAlreadySeen
    #[test]
    fn updater_refuses_manifest_older_than_already_seen() {
        let root = temp_root("anti-rollback");
        let transport = Arc::new(FakeTransport::new());
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport.clone() as Arc<dyn ChannelTransport>,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.2.0", 1, 1, vec![(BUNDLE_ENTRY, b"v12")])],
            &[],
            "e1",
        );
        up.check(false).unwrap();
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.1.0", 1, 1, vec![(BUNDLE_ENTRY, b"v11")])],
            &[],
            "e2",
        );
        assert_eq!(
            up.check(false).unwrap_err(),
            SidecarDownloadError::Signature
        );
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.AnUnchangedManifestIsNotDownloadedAgain
    #[test]
    fn updater_unchanged_manifest_not_downloaded_again() {
        let root = temp_root("etag-304");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[("1.0.0", 1, 1, vec![(BUNDLE_ENTRY, b"v1")])],
            &[],
            "etag-v1",
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport.clone() as Arc<dyn ChannelTransport>,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        up.check(false).unwrap();
        let before = transport.fetches.load(Ordering::SeqCst);
        assert!(up.check(false).unwrap().is_none());
        assert_eq!(transport.fetches.load(Ordering::SeqCst), before + 1);
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.ACheckSaysWhatTheNewestDownloadsAndWhatOnlyANewerAppRuns
    #[test]
    fn updater_check_reports_available_size_and_newer_needs_app() {
        let root = temp_root("check-info");
        let transport = Arc::new(FakeTransport::new());
        publish_release(
            &transport,
            "k1",
            "1.0.0-aaaaaaaa",
            b"RT",
            &[
                ("2.0.0", 1, 2, vec![(BUNDLE_ENTRY, b"v2")]),
                ("1.2.0", 1, 1, vec![(BUNDLE_ENTRY, b"v12")]),
            ],
            &[],
            "e1",
        );
        let mut up = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            Arc::new(TestVerifier {
                key: "k1".to_owned(),
            }),
        );
        up.check(false).unwrap();
        assert_eq!(up.available(), "1.2.0");
        assert!(up.available_bytes() > 0);
        assert!(up.newer_needs_app());
        assert!(up.staged().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiSidecarUpdaterTest.TheRollbackNoticeLastsUntilDismissed
    #[test]
    fn updater_rollback_notice_lasts_until_dismissed() {
        let root = temp_root("rollback-notice");
        let transport = Arc::new(FakeTransport::new());
        let verifier = Arc::new(TestVerifier {
            key: "k1".to_owned(),
        });
        {
            let mut up = AiSidecarUpdater::new(
                &root,
                SidecarCompat {
                    protocol: 1,
                    api_version: 1,
                },
                transport.clone() as Arc<dyn ChannelTransport>,
                verifier.clone() as Arc<dyn ChannelVerifier>,
            );
            up.set_rollback(Some(SidecarRollback {
                version: "1.1.0".to_owned(),
                to: "1.0.0".to_owned(),
                reason: "crashed".to_owned(),
                report_sent: false,
            }));
        }
        let mut reloaded = AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            transport,
            verifier,
        );
        let rb = reloaded.rollback().expect("rollback persisted");
        assert_eq!(rb.version, "1.1.0");
        assert_eq!(rb.to, "1.0.0");
        assert_eq!(rb.reason, "crashed");
        reloaded.set_rollback(None);
        assert!(reloaded.rollback().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // parity: AiAutoUpdatePolicy.ReadsTheEnvironmentAndThePolicyFile
    #[test]
    fn ai_auto_update_policy_reads_environment_and_policy_file() {
        let root = temp_root("auto-update-policy");
        let file = root.join("policy.json");
        assert!(!ai_auto_update_off_by_policy(None, &file));
        assert!(ai_auto_update_off_by_policy(Some("0"), &file));
        fs::write(&file, r#"{"ai_auto_update": false}"#).unwrap();
        assert!(ai_auto_update_off_by_policy(None, &file));
        fs::write(&file, r#"{"ai_auto_update": true}"#).unwrap();
        assert!(!ai_auto_update_off_by_policy(None, &file));
        fs::write(&file, r#"{"ai_auto_update": 0}"#).unwrap();
        assert!(!ai_auto_update_off_by_policy(None, &file));
        let _ = fs::remove_dir_all(&root);
    }
}
