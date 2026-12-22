use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(not(windows))]
use sha2::{Digest, Sha256};

/// Named kernel mutex held by the Windows installer while setup is running.
pub const SETUP_MUTEX_NAME: &str = r"Global\io.github.altqx.HikariSub.Installing";
/// Named kernel event signaled when a user tries to start HikariSub during setup.
pub const START_AFTER_SETUP_EVENT: &str = r"Global\io.github.altqx.HikariSub.StartAfterUpdate";
/// Named mutex the installer waits on while any HikariSub runs.
pub const RUNNING_MUTEX_NAME: &str = r"Global\io.github.altqx.HikariSub.Running";
/// Protected SDDL granting full access only to SYSTEM, Administrators, and Owner.
pub const PRIVATE_STAGING_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;OW)";

const MAX_INSTALLER_BYTES: u64 = 1 << 30;
#[cfg(windows)]
const APPLY_FAILED_CODE: u32 = 4;

const ALLOWED_RELEASE_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

const FILE_WRITE_DATA: u32 = 0x0002;
const FILE_APPEND_DATA: u32 = 0x0004;
const FILE_DELETE_CHILD: u32 = 0x0040;
const DELETE: u32 = 0x0001_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const WRITE_OWNER: u32 = 0x0008_0000;

const RIGHTS_CHANGES: u32 =
    FILE_WRITE_DATA | FILE_APPEND_DATA | FILE_DELETE_CHILD | DELETE | WRITE_DAC | WRITE_OWNER;
const RIGHTS_REPLACES: u32 = FILE_DELETE_CHILD | DELETE | WRITE_DAC | WRITE_OWNER;

/// Directory entry descriptor used by [`is_protected_tree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntryInfo {
    pub name: String,
    pub folder: bool,
    pub reparse: bool,
}

/// Returns `true` when `url` is an `https://` URL on an allowed GitHub release download host.
pub fn is_release_host_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let Some(slash) = rest.find('/') else {
        return false;
    };
    let host = &rest[..slash];
    if host.is_empty() || host.contains(':') || host.contains('@') {
        return false;
    }
    ALLOWED_RELEASE_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
}

/// Checks whether a Windows-style `install_dir` and all ancestors/descendants disallow user mutation.
pub fn is_protected_tree(
    install_dir: &str,
    rights_of: &dyn Fn(&str) -> Option<u32>,
    list_dir: &dyn Fn(&str) -> Option<Vec<DirEntryInfo>>,
) -> bool {
    let mut dir = install_dir.to_owned();
    while dir.len() > 3 && dir.ends_with('\\') {
        dir.pop();
    }
    let bytes = dir.as_bytes();
    if bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || bytes[2] != b'\\'
        || dir.contains('/')
        || dir.contains(r"\\")
    {
        return false;
    }
    for part in dir[3..].split('\\') {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
    }
    let mut at = 2usize;
    while at < dir.len() {
        let ancestor = if at == 2 { &dir[..3] } else { &dir[..at] };
        let Some(rights) = rights_of(ancestor) else {
            return false;
        };
        if (rights & RIGHTS_REPLACES) != 0 {
            return false;
        }
        match dir[at + 1..].find('\\') {
            Some(rel) => at += 1 + rel,
            None => break,
        }
    }
    tree_is_protected(&dir, rights_of, list_dir, 0)
}

fn tree_is_protected(
    folder: &str,
    rights_of: &dyn Fn(&str) -> Option<u32>,
    list_dir: &dyn Fn(&str) -> Option<Vec<DirEntryInfo>>,
    depth: usize,
) -> bool {
    if depth > 32 {
        return false;
    }
    let Some(rights) = rights_of(folder) else {
        return false;
    };
    if (rights & RIGHTS_CHANGES) != 0 {
        return false;
    }
    let Some(entries) = list_dir(folder) else {
        return false;
    };
    for entry in entries {
        if entry.reparse {
            return false;
        }
        let path = format!(r"{folder}\{}", entry.name);
        if entry.folder {
            if !tree_is_protected(&path, rights_of, list_dir, depth + 1) {
                return false;
            }
            continue;
        }
        let Some(file_rights) = rights_of(&path) else {
            return false;
        };
        if (file_rights & RIGHTS_CHANGES) != 0 {
            return false;
        }
    }
    true
}

/// Verified copy of an installer staged inside a private folder, holding a read-only share lock on Windows.
pub struct StagedCopy {
    pub folder: PathBuf,
    pub file: PathBuf,
    pub dacl_sddl: String,
    pub sha256: String,
    _lock: platform::LockedFile,
}

impl Drop for StagedCopy {
    fn drop(&mut self) {
        self._lock.close();
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.folder);
    }
}

/// Copies `source` into a newly created private folder under `staging_parent`, locks it read-only,
/// and verifies its streaming SHA-256 against `expected_sha256`.
pub fn stage_private_verified_copy(
    source: &Path,
    staging_parent: &Path,
    asset_name: &str,
    expected_sha256: &str,
) -> io::Result<StagedCopy> {
    if asset_name.is_empty()
        || asset_name.contains('/')
        || asset_name.contains('\\')
        || asset_name == "."
        || asset_name == ".."
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid asset name",
        ));
    }
    let (folder, dacl_sddl) = platform::create_private_staging_folder(staging_parent)?;
    let target = folder.join(asset_name);
    let copy_result = (|| -> io::Result<(platform::LockedFile, String)> {
        let mut src = File::open(source)?;
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(n as u64);
            if total > MAX_INSTALLER_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "installer exceeds size limit",
                ));
            }
            out.write_all(&buf[..n])?;
        }
        out.sync_all()?;
        drop(out);

        let mut locked = platform::LockedFile::open_locked(&target)?;
        let actual = locked.compute_sha256()?;
        if !actual.eq_ignore_ascii_case(expected_sha256) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "staged installer checksum mismatch",
            ));
        }
        Ok((locked, actual))
    })();

    match copy_result {
        Ok((lock, sha256)) => Ok(StagedCopy {
            folder,
            file: target,
            dacl_sddl,
            sha256,
            _lock: lock,
        }),
        Err(err) => {
            let _ = fs::remove_file(&target);
            let _ = fs::remove_dir(&folder);
            Err(err)
        }
    }
}

/// Checks whether `install_dir` is protected from modification by the current non-elevated user.
pub fn is_protected_from_user(install_dir: &Path) -> bool {
    platform::is_protected_from_user(install_dir)
}

/// Returns `true` when the Windows setup mutex indicates an update installer is running.
pub fn setup_running() -> bool {
    platform::setup_running(SETUP_MUTEX_NAME)
}

/// Returns `true` when a named setup mutex is currently held.
pub fn named_setup_running(mutex_name: &str) -> bool {
    platform::setup_running(mutex_name)
}

/// Signals the Windows installer event requesting a relaunch after setup finishes.
pub fn ask_start_after_setup() -> bool {
    platform::ask_start_after_setup(START_AFTER_SETUP_EVENT)
}

/// Signals a named start-after-setup event (Windows).
pub fn ask_start_after_named_setup(event_name: &str) -> bool {
    platform::ask_start_after_setup(event_name)
}

/// Holds a named Windows mutex for `hold_ms` milliseconds (used by integration tests).
pub fn hold_setup_mutex_for_test(mutex_name: &str, hold_ms: u64) -> bool {
    platform::hold_setup_mutex_for_test(mutex_name, hold_ms)
}

/// Holds [`RUNNING_MUTEX_NAME`] until the process ends, so setup waits for this HikariSub to quit (Windows).
pub fn hold_running_mutex() {
    platform::hold_running_mutex();
}

/// How a program started by [`run_hidden_and_wait`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellRunOutcome {
    /// The user declined the UAC prompt; nothing ran.
    Declined,
    NotStarted,
    Exited(i32),
}

/// Starts `program` hidden (through UAC's `runas` when `elevate`), calls `started`, then waits for it to end.
pub fn run_hidden_and_wait(
    program: &Path,
    parameters: &str,
    elevate: bool,
    started: &mut dyn FnMut(),
) -> ShellRunOutcome {
    platform::run_hidden_and_wait(program, parameters, elevate, started)
}

/// Starts `installer` with the full `command_line` and waits until setup holds its mutex or ends, at most 10 seconds.
pub fn launch_installer(installer: &Path, command_line: &str) -> bool {
    platform::launch_installer(installer, command_line)
}

/// `%WINDIR%\Temp`, the parent of an all-users update's private staging folder.
pub fn system_temp_folder() -> Option<PathBuf> {
    platform::system_temp_folder()
}

/// The running Windows as `major.minor.build`; `None` elsewhere.
pub fn windows_version() -> Option<String> {
    platform::windows_version()
}

#[cfg(windows)]
pub use platform::{OwnedNamedEvent, OwnedNamedMutex};

/// Fetches `url` enforcing `allowed` on every redirect hop (maximum 6 hops) and `limit` bytes.
pub fn fetch_https_with_policy(
    url: &str,
    allowed: &dyn Fn(&str) -> bool,
    limit: usize,
) -> Option<Vec<u8>> {
    platform::fetch_https_with_policy(url, allowed, limit)
}

/// Fetches a plain loopback HTTP URL enforcing `allowed` on every redirect hop (maximum 6 hops) and `limit` bytes.
pub fn fetch_http_loopback_with_policy(
    url: &str,
    allowed: &dyn Fn(&str) -> bool,
    limit: usize,
) -> Option<Vec<u8>> {
    let mut next = url.to_owned();
    for _ in 0..6 {
        if !allowed(&next) {
            return None;
        }
        let rest = next.strip_prefix("http://")?;
        let (authority, path) = match rest.find('/') {
            Some(pos) => (&rest[..pos], &rest[pos..]),
            None => (rest, "/"),
        };
        let (host, port) = match authority.split_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().ok()?),
            None => (authority, 80),
        };
        if host != "127.0.0.1" && host != "localhost" {
            return None;
        }
        let mut stream = TcpStream::connect((host, port)).ok()?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let req = format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).ok()?;
        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        reader.read_line(&mut status_line).ok()?;
        let status: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
        let mut location: Option<String> = None;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).ok()?;
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((name, val)) = line.split_once(':')
                && name.trim().eq_ignore_ascii_case("location")
            {
                location = Some(val.trim().to_owned());
            }
        }
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = location?;
            if loc.is_empty() || loc.len() > 16_384 {
                return None;
            }
            next = loc;
            continue;
        }
        if status != 200 {
            return None;
        }
        let mut body = Vec::new();
        reader
            .take((limit as u64).saturating_add(1))
            .read_to_end(&mut body)
            .ok()?;
        if body.len() > limit {
            return None;
        }
        return Some(body);
    }
    None
}

fn random_hex_16() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| io::Error::other("OS CSPRNG unavailable"))?;
    let mut hex = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

#[cfg(not(windows))]
fn sha256_hex_reader<R: Read>(reader: &mut R) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > MAX_INSTALLER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "file exceeds installer size cap",
            ));
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

#[cfg(not(windows))]
mod platform {
    use super::{fetch_http_loopback_with_policy, random_hex_16, sha256_hex_reader};
    use std::fs::{self, File};
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    pub struct LockedFile {
        file: Option<File>,
    }

    impl LockedFile {
        pub fn open_locked(path: &Path) -> io::Result<Self> {
            let file = File::open(path)?;
            Ok(Self { file: Some(file) })
        }

        pub fn compute_sha256(&mut self) -> io::Result<String> {
            let file = self
                .file
                .as_mut()
                .ok_or_else(|| io::Error::other("locked file already closed"))?;
            sha256_hex_reader(file)
        }

        pub fn close(&mut self) {
            self.file = None;
        }
    }

    pub fn create_private_staging_folder(parent: &Path) -> io::Result<(PathBuf, String)> {
        for _ in 0..8 {
            let candidate = parent.join(format!("HikariSub-update-{}", random_hex_16()?));
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700))?;
                    return Ok((candidate, String::new()));
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not create unique staging folder",
        ))
    }

    pub fn is_protected_from_user(install_dir: &Path) -> bool {
        let Ok(meta) = fs::metadata(install_dir) else {
            return false;
        };
        if !meta.is_dir() {
            return false;
        }
        let probe = install_dir.join(format!(".hikari-perm-probe-{}", std::process::id()));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(_) => {
                let _ = fs::remove_file(&probe);
                false
            }
            Err(_) => true,
        }
    }

    pub fn setup_running(_mutex_name: &str) -> bool {
        false
    }

    pub fn ask_start_after_setup(_event_name: &str) -> bool {
        false
    }

    pub fn hold_setup_mutex_for_test(_mutex_name: &str, _hold_ms: u64) -> bool {
        false
    }

    pub fn run_hidden_and_wait(
        _program: &Path,
        _parameters: &str,
        _elevate: bool,
        _started: &mut dyn FnMut(),
    ) -> super::ShellRunOutcome {
        super::ShellRunOutcome::NotStarted
    }

    pub fn launch_installer(_installer: &Path, _command_line: &str) -> bool {
        false
    }

    pub fn system_temp_folder() -> Option<PathBuf> {
        None
    }

    pub fn hold_running_mutex() {}

    pub fn windows_version() -> Option<String> {
        None
    }

    pub fn fetch_https_with_policy(
        url: &str,
        allowed: &dyn Fn(&str) -> bool,
        limit: usize,
    ) -> Option<Vec<u8>> {
        fetch_http_loopback_with_policy(url, allowed, limit)
    }
}

#[cfg(windows)]
mod platform {
    use super::{
        DirEntryInfo, MAX_INSTALLER_BYTES, PRIVATE_STAGING_SDDL, is_protected_tree, random_hex_16,
    };
    use sha2::{Digest, Sha256};
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_NO_MORE_FILES, ERROR_SUCCESS,
        GENERIC_READ, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Networking::WinHttp::{
        URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_INTERNET_SCHEME_HTTP,
        WINHTTP_INTERNET_SCHEME_HTTPS, WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_OPTION_SECURE_PROTOCOLS,
        WINHTTP_OPTION_SERVER_CERT_CONTEXT, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
        WinHttpQueryOption, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW,
        ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::Cryptography::{
        AUTHTYPE_SERVER, CERT_CHAIN_PARA, CERT_CHAIN_POLICY_PARA, CERT_CHAIN_POLICY_SSL,
        CERT_CHAIN_POLICY_STATUS, CERT_CONTEXT, CertFreeCertificateChain,
        CertFreeCertificateContext, CertGetCertificateChain, CertVerifyCertificateChainPolicy,
        HCERTCHAINENGINE, HTTPSPolicyCallbackData, USAGE_MATCH_TYPE_AND, szOID_PKIX_KP_SERVER_AUTH,
    };
    use windows_sys::Win32::Security::{
        AccessCheck, DACL_SECURITY_INFORMATION, DuplicateToken, GENERIC_MAPPING,
        GROUP_SECURITY_INFORMATION, GetFileSecurityW, OWNER_SECURITY_INFORMATION, PRIVILEGE_SET,
        PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, SecurityIdentification, TOKEN_DUPLICATE,
        TOKEN_QUERY,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateDirectoryW, CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_BEGIN, FILE_GENERIC_EXECUTE,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ, FIND_FIRST_EX_LARGE_FETCH,
        FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
        OPEN_EXISTING, ReadFile, SetFilePointerEx, WIN32_FIND_DATAW,
    };
    use windows_sys::Win32::System::SystemServices::MAXIMUM_ALLOWED;
    use windows_sys::Win32::System::Threading::{
        CreateMutexW, EVENT_MODIFY_STATE, GetCurrentProcess, OpenEventW, OpenMutexW,
        OpenProcessToken, ReleaseMutex, SYNCHRONIZATION_ACCESS_RIGHTS, SetEvent,
    };

    const SYNCHRONIZE_RIGHT: SYNCHRONIZATION_ACCESS_RIGHTS = 0x0010_0000;
    const WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3: u32 = 0x0000_2000;

    fn wide_str(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn wide_path(p: &Path) -> Vec<u16> {
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub struct LockedFile {
        handle: HANDLE,
    }

    impl LockedFile {
        pub fn open_locked(path: &Path) -> io::Result<Self> {
            let path_w = wide_path(path);
            // SAFETY: Opening staged installer with FILE_SHARE_READ alone so writers/renamers fail.
            let handle = unsafe {
                CreateFileW(
                    path_w.as_ptr(),
                    GENERIC_READ,
                    FILE_SHARE_READ,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Self { handle })
        }

        pub fn compute_sha256(&mut self) -> io::Result<String> {
            // SAFETY: Seeking valid file handle to offset 0.
            if unsafe { SetFilePointerEx(self.handle, 0, ptr::null_mut(), FILE_BEGIN) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 64 * 1024];
            let mut total = 0u64;
            loop {
                let mut read = 0u32;
                // SAFETY: Reading from locked file handle into `buf`.
                let ok = unsafe {
                    ReadFile(
                        self.handle,
                        buf.as_mut_ptr().cast(),
                        buf.len() as u32,
                        &mut read,
                        ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                if read == 0 {
                    break;
                }
                total = total.saturating_add(u64::from(read));
                if total > MAX_INSTALLER_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "installer exceeds cap",
                    ));
                }
                hasher.update(&buf[..read as usize]);
            }
            let digest = hasher.finalize();
            let mut hex = String::with_capacity(64);
            for b in digest {
                use std::fmt::Write;
                let _ = write!(&mut hex, "{b:02x}");
            }
            Ok(hex)
        }

        pub fn close(&mut self) {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
                // SAFETY: Closing valid Win32 file handle.
                unsafe { CloseHandle(self.handle) };
                self.handle = INVALID_HANDLE_VALUE;
            }
        }
    }

    impl Drop for LockedFile {
        fn drop(&mut self) {
            self.close();
        }
    }

    fn read_dacl_sddl(path: &Path) -> String {
        let path_w = wide_path(path);
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: Querying DACL security descriptor of `path`; freed via LocalFree.
        let status = unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut sd,
            )
        };
        if status != ERROR_SUCCESS || sd.is_null() {
            return String::new();
        }
        let mut sddl_ptr: *mut u16 = ptr::null_mut();
        let mut sddl_len = 0u32;
        // SAFETY: Converting queried DACL into an SDDL UTF-16 string; freed via LocalFree.
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut sddl_ptr,
                &mut sddl_len,
            )
        };
        // SAFETY: Freeing security descriptor returned by GetNamedSecurityInfoW.
        unsafe { LocalFree(sd.cast()) };
        if ok == 0 || sddl_ptr.is_null() {
            return String::new();
        }
        // SAFETY: `sddl_ptr` is a NUL-terminated UTF-16 buffer returned by Win32.
        unsafe {
            let mut len = 0usize;
            while *sddl_ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(sddl_ptr, len);
            let s = String::from_utf16_lossy(slice);
            LocalFree(sddl_ptr.cast());
            s
        }
    }

    struct LocalMem(*mut core::ffi::c_void);

    impl Drop for LocalMem {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: Freeing Win32 LocalAlloc buffer owned exclusively by `LocalMem`.
                unsafe { LocalFree(self.0) };
                self.0 = ptr::null_mut();
            }
        }
    }

    pub fn create_private_staging_folder(parent: &Path) -> io::Result<(PathBuf, String)> {
        let sddl_w = wide_str(PRIVATE_STAGING_SDDL);
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: Converting constant SDDL string into a security descriptor; freed via LocalMem.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let sd_guard = LocalMem(sd.cast());
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd_guard.0,
            bInheritHandle: 0,
        };
        let mut created = None;
        let mut last_err = None;
        for _ in 0..8 {
            let candidate = parent.join(format!("HikariSub-update-{}", random_hex_16()?));
            let cand_w = wide_path(&candidate);
            // SAFETY: Creating a unique directory with protected SDDL security attributes.
            if unsafe { CreateDirectoryW(cand_w.as_ptr(), &sa) } != 0 {
                created = Some(candidate);
                break;
            }
            // SAFETY: Reading Win32 last error immediately after CreateDirectoryW.
            let err = unsafe { GetLastError() };
            if err != ERROR_ALREADY_EXISTS {
                last_err = Some(io::Error::from_raw_os_error(err as i32));
                break;
            }
        }
        drop(sd_guard);
        match created {
            Some(folder) => {
                let dacl = read_dacl_sddl(&folder);
                Ok((folder, dacl))
            }
            None => Err(last_err.unwrap_or_else(|| {
                io::Error::new(io::ErrorKind::AlreadyExists, "staging folder exists")
            })),
        }
    }

    pub fn is_protected_from_user(install_dir: &Path) -> bool {
        let mut proc_token: HANDLE = ptr::null_mut();
        // SAFETY: Opening current process token to duplicate for AccessCheck.
        if unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_QUERY | TOKEN_DUPLICATE,
                &mut proc_token,
            )
        } == 0
            || proc_token.is_null()
        {
            return false;
        }
        let mut imp_token: HANDLE = ptr::null_mut();
        // SAFETY: Duplicating process token at SecurityIdentification level for AccessCheck.
        let dup_ok = unsafe { DuplicateToken(proc_token, SecurityIdentification, &mut imp_token) };
        // SAFETY: Closing process token handle.
        unsafe { CloseHandle(proc_token) };
        if dup_ok == 0 || imp_token.is_null() {
            return false;
        }

        let dir_str = install_dir.to_string_lossy().replace('/', r"\");
        let rights_of = |path: &str| -> Option<u32> {
            let path_w = wide_str(path);
            let wanted =
                OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
            let mut needed = 0u32;
            // SAFETY: Probing required security descriptor length.
            unsafe { GetFileSecurityW(path_w.as_ptr(), wanted, ptr::null_mut(), 0, &mut needed) };
            if needed == 0 {
                return None;
            }
            let mut sd = vec![0u8; needed as usize];
            // SAFETY: Reading security descriptor into sized buffer.
            if unsafe {
                GetFileSecurityW(
                    path_w.as_ptr(),
                    wanted,
                    sd.as_mut_ptr().cast(),
                    needed,
                    &mut needed,
                )
            } == 0
            {
                return None;
            }
            let mapping = GENERIC_MAPPING {
                GenericRead: FILE_GENERIC_READ,
                GenericWrite: FILE_GENERIC_WRITE,
                GenericExecute: FILE_GENERIC_EXECUTE,
                GenericAll: FILE_ALL_ACCESS,
            };
            let mut privs = vec![0u8; 1024];
            let mut privs_len = privs.len() as u32;
            let mut granted = 0u32;
            let mut allowed = 0i32;
            // SAFETY: Evaluating effective access against the duplicated identification token.
            if unsafe {
                AccessCheck(
                    sd.as_mut_ptr().cast(),
                    imp_token,
                    MAXIMUM_ALLOWED,
                    &mapping,
                    privs.as_mut_ptr().cast::<PRIVILEGE_SET>(),
                    &mut privs_len,
                    &mut granted,
                    &mut allowed,
                )
            } == 0
            {
                return None;
            }
            Some(if allowed != 0 { granted } else { 0 })
        };

        let list_dir = |folder: &str| -> Option<Vec<DirEntryInfo>> {
            let pattern_w = wide_str(&format!(r"{folder}\*"));
            // SAFETY: Zero-initializing WIN32_FIND_DATAW before FindFirstFileExW.
            let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
            // SAFETY: Enumerating directory entries with FindFirstFileExW.
            let find = unsafe {
                FindFirstFileExW(
                    pattern_w.as_ptr(),
                    FindExInfoBasic,
                    (&raw mut data).cast(),
                    FindExSearchNameMatch,
                    ptr::null(),
                    FIND_FIRST_EX_LARGE_FETCH,
                )
            };
            if find == INVALID_HANDLE_VALUE || find.is_null() {
                return None;
            }
            let mut entries = Vec::new();
            loop {
                let len = data
                    .cFileName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(data.cFileName.len());
                let name = String::from_utf16_lossy(&data.cFileName[..len]);
                if name != "." && name != ".." {
                    entries.push(DirEntryInfo {
                        name,
                        folder: (data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0,
                        reparse: (data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0,
                    });
                }
                // SAFETY: Advancing valid find handle.
                if unsafe { FindNextFileW(find, &mut data) } == 0 {
                    break;
                }
            }
            // SAFETY: Reading Win32 last error and closing valid find handle.
            let complete = unsafe {
                let err = GetLastError();
                FindClose(find);
                err == ERROR_NO_MORE_FILES
            };
            complete.then_some(entries)
        };

        let result = is_protected_tree(&dir_str, &rights_of, &list_dir);
        // SAFETY: Closing duplicated impersonation token.
        unsafe { CloseHandle(imp_token) };
        result
    }

    pub fn setup_running(mutex_name: &str) -> bool {
        let name_w = wide_str(mutex_name);
        // SAFETY: Probing existing named mutex with SYNCHRONIZE access.
        let handle = unsafe { OpenMutexW(SYNCHRONIZE_RIGHT, 0, name_w.as_ptr()) };
        if !handle.is_null() {
            // SAFETY: Closing opened mutex handle.
            unsafe { CloseHandle(handle) };
            return true;
        }
        // SAFETY: Checking whether access denial indicates an elevated mutex exists.
        unsafe { GetLastError() == ERROR_ACCESS_DENIED }
    }

    pub fn ask_start_after_setup(event_name: &str) -> bool {
        let name_w = wide_str(event_name);
        // SAFETY: Opening existing named event to signal post-setup relaunch.
        let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name_w.as_ptr()) };
        if handle.is_null() {
            return false;
        }
        // SAFETY: Signaling and closing valid event handle.
        unsafe {
            let set = SetEvent(handle) != 0;
            CloseHandle(handle);
            set
        }
    }

    pub fn hold_setup_mutex_for_test(mutex_name: &str, hold_ms: u64) -> bool {
        let name_w = wide_str(mutex_name);
        // SAFETY: Creating and initially owning named test mutex.
        let handle = unsafe { CreateMutexW(ptr::null(), 1, name_w.as_ptr()) };
        if handle.is_null() {
            return false;
        }
        thread::sleep(Duration::from_millis(hold_ms));
        // SAFETY: Releasing and closing owned test mutex.
        unsafe {
            ReleaseMutex(handle);
            CloseHandle(handle);
        }
        true
    }

    pub fn run_hidden_and_wait(
        program: &Path,
        parameters: &str,
        elevate: bool,
        started: &mut dyn FnMut(),
    ) -> super::ShellRunOutcome {
        use windows_sys::Win32::Foundation::{ERROR_CANCELLED, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, INFINITE, WaitForSingleObject,
        };
        use windows_sys::Win32::UI::Shell::{
            SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

        let file = wide_path(program);
        let params = wide_str(parameters);
        let verb = wide_str("runas");
        // SAFETY: SHELLEXECUTEINFOW is plain data; all-zero is its documented empty state.
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = if elevate { verb.as_ptr() } else { ptr::null() };
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_HIDE;
        // SAFETY: `info` and the wide strings it points to outlive the call.
        let launched = unsafe { ShellExecuteExW(&mut info) } != 0;
        if !launched || info.hProcess.is_null() {
            // SAFETY: Reading the thread's last error right after the failed call.
            let declined = unsafe { GetLastError() } == ERROR_CANCELLED;
            return if declined {
                super::ShellRunOutcome::Declined
            } else {
                super::ShellRunOutcome::NotStarted
            };
        }
        started();
        let mut code: u32 = super::APPLY_FAILED_CODE;
        // SAFETY: `hProcess` is an owned process handle from SEE_MASK_NOCLOSEPROCESS.
        unsafe {
            if WaitForSingleObject(info.hProcess, INFINITE) != WAIT_OBJECT_0
                || GetExitCodeProcess(info.hProcess, &mut code) == 0
            {
                code = super::APPLY_FAILED_CODE;
            }
            CloseHandle(info.hProcess);
        }
        super::ShellRunOutcome::Exited(code as i32)
    }

    pub fn launch_installer(installer: &Path, command_line: &str) -> bool {
        use windows_sys::Win32::Foundation::WAIT_TIMEOUT;
        use windows_sys::Win32::System::Threading::{
            CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject,
        };
        let Some(folder) = installer.parent() else {
            return false;
        };
        let program = wide_path(installer);
        let directory = wide_path(folder);
        let mut command_line = wide_str(command_line);
        // SAFETY: STARTUPINFOW and PROCESS_INFORMATION are plain data; zeroed is their empty state.
        let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        // SAFETY: As above.
        let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: Every pointer refers to a live NUL-terminated buffer; `command_line` is mutable as required.
        let created = unsafe {
            CreateProcessW(
                program.as_ptr(),
                command_line.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                0,
                ptr::null(),
                directory.as_ptr(),
                &startup,
                &mut process,
            )
        } != 0;
        if !created {
            return false;
        }
        // SAFETY: Closing the owned thread handle we do not use.
        unsafe { CloseHandle(process.hThread) };
        for _ in 0..100 {
            if setup_running(super::SETUP_MUTEX_NAME) {
                break;
            }
            // SAFETY: Waiting on the owned process handle.
            if unsafe { WaitForSingleObject(process.hProcess, 100) } != WAIT_TIMEOUT {
                break;
            }
        }
        // SAFETY: Closing the owned process handle.
        unsafe { CloseHandle(process.hProcess) };
        true
    }

    pub fn hold_running_mutex() {
        let name = wide_str(super::RUNNING_MUTEX_NAME);
        // SAFETY: Creating an unowned named mutex; the handle is kept open for the life of the process.
        let _ = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
    }

    pub fn system_temp_folder() -> Option<PathBuf> {
        use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
        let mut buffer = [0u16; 260];
        // SAFETY: Writing at most `buffer.len()` UTF-16 units into the stack buffer.
        let length = unsafe { GetSystemWindowsDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) }
            as usize;
        if length == 0 || length >= buffer.len() {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(&buffer[..length])).join("Temp"))
    }

    pub fn windows_version() -> Option<String> {
        use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
        }
        // SAFETY: OSVERSIONINFOW is plain data; zeroed is its empty state.
        let mut info: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
        info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
        // SAFETY: RtlGetVersion fills the sized struct and never fails on supported Windows.
        if unsafe { RtlGetVersion(&mut info) } != 0 {
            return None;
        }
        Some(format!(
            "{}.{}.{}",
            info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
        ))
    }

    pub struct OwnedNamedMutex(HANDLE);

    impl OwnedNamedMutex {
        pub fn create(name: &str) -> Option<Self> {
            let name_w = wide_str(name);
            // SAFETY: Creating initially owned named mutex for test verification.
            let handle = unsafe { CreateMutexW(ptr::null(), 1, name_w.as_ptr()) };
            if handle.is_null() {
                None
            } else {
                Some(Self(handle))
            }
        }
    }

    impl Drop for OwnedNamedMutex {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: Releasing and closing owned test mutex handle.
                unsafe {
                    ReleaseMutex(self.0);
                    CloseHandle(self.0);
                }
            }
        }
    }

    pub struct OwnedNamedEvent(HANDLE);

    impl OwnedNamedEvent {
        pub fn create(name: &str) -> Option<Self> {
            use windows_sys::Win32::System::Threading::CreateEventW;
            let name_w = wide_str(name);
            // SAFETY: Creating manual-reset unsignaled named event for test verification.
            let handle = unsafe { CreateEventW(ptr::null(), 1, 0, name_w.as_ptr()) };
            if handle.is_null() {
                None
            } else {
                Some(Self(handle))
            }
        }

        pub fn is_signaled(&self) -> bool {
            use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
            use windows_sys::Win32::System::Threading::WaitForSingleObject;
            // SAFETY: Non-blocking wait check on owned event handle.
            unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
        }
    }

    impl Drop for OwnedNamedEvent {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: Closing owned test event handle.
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    struct WinHttpHandle(*mut core::ffi::c_void);

    impl Drop for WinHttpHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: Closing valid WinHTTP handle.
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }

    fn trusted_by_machine(request: *mut core::ffi::c_void, host_w: &mut [u16]) -> bool {
        let mut cert: *mut CERT_CONTEXT = ptr::null_mut();
        let mut size = std::mem::size_of::<*mut CERT_CONTEXT>() as u32;
        // SAFETY: Querying peer server certificate context from WinHTTP request handle.
        let ok = unsafe {
            WinHttpQueryOption(
                request,
                WINHTTP_OPTION_SERVER_CERT_CONTEXT,
                (&raw mut cert).cast(),
                &mut size,
            )
        };
        if ok == 0 || cert.is_null() {
            return false;
        }
        let mut server_auth = [szOID_PKIX_KP_SERVER_AUTH.cast_mut()];
        // SAFETY: Zero-initializing CERT_CHAIN_PARA before filling fields.
        let mut chain_para: CERT_CHAIN_PARA = unsafe { std::mem::zeroed() };
        chain_para.cbSize = std::mem::size_of::<CERT_CHAIN_PARA>() as u32;
        chain_para.RequestedUsage.dwType = USAGE_MATCH_TYPE_AND;
        chain_para.RequestedUsage.Usage.cUsageIdentifier = 1;
        chain_para.RequestedUsage.Usage.rgpszUsageIdentifier = server_auth.as_mut_ptr();
        let mut chain = ptr::null_mut();
        let hcce_local_machine: HCERTCHAINENGINE = 1usize as HCERTCHAINENGINE;
        let mut trusted = false;
        // SAFETY: Building certificate chain against HCCE_LOCAL_MACHINE (ignores user-added roots).
        if unsafe {
            CertGetCertificateChain(
                hcce_local_machine,
                cert,
                ptr::null(),
                (*cert).hCertStore,
                &chain_para,
                0,
                ptr::null(),
                &mut chain,
            )
        } != 0
            && !chain.is_null()
        {
            let mut ssl = HTTPSPolicyCallbackData::default();
            ssl.Anonymous.cbSize = std::mem::size_of::<HTTPSPolicyCallbackData>() as u32;
            ssl.dwAuthType = AUTHTYPE_SERVER;
            ssl.pwszServerName = host_w.as_mut_ptr();
            // SAFETY: Zero-initializing policy structs before CertVerifyCertificateChainPolicy.
            let mut policy: CERT_CHAIN_POLICY_PARA = unsafe { std::mem::zeroed() };
            policy.cbSize = std::mem::size_of::<CERT_CHAIN_POLICY_PARA>() as u32;
            policy.pvExtraPolicyPara = (&raw mut ssl).cast();
            // SAFETY: Zero-initializing output status struct.
            let mut status: CERT_CHAIN_POLICY_STATUS = unsafe { std::mem::zeroed() };
            status.cbSize = std::mem::size_of::<CERT_CHAIN_POLICY_STATUS>() as u32;
            // SAFETY: Verifying SSL certificate chain policy and freeing chain context.
            unsafe {
                trusted = CertVerifyCertificateChainPolicy(
                    CERT_CHAIN_POLICY_SSL,
                    chain,
                    &policy,
                    &mut status,
                ) != 0
                    && status.dwError == 0;
                CertFreeCertificateChain(chain);
            }
        }
        // SAFETY: Freeing server certificate context queried from WinHTTP.
        unsafe { CertFreeCertificateContext(cert) };
        trusted
    }

    pub fn fetch_https_with_policy(
        url: &str,
        allowed: &dyn Fn(&str) -> bool,
        limit: usize,
    ) -> Option<Vec<u8>> {
        let agent_w = wide_str("HikariSub");
        // SAFETY: Opening WinHTTP session handle with automatic proxy.
        let session = WinHttpHandle(unsafe {
            WinHttpOpen(
                agent_w.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        });
        if session.0.is_null() {
            return None;
        }
        // SAFETY: Setting 30s timeouts and TLS 1.2/1.3 secure protocols on valid WinHTTP session.
        unsafe {
            WinHttpSetTimeouts(session.0, 30_000, 30_000, 30_000, 30_000);
            let mut protocols =
                WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
            if WinHttpSetOption(
                session.0,
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                (&raw mut protocols).cast(),
                std::mem::size_of::<u32>() as u32,
            ) == 0
            {
                let mut fallback = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
                WinHttpSetOption(
                    session.0,
                    WINHTTP_OPTION_SECURE_PROTOCOLS,
                    (&raw mut fallback).cast(),
                    std::mem::size_of::<u32>() as u32,
                );
            }
        }

        let mut next = url.to_owned();
        for _ in 0..6 {
            let wide = wide_str(&next);
            // SAFETY: Zero-initializing URL_COMPONENTS for WinHttpCrackUrl.
            let mut parts: URL_COMPONENTS = unsafe { std::mem::zeroed() };
            parts.dwStructSize = std::mem::size_of::<URL_COMPONENTS>() as u32;
            parts.dwHostNameLength = u32::MAX;
            parts.dwUrlPathLength = u32::MAX;
            parts.dwExtraInfoLength = u32::MAX;
            let wide_len = wide.len().saturating_sub(1) as u32;
            if wide_len == 0 {
                return None;
            }
            // SAFETY: Cracking UTF-16 URL into slices pointing inside `wide`.
            let cracked = unsafe { WinHttpCrackUrl(wide.as_ptr(), wide_len, 0, &mut parts) };
            if cracked == 0 || parts.lpszHostName.is_null() || parts.dwHostNameLength == 0 {
                return None;
            }
            let secure = parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;
            if !allowed(&next) || (!secure && parts.nScheme != WINHTTP_INTERNET_SCHEME_HTTP) {
                return None;
            }
            // SAFETY: Slices lie within `wide` as validated by WinHttpCrackUrl.
            let mut host_w: Vec<u16> = unsafe {
                let slice =
                    std::slice::from_raw_parts(parts.lpszHostName, parts.dwHostNameLength as usize);
                slice.iter().copied().chain(std::iter::once(0)).collect()
            };
            // SAFETY: Slices lie within `wide` as validated by WinHttpCrackUrl.
            let target_w: Vec<u16> = unsafe {
                let mut v = if !parts.lpszUrlPath.is_null() && parts.dwUrlPathLength > 0 {
                    std::slice::from_raw_parts(parts.lpszUrlPath, parts.dwUrlPathLength as usize)
                        .to_vec()
                } else {
                    vec![u16::from(b'/')]
                };
                if !parts.lpszExtraInfo.is_null() && parts.dwExtraInfoLength > 0 {
                    v.extend_from_slice(std::slice::from_raw_parts(
                        parts.lpszExtraInfo,
                        parts.dwExtraInfoLength as usize,
                    ));
                }
                v.push(0);
                v
            };

            // SAFETY: Opening WinHTTP connection handle to parsed host/port.
            let conn = WinHttpHandle(unsafe {
                WinHttpConnect(session.0, host_w.as_ptr(), parts.nPort, 0)
            });
            if conn.0.is_null() {
                return None;
            }
            let verb_w = wide_str("GET");
            // SAFETY: Opening WinHTTP GET request handle.
            let req = WinHttpHandle(unsafe {
                WinHttpOpenRequest(
                    conn.0,
                    verb_w.as_ptr(),
                    target_w.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    if secure { WINHTTP_FLAG_SECURE } else { 0 },
                )
            });
            if req.0.is_null() {
                return None;
            }
            let mut policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            // SAFETY: Disabling automatic redirects so every hop passes `allowed` and cert check.
            if unsafe {
                WinHttpSetOption(
                    req.0,
                    WINHTTP_OPTION_REDIRECT_POLICY,
                    (&raw mut policy).cast(),
                    std::mem::size_of::<u32>() as u32,
                )
            } == 0
            {
                return None;
            }
            // SAFETY: Sending GET request and waiting for response headers.
            if unsafe {
                WinHttpSendRequest(req.0, ptr::null(), 0, ptr::null(), 0, 0, 0) == 0
                    || WinHttpReceiveResponse(req.0, ptr::null_mut()) == 0
            } {
                return None;
            }
            if secure && !trusted_by_machine(req.0, &mut host_w) {
                return None;
            }
            let mut status = 0u32;
            let mut status_size = std::mem::size_of::<u32>() as u32;
            // SAFETY: Querying numeric HTTP status code into stack u32.
            if unsafe {
                WinHttpQueryHeaders(
                    req.0,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    ptr::null(),
                    (&raw mut status).cast(),
                    &mut status_size,
                    ptr::null_mut(),
                )
            } == 0
            {
                return None;
            }
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let mut bytes = 0u32;
                // SAFETY: Probing Location header byte length.
                unsafe {
                    WinHttpQueryHeaders(
                        req.0,
                        WINHTTP_QUERY_LOCATION,
                        ptr::null(),
                        ptr::null_mut(),
                        &mut bytes,
                        ptr::null_mut(),
                    );
                }
                if bytes == 0 || bytes > 16_384 {
                    return None;
                }
                let mut loc_w = vec![0u16; (bytes as usize) / 2 + 1];
                // SAFETY: Reading Location header into allocated UTF-16 buffer.
                if unsafe {
                    WinHttpQueryHeaders(
                        req.0,
                        WINHTTP_QUERY_LOCATION,
                        ptr::null(),
                        loc_w.as_mut_ptr().cast(),
                        &mut bytes,
                        ptr::null_mut(),
                    )
                } == 0
                {
                    return None;
                }
                let end = loc_w.iter().position(|&c| c == 0).unwrap_or(loc_w.len());
                next = String::from_utf16(&loc_w[..end]).ok()?;
                if next.is_empty() {
                    return None;
                }
                continue;
            }
            if status != 200 {
                return None;
            }

            let mut body = Vec::new();
            loop {
                let mut avail = 0u32;
                // SAFETY: Querying available response body bytes.
                if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 {
                    return None;
                }
                if avail == 0 {
                    break;
                }
                if body.len().saturating_add(avail as usize) > limit {
                    return None;
                }
                let start = body.len();
                body.resize(start + avail as usize, 0);
                let mut read = 0u32;
                // SAFETY: Reading up to `avail` bytes into freshly resized slice.
                if unsafe {
                    WinHttpReadData(req.0, body[start..].as_mut_ptr().cast(), avail, &mut read)
                } == 0
                {
                    return None;
                }
                body.truncate(start + read as usize);
            }
            return Some(body);
        }
        None
    }
}
