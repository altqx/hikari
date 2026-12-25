#[cfg(target_os = "linux")]
use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hikari_seams::{CredentialStore, ServiceError};

use crate::user_alone::keep_for_user_alone;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialError {
    NotFound,
    Denied,
    Unavailable,
    NotPrivate,
    Other(String),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("credential not found"),
            Self::Denied => f.write_str("credential access denied"),
            Self::Unavailable => f.write_str("credential store unavailable"),
            Self::NotPrivate => f.write_str("credential folder cannot be made private"),
            Self::Other(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for CredentialError {}

impl From<CredentialError> for ServiceError {
    fn from(err: CredentialError) -> Self {
        match err {
            CredentialError::Unavailable => Self::unsupported(err.to_string()),
            CredentialError::Denied => Self::Denied(err.to_string()),
            CredentialError::NotPrivate => Self::NotPrivate(err.to_string()),
            other => Self::new(other.to_string()),
        }
    }
}

/// OS credential store backed by Secret Service (`oo7`) on Linux and Credential Manager on Windows.
#[derive(Debug, Default, Clone)]
pub struct OsCredentialStore;

impl OsCredentialStore {
    pub const fn new() -> Self {
        Self
    }

    pub fn read_secret(&self, service: &str, account: &str) -> Result<String, CredentialError> {
        os_backend::read_secret(service, account)
    }

    pub fn write_secret(
        &self,
        service: &str,
        account: &str,
        secret: &str,
    ) -> Result<(), CredentialError> {
        os_backend::write_secret(service, account, secret)
    }

    pub fn remove_secret(&self, service: &str, account: &str) -> Result<(), CredentialError> {
        os_backend::remove_secret(service, account)
    }
}

impl CredentialStore for OsCredentialStore {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
        match self.read_secret(service, account) {
            Ok(secret) => Ok(Some(secret)),
            Err(CredentialError::NotFound) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
        self.write_secret(service, account, secret)
            .map_err(Into::into)
    }

    fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
        match self.remove_secret(service, account) {
            Ok(()) => Ok(true),
            Err(CredentialError::NotFound) => Ok(false),
            Err(err) => Err(err.into()),
        }
    }
}

/// The service HikariSub's AI and plugin keys are stored under.
pub const APP_KEY_SERVICE: &str = "hikarisub";

/// Non-roaming local OS keychain storage for account tokens:
/// Windows Credential Manager (`CRED_PERSIST_LOCAL_MACHINE`, never `FileKeyStore`),
/// Linux Secret Service (`oo7` local keyring), and macOS Keychain
/// (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, never `kSecAttrSynchronizable`).
pub fn local_only_key_store() -> Arc<dyn CredentialStore> {
    Arc::new(OsCredentialStore::new())
}

/// The system's store for HikariSub's keys: Secret Service on Linux, a private folder of
/// DPAPI-sealed files on Windows. Unavailable on Windows without a `user_folder`.
pub fn app_key_store(user_folder: Option<&Path>) -> Arc<dyn CredentialStore> {
    #[cfg(windows)]
    {
        let folder = user_folder
            .map(|folder| folder.join("ai").join("secrets"))
            .unwrap_or_default();
        Arc::new(
            FileKeyStore::new(folder)
                .with_newer_entries(Arc::new(OsCredentialStore::new()))
                .with_older_entries(Arc::new(QtCredentialStore)),
        )
    }
    #[cfg(target_os = "linux")]
    {
        let _ = user_folder;
        Arc::new(MovingKeyStore::new(
            Arc::new(OsCredentialStore::new()),
            Arc::new(QtCredentialStore),
        ))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = user_folder;
        Arc::new(OsCredentialStore::new())
    }
}

/// Keeps keys in `store`. An entry in `earlier` moves there once, when its key is first read, and
/// never after its key was saved or removed. A removed key leaves an empty entry in `store`.
pub struct MovingKeyStore {
    store: Arc<dyn CredentialStore>,
    earlier: Arc<dyn CredentialStore>,
    turn: Mutex<()>,
}

impl MovingKeyStore {
    pub fn new(store: Arc<dyn CredentialStore>, earlier: Arc<dyn CredentialStore>) -> Self {
        Self {
            store,
            earlier,
            turn: Mutex::new(()),
        }
    }

    fn take_turn(&self) -> MutexGuard<'_, ()> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn remove_earlier_if_saved(&self, service: &str, account: &str, secret: &str) {
        if self.store.read(service, account).ok().flatten().as_deref() == Some(secret) {
            let _ = self.earlier.remove(service, account);
        }
    }
}

impl CredentialStore for MovingKeyStore {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
        let _turn = self.take_turn();
        if let Some(secret) = self.store.read(service, account)? {
            return Ok(Some(secret).filter(|secret| !secret.is_empty()));
        }
        let earlier = self.earlier.read(service, account).ok().flatten();
        if let Some(secret) = &earlier
            && self.store.write(service, account, secret).is_ok()
        {
            self.remove_earlier_if_saved(service, account, secret);
        }
        Ok(earlier)
    }

    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
        let _turn = self.take_turn();
        self.store.write(service, account, secret)?;
        self.remove_earlier_if_saved(service, account, secret);
        Ok(())
    }

    fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
        let _turn = self.take_turn();
        let had = self
            .store
            .read(service, account)?
            .is_some_and(|secret| !secret.is_empty());
        let had_earlier = self.earlier.remove(service, account)?;
        if !had && !had_earlier {
            return Ok(false);
        }
        if self.store.write(service, account, "").is_err() && had {
            self.store.remove(service, account)?;
        }
        Ok(true)
    }
}

/// A folder of keys kept for the user alone, one file each, sealed with DPAPI on Windows.
/// An entry in an earlier store moves here once, when its key is first read, and never after its
/// key was saved or removed here.
pub struct FileKeyStore {
    folder: PathBuf,
    newer: Option<Arc<dyn CredentialStore>>,
    older: Option<Arc<dyn CredentialStore>>,
    turn: Mutex<()>,
}

impl FileKeyStore {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            newer: None,
            older: None,
            turn: Mutex::new(()),
        }
    }

    /// Moves entries from `store`, which win once over a file HikariSub's Qt builds wrote.
    pub fn with_newer_entries(mut self, store: Arc<dyn CredentialStore>) -> Self {
        self.newer = Some(store);
        self
    }

    /// Moves entries from `store` for keys that have no file.
    pub fn with_older_entries(mut self, store: Arc<dyn CredentialStore>) -> Self {
        self.older = Some(store);
        self
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn take_turn(&self) -> Result<MutexGuard<'_, ()>, CredentialError> {
        if self.folder.as_os_str().is_empty() {
            return Err(CredentialError::Unavailable);
        }
        Ok(self.turn.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn key_path(&self, service: &str, account: &str) -> PathBuf {
        // MUST KILL: files of APP_KEY_SERVICE are named without it, as HikariSub's Qt builds named them.
        let key_id = match service {
            "" | APP_KEY_SERVICE => account.to_owned(),
            _ => format!("{service}:{account}"),
        };
        self.folder
            .join(format!("{}.key", hex_encode(key_id.as_bytes())))
    }

    fn write_file(
        &self,
        service: &str,
        account: &str,
        sealed: &[u8],
    ) -> Result<(), CredentialError> {
        fs::create_dir_all(&self.folder).map_err(|e| CredentialError::Other(e.to_string()))?;
        if !keep_for_user_alone(&self.folder) {
            return Err(CredentialError::NotPrivate);
        }
        let dest = self.key_path(service, account);
        let tmp = dest.with_extension("key.tmp");
        let contents = [SETTLED, sealed].concat();
        let written = match write_private_file(&tmp, &contents).and_then(|()| fs::read(&tmp)) {
            Ok(read_back) if read_back != contents => Err(CredentialError::Other(
                "the saved key reads back differently".to_owned(),
            )),
            Ok(_) if !keep_for_user_alone(&tmp) => Err(CredentialError::NotPrivate),
            Ok(_) => Ok(()),
            Err(err) => Err(CredentialError::Other(err.to_string())),
        };
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
            return written;
        }
        if let Err(err) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&tmp);
            return Err(CredentialError::Other(err.to_string()));
        }
        Ok(())
    }

    fn read_file(&self, service: &str, account: &str) -> Result<KeyFile, CredentialError> {
        let bytes = fs::read(self.key_path(service, account)).map_err(|err| file_error(&err))?;
        Ok(match bytes.strip_prefix(SETTLED) {
            Some([]) => KeyFile::Removed,
            Some(sealed) => KeyFile::Settled(sealed.to_vec()),
            None => KeyFile::FromQt(bytes),
        })
    }

    /// Deletes the earlier entries only after `secret` is on disk and can be read again.
    fn settle(&self, service: &str, account: &str, secret: &str) -> Result<(), CredentialError> {
        let sealed = seal_bytes(secret.as_bytes())?;
        if unseal_text(&sealed)? != secret {
            return Err(CredentialError::Other("the key can't be sealed".to_owned()));
        }
        self.write_file(service, account, &sealed)?;
        let _ = self.remove_earlier(service, account);
        Ok(())
    }

    fn remove_earlier(&self, service: &str, account: &str) -> Result<bool, CredentialError> {
        let [newer, older] = [&self.newer, &self.older].map(|earlier| {
            earlier
                .as_ref()
                .map_or(Ok(false), |earlier| earlier.remove(service, account))
                .map_err(|err| CredentialError::Other(err.to_string()))
        });
        Ok(newer? | older?)
    }

    pub fn read_secret(&self, service: &str, account: &str) -> Result<String, CredentialError> {
        let _turn = self.take_turn()?;
        let from_qt = match self.read_file(service, account) {
            Ok(KeyFile::Settled(sealed)) => return unseal_text(&sealed),
            Ok(KeyFile::Removed) => return Err(CredentialError::NotFound),
            Ok(KeyFile::FromQt(sealed)) => Some(sealed),
            Err(CredentialError::NotFound) => None,
            Err(err) => return Err(err),
        };
        let entry = |earlier: &Option<Arc<dyn CredentialStore>>| match earlier {
            Some(earlier) => earlier.read(service, account),
            None => Ok(None),
        };
        let secret = match (entry(&self.newer), from_qt) {
            (Ok(Some(secret)), _) => secret,
            (Ok(None), Some(sealed)) => unseal_text(&sealed)?,
            (Ok(None), None) => entry(&self.older)
                .ok()
                .flatten()
                .ok_or(CredentialError::NotFound)?,
            (Err(_), Some(sealed)) => return unseal_text(&sealed),
            (Err(_), None) => return Err(CredentialError::NotFound),
        };
        let _ = self.settle(service, account, &secret);
        Ok(secret)
    }

    pub fn write_secret(
        &self,
        service: &str,
        account: &str,
        secret: &str,
    ) -> Result<(), CredentialError> {
        let _turn = self.take_turn()?;
        self.settle(service, account, secret)
    }

    pub fn remove_secret(&self, service: &str, account: &str) -> Result<(), CredentialError> {
        let _turn = self.take_turn()?;
        let had_file = !matches!(
            self.read_file(service, account),
            Ok(KeyFile::Removed) | Err(CredentialError::NotFound)
        );
        let removed_earlier = self.remove_earlier(service, account);
        if !had_file && removed_earlier == Ok(false) {
            return Err(CredentialError::NotFound);
        }
        if self.write_file(service, account, &[]).is_err() && had_file {
            fs::remove_file(self.key_path(service, account)).map_err(|err| file_error(&err))?;
        }
        removed_earlier.map(|_| ())
    }
}

/// Starts a file whose key has moved, been saved or been removed here: its earlier entries no
/// longer count. A removed key's file holds nothing else.
const SETTLED: &[u8] = b"HKR1";

enum KeyFile {
    Settled(Vec<u8>),
    Removed,
    FromQt(Vec<u8>),
}

fn unseal_text(sealed: &[u8]) -> Result<String, CredentialError> {
    String::from_utf8(unseal_bytes(sealed)?)
        .map_err(|e| CredentialError::Other(format!("invalid UTF-8 secret: {e}")))
}

fn file_error(err: &io::Error) -> CredentialError {
    match err.kind() {
        io::ErrorKind::NotFound => CredentialError::NotFound,
        io::ErrorKind::PermissionDenied => CredentialError::Denied,
        _ => CredentialError::Other(err.to_string()),
    }
}

impl CredentialStore for FileKeyStore {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
        match self.read_secret(service, account) {
            Ok(secret) => Ok(Some(secret)),
            Err(CredentialError::NotFound) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
        self.write_secret(service, account, secret)
            .map_err(Into::into)
    }

    fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
        match self.remove_secret(service, account) {
            Ok(()) => Ok(true),
            Err(CredentialError::NotFound) => Ok(false),
            Err(err) => Err(err.into()),
        }
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn write_private_file(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(data)?;
    file.sync_all()
}

#[cfg(windows)]
fn seal_bytes(data: &[u8]) -> Result<Vec<u8>, CredentialError> {
    dpapi_transform(data, true)
}

#[cfg(windows)]
fn unseal_bytes(data: &[u8]) -> Result<Vec<u8>, CredentialError> {
    dpapi_transform(data, false)
}

#[cfg(not(windows))]
fn seal_bytes(data: &[u8]) -> Result<Vec<u8>, CredentialError> {
    Ok(data.to_vec())
}

#[cfg(not(windows))]
fn unseal_bytes(data: &[u8]) -> Result<Vec<u8>, CredentialError> {
    Ok(data.to_vec())
}

#[cfg(windows)]
fn dpapi_transform(data: &[u8], seal: bool) -> Result<Vec<u8>, CredentialError> {
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    let len = u32::try_from(data.len())
        .map_err(|_| CredentialError::Other("secret exceeds DPAPI size limit".to_owned()))?;
    let input = CRYPT_INTEGER_BLOB {
        cbData: len,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` points to `data` for the duration of the synchronous DPAPI call; `output.pbData` is freed via LocalFree.
    let ok = unsafe {
        if seal {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 || output.pbData.is_null() {
        return Err(CredentialError::Other("DPAPI operation failed".to_owned()));
    }
    // SAFETY: DPAPI allocated `output.cbData` bytes at `output.pbData`; zero before releasing.
    let result = unsafe {
        let slice = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copied = slice.to_vec();
        for b in slice {
            ptr::write_volatile(b, 0);
        }
        LocalFree(output.pbData.cast());
        copied
    };
    Ok(result)
}

#[cfg(target_os = "linux")]
mod os_backend {
    use super::CredentialError;
    use oo7::dbus::{Collection, Error as DbusError, Service, ServiceError as SecretServiceError};
    use oo7::zbus;
    use std::collections::HashMap;
    use std::time::Duration;

    const KEYRING_NAMES: [&str; 3] = [
        "org.freedesktop.secrets",
        "org.kde.kwalletd6",
        "org.kde.kwalletd5",
    ];

    fn attrs(service: &str, account: &str) -> HashMap<String, String> {
        HashMap::from([
            ("service".to_owned(), service.to_owned()),
            ("account".to_owned(), account.to_owned()),
        ])
    }

    fn map_err(err: DbusError) -> CredentialError {
        match err {
            DbusError::Dismissed | DbusError::Service(SecretServiceError::IsLocked(_)) => {
                CredentialError::Denied
            }
            DbusError::NotFound(_)
            | DbusError::Deleted
            | DbusError::Service(SecretServiceError::NoSuchObject(_)) => CredentialError::NotFound,
            DbusError::ZBus(_) | DbusError::IO(_) => CredentialError::Unavailable,
            other => CredentialError::Other(other.to_string()),
        }
    }

    async fn open_collection() -> Result<Collection, CredentialError> {
        let cnx = zbus::connection::Builder::session()
            .method_timeout(Duration::from_secs(10))
            .build()
            .await
            .map_err(|_| CredentialError::Unavailable)?;
        let dbus = zbus::fdo::DBusProxy::new(&cnx)
            .await
            .map_err(|_| CredentialError::Unavailable)?;
        let activatable = dbus
            .list_activatable_names()
            .await
            .map_err(|_| CredentialError::Unavailable)?;
        let mut reachable = false;
        for name in KEYRING_NAMES {
            if activatable.iter().any(|n| n.as_str() == name) {
                reachable = true;
                break;
            }
            if let Ok(bus_name) = zbus::names::BusName::try_from(name)
                && dbus.name_has_owner(bus_name).await.unwrap_or(false)
            {
                reachable = true;
                break;
            }
        }
        if !reachable {
            return Err(CredentialError::Unavailable);
        }
        let svc = Service::new_with_connection(&cnx).await.map_err(map_err)?;
        let collection = svc.default_collection().await.map_err(map_err)?;
        if collection.is_locked().await.map_err(map_err)? {
            collection.unlock(None).await.map_err(map_err)?;
        }
        Ok(collection)
    }

    pub fn read_secret(service: &str, account: &str) -> Result<String, CredentialError> {
        read_item(&attrs(service, account))
    }

    pub fn read_item(attrs: &HashMap<String, String>) -> Result<String, CredentialError> {
        futures_lite::future::block_on(async {
            let collection = open_collection().await?;
            let items = collection.search_items(attrs).await.map_err(map_err)?;
            let Some(item) = items.into_iter().next() else {
                return Err(CredentialError::NotFound);
            };
            if item.is_locked().await.map_err(map_err)? {
                item.unlock(None).await.map_err(map_err)?;
            }
            let secret = item.secret().await.map_err(map_err)?;
            String::from_utf8(secret.as_bytes().to_vec())
                .map_err(|e| CredentialError::Other(format!("invalid UTF-8 secret: {e}")))
        })
    }

    pub fn write_secret(service: &str, account: &str, secret: &str) -> Result<(), CredentialError> {
        futures_lite::future::block_on(async {
            let collection = open_collection().await?;
            let label = format!("{service}: {account}");
            collection
                .create_item(
                    &label,
                    &attrs(service, account),
                    oo7::Secret::text(secret),
                    true,
                    None,
                )
                .await
                .map_err(map_err)?;
            Ok(())
        })
    }

    pub fn remove_secret(service: &str, account: &str) -> Result<(), CredentialError> {
        remove_items(&attrs(service, account))
    }

    pub fn remove_items(attrs: &HashMap<String, String>) -> Result<(), CredentialError> {
        futures_lite::future::block_on(async {
            let collection = open_collection().await?;
            let items = collection.search_items(attrs).await.map_err(map_err)?;
            if items.is_empty() {
                return Err(CredentialError::NotFound);
            }
            for item in items {
                item.delete(None).await.map_err(map_err)?;
            }
            Ok(())
        })
    }
}

#[cfg(windows)]
mod os_backend {
    use super::{CredentialError, unseal_bytes};
    use std::ptr;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    };

    fn target_wide(service: &str, account: &str) -> Vec<u16> {
        format!("{service}/{account}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect()
    }

    fn map_last_error() -> CredentialError {
        // SAFETY: Reading thread-local Win32 error code immediately after failed call.
        match unsafe { GetLastError() } {
            ERROR_NOT_FOUND => CredentialError::NotFound,
            ERROR_ACCESS_DENIED => CredentialError::Denied,
            code => CredentialError::Other(format!("Win32 credential error {code}")),
        }
    }

    pub fn read_secret(service: &str, account: &str) -> Result<String, CredentialError> {
        read_item(&target_wide(service, account))
    }

    /// Reads an entry of ours, or one QtKeychain split over its attributes because of its size.
    pub fn read_item(target: &[u16]) -> Result<String, CredentialError> {
        let mut cred: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: `target` is NUL-terminated UTF-16; `cred` is freed via CredFree on success.
        let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) };
        if ok == 0 || cred.is_null() {
            return Err(map_last_error());
        }
        // SAFETY: CredReadW filled `cred`; every blob and attribute lives until CredFree.
        let (data, split) = unsafe {
            let c = &*cred;
            let mut data = copy_blob(c.CredentialBlob, c.CredentialBlobSize);
            for i in 0..c.AttributeCount as usize {
                let attribute = &*c.Attributes.add(i);
                data.extend(copy_blob(attribute.Value, attribute.ValueSize));
            }
            let split = c.AttributeCount > 0;
            CredFree(cred.cast());
            (data, split)
        };
        let data = if split { unseal_bytes(&data)? } else { data };
        String::from_utf8(data)
            .map_err(|e| CredentialError::Other(format!("invalid UTF-8 secret: {e}")))
    }

    unsafe fn copy_blob(bytes: *const u8, len: u32) -> Vec<u8> {
        if bytes.is_null() || len == 0 {
            return Vec::new();
        }
        // SAFETY: The caller passes a buffer of `len` bytes.
        unsafe { std::slice::from_raw_parts(bytes, len as usize) }.to_vec()
    }

    pub fn write_secret(service: &str, account: &str, secret: &str) -> Result<(), CredentialError> {
        let mut target = target_wide(service, account);
        let mut user: Vec<u16> = account.encode_utf16().chain(std::iter::once(0)).collect();
        let mut blob = secret.as_bytes().to_vec();
        let blob_len = u32::try_from(blob.len())
            .map_err(|_| CredentialError::Other("secret too large".to_owned()))?;
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            UserName: user.as_mut_ptr(),
            CredentialBlobSize: blob_len,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..CREDENTIALW::default()
        };
        // SAFETY: All pointers inside `cred` remain valid for the synchronous CredWriteW call.
        let ok = unsafe { CredWriteW(&cred, 0) };
        for b in &mut blob {
            // SAFETY: Zeroing secret buffer before drop.
            unsafe { ptr::write_volatile(b, 0) };
        }
        if ok == 0 {
            return Err(map_last_error());
        }
        Ok(())
    }

    pub fn remove_secret(service: &str, account: &str) -> Result<(), CredentialError> {
        remove_items(&target_wide(service, account))
    }

    pub fn remove_items(target: &[u16]) -> Result<(), CredentialError> {
        // SAFETY: `target` is a NUL-terminated UTF-16 string.
        let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            return Err(map_last_error());
        }
        Ok(())
    }
}

/// The entries HikariSub's Qt builds left in Credential Manager or the Linux keyring, to read
/// and remove.
#[cfg(any(windows, target_os = "linux"))]
struct QtCredentialStore;

#[cfg(target_os = "linux")]
impl QtCredentialStore {
    // KWallet's Secret Service lists its own entries with the same two attributes.
    fn target(service: &str, account: &str) -> Option<HashMap<String, String>> {
        (service == APP_KEY_SERVICE).then(|| {
            HashMap::from([
                ("server".to_owned(), "HikariSub".to_owned()),
                ("user".to_owned(), format!("ai-provider/{account}")),
            ])
        })
    }
}

#[cfg(windows)]
impl QtCredentialStore {
    fn target(service: &str, account: &str) -> Option<Vec<u16>> {
        (service == APP_KEY_SERVICE).then(|| {
            format!("ai-provider/{account}@HikariSub")
                .encode_utf16()
                .chain([0])
                .collect()
        })
    }
}

#[cfg(any(windows, target_os = "linux"))]
impl CredentialStore for QtCredentialStore {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
        let Some(target) = Self::target(service, account) else {
            return Ok(None);
        };
        match os_backend::read_item(&target) {
            Ok(secret) => Ok(Some(secret)),
            Err(CredentialError::NotFound) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn write(&self, _service: &str, _account: &str, _secret: &str) -> Result<(), ServiceError> {
        Err(CredentialError::Unavailable.into())
    }

    fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
        let Some(target) = Self::target(service, account) else {
            return Ok(false);
        };
        match os_backend::remove_items(&target) {
            Ok(()) => Ok(true),
            Err(CredentialError::NotFound) => Ok(false),
            Err(err) => Err(err.into()),
        }
    }
}

#[cfg(target_os = "macos")]
mod os_backend {
    use super::CredentialError;
    use std::ffi::c_void;
    use std::ptr;

    type CFAllocatorRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFMutableDictionaryRef = *mut c_void;
    type CFStringRef = *const c_void;
    type CFDataRef = *const c_void;
    type CFTypeRef = *const c_void;
    type CFIndex = isize;
    type OSStatus = i32;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const ERR_SEC_SUCCESS: OSStatus = 0;
    const ERR_SEC_USER_CANCELED: OSStatus = -128;
    const ERR_SEC_AUTH_FAILED: OSStatus = -25293;
    const ERR_SEC_DUPLICATE_ITEM: OSStatus = -25299;
    const ERR_SEC_ITEM_NOT_FOUND: OSStatus = -25300;
    const ERR_SEC_INTERACTION_NOT_ALLOWED: OSStatus = -25308;

    #[repr(C)]
    struct CfOpaque([u8; 0]);

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFAllocatorDefault: CFAllocatorRef;
        static kCFBooleanTrue: CFTypeRef;
        static kCFTypeDictionaryKeyCallBacks: CfOpaque;
        static kCFTypeDictionaryValueCallBacks: CfOpaque;

        fn CFRelease(cf: CFTypeRef);
        fn CFStringCreateWithBytes(
            alloc: CFAllocatorRef,
            bytes: *const u8,
            num_bytes: CFIndex,
            encoding: u32,
            is_external_representation: u8,
        ) -> CFStringRef;
        fn CFDataCreate(alloc: CFAllocatorRef, bytes: *const u8, length: CFIndex) -> CFDataRef;
        fn CFDataGetLength(the_data: CFDataRef) -> CFIndex;
        fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
        fn CFDictionaryCreateMutable(
            allocator: CFAllocatorRef,
            capacity: CFIndex,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFMutableDictionaryRef;
        fn CFDictionarySetValue(the_dict: CFMutableDictionaryRef, key: CFTypeRef, value: CFTypeRef);
    }

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecClass: CFStringRef;
        static kSecClassGenericPassword: CFStringRef;
        static kSecAttrService: CFStringRef;
        static kSecAttrAccount: CFStringRef;
        static kSecAttrAccessible: CFStringRef;
        static kSecAttrAccessibleWhenUnlockedThisDeviceOnly: CFStringRef;
        static kSecValueData: CFStringRef;
        static kSecReturnData: CFStringRef;
        static kSecMatchLimit: CFStringRef;
        static kSecMatchLimitOne: CFStringRef;

        fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemAdd(attributes: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemUpdate(query: CFDictionaryRef, attributes_to_update: CFDictionaryRef)
        -> OSStatus;
        fn SecItemDelete(query: CFDictionaryRef) -> OSStatus;
    }

    struct CfOwned(CFTypeRef);

    impl Drop for CfOwned {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned CoreFoundation object created with Create/Copy.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn cf_string(s: &str) -> Result<CfOwned, CredentialError> {
        let len = CFIndex::try_from(s.len())
            .map_err(|_| CredentialError::Other("keychain string too long".to_owned()))?;
        // SAFETY: `s.as_ptr()` is valid UTF-8 for `len` bytes during the synchronous call.
        let raw = unsafe {
            CFStringCreateWithBytes(
                kCFAllocatorDefault,
                s.as_ptr(),
                len,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        if raw.is_null() {
            return Err(CredentialError::Unavailable);
        }
        Ok(CfOwned(raw))
    }

    fn cf_data(bytes: &[u8]) -> Result<CfOwned, CredentialError> {
        let len = CFIndex::try_from(bytes.len())
            .map_err(|_| CredentialError::Other("keychain secret too large".to_owned()))?;
        // SAFETY: `bytes.as_ptr()` is valid for `len` bytes during the synchronous call.
        let raw = unsafe { CFDataCreate(kCFAllocatorDefault, bytes.as_ptr(), len) };
        if raw.is_null() {
            return Err(CredentialError::Unavailable);
        }
        Ok(CfOwned(raw))
    }

    fn cf_dict() -> Result<CfOwned, CredentialError> {
        // SAFETY: Standard CoreFoundation mutable dictionary creation with retain/release callbacks.
        let raw = unsafe {
            CFDictionaryCreateMutable(
                kCFAllocatorDefault,
                0,
                (&raw const kCFTypeDictionaryKeyCallBacks).cast::<c_void>(),
                (&raw const kCFTypeDictionaryValueCallBacks).cast::<c_void>(),
            )
        };
        if raw.is_null() {
            return Err(CredentialError::Unavailable);
        }
        Ok(CfOwned(raw.cast()))
    }

    fn dict_set(dict: &CfOwned, key: CFTypeRef, value: CFTypeRef) {
        // SAFETY: `dict.0` is a valid CFMutableDictionaryRef and `key`/`value` are valid CFTypeRefs.
        unsafe { CFDictionarySetValue(dict.0.cast_mut(), key, value) };
    }

    fn map_status(status: OSStatus) -> CredentialError {
        match status {
            ERR_SEC_ITEM_NOT_FOUND => CredentialError::NotFound,
            ERR_SEC_AUTH_FAILED | ERR_SEC_USER_CANCELED | ERR_SEC_INTERACTION_NOT_ALLOWED => {
                CredentialError::Denied
            }
            code => CredentialError::Other(format!("macOS Keychain error {code}")),
        }
    }

    fn base_query(service: &str, account: &str) -> Result<CfOwned, CredentialError> {
        let dict = cf_dict()?;
        let svc = cf_string(service)?;
        let acct = cf_string(account)?;
        // SAFETY: Static Security.framework CFStringRef constants are immutable process globals.
        unsafe {
            dict_set(&dict, kSecClass, kSecClassGenericPassword);
            dict_set(&dict, kSecAttrService, svc.0);
            dict_set(&dict, kSecAttrAccount, acct.0);
        }
        Ok(dict)
    }

    pub fn read_secret(service: &str, account: &str) -> Result<String, CredentialError> {
        let query = base_query(service, account)?;
        // SAFETY: Static Security/CoreFoundation constants are immutable process globals.
        unsafe {
            dict_set(&query, kSecReturnData, kCFBooleanTrue);
            dict_set(&query, kSecMatchLimit, kSecMatchLimitOne);
        }
        let mut result: CFTypeRef = ptr::null();
        // SAFETY: `query.0` is a valid CFDictionaryRef; `result` receives a retained CFDataRef on success.
        let status = unsafe { SecItemCopyMatching(query.0, &mut result) };
        if status != ERR_SEC_SUCCESS {
            return Err(map_status(status));
        }
        if result.is_null() {
            return Err(CredentialError::NotFound);
        }
        let data = CfOwned(result);
        // SAFETY: `SecItemCopyMatching` with `kSecReturnData = true` returns a valid CFDataRef.
        let bytes = unsafe {
            let len = usize::try_from(CFDataGetLength(data.0))
                .map_err(|_| CredentialError::Other("invalid Keychain length".to_owned()))?;
            let ptr = CFDataGetBytePtr(data.0);
            if ptr.is_null() || len == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(ptr, len).to_vec()
            }
        };
        String::from_utf8(bytes)
            .map_err(|e| CredentialError::Other(format!("invalid UTF-8 secret: {e}")))
    }

    pub fn write_secret(service: &str, account: &str, secret: &str) -> Result<(), CredentialError> {
        let attrs = base_query(service, account)?;
        let data = cf_data(secret.as_bytes())?;
        // SAFETY: `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` without `kSecAttrSynchronizable` keeps the item local-only.
        unsafe {
            dict_set(
                &attrs,
                kSecAttrAccessible,
                kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            );
            dict_set(&attrs, kSecValueData, data.0);
        }
        // SAFETY: `attrs.0` is a valid CFDictionaryRef for synchronous SecItemAdd.
        let status = unsafe { SecItemAdd(attrs.0, ptr::null_mut()) };
        if status == ERR_SEC_SUCCESS {
            return Ok(());
        }
        if status == ERR_SEC_DUPLICATE_ITEM {
            let query = base_query(service, account)?;
            let update = cf_dict()?;
            // SAFETY: Static Security.framework keys are immutable process globals.
            unsafe {
                dict_set(
                    &update,
                    kSecAttrAccessible,
                    kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                );
                dict_set(&update, kSecValueData, data.0);
            }
            // SAFETY: `query.0` and `update.0` are valid CFDictionaryRefs for synchronous SecItemUpdate.
            let update_status = unsafe { SecItemUpdate(query.0, update.0) };
            return if update_status == ERR_SEC_SUCCESS {
                Ok(())
            } else {
                Err(map_status(update_status))
            };
        }
        Err(map_status(status))
    }

    pub fn remove_secret(service: &str, account: &str) -> Result<(), CredentialError> {
        let query = base_query(service, account)?;
        // SAFETY: `query.0` is a valid CFDictionaryRef for synchronous SecItemDelete.
        let status = unsafe { SecItemDelete(query.0) };
        if status == ERR_SEC_SUCCESS {
            Ok(())
        } else {
            Err(map_status(status))
        }
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
mod os_backend {
    use super::CredentialError;

    pub fn read_secret(_service: &str, _account: &str) -> Result<String, CredentialError> {
        Err(CredentialError::Unavailable)
    }

    pub fn write_secret(
        _service: &str,
        _account: &str,
        _secret: &str,
    ) -> Result<(), CredentialError> {
        Err(CredentialError::Unavailable)
    }

    pub fn remove_secret(_service: &str, _account: &str) -> Result<(), CredentialError> {
        Err(CredentialError::Unavailable)
    }
}

#[cfg(test)]
mod local_only_tests {
    use super::*;

    #[test]
    fn local_only_key_store_handles_absent_key_and_never_uses_file_fallback() {
        let store = local_only_key_store();
        let account = format!("hikari-local-only-absent-{}", std::process::id());
        let service = "hikarisub.account.test";
        match store.read(service, &account) {
            Ok(val) => assert_eq!(val, None),
            Err(ServiceError::Unsupported(_)) | Err(ServiceError::Denied(_)) => {}
            Err(other) => panic!("unexpected local_only_key_store read error: {other}"),
        }
        match store.remove(service, &account) {
            Ok(removed) => assert!(!removed),
            Err(ServiceError::Unsupported(_)) | Err(ServiceError::Denied(_)) => {}
            Err(other) => panic!("unexpected local_only_key_store remove error: {other}"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn local_only_key_store_writes_cred_persist_local_machine_directly() {
        use std::ptr;
        use windows_sys::Win32::Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW,
        };

        let store = local_only_key_store();
        let service = "hikarisub.account.test";
        let account = format!("local-only-{}", std::process::id());
        let secret = "hka_test_non_roaming_token";

        store.write(service, &account, secret).unwrap();
        assert_eq!(
            store.read(service, &account).unwrap().as_deref(),
            Some(secret)
        );

        let target: Vec<u16> = format!("{service}/{account}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut cred: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: `target` is NUL-terminated UTF-16; `cred` is freed via CredFree on success.
        let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) };
        assert_ne!(ok, 0);
        // SAFETY: CredReadW populated `cred`; read Persist then release with CredFree.
        let persist = unsafe {
            let p = (*cred).Persist;
            CredFree(cred.cast());
            p
        };
        assert_eq!(persist, CRED_PERSIST_LOCAL_MACHINE);

        assert!(store.remove(service, &account).unwrap());
        assert_eq!(store.read(service, &account).unwrap(), None);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::ptr;
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIAL_ATTRIBUTEW, CREDENTIALW,
        CredWriteW,
    };

    fn write_as_qtkeychain(account: &str, blob: &[u8], attributes: &[&[u8]]) {
        let mut target = QtCredentialStore::target(APP_KEY_SERVICE, account).unwrap();
        let mut keyword: Vec<u16> = "QtKeychain Attrib\0".encode_utf16().collect();
        let mut attributes: Vec<CREDENTIAL_ATTRIBUTEW> = attributes
            .iter()
            .map(|value| CREDENTIAL_ATTRIBUTEW {
                Keyword: keyword.as_mut_ptr(),
                Flags: 0,
                ValueSize: value.len() as u32,
                Value: value.as_ptr().cast_mut(),
            })
            .collect();
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: attributes.len() as u32,
            Attributes: if attributes.is_empty() {
                ptr::null_mut()
            } else {
                attributes.as_mut_ptr()
            },
            ..CREDENTIALW::default()
        };
        // SAFETY: Every pointer in `entry` is valid for the synchronous call.
        let written = unsafe { CredWriteW(&entry, 0) };
        assert_ne!(written, 0, "{}", io::Error::last_os_error());
    }

    #[test]
    fn entries_of_earlier_versions_move_out_of_credential_manager_once() {
        let user_folder =
            std::env::temp_dir().join(format!("hikari-app-keys-{}", std::process::id()));
        let id = |name: &str| format!("test-{}-{name}", std::process::id());
        let large = "large sign-in ".repeat(300);
        let sealed = seal_bytes(large.as_bytes()).unwrap();
        let (blob, rest) = sealed.split_at(2560);
        write_as_qtkeychain(&id("qt"), b"sk-qt", &[]);
        write_as_qtkeychain(&id("large"), blob, &rest.chunks(256).collect::<Vec<_>>());
        let beta7 = OsCredentialStore::new();
        beta7
            .write_secret(APP_KEY_SERVICE, &id("beta7"), "sk-beta7")
            .unwrap();

        let store = app_key_store(Some(&user_folder));
        for (name, secret) in [
            ("qt", "sk-qt"),
            ("large", large.as_str()),
            ("beta7", "sk-beta7"),
        ] {
            for _ in 0..2 {
                let read = store.read(APP_KEY_SERVICE, &id(name)).unwrap();
                assert!(read.as_deref() == Some(secret), "{name}");
            }
            assert_eq!(beta7.read(APP_KEY_SERVICE, &id(name)), Ok(None), "{name}");
            assert_eq!(
                QtCredentialStore.read(APP_KEY_SERVICE, &id(name)),
                Ok(None),
                "{name}"
            );
            assert_eq!(store.remove(APP_KEY_SERVICE, &id(name)), Ok(true), "{name}");
        }
        fs::remove_dir_all(&user_folder).unwrap();
    }
}
