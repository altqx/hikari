use std::cell::RefCell;
use std::path::Path;
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::mpsc;
use futures::future::{Either, select};
use futures::{FutureExt as _, StreamExt as _};
use gpui::{App, AsyncApp, Global};
use hikari_ai::features::{AiFeaturePorts, AiFeatures, ComponentJob};
use hikari_ai::sidecar_host::SIDECAR_PROTOCOL_VERSION;
use hikari_ai::updater::{AiSidecarUpdater, SidecarCompat};
use hikari_api::API_VERSION;
use hikari_telemetry::AiVersionsProvider;

use crate::ai_channel::{self, AiChannelTransport, AiChannelVerifier};
use crate::lifecycle;
use crate::update_transport::{CancelCheck, ProgressSink};

struct InstalledAi(AiFeatures);

impl Global for InstalledAi {}

/// The AI component versions usage data and crash reports carry, from the last idle look while a
/// download holds the updater.
pub(crate) fn versions(cx: &App) -> Option<AiVersionsProvider> {
    let features = cx.try_global::<InstalledAi>()?.0.clone();
    let last = RefCell::new(serde_json::Map::new());
    Some(Box::new(move || {
        if let Some(snapshot) = features.component_snapshot() {
            last.replace(snapshot.version_properties());
        }
        last.borrow().clone()
    }))
}

/// Configures the AI sidecar updater port when a user folder is available and no local sidecar is set.
pub(crate) fn updater_ports(user_folder: Option<&Path>, ports: &mut AiFeaturePorts) -> bool {
    let Some(folder) = user_folder else {
        return false;
    };
    if ports.local_sidecar.is_some() {
        return false;
    }
    let root = folder.join("ai").join("sidecar");
    let version = crate::app_version();
    let source = ai_channel::channel_source();
    let activity = Arc::clone(&ports.activity);
    let activity_for_cancel = Arc::clone(&ports.activity);
    let sink: ProgressSink = Arc::new(move |received, total| {
        activity.set_progress(received, total);
    });
    let cancel: CancelCheck = Arc::new(move || activity_for_cancel.cancel_requested());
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
                Some(Arc::clone(&cancel)),
            )),
            Arc::new(AiChannelVerifier::new(source.keys.clone())),
        )
    }));
    true
}

/// Installs the background AI sidecar check, update, failure-reporting, and idle-switch driver.
// MUST KILL: hikari-ai's updater blocks on the network while holding its mutex, so the app drives it from the background executor.
pub(crate) fn install(features: AiFeatures, cx: &mut App) {
    cx.set_global(InstalledAi(features.clone()));
    let activity = features.component_activity();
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
            if activity.is_busy() {
                continue;
            }

            for (version, reason) in features.take_sidecar_failures() {
                let f = features.clone();
                let (failed, why) = (version.clone(), reason.clone());
                let rolled_back = cx
                    .background_executor()
                    .spawn(async move { f.report_sidecar_failure(&failed, &why) })
                    .await;
                if rolled_back
                    && cx.update(|cx| lifecycle::ai_component_rolled_back(&version, &reason, cx))
                {
                    let f = features.clone();
                    cx.background_executor()
                        .spawn(async move { f.mark_rollback_reported() })
                        .await;
                }
            }

            if features.take_install_request() {
                if !activity.begin(ComponentJob::Install) {
                    continue;
                }
                features.emit_components_changed();
                let f = features.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { f.install_component() })
                    .await;
                activity.finish(&result);
                features.emit_components_changed();
                continue;
            }
            if features.take_describe_request() {
                if !activity.begin(ComponentJob::Describe) {
                    continue;
                }
                let f = features.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { f.describe_component() })
                    .await;
                if let Ok(bytes) = result {
                    activity.set_install_size(bytes);
                }
                activity.finish(&result);
                features.emit_components_changed();
                continue;
            }

            let update_requested = features.take_update_request();
            let check_requested = features.take_check_request();
            let now = Instant::now();
            let timer_active = features.check_timer_active();
            let due = if update_requested || check_requested {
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
                if !activity.begin(if update_requested {
                    ComponentJob::Update
                } else {
                    ComponentJob::Check
                }) {
                    continue;
                }
                features.emit_components_changed();
                let f = features.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        if update_requested {
                            f.update_now()
                        } else {
                            f.stage()
                        }
                    })
                    .await;
                activity.finish(&result);
                features.emit_components_changed();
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
