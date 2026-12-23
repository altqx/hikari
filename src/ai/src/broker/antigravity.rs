//! Antigravity's Google sign-in, kept in the keychain and lent to the agent as a file.

use super::AgentSpec;
use crate::providers::{KeyError, KeyStore};
use crate::sandbox::{ProcessHandle, ProcessStart, SandboxLauncher, start_unconfined};
use crate::sidecar_host::{current_environment, sidecar_environment};
use crate::signin::{PrivacyCheck, SecretWrite, write_private_file};
use serde_json::Value;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use url::Url;

pub const ANTIGRAVITY_SECRET: &str = "antigravity-google";
pub const ANTIGRAVITY_TOKEN_FILE: &str = "gemini/app-data/antigravity-oauth-token";
pub const ANTIGRAVITY_MINIMUM_VERSION: &str = "1.5.0";

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const SIGN_IN_CHECK: Duration = Duration::from_millis(200);

pub fn agent_sign_in_not_saved(result: SecretWrite, detail: &str) -> String {
    match result {
        SecretWrite::NotPrivate => {
            "The agent's sign-in wasn't saved because its folder can't be made private to you, for example on a FAT32 or exFAT drive.".to_owned()
        }
        SecretWrite::Failed => {
            if detail.is_empty() {
                "The sign-in couldn't be written for the agent".to_owned()
            } else {
                detail.to_owned()
            }
        }
        SecretWrite::Saved => String::new(),
    }
}

/// Reference-counted lease lending a base64 keychain secret to a private token file.
pub struct TokenFileLease<K: KeyStore + Send + 'static> {
    keys: Arc<Mutex<K>>,
    secret: String,
    file: PathBuf,
    sign_in_first: String,
    users: Mutex<usize>,
    can_privatize: PrivacyCheck,
}

impl<K: KeyStore + Send + 'static> TokenFileLease<K> {
    pub fn new(
        keys: Arc<Mutex<K>>,
        secret: impl Into<String>,
        file: impl Into<PathBuf>,
        sign_in_first: impl Into<String>,
        can_privatize: PrivacyCheck,
    ) -> Self {
        let file = file.into();
        let _ = fs::remove_file(&file);
        Self {
            keys,
            secret: secret.into(),
            file,
            sign_in_first: sign_in_first.into(),
            users: Mutex::new(0),
            can_privatize,
        }
    }

    pub(super) fn keep_private(&self, folder: &Path) -> bool {
        (self.can_privatize)(folder)
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn acquire(&self) -> Result<(), String> {
        let mut users = self.users.lock().expect("token lease mutex");
        if *users > 0 {
            *users += 1;
            return Ok(());
        }
        let stored = self
            .keys
            .lock()
            .expect("keys mutex")
            .read(&self.secret)
            .ok()
            .filter(|s| !s.is_empty())
            .and_then(|s| hikari_base64::decode(s.as_bytes()));
        let Some(bytes) = stored else {
            let _ = fs::remove_file(&self.file);
            return Err(self.sign_in_first.clone());
        };
        if fs::read(&self.file).ok().as_deref() != Some(bytes.as_slice()) {
            let (res, detail) = write_private_file(&self.file, &bytes, self.can_privatize.as_ref());
            if res != SecretWrite::Saved {
                return Err(agent_sign_in_not_saved(res, &detail));
            }
        }
        *users += 1;
        Ok(())
    }

    pub fn release(&self) {
        let mut users = self.users.lock().expect("token lease mutex");
        if *users == 0 {
            return;
        }
        *users -= 1;
        if *users > 0 {
            return;
        }
        let refreshed = fs::read(&self.file).unwrap_or_default();
        let _ = fs::remove_file(&self.file);
        let mut keys = self.keys.lock().expect("keys mutex");
        let kept = keys.read(&self.secret).unwrap_or_default();
        let refreshed = hikari_base64::encode(&refreshed);
        if !kept.is_empty() && !refreshed.is_empty() && refreshed != kept {
            let _ = keys.write(&self.secret, &refreshed);
        }
    }

    /// Moves the sign-in the agent just wrote into the keychain.
    pub fn keep(&self) -> Result<(), String> {
        let users = self.users.lock().expect("token lease mutex");
        let token = fs::read(&self.file).unwrap_or_default();
        if *users == 0 {
            let _ = fs::remove_file(&self.file);
        }
        if token.is_empty() {
            return Err("The agent signed in but left no sign-in to keep".to_owned());
        }
        let mut keys = self.keys.lock().expect("keys mutex");
        keys.write(&self.secret, &hikari_base64::encode(&token))
            .map_err(|error| match error {
                KeyError::NotPrivate => agent_sign_in_not_saved(SecretWrite::NotPrivate, ""),
                _ => "Google signed you in, but the keychain couldn't keep the sign-in. Unlock your keychain, then sign in again.".to_owned(),
            })
    }
}

struct SigningIn {
    process: Box<dyn ProcessHandle>,
    input: Box<dyn Write + Send>,
    code: bool,
}

/// `agy acp --login` in Antigravity's profile: names Google's sign-in page, takes the code that
/// page shows, and keeps the sign-in in the keychain as soon as agy writes it, whether or not agy
/// exits.
pub struct AntigravitySignIn<K: KeyStore + Send + 'static> {
    spec: AgentSpec,
    launcher: Option<Arc<dyn SandboxLauncher>>,
    lease: Arc<TokenFileLease<K>>,
    running: Mutex<Option<SigningIn>>,
    cancelled: AtomicBool,
}

impl<K: KeyStore + Send + 'static> AntigravitySignIn<K> {
    pub fn new(
        spec: AgentSpec,
        launcher: Option<Arc<dyn SandboxLauncher>>,
        lease: Arc<TokenFileLease<K>>,
    ) -> Self {
        Self {
            spec,
            launcher,
            lease,
            running: Mutex::new(None),
            cancelled: AtomicBool::new(false),
        }
    }

    /// Runs the sign-in to its end and names Google's page through `link_ready` on the way.
    pub fn run(&self, link_ready: impl FnOnce(Url)) -> Result<(), String> {
        let _ = fs::remove_file(self.lease.file());
        let signed_in = self.sign_in(link_ready);
        if let Some(mut signing_in) = self.running.lock().expect("sign-in").take() {
            signing_in.process.kill_tree();
        }
        if signed_in.is_err() {
            let _ = fs::remove_file(self.lease.file());
        }
        signed_in.and_then(|()| self.lease.keep())
    }

    pub fn enter_code(&self, code: &str) {
        let code = code.trim();
        if code.is_empty() || code.contains('\n') {
            return;
        }
        if let Some(signing_in) = &mut *self.running.lock().expect("sign-in") {
            signing_in.code |= writeln!(signing_in.input, "{code}")
                .and_then(|()| signing_in.input.flush())
                .is_ok();
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(mut signing_in) = self.running.lock().expect("sign-in").take() {
            signing_in.process.kill_tree();
        }
    }

    fn sign_in(&self, link_ready: impl FnOnce(Url)) -> Result<(), String> {
        let printed = self.start()?;
        let deadline = Instant::now() + SIGN_IN_TIMEOUT;
        let mut link_ready = Some(link_ready);
        let mut output = String::new();
        let mut printing = true;
        loop {
            match printed.recv_timeout(SIGN_IN_CHECK) {
                Ok(text) => output.push_str(&String::from_utf8_lossy(&text)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    printing = false;
                    thread::sleep(SIGN_IN_CHECK);
                }
            }
            if let Some(link) = google_link(&output)
                && let Some(link_ready) = link_ready.take()
            {
                link_ready(link);
            }
            let mut running = self.running.lock().expect("sign-in");
            let Some(signing_in) = running.as_mut() else {
                return Err("cancelled".to_owned());
            };
            if signing_in.code && self.token_written() {
                return Ok(());
            }
            match signing_in.process.wait_timeout(Duration::ZERO) {
                Ok(None) => {}
                Ok(Some(0)) => return Ok(()),
                Ok(Some(_)) | Err(_) if printing => {}
                Ok(Some(_)) | Err(_) => {
                    let last = output.lines().map(str::trim).rfind(|line| !line.is_empty());
                    return Err(last.unwrap_or("Antigravity's sign-in failed").to_owned());
                }
            }
            if Instant::now() >= deadline {
                return Err("The sign-in timed out".to_owned());
            }
        }
    }

    fn start(&self) -> Result<Receiver<Vec<u8>>, String> {
        let mut environment = sidecar_environment(&current_environment());
        environment.extend(self.spec.environment.clone());
        let start = ProcessStart {
            program: self.spec.program.clone(),
            arguments: [self.spec.arguments.as_slice(), &["--login".to_owned()]].concat(),
            environment,
            working_directory: self.spec.working_directory.clone(),
        };
        let started = match (&self.spec.sandbox, &self.launcher) {
            (Some(profile), Some(launcher)) => launcher.start(profile, &start),
            (Some(_), None) => Err(io::Error::other("this app has no sandbox")),
            (None, _) => start_unconfined(&start),
        };
        let started = started.map_err(|_| "Antigravity didn't start".to_owned())?;
        let (print, printed) = mpsc::channel();
        for mut output in [started.stdout, started.stderr] {
            let print = print.clone();
            thread::spawn(move || {
                let mut buffer = [0; 4096];
                while let Ok(read @ 1..) = output.read(&mut buffer) {
                    if print.send(buffer[..read].to_vec()).is_err() {
                        break;
                    }
                }
            });
        }
        let mut running = self.running.lock().expect("sign-in");
        let mut process = started.handle;
        if self.cancelled.load(Ordering::SeqCst) {
            process.kill_tree();
            return Err("cancelled".to_owned());
        }
        *running = Some(SigningIn {
            process,
            input: started.stdin,
            code: false,
        });
        Ok(printed)
    }

    fn token_written(&self) -> bool {
        fs::read(self.lease.file())
            .ok()
            .and_then(|token| serde_json::from_slice::<Value>(&token).ok())
            .is_some_and(|token| token.is_object())
    }
}

/// Google's sign-in page in what agy printed so far, once the whole address is there.
fn google_link(output: &str) -> Option<Url> {
    let at = output.find("https://accounts.google.com/")?;
    let end = output[at..].find(char::is_whitespace)?;
    Url::parse(&output[at..at + end]).ok()
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::antigravity_agent;
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[derive(Default)]
    struct Keys(Option<String>);

    impl KeyStore for Keys {
        fn read(&mut self, _: &str) -> Result<String, KeyError> {
            self.0.clone().ok_or(KeyError::NotFound)
        }
        fn write(&mut self, _: &str, key: &str) -> Result<(), KeyError> {
            self.0 = Some(key.to_owned());
            Ok(())
        }
        fn remove(&mut self, _: &str) -> Result<(), KeyError> {
            self.0 = None;
            Ok(())
        }
    }

    const AGY: &str = r#"#!/bin/sh
while [ "$1" != --gemini-dir ]; do shift; done
gemini="$2"
echo 'Open this link in a browser to log in with Google:'
echo '  https://accounts.google.com/o/oauth2/auth?client_id=x&state=y'
read code
[ "$code" = good ] || { echo 'login failed: bad code'; exit 1; }
printf '{"token":' > "$gemini/app-data/antigravity-oauth-token"
printf '"t"}' >> "$gemini/app-data/antigravity-oauth-token"
while read line; do :; done
"#;

    #[test]
    fn a_sign_in_ends_in_the_keychain_and_a_sign_out_stays_signed_out() {
        let dir = std::env::temp_dir().join(format!("hikari-agy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let program = dir.join("agy");
        fs::write(&program, AGY).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        let profile = dir.join("profile");
        let keys = Arc::new(Mutex::new(Keys::default()));
        let lease = Arc::new(TokenFileLease::new(
            Arc::clone(&keys),
            "agy",
            profile.join(ANTIGRAVITY_TOKEN_FILE),
            "sign in first",
            Arc::new(|_| true),
        ));
        let sign_in = |code: &str| {
            let mut spec = antigravity_agent::<Keys>(&program, &profile, "/app/hikarisub", None);
            spec.sandbox = None;
            let sign_in = AntigravitySignIn::new(spec, None, Arc::clone(&lease));
            sign_in.run(|link| {
                assert_eq!(link.host_str(), Some("accounts.google.com"));
                sign_in.enter_code(code);
            })
        };
        assert_eq!(lease.acquire(), Err("sign in first".to_owned()));
        let spec = antigravity_agent::<Keys>(&program, &profile, "/app/hikarisub", None);
        let unconfined = AgentSpec {
            sandbox: None,
            ..spec
        };
        let cancelled = AntigravitySignIn::new(unconfined, None, Arc::clone(&lease));
        cancelled.cancel();
        let ended = cancelled.run(|_| panic!("a sign-in cancelled before its start goes on"));
        assert_eq!(ended, Err("cancelled".to_owned()));

        assert_eq!(sign_in("bad"), Err("login failed: bad code".to_owned()));
        assert_eq!(keys.lock().unwrap().0, None);
        assert_eq!(sign_in("good"), Ok(()));
        let signed_in = Some(hikari_base64::encode(br#"{"token":"t"}"#));
        assert_eq!(keys.lock().unwrap().0, signed_in);
        assert!(!lease.file().exists());

        lease.acquire().unwrap();
        fs::write(lease.file(), "rotated").unwrap();
        lease.release();
        assert_eq!(
            keys.lock().unwrap().0,
            Some(hikari_base64::encode(b"rotated"))
        );

        lease.acquire().unwrap();
        fs::write(lease.file(), "rotated again").unwrap();
        keys.lock().unwrap().0 = None;
        lease.release();
        assert_eq!(keys.lock().unwrap().0, None);
        assert!(!lease.file().exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
