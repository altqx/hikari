use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use super::AgentSpec;
use super::specs::native;

const PEM_LINE: usize = 64;

/// The root certificates this system trusts for the user, as DER.
pub fn system_roots() -> Vec<Vec<u8>> {
    let found = rustls_native_certs::load_native_certs().certs;
    found.iter().map(|root| root.to_vec()).collect()
}

fn pem_of(certificates: &[Vec<u8>]) -> String {
    let mut out = String::new();
    for der in certificates {
        out.push_str("-----BEGIN CERTIFICATE-----\n");
        let mut text = hikari_base64::encode(der);
        while !text.is_empty() {
            let rest = text.split_off(text.len().min(PEM_LINE));
            out.push_str(&text);
            out.push('\n');
            text = rest;
        }
        out.push_str("-----END CERTIFICATE-----\n");
    }
    out
}

/// A PEM file of the system's roots, written afresh before each process that uses it starts and
/// deleted when the last one exits. Make only one for each folder.
pub struct LentRoots {
    path: PathBuf,
    roots: Box<dyn Fn() -> Vec<Vec<u8>> + Send + Sync>,
    users: Mutex<usize>,
}

impl LentRoots {
    pub fn new(folder: &Path, roots: impl Fn() -> Vec<Vec<u8>> + Send + Sync + 'static) -> Self {
        let path = folder.join("roots.pem");
        let _ = fs::remove_file(&path);
        Self {
            path,
            roots: Box::new(roots),
            users: Mutex::default(),
        }
    }

    fn acquire(&self) -> Result<(), String> {
        let mut users = self.users.lock().unwrap_or_else(PoisonError::into_inner);
        let roots = (self.roots)();
        let pem = pem_of(&roots);
        if roots.is_empty()
            || hikari_document::atomic_write(&self.path, pem.as_bytes(), None).is_err()
        {
            return Err("HikariSub couldn't write this system's trusted roots for it".to_owned());
        }
        *users += 1;
        Ok(())
    }

    fn release(&self) {
        let mut users = self.users.lock().unwrap_or_else(PoisonError::into_inner);
        *users = users.saturating_sub(1);
        if *users == 0 {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Points Codex at the file, which it can read but not write.
pub fn lend_roots(spec: &mut AgentSpec, lease: Arc<LentRoots>) {
    if let Some(folder) = lease.path.parent() {
        let _ = fs::create_dir_all(folder);
        if let Some(profile) = &mut spec.sandbox {
            profile.read.push(folder.to_path_buf());
        }
    }
    spec.environment
        .insert("CODEX_CA_CERTIFICATE".to_owned(), native(&lease.path));
    let (lent, before) = (Arc::clone(&lease), spec.before.take());
    spec.before = Some(Arc::new(move || {
        lent.acquire()?;
        before
            .as_ref()
            .map_or(Ok(()), |before| before())
            .inspect_err(|_| lent.release())
    }));
    let after = spec.after.take();
    spec.after = Some(Arc::new(move || {
        if let Some(after) = &after {
            after();
        }
        lease.release();
    }));
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use rustls_pki_types::CertificateDer;
    use rustls_pki_types::pem::PemObject as _;

    use super::*;

    #[test]
    fn codex_has_the_roots_only_while_one_of_its_processes_runs() {
        let folder = std::env::temp_dir().join(format!("hikari-roots-{}", std::process::id()));
        let certificates = vec![vec![7; 100], (0..=255).collect::<Vec<u8>>()];
        let refuses = Arc::new(AtomicBool::new(false));
        let refused = Arc::clone(&refuses);
        let mut spec = AgentSpec {
            before: Some(Arc::new(move || {
                if refused.load(Ordering::SeqCst) {
                    return Err("not signed in".to_owned());
                }
                Ok(())
            })),
            ..AgentSpec::default()
        };
        let lent = certificates.clone();
        let lease = Arc::new(LentRoots::new(&folder, move || lent.clone()));
        lend_roots(&mut spec, Arc::clone(&lease));
        let mut restarted = AgentSpec::default();
        lend_roots(&mut restarted, lease);
        let file = PathBuf::from(&spec.environment["CODEX_CA_CERTIFICATE"]);
        let (before, after) = (spec.before.unwrap(), spec.after.unwrap());

        before().unwrap();
        before().unwrap();
        after();
        let read: Vec<Vec<u8>> = CertificateDer::pem_file_iter(&file)
            .unwrap()
            .map(|root| root.unwrap().to_vec())
            .collect();
        assert_eq!(read, certificates);
        restarted.before.unwrap()().unwrap();
        after();
        assert!(file.exists(), "a Codex of a restarted broker still uses it");
        restarted.after.unwrap()();
        assert!(!file.exists());

        refuses.store(true, Ordering::SeqCst);
        assert_eq!(before().unwrap_err(), "not signed in");
        assert!(!file.exists());
        let _ = fs::remove_dir_all(&folder);
    }
}
