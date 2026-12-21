use std::path::Path;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::channel::mpsc;
use futures::future::{Either, select};
use futures::{FutureExt as _, StreamExt as _};
use gpui::{App, AsyncApp, Global};
use hikari_ai::features::{AiFeaturePorts, AiFeatures};
use hikari_ai::sidecar_host::SIDECAR_PROTOCOL_VERSION;
use hikari_ai::updater::{AiSidecarUpdater, SidecarCompat};
use hikari_api::API_VERSION;

use crate::ai_channel::{self, AiChannelTransport, AiChannelVerifier};
use crate::lifecycle::update_transport::ProgressSink;

/// Live download progress and busy state shared between the AI update driver and UI.
pub(crate) struct AiUpdateProgress {
    pub(crate) received: AtomicU64,
    pub(crate) total: AtomicU64,
    pub(crate) busy: AtomicBool,
}

/// GPUI global exposing [`AiUpdateProgress`] to the AI settings UI.
#[derive(Clone)]
pub(crate) struct AiUpdateProgressHandle(pub(crate) Arc<AiUpdateProgress>);

impl Global for AiUpdateProgressHandle {}

/// Configures the AI sidecar updater port when a user folder is available and no local sidecar is set.
pub(crate) fn updater_ports(
    user_folder: Option<&Path>,
    ports: &mut AiFeaturePorts,
) -> Option<Arc<AiUpdateProgress>> {
    let folder = user_folder?;
    if ports.local_sidecar.is_some() {
        return None;
    }
    let progress = Arc::new(AiUpdateProgress {
        received: AtomicU64::new(0),
        total: AtomicU64::new(0),
        busy: AtomicBool::new(false),
    });
    let root = folder.join("ai").join("sidecar");
    let version = crate::app_version();
    let source = ai_channel::channel_source();
    let sink_progress = Arc::clone(&progress);
    let sink: ProgressSink = Arc::new(move |received, total| {
        sink_progress.received.store(received, Ordering::Relaxed);
        sink_progress.total.store(total, Ordering::Relaxed);
    });
    ports.sidecar_updater = Some(Arc::new(move || {
        AiSidecarUpdater::new(
            root.clone(),
            SidecarCompat {
                protocol: SIDECAR_PROTOCOL_VERSION as i32,
                api_version: API_VERSION as i32,
            },
            Arc::new(AiChannelTransport::new(
                &version,
                Some(Arc::clone(&sink)),
                &source,
            )),
            Arc::new(AiChannelVerifier::new(source.keys.clone())),
        )
    }));
    Some(progress)
}

/// Installs the AI sidecar update progress global and background check/idle-switch driver.
// MUST KILL: hikari-ai's updater blocks on the network while holding its mutex, so the app drives it from the background executor.
pub(crate) fn install(features: AiFeatures, progress: Arc<AiUpdateProgress>, cx: &mut App) {
    cx.set_global(AiUpdateProgressHandle(progress));
    let progress = Arc::clone(&cx.global::<AiUpdateProgressHandle>().0);
    let (wake_tx, mut wake_rx) = mpsc::unbounded::<()>();
    let wake_switched = wake_tx.clone();
    features.on_switched(Arc::new(move |_| {
        let _ = wake_switched.unbounded_send(());
    }));
    let wake_components = wake_tx.clone();
    features.on_components_changed(Arc::new(move || {
        let _ = wake_components.unbounded_send(());
    }));
    if features.on() {
        let _ = wake_tx.unbounded_send(());
    }

    let timing = features.ports().timing.clone();
    let poll_interval = Duration::from_millis(timing.poll_ms);
    let check_interval = Duration::from_millis(timing.check_ms);

    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut next_check: Option<Instant> = None;
        loop {
            let closed = {
                let timer = pin!(cx.background_executor().timer(poll_interval).fuse());
                let wake = pin!(wake_rx.next().fuse());
                matches!(select(timer, wake).await, Either::Right((None, _)))
            };
            if closed {
                break;
            }
            while wake_rx.try_recv().is_ok() {}

            if !features.on() {
                next_check = None;
                continue;
            }
            if progress.busy.load(Ordering::Acquire) {
                continue;
            }

            for (version, reason) in features.take_sidecar_failures() {
                let f = features.clone();
                let _ = cx
                    .background_executor()
                    .spawn(async move { f.report_sidecar_failure(&version, &reason) })
                    .await;
            }

            let now = Instant::now();
            let timer_active = features.check_timer_active();
            let requested = features.take_check_request();
            let due = if requested {
                true
            } else if timer_active {
                match next_check {
                    Some(deadline) => now >= deadline,
                    None => {
                        next_check = Some(now + check_interval);
                        false
                    }
                }
            } else {
                next_check = None;
                false
            };

            if due {
                if progress
                    .busy
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    continue;
                }
                let f = features.clone();
                let _ = cx
                    .background_executor()
                    .spawn(async move { f.stage() })
                    .await;
                progress.received.store(0, Ordering::Relaxed);
                progress.total.store(0, Ordering::Relaxed);
                progress.busy.store(false, Ordering::Release);
                next_check = Some(Instant::now() + check_interval);
            } else {
                let f = features.clone();
                let _ = cx
                    .background_executor()
                    .spawn(async move { f.poll_idle_switch(Instant::now()) })
                    .await;
            }
        }
    })
    .detach();
}
