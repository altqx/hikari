use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

/// Per-user private file credential store sealed with Windows DPAPI, with one-time migration
/// from an earlier [`CredentialStore`] (such as Windows Credential Manager).
pub struct FileKeyStore {
    folder: PathBuf,
    earlier: Option<Arc<dyn CredentialStore>>,
}

impl FileKeyStore {
    pub fn new(folder: impl Into<PathBuf>, earlier: Option<Arc<dyn CredentialStore>>) -> Self {
        Self {
            folder: folder.into(),
            earlier,
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn key_path(&self, service: &str, account: &str) -> PathBuf {
        let mut key_id = String::with_capacity(service.len() + account.len() + 1);
        if !service.is_empty() {
            key_id.push_str(service);
            key_id.push(':');
        }
        key_id.push_str(account);
        let hex = hex_encode(key_id.as_bytes());
        self.folder.join(format!("{hex}.key"))
    }

    fn save_sealed(
        &self,
        service: &str,
        account: &str,
        secret: &str,
    ) -> Result<(), CredentialError> {
        if self.folder.as_os_str().is_empty() {
            return Err(CredentialError::Unavailable);
        }
        fs::create_dir_all(&self.folder).map_err(|e| CredentialError::Other(e.to_string()))?;
        if !keep_for_user_alone(&self.folder) {
            return Err(CredentialError::NotPrivate);
        }
        let sealed = seal_bytes(secret.as_bytes())?;
        let dest = self.key_path(service, account);
        let tmp = dest.with_extension("key.tmp");
        write_private_file(&tmp, &sealed).map_err(|e| CredentialError::Other(e.to_string()))?;
        if !keep_for_user_alone(&tmp) {
            let _ = fs::remove_file(&tmp);
            return Err(CredentialError::NotPrivate);
        }
        if let Err(err) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&tmp);
            return Err(CredentialError::Other(err.to_string()));
        }
        Ok(())
    }

    pub fn read_secret(&self, service: &str, account: &str) -> Result<String, CredentialError> {
        if self.folder.as_os_str().is_empty() {
            return Err(CredentialError::Unavailable);
        }
        let path = self.key_path(service, account);
        match fs::read(&path) {
            Ok(bytes) => {
                let plain = unseal_bytes(&bytes)?;
                String::from_utf8(plain)
                    .map_err(|e| CredentialError::Other(format!("invalid UTF-8 secret: {e}")))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let Some(ref earlier) = self.earlier else {
                    return Err(CredentialError::NotFound);
                };
                match earlier.read(service, account) {
                    Ok(Some(secret)) => {
                        if self.save_sealed(service, account, &secret).is_ok() {
                            let _ = earlier.remove(service, account);
                        }
                        Ok(secret)
                    }
                    _ => Err(CredentialError::NotFound),
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                Err(CredentialError::Denied)
            }
            Err(err) => Err(CredentialError::Other(err.to_string())),
        }
    }

    pub fn write_secret(
        &self,
        service: &str,
        account: &str,
        secret: &str,
    ) -> Result<(), CredentialError> {
        if self.folder.as_os_str().is_empty() {
            return Err(CredentialError::Unavailable);
        }
        self.save_sealed(service, account, secret)
    }

    pub fn remove_secret(&self, service: &str, account: &str) -> Result<(), CredentialError> {
        if self.folder.as_os_str().is_empty() {
            return Err(CredentialError::Unavailable);
        }
        if let Some(ref earlier) = self.earlier {
            let _ = earlier.remove(service, account);
        }
        let path = self.key_path(service, account);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                Err(CredentialError::NotFound)
            }
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                Err(CredentialError::Denied)
            }
            Err(err) => Err(CredentialError::Other(err.to_string())),
        }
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

fn write_private_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(data)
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
        futures_lite::future::block_on(async {
            let collection = open_collection().await?;
            let items = collection
                .search_items(&attrs(service, account))
                .await
                .map_err(map_err)?;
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
        futures_lite::future::block_on(async {
            let collection = open_collection().await?;
            let items = collection
                .search_items(&attrs(service, account))
                .await
                .map_err(map_err)?;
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
    use super::CredentialError;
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
        let target = target_wide(service, account);
        let mut cred: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: `target` is NUL-terminated UTF-16; `cred` is freed via CredFree on success.
        let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) };
        if ok == 0 || cred.is_null() {
            return Err(map_last_error());
        }
        // SAFETY: `cred` points to a valid CREDENTIALW allocated by CredReadW.
        let bytes = unsafe {
            let c = &*cred;
            let data = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            };
            CredFree(cred.cast());
            data
        };
        String::from_utf8(bytes)
            .map_err(|e| CredentialError::Other(format!("invalid UTF-8 secret: {e}")))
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
        let target = target_wide(service, account);
        // SAFETY: `target` is a NUL-terminated UTF-16 string.
        let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            return Err(map_last_error());
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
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
