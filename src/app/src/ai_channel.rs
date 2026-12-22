use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_ai::updater::{
    CHANNEL_MANIFEST, CHANNEL_TAG, ChannelTransport, ChannelVerifier, FetchOutcome,
};
use hikari_minisign::PublicKey;
use hikari_updates::{release_keys, release_signature_problem, signature_problem_text};

use crate::update_transport::{
    CancelCheck, Conditional, HttpsUpdateTransport, ProgressSink, origin_of,
};

const GITHUB_DOWNLOAD_BASE: &str = "https://github.com/altqx/hikari/releases/download/";

/// Download base, optional local-feed origin, and signing keys for the AI channel.
pub(crate) struct AiChannelSource {
    pub(crate) base: String,
    pub(crate) test_origin: Option<String>,
    pub(crate) keys: Vec<PublicKey>,
}

/// Returns the AI channel source, defaulting to GitHub releases.
// MUST KILL: a debug-only feed override; qt-final only points SidecarSource::local at a feed in tests.
pub(crate) fn channel_source() -> AiChannelSource {
    if cfg!(debug_assertions)
        && let Ok(mut feed) = std::env::var("HIKARISUB_AI_CHANNEL_FEED")
        && !feed.is_empty()
    {
        if !feed.ends_with('/') {
            feed.push('/');
        }
        let test_origin = if feed.starts_with("file://") {
            Some(feed.clone())
        } else {
            origin_of(&feed).map(str::to_owned)
        };
        let keys = std::env::var("HIKARISUB_AI_CHANNEL_KEY")
            .ok()
            .and_then(|key| PublicKey::parse(&key))
            .into_iter()
            .collect();
        return AiChannelSource {
            base: feed,
            test_origin,
            keys,
        };
    }
    AiChannelSource {
        base: GITHUB_DOWNLOAD_BASE.to_owned(),
        test_origin: None,
        keys: release_keys(),
    }
}

/// HTTPS transport for AI sidecar channel manifests, signatures, and assets.
pub(crate) struct AiChannelTransport {
    https: HttpsUpdateTransport,
    base: String,
    plan: Arc<DownloadPlan>,
}

#[derive(Default)]
struct DownloadPlan {
    before: AtomicU64,
    total: AtomicU64,
}

impl DownloadPlan {
    fn overall(&self, received: u64) -> (u64, u64) {
        let total = self.total.load(Ordering::Relaxed);
        let done = self.before.load(Ordering::Relaxed) + received;
        (done.min(total), total)
    }
}

impl AiChannelTransport {
    /// Creates a channel transport backed by `source` with optional progress and cancellation hooks.
    pub(crate) fn new(
        version: &str,
        progress: Option<ProgressSink>,
        source: &AiChannelSource,
        cancel: Option<CancelCheck>,
    ) -> Self {
        let mut base = source.base.clone();
        if !base.ends_with('/') {
            base.push('/');
        }
        let plan = Arc::new(DownloadPlan::default());
        let planned = Arc::clone(&plan);
        let progress = progress.map(|report| {
            Arc::new(move |received, _| {
                let (done, total) = planned.overall(received);
                report(done, total);
            }) as ProgressSink
        });
        let mut https = HttpsUpdateTransport::new(version, progress, source.test_origin.clone());
        if let Some(cancel) = cancel {
            https = https.with_cancel(cancel);
        }
        Self { https, base, plan }
    }
}

impl ChannelTransport for AiChannelTransport {
    fn plan_asset(&self, before: u64, total: u64) {
        self.plan.before.store(before, Ordering::Relaxed);
        self.plan.total.store(total, Ordering::Relaxed);
    }

    fn fetch(
        &self,
        asset_name: &str,
        etag: Option<&str>,
        max_bytes: u64,
    ) -> Result<FetchOutcome, String> {
        let url = format!("{}{CHANNEL_TAG}/{asset_name}", self.base);
        let limit = usize::try_from(max_bytes).unwrap_or(usize::MAX);
        match self.https.fetch_conditional(&url, etag, limit) {
            Ok(Conditional::NotModified) => Ok(FetchOutcome::NotModified),
            Ok(Conditional::Body { bytes, etag }) => Ok(FetchOutcome::Body { bytes, etag }),
            Err(err) => Err(err.to_string()),
        }
    }
}

/// Minisign verifier for signed AI channel manifests.
pub(crate) struct AiChannelVerifier {
    keys: Vec<PublicKey>,
}

impl AiChannelVerifier {
    /// Creates a verifier trusting `keys`.
    pub(crate) fn new(keys: Vec<PublicKey>) -> Self {
        Self { keys }
    }
}

impl ChannelVerifier for AiChannelVerifier {
    fn verify_manifest(
        &self,
        manifest: &[u8],
        signature: &[u8],
        expected_tag: &str,
    ) -> Result<(), String> {
        let sig =
            std::str::from_utf8(signature).map_err(|_| "the signature is malformed".to_owned())?;
        if let Some(problem) = release_signature_problem(
            manifest,
            Some(sig),
            expected_tag,
            CHANNEL_MANIFEST,
            &self.keys,
        ) {
            return Err(signature_problem_text(problem).to_owned());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_updates::SignatureProblem;

    #[test]
    fn verifier_checks_key_tag_and_bytes() {
        const MANIFEST: &[u8] = b"{\"schema\":1}\n";
        const PUBLIC_KEY: &str = "RWTOwo6X61jRSTpENwv5QSsAfZnOUaP8w+rQqxHg//K99pVEDVYnt6Q8";
        const SIGNATURE: &[u8] = concat!(
            "untrusted comment: signature from minisign secret key\n",
            "RUTOwo6X61jRSVmzufhmzNw4UvNnimhMH+1n3qMBIedWRluqueyFhSB0f++LliLWr7Z4PshsLomGgdfuci9zeleOu6t51p4y6Q8=\n",
            "trusted comment: hikarisub ai-v1.2.0 hikari-ai-update.json\n",
            "SQ+wC4FX/bBBVkPmRPV9Fhn0m0/v4/9wFpDvlsgpWkSmd7lh6XLUsUIsX49AkXXUUXX6ziCNuAfb49GcKPe5AA==\n",
        )
        .as_bytes();

        let key = PublicKey::parse(PUBLIC_KEY).expect("valid test public key");
        let verifier = AiChannelVerifier::new(vec![key]);
        let release_verifier = AiChannelVerifier::new(release_keys());

        assert_eq!(
            verifier.verify_manifest(MANIFEST, SIGNATURE, "ai-v1.2.0"),
            Ok(())
        );
        assert_eq!(
            verifier.verify_manifest(MANIFEST, SIGNATURE, "ai-v1.2.1"),
            Err(signature_problem_text(SignatureProblem::OtherRelease).to_owned())
        );
        assert_eq!(
            release_verifier.verify_manifest(MANIFEST, SIGNATURE, "ai-v1.2.0"),
            Err(signature_problem_text(SignatureProblem::UntrustedKey).to_owned())
        );
        assert_eq!(
            verifier.verify_manifest(b"{\"schema\":2}\n", SIGNATURE, "ai-v1.2.0"),
            Err(signature_problem_text(SignatureProblem::BadSignature).to_owned())
        );
    }
}
