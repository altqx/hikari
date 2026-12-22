use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::read::DeflateDecoder;
use hikari_minisign::sha256_hex;
use hikari_plugin_protocol::manifest::{Manifest, ProgramDownload, ProgramRun};

use crate::archive::{UnpackLimits, unpack_tar_gz};
use crate::net::{
    BodyEncoding, HttpRequest, HttpResponse, HttpTransport, MAX_REDIRECTS, TIMEOUT_MS,
    resolve_redirect_url,
};
use crate::package::this_platform;

const MAX_DOWNLOAD_BYTES: usize = 512 * 1024 * 1024;
const MAX_ARCHIVE_FILES: usize = 4096;
const MAX_ARCHIVE_UNPACKED_BYTES: usize = 512 * 1024 * 1024;

static STAGING_SEQ: AtomicU64 = AtomicU64::new(1);

/// Downloads, verifies, unpacks, and garbage-collects per-platform plugin helper programs.
pub struct PluginProgramDownloads {
    root: PathBuf,
    transport: Arc<dyn HttpTransport>,
    problems: BTreeMap<String, String>,
    fetching: BTreeSet<String>,
}

impl PluginProgramDownloads {
    pub fn new(root: PathBuf, transport: Arc<dyn HttpTransport>) -> Self {
        Self {
            root,
            transport,
            problems: BTreeMap::new(),
            fetching: BTreeSet::new(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Collects the SHA-256 digests of all downloadable programs for the current platform.
    pub fn hashes(manifest: &Manifest) -> BTreeSet<String> {
        let plat = this_platform();
        let mut out = BTreeSet::new();
        for prog in &manifest.programs {
            if let Some(run) = prog.platforms.get(plat)
                && let Some(dl) = &run.download
                && is_valid_sha256(&dl.sha256)
            {
                out.insert(dl.sha256.clone());
            }
        }
        out
    }

    /// Returns the verified executable path for `run` if already downloaded and present.
    pub fn file(&self, plugin_id: &str, run: &ProgramRun) -> Option<PathBuf> {
        let dl = run.download.as_ref()?;
        if !is_safe_plugin_dir_name(plugin_id) || !is_valid_sha256(&dl.sha256) {
            return None;
        }
        let rel = entry_rel_path(dl)?;
        let full_rel = Path::new(plugin_id).join(&dl.sha256).join(&rel);
        verify_regular_file_no_symlinks(&self.root, &full_rel)
    }

    /// Returns IDs of programs for the current platform whose verified download is not yet kept.
    pub fn missing(&self, plugin_id: &str, manifest: &Manifest) -> Vec<String> {
        let plat = this_platform();
        let mut out = Vec::new();
        for prog in &manifest.programs {
            if let Some(run) = prog.platforms.get(plat)
                && run.download.is_some()
                && self.file(plugin_id, run).is_none()
            {
                out.push(prog.id.clone());
            }
        }
        out
    }

    pub fn fetching(&self, plugin_id: &str) -> bool {
        self.fetching.contains(plugin_id)
    }

    pub fn problem(&self, plugin_id: &str) -> Option<&str> {
        self.problems.get(plugin_id).map(String::as_str)
    }

    /// Downloads and verifies every missing program for `plugin_id` on the current platform.
    pub fn fetch(
        &mut self,
        plugin_id: &str,
        manifest: &Manifest,
        network_allowed: bool,
    ) -> Result<(), String> {
        self.problems.remove(plugin_id);
        if !is_safe_plugin_dir_name(plugin_id) {
            let msg = "invalid plugin id".to_owned();
            self.problems.insert(plugin_id.to_owned(), msg.clone());
            return Err(msg);
        }

        let plat = this_platform();
        let mut needed: Vec<(&str, &ProgramRun, &ProgramDownload)> = Vec::new();
        for prog in &manifest.programs {
            if let Some(run) = prog.platforms.get(plat)
                && let Some(dl) = &run.download
                && self.file(plugin_id, run).is_none()
            {
                needed.push((&prog.id, run, dl));
            }
        }
        if needed.is_empty() {
            return Ok(());
        }
        if !network_allowed {
            let msg =
                "Its programs aren’t downloaded: “Let plugins connect to the internet” is off."
                    .to_owned();
            self.problems.insert(plugin_id.to_owned(), msg.clone());
            return Err(msg);
        }

        self.fetching.insert(plugin_id.to_owned());
        let result = self.fetch_needed(plugin_id, &needed);
        self.fetching.remove(plugin_id);
        if let Err(err) = &result {
            self.problems.insert(plugin_id.to_owned(), err.clone());
        }
        result
    }

    fn fetch_needed(
        &self,
        plugin_id: &str,
        needed: &[(&str, &ProgramRun, &ProgramDownload)],
    ) -> Result<(), String> {
        let plugin_dir = self.root.join(plugin_id);
        fs::create_dir_all(&plugin_dir)
            .map_err(|e| format!("could not create plugin program directory: {e}"))?;

        for &(prog_id, _run, dl) in needed {
            self.fetch_one(plugin_id, &plugin_dir, prog_id, dl)?;
        }
        Ok(())
    }

    fn download(&self, mut req: HttpRequest, prog_id: &str) -> Result<HttpResponse, String> {
        for _ in 0..=MAX_REDIRECTS {
            let resp = self
                .transport
                .send(&req)
                .map_err(|e| format!("{prog_id}: download failed ({})", e.code_label()))?;
            let location = resp
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("location"))
                .map(|(_, v)| v.as_str());
            match (resp.status, location) {
                (301 | 302 | 303 | 307 | 308, Some(location)) => {
                    let next = resolve_redirect_url(&req.url, location)
                        .map_err(|e| format!("{prog_id}: download failed ({})", e.code_label()))?;
                    if !next.starts_with("https://") {
                        return Err(format!("{prog_id}: download redirected off HTTPS"));
                    }
                    req.url = next;
                }
                _ => return Ok(resp),
            }
        }
        Err(format!("{prog_id}: too many redirects"))
    }

    fn fetch_one(
        &self,
        _plugin_id: &str,
        plugin_dir: &Path,
        prog_id: &str,
        dl: &ProgramDownload,
    ) -> Result<(), String> {
        if !is_valid_sha256(&dl.sha256) {
            return Err(format!("{prog_id}: invalid sha256"));
        }
        let expected_size = usize::try_from(dl.size)
            .ok()
            .filter(|&n| n > 0 && n <= MAX_DOWNLOAD_BYTES)
            .ok_or_else(|| format!("{prog_id}: invalid declared size"))?;
        let rel = entry_rel_path(dl).ok_or_else(|| format!("{prog_id}: unsafe entry path"))?;

        let req = HttpRequest {
            url: dl.url.clone(),
            method: "GET".to_owned(),
            headers: BTreeMap::new(),
            body: Vec::new(),
            encoding: BodyEncoding::Base64,
            max_response_bytes: expected_size,
            timeout_ms: TIMEOUT_MS,
        };
        let resp = self.download(req, prog_id)?;
        if resp.status != 200 {
            return Err(format!("{prog_id}: HTTP status {}", resp.status));
        }
        if resp.body.len() != expected_size {
            return Err(format!(
                "{prog_id}: downloaded size {} does not match declared {expected_size}",
                resp.body.len()
            ));
        }
        if sha256_hex(&resp.body) != dl.sha256 {
            return Err(format!("{prog_id}: it isn’t the file the plugin names"));
        }

        let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
        let stage = plugin_dir.join(format!(".stage-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&stage);
        fs::create_dir_all(&stage).map_err(|e| format!("{prog_id}: create stage: {e}"))?;

        let unpack_result = (|| -> Result<(), String> {
            match dl.archive.as_str() {
                "" => {
                    let target = stage.join(&rel);
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent)
                            .map_err(|e| format!("{prog_id}: create parent: {e}"))?;
                    }
                    fs::write(&target, &resp.body)
                        .map_err(|e| format!("{prog_id}: write program: {e}"))?;
                }
                "tar.gz" => {
                    let arc_path = stage.join(".archive.tar.gz");
                    let out_dir = stage.join("out");
                    fs::create_dir_all(&out_dir)
                        .map_err(|e| format!("{prog_id}: create out dir: {e}"))?;
                    fs::write(&arc_path, &resp.body)
                        .map_err(|e| format!("{prog_id}: write archive: {e}"))?;
                    let limits = UnpackLimits {
                        files: MAX_ARCHIVE_FILES,
                        bytes: MAX_ARCHIVE_UNPACKED_BYTES as u64,
                    };
                    let res = unpack_tar_gz(&arc_path, &out_dir, limits);
                    let _ = fs::remove_file(&arc_path);
                    res.map_err(|p| format!("{prog_id}: unpack failed ({:?})", p.kind))?;
                    move_dir_contents(&out_dir, &stage)?;
                    let _ = fs::remove_dir_all(&out_dir);
                }
                "zip" => {
                    unpack_zip_safe(
                        &resp.body,
                        &stage,
                        MAX_ARCHIVE_FILES,
                        MAX_ARCHIVE_UNPACKED_BYTES,
                    )
                    .map_err(|e| format!("{prog_id}: {e}"))?;
                }
                other => return Err(format!("{prog_id}: unsupported archive kind {other}")),
            }

            let entry_path = verify_regular_file_no_symlinks(&stage, &rel).ok_or_else(|| {
                format!(
                    "{prog_id}: archive does not hold a regular file at {}",
                    rel.display()
                )
            })?;
            mark_executable(&entry_path)?;
            Ok(())
        })();

        if let Err(err) = unpack_result {
            let _ = fs::remove_dir_all(&stage);
            return Err(err);
        }

        let dest = plugin_dir.join(&dl.sha256);
        if dest.exists() {
            let _ = fs::remove_dir_all(&dest);
        }
        if let Err(e) = fs::rename(&stage, &dest) {
            let _ = fs::remove_dir_all(&stage);
            return Err(format!("{prog_id}: it couldn’t be kept ({e})"));
        }
        Ok(())
    }

    /// Removes any downloaded program folders for `plugin_id` whose hash is not in `keep_hashes`.
    pub fn keep_only(&self, plugin_id: &str, keep_hashes: &BTreeSet<String>) {
        if !is_safe_plugin_dir_name(plugin_id) {
            return;
        }
        let dir = self.root.join(plugin_id);
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !keep_hashes.contains(name_str.as_ref()) {
                let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
                let path = entry.path();
                if is_dir {
                    let _ = fs::remove_dir_all(path);
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }

    /// Removes downloaded program folders for every plugin not in `installed_ids`.
    pub fn keep_plugins(&self, installed_ids: &BTreeSet<String>) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !installed_ids.contains(name_str.as_ref()) {
                let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
                let path = entry.path();
                if is_dir {
                    let _ = fs::remove_dir_all(path);
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

fn is_valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_safe_plugin_dir_name(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains(':')
        && !id.contains('\0')
        && id != ".."
}

fn verify_regular_file_no_symlinks(base: &Path, rel: &Path) -> Option<PathBuf> {
    let parts: Vec<&std::ffi::OsStr> = rel
        .components()
        .map(|c| match c {
            Component::Normal(p) => Some(p),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    if parts.is_empty() {
        return None;
    }
    let mut cur = base.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        cur.push(part);
        let meta = fs::symlink_metadata(&cur).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
        let is_last = i + 1 == parts.len();
        if is_last {
            if !meta.is_file() {
                return None;
            }
        } else if !meta.is_dir() {
            return None;
        }
    }
    Some(cur)
}

fn sanitize_rel_path(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() || raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_str()?;
                if s.is_empty() || s == "." || s == ".." || s.contains(':') {
                    return None;
                }
                out.push(part);
            }
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn entry_rel_path(dl: &ProgramDownload) -> Option<PathBuf> {
    if !dl.archive.is_empty() {
        return sanitize_rel_path(&dl.entry);
    }
    if !dl.entry.is_empty() {
        return sanitize_rel_path(&dl.entry);
    }
    let without_query = dl.url.split(['?', '#']).next().unwrap_or("");
    let basename = without_query.rsplit('/').next().unwrap_or("");
    if basename.is_empty() {
        sanitize_rel_path("program")
    } else {
        sanitize_rel_path(basename)
    }
}

fn mark_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("chmod +x {}: {e}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn move_dir_contents(src: &Path, dst: &Path) -> Result<(), String> {
    let entries = fs::read_dir(src).map_err(|e| format!("read unpacked dir: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("read unpacked entry: {e}"))?;
        let target = dst.join(entry.file_name());
        fs::rename(entry.path(), &target)
            .map_err(|e| format!("move unpacked entry {}: {e}", target.display()))?;
    }
    Ok(())
}

fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let slice = buf.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let slice = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn unpack_zip_safe(
    bytes: &[u8],
    dest: &Path,
    max_files: usize,
    max_bytes: usize,
) -> Result<(), String> {
    let min_eocd = 22usize;
    if bytes.len() < min_eocd {
        return Err("invalid zip archive".to_owned());
    }
    let search_start = bytes.len().saturating_sub(65_557);
    let eocd_pos = (search_start..=bytes.len() - min_eocd)
        .rev()
        .find(|&i| bytes.get(i..i + 4) == Some(b"PK\x05\x06"))
        .ok_or_else(|| "missing zip end-of-central-directory".to_owned())?;

    let entry_count = read_u16_le(bytes, eocd_pos + 10).unwrap_or(0) as usize;
    let cd_size = read_u32_le(bytes, eocd_pos + 12).unwrap_or(0) as usize;
    let cd_offset = read_u32_le(bytes, eocd_pos + 16).unwrap_or(0) as usize;

    if entry_count == 0 || entry_count > max_files {
        return Err("zip entry count out of bounds".to_owned());
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .filter(|&end| end <= eocd_pos)
        .ok_or_else(|| "zip central directory out of bounds".to_owned())?;

    let mut pos = cd_offset;
    let mut seen_lower = BTreeSet::new();
    let mut files_written = 0usize;
    let mut bytes_written = 0usize;

    for _ in 0..entry_count {
        if pos + 46 > cd_end || bytes.get(pos..pos + 4) != Some(b"PK\x01\x02") {
            return Err("malformed zip central directory header".to_owned());
        }
        let method = read_u16_le(bytes, pos + 10).ok_or_else(|| "zip method".to_owned())?;
        let comp_size =
            read_u32_le(bytes, pos + 20).ok_or_else(|| "zip comp size".to_owned())? as usize;
        let uncomp_size =
            read_u32_le(bytes, pos + 24).ok_or_else(|| "zip uncomp size".to_owned())? as usize;
        let name_len =
            read_u16_le(bytes, pos + 28).ok_or_else(|| "zip name len".to_owned())? as usize;
        let extra_len =
            read_u16_le(bytes, pos + 30).ok_or_else(|| "zip extra len".to_owned())? as usize;
        let comment_len =
            read_u16_le(bytes, pos + 32).ok_or_else(|| "zip comment len".to_owned())? as usize;
        let ext_attr = read_u32_le(bytes, pos + 38).unwrap_or(0);
        let local_off =
            read_u32_le(bytes, pos + 42).ok_or_else(|| "zip local off".to_owned())? as usize;

        let name_end = pos + 46 + name_len;
        if name_end + extra_len + comment_len > cd_end {
            return Err("zip central directory entry truncated".to_owned());
        }
        let raw_name = std::str::from_utf8(&bytes[pos + 46..name_end])
            .map_err(|_| "zip entry name is not UTF-8".to_owned())?;
        pos = name_end + extra_len + comment_len;

        let unix_mode = (ext_attr >> 16) & 0o170000;
        if unix_mode != 0 && unix_mode != 0o100000 && unix_mode != 0o040000 {
            return Err("zip archive contains a special file".to_owned());
        }
        if raw_name.ends_with('/') {
            let trimmed = raw_name.trim_end_matches('/');
            if !trimmed.is_empty() {
                let rel = sanitize_rel_path(trimmed)
                    .ok_or_else(|| "zip directory breaks path rules".to_owned())?;
                fs::create_dir_all(dest.join(rel)).map_err(|e| format!("create zip dir: {e}"))?;
            }
            continue;
        }

        let rel =
            sanitize_rel_path(raw_name).ok_or_else(|| "zip entry breaks path rules".to_owned())?;
        let key = rel.to_string_lossy().to_ascii_lowercase();
        if !seen_lower.insert(key) {
            return Err("zip archive has clashing paths".to_owned());
        }
        files_written += 1;
        if files_written > max_files {
            return Err("zip archive exceeds file limit".to_owned());
        }

        if local_off + 30 > cd_offset || bytes.get(local_off..local_off + 4) != Some(b"PK\x03\x04")
        {
            return Err("malformed zip local file header".to_owned());
        }
        let l_name_len = read_u16_le(bytes, local_off + 26).unwrap_or(0) as usize;
        let l_extra_len = read_u16_le(bytes, local_off + 28).unwrap_or(0) as usize;
        let data_start = local_off
            .checked_add(30)
            .and_then(|v| v.checked_add(l_name_len))
            .and_then(|v| v.checked_add(l_extra_len))
            .ok_or_else(|| "zip local header overflow".to_owned())?;
        let data_end = data_start
            .checked_add(comp_size)
            .filter(|&end| end <= cd_offset)
            .ok_or_else(|| "zip compressed data out of bounds".to_owned())?;
        let comp = &bytes[data_start..data_end];

        let remaining = max_bytes.saturating_sub(bytes_written);
        if uncomp_size > remaining {
            return Err("zip archive exceeds byte limit".to_owned());
        }
        let out_bytes = match method {
            0 => {
                if comp.len() != uncomp_size {
                    return Err("zip stored entry size mismatch".to_owned());
                }
                comp.to_vec()
            }
            8 => {
                let mut decoder = DeflateDecoder::new(comp);
                let mut buf = Vec::new();
                decoder
                    .by_ref()
                    .take((remaining as u64).saturating_add(1))
                    .read_to_end(&mut buf)
                    .map_err(|_| "corrupt zip deflate stream".to_owned())?;
                if buf.len() > remaining || buf.len() != uncomp_size {
                    return Err("zip deflated size mismatch or too large".to_owned());
                }
                buf
            }
            other => return Err(format!("unsupported zip compression method {other}")),
        };

        bytes_written = bytes_written.saturating_add(out_bytes.len());
        let out_path = dest.join(&rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create zip parent: {e}"))?;
        }
        let mut f = File::create(&out_path).map_err(|e| format!("create zip file: {e}"))?;
        io::Write::write_all(&mut f, &out_bytes).map_err(|e| format!("write zip file: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use hikari_plugin_protocol::manifest::{Confinement, Program};

    use super::*;
    use crate::net::{HttpResponse, NetError};

    const BODY: &[u8] = b"#!/bin/sh\necho hi\n";

    struct Redirecting {
        hops: Mutex<Vec<HttpResponse>>,
        seen: Mutex<Vec<String>>,
    }

    impl HttpTransport for Redirecting {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, NetError> {
            self.seen.lock().unwrap().push(request.url.clone());
            Ok(self.hops.lock().unwrap().remove(0))
        }
    }

    fn hop(status: u16, location: Option<&str>, body: &[u8]) -> HttpResponse {
        HttpResponse {
            status,
            url: String::new(),
            headers: location
                .map(|l| BTreeMap::from([("location".to_owned(), l.to_owned())]))
                .unwrap_or_default(),
            body: body.to_vec(),
        }
    }

    fn manifest() -> Manifest {
        let run = ProgramRun {
            download: Some(ProgramDownload {
                url: "https://github.com/o/r/releases/download/v1/tool".to_owned(),
                sha256: sha256_hex(BODY),
                size: BODY.len() as i64,
                archive: String::new(),
                entry: "tool".to_owned(),
            }),
            ..ProgramRun::default()
        };
        Manifest {
            id: "com.example.tool".to_owned(),
            programs: vec![Program {
                id: "tool".to_owned(),
                title: "Tool".to_owned(),
                platforms: BTreeMap::from([(this_platform().to_owned(), run)]),
                network: false,
                api: false,
                confinement: Confinement::Container,
            }],
            ..Manifest::default()
        }
    }

    fn fetch(hops: Vec<HttpResponse>, root: &Path) -> (Result<(), String>, Vec<String>) {
        let transport = Arc::new(Redirecting {
            hops: Mutex::new(hops),
            seen: Mutex::new(Vec::new()),
        });
        let mut downloads = PluginProgramDownloads::new(root.to_path_buf(), transport.clone());
        let result = downloads.fetch("com.example.tool", &manifest(), true);
        let seen = transport.seen.lock().unwrap().clone();
        (result, seen)
    }

    #[test]
    fn release_downloads_follow_https_redirects_and_refuse_leaving_https() {
        let root = std::env::temp_dir().join(format!("hk-dl-redirect-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);

        let (result, seen) = fetch(
            vec![
                hop(302, Some("https://objects.example.com/tool?sig=1"), b""),
                hop(200, None, BODY),
            ],
            &root,
        );
        assert_eq!(result, Ok(()));
        assert_eq!(seen[1], "https://objects.example.com/tool?sig=1");
        let kept = PluginProgramDownloads::new(
            root.clone(),
            Arc::new(Redirecting {
                hops: Mutex::new(Vec::new()),
                seen: Mutex::new(Vec::new()),
            }),
        );
        let run = &manifest().programs[0].platforms[this_platform()];
        assert_eq!(
            fs::read(kept.file("com.example.tool", run).unwrap()).unwrap(),
            BODY
        );

        let _ = fs::remove_dir_all(&root);
        let (result, seen) = fetch(
            vec![hop(302, Some("http://objects.example.com/tool"), b"")],
            &root,
        );
        assert!(result.unwrap_err().contains("off HTTPS"));
        assert_eq!(seen.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }
}
