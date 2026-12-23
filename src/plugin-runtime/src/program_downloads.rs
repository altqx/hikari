use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_minisign::sha256_hex;
use hikari_plugin_protocol::manifest::{Manifest, ProgramDownload, ProgramRun};

use crate::archive::{UnpackClaims, UnpackLimits, UnpackProblem, unpack_tar_gz};
use crate::net::{
    BodyEncoding, HttpRequest, HttpResponse, HttpTransport, MAX_REDIRECTS, resolve_redirect_url,
    transfer_timeout_ms,
};
use crate::package::this_platform;
use crate::zip::zip_entries;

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
            timeout_ms: transfer_timeout_ms(expected_size),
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
                    let limits = UnpackLimits {
                        files: MAX_ARCHIVE_FILES,
                        bytes: MAX_ARCHIVE_UNPACKED_BYTES as u64,
                    };
                    unpack_zip(&resp.body, &stage, limits)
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

/// The regular file `rel` inside `base`, or `None` when it or a folder on the way is a link.
pub fn verify_regular_file_no_symlinks(base: &Path, rel: &Path) -> Option<PathBuf> {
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

pub(crate) fn mark_executable(path: &Path) -> Result<(), String> {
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

fn unpack_zip(bytes: &[u8], dest: &Path, limits: UnpackLimits) -> Result<(), String> {
    let refused = |p: UnpackProblem| format!("unpack failed ({:?})", p.kind);
    let mut claims = UnpackClaims::new(limits);
    for entry in zip_entries(bytes, limits).map_err(refused)? {
        let path = entry.path.trim_end_matches('/');
        let target = dest.join(path);
        if entry.is_folder() {
            claims.folder(path).map_err(refused)?;
            fs::create_dir_all(target).map_err(|e| format!("create zip dir: {e}"))?;
            continue;
        }
        claims.file(path, entry.size as u64).map_err(refused)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create zip parent: {e}"))?;
        }
        fs::write(target, entry.read().map_err(refused)?)
            .map_err(|e| format!("write zip file: {e}"))?;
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
