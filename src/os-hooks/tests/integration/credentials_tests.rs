use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

#[cfg(target_os = "linux")]
use hikari_os_hooks::OsCredentialStore;
use hikari_os_hooks::{
    APP_KEY_SERVICE, CredentialError, FileKeyStore, MovingKeyStore, PrivatePipeServer,
    channel_problem, is_for_user_alone,
};
use hikari_seams::{CredentialStore, ServiceError};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-os-hooks-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct MemoryCredentialStore {
    entries: Mutex<std::collections::HashMap<(String, String), String>>,
}

impl CredentialStore for MemoryCredentialStore {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
        Ok(self
            .entries
            .lock()
            .expect("mem cred")
            .get(&(service.to_owned(), account.to_owned()))
            .cloned())
    }

    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
        self.entries
            .lock()
            .expect("mem cred")
            .insert((service.to_owned(), account.to_owned()), secret.to_owned());
        Ok(())
    }

    fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
        Ok(self
            .entries
            .lock()
            .expect("mem cred")
            .remove(&(service.to_owned(), account.to_owned()))
            .is_some())
    }
}

#[cfg(target_os = "linux")]
#[test]
fn without_keyring_daemon_every_call_is_unavailable() {
    let saved = std::env::var_os("DBUS_SESSION_BUS_ADDRESS");
    // SAFETY: Only test in this integration binary reading DBUS_SESSION_BUS_ADDRESS.
    unsafe {
        std::env::set_var(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/hikari-no-session-bus",
        );
    }
    let store = OsCredentialStore::new();
    let svc = format!("HikariSub-test-{}", std::process::id());
    assert_eq!(
        store.write_secret(&svc, "p", "sk-never-stored"),
        Err(CredentialError::Unavailable)
    );
    assert_eq!(
        store.read_secret(&svc, "p"),
        Err(CredentialError::Unavailable)
    );
    assert_eq!(
        store.remove_secret(&svc, "p"),
        Err(CredentialError::Unavailable)
    );
    assert!(
        store
            .read(&svc, "p")
            .expect_err("seams unavailable")
            .is_unsupported()
    );
    // SAFETY: Restoring previous DBUS_SESSION_BUS_ADDRESS value after test.
    unsafe {
        match saved {
            Some(v) => std::env::set_var("DBUS_SESSION_BUS_ADDRESS", v),
            None => std::env::remove_var("DBUS_SESSION_BUS_ADDRESS"),
        }
    }
}

#[test]
fn file_key_store_without_folder_is_unavailable() {
    let store = FileKeyStore::new(PathBuf::new());
    assert_eq!(
        store.write_secret("HikariSub", "p", "k"),
        Err(CredentialError::Unavailable)
    );
    assert_eq!(
        store.read_secret("HikariSub", "p"),
        Err(CredentialError::Unavailable)
    );
    assert_eq!(
        store.remove_secret("HikariSub", "p"),
        Err(CredentialError::Unavailable)
    );
    assert!(
        store
            .read("HikariSub", "p")
            .expect_err("unsupported")
            .is_unsupported()
    );
}

#[test]
fn file_key_store_moves_earlier_entries_once_and_keeps_the_latest_key() {
    let dir = TempDir::new("file-store-move");
    let folder = dir.path().join("secrets");
    let (newer, older) = (
        Arc::new(MemoryCredentialStore::default()),
        Arc::new(MemoryCredentialStore::default()),
    );
    let store = FileKeyStore::new(&folder)
        .with_newer_entries(newer.clone())
        .with_older_entries(older.clone());
    let read = |account| store.read_secret(APP_KEY_SERVICE, account);
    let plant = |secret| {
        for earlier in [&newer, &older] {
            earlier.write(APP_KEY_SERVICE, "openai", secret).unwrap();
        }
    };
    let left_in_newer = || newer.read(APP_KEY_SERVICE, "openai").unwrap();
    let file = folder.join("6f70656e6169.key");

    older.write(APP_KEY_SERVICE, "openai", "older").unwrap();
    assert_eq!(read("openai").as_deref(), Ok("older"));
    assert_eq!(older.read(APP_KEY_SERVICE, "openai"), Ok(None));
    assert!(is_for_user_alone(&folder));
    plant("planted");
    assert_eq!(read("openai").as_deref(), Ok("older"));

    let as_qt_wrote_it = fs::read(&file).unwrap()["HKR1".len()..].to_vec();
    fs::write(&file, &as_qt_wrote_it).unwrap();
    plant("beta.7");
    assert_eq!(read("openai").as_deref(), Ok("beta.7"));
    assert_eq!(left_in_newer(), None);
    plant("planted");
    assert_eq!(read("openai").as_deref(), Ok("beta.7"));

    newer.remove(APP_KEY_SERVICE, "openai").unwrap();
    fs::write(&file, &as_qt_wrote_it).unwrap();
    assert_eq!(read("openai").as_deref(), Ok("older"));
    plant("planted");
    assert_eq!(read("openai").as_deref(), Ok("older"));

    store
        .write_secret(APP_KEY_SERVICE, "openai", "typed")
        .unwrap();
    assert_eq!(left_in_newer(), None);
    plant("planted");
    assert_eq!(read("openai").as_deref(), Ok("typed"));
    store.remove_secret(APP_KEY_SERVICE, "openai").unwrap();
    assert_eq!(left_in_newer(), None);
    plant("planted");
    assert_eq!(read("openai"), Err(CredentialError::NotFound));
}

#[test]
fn moving_key_store_moves_each_key_once_and_only_after_it_reads_back() {
    #[derive(Default)]
    struct Forgetful(MemoryCredentialStore);
    impl CredentialStore for Forgetful {
        fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
            self.0.read(service, account)
        }
        fn write(&self, _: &str, _: &str, _: &str) -> Result<(), ServiceError> {
            Ok(())
        }
        fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
            self.0.remove(service, account)
        }
    }

    let earlier = Arc::new(MemoryCredentialStore::default());
    let plant = |secret| earlier.write(APP_KEY_SERVICE, "openai", secret).unwrap();
    let left = || earlier.read(APP_KEY_SERVICE, "openai").unwrap();
    let kept = MovingKeyStore::new(Arc::new(Forgetful::default()), earlier.clone());
    plant("qt");
    for _ in 0..2 {
        let read = kept.read(APP_KEY_SERVICE, "openai").unwrap();
        assert_eq!(read.as_deref(), Some("qt"));
    }
    assert_eq!(left().as_deref(), Some("qt"));

    let store = MovingKeyStore::new(Arc::new(MemoryCredentialStore::default()), earlier.clone());
    let read = || store.read(APP_KEY_SERVICE, "openai").unwrap();
    assert_eq!(read().as_deref(), Some("qt"));
    assert_eq!(left(), None);
    plant("planted");
    assert_eq!(read().as_deref(), Some("qt"));
    store.write(APP_KEY_SERVICE, "openai", "typed").unwrap();
    assert_eq!(left(), None);
    plant("planted");
    assert_eq!(read().as_deref(), Some("typed"));
    assert_eq!(store.remove(APP_KEY_SERVICE, "openai"), Ok(true));
    assert_eq!(left(), None);
    plant("planted");
    assert_eq!(read(), None);
}

#[test]
fn file_key_store_keeps_the_earlier_entry_when_the_move_fails() {
    let dir = TempDir::new("file-store-blocked");
    let blocked = dir.path().join("secrets");
    fs::create_dir_all(blocked.join("6f70656e6169.key.tmp")).unwrap();
    let earlier = Arc::new(MemoryCredentialStore::default());
    earlier.write(APP_KEY_SERVICE, "openai", "kept").unwrap();
    let store = FileKeyStore::new(&blocked).with_newer_entries(earlier.clone());
    for _ in 0..2 {
        assert_eq!(
            store.read_secret(APP_KEY_SERVICE, "openai").as_deref(),
            Ok("kept")
        );
    }
    assert_eq!(
        earlier.read(APP_KEY_SERVICE, "openai"),
        Ok(Some("kept".to_owned()))
    );
}

#[cfg(windows)]
#[test]
fn file_key_store_round_trips_encrypted_and_goes_when_removed() {
    let dir = TempDir::new("dpapi-rt");
    let folder = dir.path().join("secrets");
    let store = FileKeyStore::new(&folder);

    store
        .write_secret("HikariSub", "codex-chatgpt", "sk-round-trip")
        .expect("write");
    assert_eq!(
        store
            .read_secret("HikariSub", "codex-chatgpt")
            .expect("read"),
        "sk-round-trip"
    );
    let files: Vec<_> = fs::read_dir(&folder)
        .expect("read_dir")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(files.len(), 1);
    let raw = fs::read(files[0].path()).expect("read raw file");
    assert!(
        !raw.windows(b"sk-round-trip".len())
            .any(|w| w == b"sk-round-trip")
    );

    store
        .remove_secret("HikariSub", "codex-chatgpt")
        .expect("remove");
    assert_eq!(
        store.read_secret("HikariSub", "codex-chatgpt"),
        Err(CredentialError::NotFound)
    );
    assert_eq!(
        store.remove_secret("HikariSub", "codex-chatgpt"),
        Err(CredentialError::NotFound)
    );
}

#[cfg(windows)]
#[test]
fn file_key_store_unprivatizable_folder_gets_no_key() {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT,
        SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };

    let dir = TempDir::new("unprivate");
    let folder = dir.path().join("secrets");
    fs::create_dir_all(&folder).expect("mkdir");

    let sddl: Vec<u16> = "D:P(A;OICI;GRGX;;;OW)(A;OICI;GRGX;;;WD)\0"
        .encode_utf16()
        .collect();
    let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: Converting a valid constant SDDL string; freed via LocalFree below.
    let parsed = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            ptr::null_mut(),
        )
    };
    assert_ne!(parsed, 0);
    let mut present = 0;
    let mut defaulted = 0;
    let mut acl: *mut ACL = ptr::null_mut();
    // SAFETY: `sd` was allocated above.
    unsafe {
        GetSecurityDescriptorDacl(sd, &mut present, &mut acl, &mut defaulted);
    }
    let path_w: Vec<u16> = folder
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: Applying read-only protected DACL to test directory.
    let status = unsafe {
        SetNamedSecurityInfoW(
            path_w.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            acl,
            ptr::null(),
        )
    };
    assert_eq!(status, ERROR_SUCCESS);
    // SAFETY: Freeing SDDL descriptor.
    unsafe { LocalFree(sd) };

    let earlier = Arc::new(MemoryCredentialStore::default());
    earlier.write("HikariSub", "p", "sk-earlier").unwrap();
    let store = FileKeyStore::new(&folder).with_newer_entries(earlier.clone());
    assert_eq!(
        store.write_secret("HikariSub", "p", "sk-never-stored"),
        Err(CredentialError::NotPrivate)
    );
    assert_eq!(
        store.read_secret("HikariSub", "p").as_deref(),
        Ok("sk-earlier")
    );
    assert_eq!(
        earlier.read("HikariSub", "p"),
        Ok(Some("sk-earlier".to_owned()))
    );
    assert_eq!(fs::read_dir(&folder).expect("read_dir").count(), 0);

    let _ = hikari_os_hooks::keep_for_user_alone(&folder);
}

#[cfg(windows)]
#[test]
fn file_key_store_low_rights_agents_cannot_read_or_list_keys() {
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree, WAIT_OBJECT_0};
    use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
    use windows_sys::Win32::Security::{
        CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, PSID, SID_AND_ATTRIBUTES,
        SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
        TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel,
    };
    use windows_sys::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess,
        OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject,
    };

    let dir = TempDir::new("low-rights");
    let folder = dir.path().join("secrets");
    let store = FileKeyStore::new(&folder);
    store
        .write_secret("HikariSub", "p", "sk-secret")
        .expect("write secret");
    let key_file = fs::read_dir(&folder)
        .expect("read_dir")
        .filter_map(Result::ok)
        .next()
        .expect("key file")
        .path();

    let run_low = |cmd_args: &str| -> u32 {
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: Opening current process token to derive a low-integrity restricted token.
        let opened = unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
                &mut token,
            )
        };
        assert_ne!(opened, 0);
        let mut low_token: HANDLE = ptr::null_mut();
        // SAFETY: Creating restricted token from current user token.
        let restricted = unsafe {
            CreateRestrictedToken(
                token,
                DISABLE_MAX_PRIVILEGE,
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                &mut low_token,
            )
        };
        assert_ne!(restricted, 0);
        // SAFETY: Closing original process token handle.
        unsafe { CloseHandle(token) };

        let low_sid_str: Vec<u16> = "S-1-16-4096\0".encode_utf16().collect();
        let mut low_sid: PSID = ptr::null_mut();
        // SAFETY: Parsing well-known Low Mandatory Level SID.
        let sid_ok = unsafe { ConvertStringSidToSidW(low_sid_str.as_ptr(), &mut low_sid) };
        assert_ne!(sid_ok, 0);
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: low_sid,
                Attributes: SE_GROUP_INTEGRITY as u32,
            },
        };
        // SAFETY: Assigning Low Integrity level to restricted token.
        let label_ok = unsafe {
            SetTokenInformation(
                low_token,
                TokenIntegrityLevel,
                (&raw const label).cast(),
                std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32,
            )
        };
        assert_ne!(label_ok, 0);
        // SAFETY: Freeing SID allocated by ConvertStringSidToSidW.
        unsafe { LocalFree(low_sid) };

        let mut cmdline: Vec<u16> = format!("cmd.exe /C {cmd_args}\0").encode_utf16().collect();
        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..STARTUPINFOW::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        // SAFETY: Launching cmd.exe under the low-integrity restricted token.
        let started = unsafe {
            CreateProcessAsUserW(
                low_token,
                ptr::null(),
                cmdline.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                CREATE_NO_WINDOW,
                ptr::null(),
                ptr::null(),
                &si,
                &mut pi,
            )
        };
        // SAFETY: Closing low token handle after process spawn.
        unsafe { CloseHandle(low_token) };
        assert_ne!(started, 0, "CreateProcessAsUserW failed");
        // SAFETY: Waiting for child process completion and reading exit code.
        unsafe {
            assert_eq!(WaitForSingleObject(pi.hProcess, 15_000), WAIT_OBJECT_0);
            let mut code = 0u32;
            GetExitCodeProcess(pi.hProcess, &mut code);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            code
        }
    };

    assert_ne!(
        run_low(&format!("type \"{}\"", key_file.display())),
        0,
        "low-integrity process must not read key file"
    );
    assert_ne!(
        run_low(&format!("dir /B \"{}\"", folder.display())),
        0,
        "low-integrity process must not list secrets folder"
    );
}

#[test]
fn private_pipe_opens_channel_for_low_rights_agents() {
    let dir = TempDir::new("private-pipe");
    let helper = dir.path().join("helper");
    fs::write(&helper, b"stub").expect("write helper");
    assert_eq!(channel_problem(&helper), "");

    let my_pid = std::process::id();
    #[cfg(unix)]
    let endpoint = dir.path().join("agent.sock").to_string_lossy().into_owned();
    #[cfg(windows)]
    let endpoint = format!(r"\\.\pipe\hikari-test-private-{}", std::process::id());

    let server = PrivatePipeServer::listen(&endpoint, None, Arc::new(move |pid| pid == my_pid))
        .expect("listen private pipe");
    let ep = server.endpoint().to_owned();

    let handle = thread::spawn(move || {
        let mut stream = server.accept().expect("accept");
        let mut buf = [0u8; 4];
        stream.read_exact(&mut buf).expect("read ping");
        assert_eq!(&buf, b"ping");
        stream.write_all(b"pong").expect("write pong");
    });

    #[cfg(unix)]
    {
        use std::os::unix::net::UnixStream;
        let mut client = UnixStream::connect(&ep).expect("connect unix");
        client.write_all(b"ping").expect("send ping");
        let mut buf = [0u8; 4];
        client.read_exact(&mut buf).expect("recv pong");
        assert_eq!(&buf, b"pong");
    }
    #[cfg(windows)]
    {
        let mut client = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&ep)
            .expect("connect pipe");
        client.write_all(b"ping").expect("send ping");
        let mut buf = [0u8; 4];
        client.read_exact(&mut buf).expect("recv pong");
        assert_eq!(&buf, b"pong");
    }
    handle.join().expect("server thread");
}

#[cfg(windows)]
#[test]
fn private_pipe_without_low_rights_helper_no_channel_offered() {
    let dir = TempDir::new("missing-helper");
    let missing = dir.path().join("hikarisub-confine.exe");
    let why = channel_problem(&missing);
    assert!(
        why.contains("low-rights helper is missing"),
        "unexpected message: {why}"
    );
}
