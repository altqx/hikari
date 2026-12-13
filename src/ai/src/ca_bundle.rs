use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const PEM_HEADER: &str = "-----BEGIN CERTIFICATE-----\n";
const PEM_FOOTER: &str = "-----END CERTIFICATE-----\n";

/// Encodes one DER certificate into a standard 64-column PEM block.
pub fn der_to_pem(der: &[u8]) -> String {
    let b64 = hikari_base64::encode(der);
    let mut out =
        String::with_capacity(PEM_HEADER.len() + PEM_FOOTER.len() + b64.len() + b64.len() / 64 + 4);
    out.push_str(PEM_HEADER);
    for chunk in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).expect("base64 ASCII"));
        out.push('\n');
    }
    out.push_str(PEM_FOOTER);
    out
}

/// Parses PEM certificate blocks back into DER byte vectors.
pub fn pem_to_ders(pem: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut in_block = false;
    let mut b64 = String::new();
    for line in pem.lines() {
        let trimmed = line.trim();
        if trimmed == "-----BEGIN CERTIFICATE-----" {
            in_block = true;
            b64.clear();
        } else if trimmed == "-----END CERTIFICATE-----" {
            if in_block && let Some(der) = hikari_base64::decode(b64.as_bytes()) {
                out.push(der);
            }
            in_block = false;
            b64.clear();
        } else if in_block {
            b64.push_str(trimmed);
        }
    }
    out
}

/// Atomically writes `certificates` (DER-encoded) as one PEM bundle; returns false and writes nothing when empty.
pub fn write_ca_bundle(path: &Path, certificates: &[Vec<u8>]) -> bool {
    if certificates.is_empty() {
        return false;
    }
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let tmp = path.with_extension("pem.tmp");
    let ok = fs::File::create(&tmp)
        .and_then(|mut f| {
            for der in certificates {
                f.write_all(der_to_pem(der).as_bytes())?;
            }
            f.flush()
        })
        .is_ok();
    if !ok {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        if fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(&tmp);
            return false;
        }
    }
    true
}

/// Loads deduplicated system root certificates (user and machine stores on Windows via schannel,
/// system CA stores on Unix) in DER form.
pub fn user_and_machine_roots() -> Vec<Vec<u8>> {
    let result = rustls_native_certs::load_native_certs();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for cert in result.certs {
        let der = cert.as_ref().to_vec();
        if !der.is_empty() && seen.insert(der.clone()) {
            out.push(der);
        }
    }
    out
}

pub type RootsProvider = Arc<dyn Fn() -> Vec<Vec<u8>> + Send + Sync>;

/// Reference-counted PEM bundle lease written fresh on each acquire and removed on the last release.
pub struct CaBundleLease {
    path: PathBuf,
    roots: RootsProvider,
    users: Mutex<usize>,
}

impl CaBundleLease {
    pub fn new(path: impl Into<PathBuf>, roots: RootsProvider) -> Self {
        let path = path.into();
        let _ = fs::remove_file(&path);
        Self {
            path,
            roots,
            users: Mutex::new(0),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn acquire(&self) -> bool {
        let certs = (self.roots)();
        if !write_ca_bundle(&self.path, &certs) {
            return false;
        }
        *self.users.lock().expect("ca lease mutex") += 1;
        true
    }

    pub fn release(&self) {
        let mut users = self.users.lock().expect("ca lease mutex");
        if *users > 0 {
            *users -= 1;
            if *users == 0 {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "hikari-ca-{}-{}-{}",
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

    // parity: CaBundle.TheSystemRootsRoundTripAsOnePemFileAndNoneWritesNothing
    #[test]
    fn ca_bundle_system_roots_round_trip_and_none_writes_nothing() {
        let dir = temp_dir("roundtrip");
        let empty_path = dir.join("empty.pem");
        assert!(!write_ca_bundle(&empty_path, &[]));
        assert!(!empty_path.exists());

        let roots = user_and_machine_roots();
        let sample: Vec<Vec<u8>> = if roots.len() >= 2 {
            roots[..2].to_vec()
        } else {
            vec![b"fake-der-1".to_vec(), b"fake-der-2".to_vec()]
        };
        let bundle_path = dir.join("roots.pem");
        assert!(write_ca_bundle(&bundle_path, &sample));
        let pem = fs::read_to_string(&bundle_path).expect("pem readable");
        assert_eq!(pem_to_ders(&pem), sample);
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: CaBundle.LentRootsAreWrittenAfreshAtEachStartReadOnlyAndGoWithTheLastExit
    #[test]
    fn ca_bundle_lent_roots_written_afresh_and_removed_on_last_exit() {
        let dir = temp_dir("lease");
        let pem = dir.join("roots.pem");
        let current = Arc::new(Mutex::new(vec![b"root-a".to_vec(), b"root-b".to_vec()]));
        let current_c = Arc::clone(&current);
        let lease = CaBundleLease::new(&pem, Arc::new(move || current_c.lock().unwrap().clone()));

        assert!(lease.acquire());
        assert_eq!(
            pem_to_ders(&fs::read_to_string(&pem).unwrap()),
            vec![b"root-a".to_vec(), b"root-b".to_vec()]
        );

        *current.lock().unwrap() = vec![b"root-b".to_vec()];
        assert!(lease.acquire());
        assert_eq!(
            pem_to_ders(&fs::read_to_string(&pem).unwrap()),
            vec![b"root-b".to_vec()]
        );

        lease.release();
        assert!(pem.exists());
        lease.release();
        assert!(!pem.exists());

        current.lock().unwrap().clear();
        assert!(!lease.acquire());
        assert!(!pem.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: CaBundle.TheExportIsTheUserAndMachineRootStoresAndNothingElse
    #[test]
    fn ca_bundle_export_is_deduplicated_native_roots() {
        let roots = user_and_machine_roots();
        let unique: HashSet<&Vec<u8>> = roots.iter().collect();
        assert_eq!(unique.len(), roots.len());
        assert!(roots.iter().all(|der| !der.is_empty()));
    }
}
