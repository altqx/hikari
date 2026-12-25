use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Styled as _, Task, Window, div, px,
};
use hikari_plugin_protocol::manifest::{Manifest, TrustTier, read_permissions};
use hikari_plugin_runtime::installer::InstallReview;
use hikari_plugin_runtime::marketplace::{
    ListedVersion, Listing, MarketIndex, load_highest_serial, save_highest_serial,
};
use hikari_plugin_runtime::sync_bridge::{
    DEFAULT_MARKETPLACE_ORIGIN, InformationalFilePlugin, PendingSyncedPlugin, PluginSyncBridge,
    SyncedPluginEntry, apply_post_install_synced_choices, verify_synced_install_review,
};
use hikari_shell::controls::Button;
use hikari_shell::{LocaleDirectionExt as _, ToastLevel, program_direction};
use hikari_theme::ThemeMetrics;

use crate::installing::{
    PluginFilesGuard, download_problem_text, install_reviewed, localized, no_user_folder,
    plugin_installer, reload_plugin, tell_not_installed, text,
};
use crate::manifest_text::{permission_lines, refusal_text};
use crate::market::MarketplaceHandle;
use crate::market_client::IndexProblem;
use crate::market_view::Colours;
use crate::question::{INSTALL, InstallQuestion, Origin};
use crate::runtime::{ManagedPluginSnapshot, PluginRuntimeGlobal};
use crate::wiring::{PLUGIN_API_VERSION, PluginsPanelRequest, ask, plugins_changed, toast, tr};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Global handle to [`PluginSyncApprovalController`].
#[derive(Clone)]
pub struct PluginSyncApprovalHandle(pub Entity<PluginSyncApprovalController>);

impl Global for PluginSyncApprovalHandle {}

/// Installs [`PluginSyncApprovalController`] as a global for the Plugins panel and sync bridge.
pub fn install_plugin_sync_approval(
    bridge: Arc<PluginSyncBridge>,
    cx: &mut App,
) -> Entity<PluginSyncApprovalController> {
    let controller = cx.new(|_| PluginSyncApprovalController::new(bridge));
    cx.set_global(PluginSyncApprovalHandle(controller.clone()));
    controller
}

/// Returns the global [`PluginSyncApprovalController`] when installed.
pub fn plugin_sync_approval_controller(cx: &App) -> Option<Entity<PluginSyncApprovalController>> {
    cx.try_global::<PluginSyncApprovalHandle>()
        .map(|h| h.0.clone())
}

/// Coordinates user trust/permission approval for synced plugins and informational file-plugin rows.
pub struct PluginSyncApprovalController {
    bridge: Arc<PluginSyncBridge>,
    session_generation: Arc<AtomicU64>,
    sync_active: bool,
    pending: Vec<PendingSyncedPlugin>,
    remote_files: Vec<InformationalFilePlugin>,
    verifying: Option<String>,
    last_error: Option<(String, String)>,
    _verify_task: Option<Task<()>>,
    _skip_task: Option<Task<()>>,
}

impl PluginSyncApprovalController {
    pub fn new(bridge: Arc<PluginSyncBridge>) -> Self {
        let pending = bridge.pending_approvals();
        let remote_files = bridge.remote_file_plugins();
        Self {
            bridge,
            session_generation: Arc::new(AtomicU64::new(0)),
            sync_active: false,
            pending,
            remote_files,
            verifying: None,
            last_error: None,
            _verify_task: None,
            _skip_task: None,
        }
    }

    pub fn bridge(&self) -> &Arc<PluginSyncBridge> {
        &self.bridge
    }

    pub fn sync_active(&self) -> bool {
        self.sync_active
    }

    pub fn pending(&self) -> &[PendingSyncedPlugin] {
        &self.pending
    }

    pub fn remote_files(&self) -> &[InformationalFilePlugin] {
        &self.remote_files
    }

    pub fn verifying(&self) -> Option<&str> {
        self.verifying.as_deref()
    }

    pub fn last_error(&self) -> Option<(&str, &str)> {
        self.last_error
            .as_ref()
            .map(|(id, msg)| (id.as_str(), msg.as_str()))
    }

    pub fn session_generation(&self) -> u64 {
        self.session_generation.load(Ordering::Acquire)
    }

    pub fn set_sync_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.sync_active != active {
            self.sync_active = active;
            cx.notify();
            cx.refresh_windows();
        }
    }

    /// Synchronizes UI snapshots and runtime plugins after [`PluginSyncBridge`] applies a sync cycle.
    pub fn refresh_from_bridge(&mut self, cx: &mut Context<Self>) {
        self.pending = self.bridge.pending_approvals();
        self.remote_files = self.bridge.remote_file_plugins();
        let changes = self.bridge.take_applied_changes();

        let mut runtime_touched = false;
        if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
            for id in &changes.uninstalled_ids {
                if rt.with_state_mut(|st, bridge| st.begin_replacing(bridge, id)) {
                    if let Some(guard) = cx.try_global::<PluginFilesGuard>().cloned() {
                        (guard.0)(id, cx);
                    }
                    rt.with_state_mut(|st, _| st.end_replacing(id));
                    rt.sync_plugin_shortcuts_to_keymap(id, cx);
                    runtime_touched = true;
                }
            }
        }
        for id in &changes.changed_installed_ids {
            reload_plugin(id, cx);
            runtime_touched = true;
        }
        if runtime_touched {
            plugins_changed(cx);
        }
        if runtime_touched || changes.state_changed {
            cx.notify();
            cx.refresh_windows();
        }
    }

    /// Cancels in-flight verification/install prompts and clears synced queues on sign-out or reset.
    pub fn handle_sign_out(&mut self, cx: &mut Context<Self>) {
        self.session_generation.fetch_add(1, Ordering::SeqCst);
        self._verify_task = None;
        self._skip_task = None;
        self.verifying = None;
        self.last_error = None;
        self.sync_active = false;
        self.bridge.clear_sync_state();
        self.pending.clear();
        self.remote_files.clear();
        cx.notify();
        cx.refresh_windows();
    }

    /// Skips a pending synced plugin on this machine without tombstoning it on other machines.
    pub fn skip_pending(&mut self, plugin_id: String, cx: &mut Context<Self>) {
        let generation = self.session_generation.load(Ordering::Acquire);
        let gen_ref = Arc::clone(&self.session_generation);
        let bridge = Arc::clone(&self.bridge);
        self.pending.retain(|item| item.id != plugin_id);
        if self
            .last_error
            .as_ref()
            .is_some_and(|(id, _)| id == &plugin_id)
        {
            self.last_error = None;
        }
        cx.notify();
        cx.refresh_windows();

        let save = cx.background_executor().spawn(async move {
            if gen_ref.load(Ordering::Acquire) != generation {
                return;
            }
            let _ = bridge.skip_pending(&plugin_id);
        });
        self._skip_task = Some(cx.spawn(async move |this, cx| {
            save.await;
            let _ = this.update(cx, |this, cx| {
                if this.session_generation.load(Ordering::Acquire) != generation {
                    return;
                }
                this.pending = this.bridge.pending_approvals();
                cx.notify();
                cx.refresh_windows();
            });
        }));
    }

    /// Downloads and verifies the signed marketplace package off the UI thread, then opens
    /// the standard permission & key-trust confirmation dialog before installing.
    pub fn approve_and_install(&mut self, plugin_id: String, cx: &mut Context<Self>) {
        if self.verifying.is_some() {
            return;
        }
        let Some(synced_entry) = self
            .pending
            .iter()
            .find(|p| p.id == plugin_id)
            .map(|p| p.entry.clone())
        else {
            return;
        };
        let Some(installer) = plugin_installer(cx) else {
            let msg = no_user_folder(cx);
            self.last_error = Some((plugin_id, msg.clone()));
            tell_not_installed(Some(msg), cx);
            cx.notify();
            return;
        };
        let Some(market) = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone()) else {
            let msg = tr(cx, "plugins-sync-marketplace-unavailable", &[]);
            self.last_error = Some((plugin_id, msg.clone()));
            tell_not_installed(Some(msg), cx);
            cx.notify();
            return;
        };

        let generation = self.session_generation.load(Ordering::Acquire);
        let gen_ref = Arc::clone(&self.session_generation);
        let client = market.read(cx).client();
        let cached_runnable = market.read(cx).runnable(&plugin_id);
        let serial_file = installer
            .folders()
            .registry
            .with_file_name("marketplace.json");
        let id_for_bg = plugin_id.clone();

        self.verifying = Some(plugin_id.clone());
        self.last_error = None;
        cx.notify();
        cx.refresh_windows();

        let verified = cx.background_executor().spawn(async move {
            if gen_ref.load(Ordering::Acquire) != generation {
                return Err(VerifyFailure::Cancelled);
            }
            let (listing, listed) = match cached_runnable {
                Some(pair) => pair,
                None => {
                    let highest = load_highest_serial(&serial_file);
                    let index = client.index(highest).map_err(VerifyFailure::Index)?;
                    if index.serial > highest {
                        save_highest_serial(&serial_file, index.serial);
                    }
                    let listing = index
                        .find(&id_for_bg)
                        .cloned()
                        .ok_or(VerifyFailure::NotListed)?;
                    if listing.revoked.is_some() {
                        return Err(VerifyFailure::Revoked);
                    }
                    let listed = listing
                        .newest_for_app(PLUGIN_API_VERSION, APP_VERSION)
                        .cloned()
                        .ok_or(VerifyFailure::NotListed)?;
                    (listing, listed)
                }
            };
            if gen_ref.load(Ordering::Acquire) != generation {
                return Err(VerifyFailure::Cancelled);
            }
            let files = client.package(&listed).map_err(VerifyFailure::Download)?;
            let review = installer
                .review_listed(files, &listing, &listed, false)
                .map_err(VerifyFailure::Refusal)?;
            verify_synced_install_review(&review, &listing).map_err(VerifyFailure::Trust)?;
            Ok((listing, listed, review))
        });

        self._verify_task = Some(cx.spawn(async move |this, cx| {
            let outcome = verified.await;
            let _ = this.update(cx, |this, cx| {
                if this.session_generation.load(Ordering::Acquire) != generation {
                    return;
                }
                this.verifying = None;
                match outcome {
                    Ok((listing, listed, review)) => {
                        this.prompt_permission_confirmation(
                            plugin_id,
                            synced_entry,
                            listing,
                            listed,
                            review,
                            generation,
                            cx,
                        );
                    }
                    Err(VerifyFailure::Cancelled) => {}
                    Err(failure) => {
                        let msg = verify_failure_text(&failure, cx);
                        this.last_error = Some((plugin_id, msg.clone()));
                        tell_not_installed(Some(msg), cx);
                    }
                }
                cx.notify();
                cx.refresh_windows();
            });
        }));
    }

    #[allow(clippy::too_many_arguments)]
    fn prompt_permission_confirmation(
        &self,
        plugin_id: String,
        synced_entry: SyncedPluginEntry,
        listing: Listing,
        listed: ListedVersion,
        review: InstallReview,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(installer) = plugin_installer(cx) else {
            return tell_not_installed(Some(no_user_folder(cx)), cx);
        };
        let current = if review.installed_version.is_empty() {
            None
        } else {
            installer.installed_manifest(&plugin_id).ok()
        };
        let origin = Origin::Marketplace {
            signed_by: listing.author_name.clone(),
            changelog: listed.changelog.clone(),
        };
        let manifest = localized(&review.package, installer.locale());
        let question = InstallQuestion {
            review: &review,
            manifest: &manifest,
            current: current.as_ref(),
            origin: &origin,
            held: false,
        };
        let Some(spec) = text(cx, |i18n| question.message(i18n)) else {
            return;
        };
        let gen_ref = Arc::clone(&self.session_generation);
        let bridge = Arc::clone(&self.bridge);
        let weak = cx.entity().downgrade();
        let display_name = manifest.name.clone();

        let answered = move |answer: &str, cx: &mut App| {
            if answer != INSTALL || gen_ref.load(Ordering::Acquire) != generation {
                return;
            }
            let retrusted = review.needs_retrust;
            let manifest_for_choices = review.package.manifest.clone();
            let review_arc = Arc::new(review);
            let gen_done = Arc::clone(&gen_ref);
            let id_done = plugin_id.clone();

            install_reviewed(
                review_arc,
                retrusted,
                move |installed, cx| match installed {
                    Ok(()) => {
                        let Some(installer) = plugin_installer(cx) else {
                            return;
                        };
                        let bridge_bg = Arc::clone(&bridge);
                        let id_bg = id_done.clone();
                        let synced_bg = synced_entry.clone();
                        let gen_bg = Arc::clone(&gen_done);
                        let apply_choices = cx.background_executor().spawn(async move {
                            if gen_bg.load(Ordering::Acquire) != generation {
                                return;
                            }
                            let _ = apply_post_install_synced_choices(
                                &installer,
                                &manifest_for_choices,
                                &synced_bg,
                            );
                            let _ = bridge_bg.mark_installed_approved(&id_bg);
                        });
                        cx.spawn(async move |cx| {
                            apply_choices.await;
                            cx.update(|cx| {
                                if gen_done.load(Ordering::Acquire) != generation {
                                    return;
                                }
                                reload_plugin(&id_done, cx);
                                cx.set_global(PluginsPanelRequest::Choose(id_done.clone()));
                                let _ = weak.update(cx, |ctrl, cx| ctrl.refresh_from_bridge(cx));
                                let msg = tr(
                                    cx,
                                    "plugins-sync-install-approved",
                                    &[("name", display_name)],
                                );
                                toast(ToastLevel::Info, msg, cx);
                            });
                        })
                        .detach();
                    }
                    Err(why) => tell_not_installed(Some(why), cx),
                },
                cx,
            );
        };
        ask(spec, Box::new(answered), cx);
    }
}

enum VerifyFailure {
    Cancelled,
    NotListed,
    Revoked,
    Index(IndexProblem),
    Download(crate::market_client::DownloadProblem),
    Refusal(hikari_plugin_runtime::installer::InstallRefusal),
    Trust(String),
}

fn verify_failure_text(failure: &VerifyFailure, cx: &App) -> String {
    match failure {
        VerifyFailure::Cancelled => String::new(),
        VerifyFailure::NotListed => tr(cx, "plugins-sync-not-in-marketplace", &[]),
        VerifyFailure::Revoked => tr(cx, "plugins-sync-revoked-in-marketplace", &[]),
        VerifyFailure::Index(IndexProblem::Unreachable(why)) => why.clone(),
        VerifyFailure::Index(IndexProblem::Refused(refusal)) => refusal.detail.clone(),
        VerifyFailure::Download(problem) => {
            text(cx, |i18n| download_problem_text(problem, i18n)).unwrap_or_default()
        }
        VerifyFailure::Refusal(refusal) => {
            text(cx, |i18n| refusal_text(refusal, i18n)).unwrap_or_default()
        }
        VerifyFailure::Trust(msg) => msg.clone(),
    }
}

enum PendingIndexState {
    IndexNotLoaded,
    NotListed,
    Revoked,
    Listed {
        author: String,
        unrestricted: bool,
        permissions: Vec<String>,
    },
}

fn inspect_pending_in_index(id: &str, index: Option<&MarketIndex>, cx: &App) -> PendingIndexState {
    let Some(index) = index else {
        return PendingIndexState::IndexNotLoaded;
    };
    let Some(listing) = index.find(id) else {
        return PendingIndexState::NotListed;
    };
    if listing.revoked.is_some() {
        return PendingIndexState::Revoked;
    }
    let Some(version) = listing.newest_for_app(PLUGIN_API_VERSION, APP_VERSION) else {
        return PendingIndexState::NotListed;
    };
    let manifest = Manifest {
        tier: if version.unrestricted {
            TrustTier::Unrestricted
        } else {
            TrustTier::Restricted
        },
        permissions: read_permissions(&version.permissions),
        ..Manifest::default()
    };
    let permissions = text(cx, |i18n| {
        permission_lines(&manifest, None, i18n)
            .into_iter()
            .map(|line| line.text)
            .collect()
    })
    .unwrap_or_default();
    PendingIndexState::Listed {
        author: listing.author_name.clone(),
        unrestricted: version.unrestricted,
        permissions,
    }
}

/// Renders pending synced plugin approvals and remote file-installed plugins inside Plugins › Installed.
pub(crate) fn sync_approval_section(_window: &mut Window, cx: &App) -> Option<AnyElement> {
    let handle = plugin_sync_approval_controller(cx)?;
    let ctrl = handle.read(cx);
    let pending = ctrl.pending().to_vec();
    let remote_files = ctrl.remote_files().to_vec();
    if pending.is_empty() && remote_files.is_empty() {
        return None;
    }
    let verifying = ctrl.verifying().map(str::to_owned);
    let last_error = ctrl
        .last_error()
        .map(|(id, msg)| (id.to_owned(), msg.to_owned()));
    let c = Colours::active(cx);
    let dir = program_direction(cx);
    let market_entity = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone());
    let index_snapshot = market_entity
        .as_ref()
        .and_then(|m| m.read(cx).index().cloned());

    let mut container = div().flex().flex_col().gap(px(8.0));

    if !pending.is_empty() {
        let heading = tr(
            cx,
            "plugins-sync-pending-heading",
            &[("count", pending.len().to_string())],
        );
        let subtitle = tr(cx, "plugins-sync-pending-subtitle", &[]);
        let mut card = div()
            .id("plugins-sync-pending-card")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(8.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(c.field)
            .border_1()
            .border_color(c.warning)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(heading)),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(c.muted)
                    .child(SharedString::from(subtitle)),
            );

        for (idx, item) in pending.into_iter().enumerate() {
            let id = item.id.clone();
            let title_text = format!("{} {}", item.entry.name, item.entry.version);
            let index_state = inspect_pending_in_index(&id, index_snapshot.as_ref(), cx);
            let is_verifying_this = verifying.as_deref() == Some(id.as_str());
            let any_verifying = verifying.is_some();

            let (source_text, perm_text, perm_colour, can_approve) = match index_state {
                PendingIndexState::IndexNotLoaded => {
                    let origin = item
                        .entry
                        .source_url
                        .as_deref()
                        .unwrap_or(DEFAULT_MARKETPLACE_ORIGIN);
                    (
                        tr(
                            cx,
                            "plugins-sync-source-marketplace",
                            &[("origin", origin.to_owned())],
                        ),
                        tr(cx, "plugins-sync-permissions-unverified", &[]),
                        c.muted,
                        true,
                    )
                }
                PendingIndexState::NotListed => (
                    tr(
                        cx,
                        "plugins-sync-source-marketplace",
                        &[("origin", DEFAULT_MARKETPLACE_ORIGIN.to_owned())],
                    ),
                    tr(cx, "plugins-sync-not-in-marketplace", &[]),
                    c.warning,
                    false,
                ),
                PendingIndexState::Revoked => (
                    tr(
                        cx,
                        "plugins-sync-source-marketplace",
                        &[("origin", DEFAULT_MARKETPLACE_ORIGIN.to_owned())],
                    ),
                    tr(cx, "plugins-sync-revoked-in-marketplace", &[]),
                    c.danger,
                    false,
                ),
                PendingIndexState::Listed {
                    author,
                    unrestricted,
                    permissions,
                } => {
                    let source = if author.is_empty() {
                        tr(
                            cx,
                            "plugins-sync-source-marketplace",
                            &[("origin", DEFAULT_MARKETPLACE_ORIGIN.to_owned())],
                        )
                    } else {
                        tr(
                            cx,
                            "plugins-sync-source-marketplace-author",
                            &[("author", author)],
                        )
                    };
                    let (perm, colour) = if permissions.is_empty() {
                        (tr(cx, "plugins-sync-permissions-none", &[]), c.muted)
                    } else {
                        let joined = permissions.join("; ");
                        (
                            tr(
                                cx,
                                "plugins-sync-permissions-label",
                                &[("permissions", joined)],
                            ),
                            if unrestricted { c.warning } else { c.text },
                        )
                    };
                    (source, perm, colour, true)
                }
            };

            let approve_label = if is_verifying_this {
                tr(cx, "plugins-sync-approving", &[])
            } else {
                tr(cx, "plugins-sync-approve-install", &[])
            };
            let skip_label = tr(cx, "plugins-sync-skip", &[]);

            let handle_approve = handle.clone();
            let id_approve = id.clone();
            let approve_btn = Button::new(
                SharedString::from(format!("plugins-sync-approve-{idx}")),
                SharedString::from(approve_label),
            )
            .primary()
            .min_width(0.0)
            .disabled(!can_approve || any_verifying)
            .on_click(move |_, _, cx| {
                let id = id_approve.clone();
                handle_approve.update(cx, |ctrl, cx| ctrl.approve_and_install(id, cx));
            });

            let handle_skip = handle.clone();
            let id_skip = id.clone();
            let skip_btn = Button::new(
                SharedString::from(format!("plugins-sync-skip-{idx}")),
                SharedString::from(skip_label),
            )
            .min_width(0.0)
            .disabled(is_verifying_this)
            .on_click(move |_, _, cx| {
                let id = id_skip.clone();
                handle_skip.update(cx, |ctrl, cx| ctrl.skip_pending(id, cx));
            });

            let mut row = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .pt(px(6.0))
                .border_t_1()
                .border_color(c.line)
                .child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(SharedString::from(title_text)),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(c.muted)
                                .child(SharedString::from(id.clone())),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(c.muted)
                        .child(SharedString::from(source_text)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(perm_colour)
                        .child(SharedString::from(perm_text)),
                );

            if let Some((_, err)) = last_error.as_ref().filter(|(eid, _)| eid == &id) {
                row = row.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(c.danger)
                        .child(SharedString::from(err.clone())),
                );
            }

            row = row.child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(approve_btn)
                    .child(skip_btn),
            );
            card = card.child(row);
        }

        container = container.child(card);
    }

    if !remote_files.is_empty() {
        let heading = tr(cx, "plugins-sync-remote-file-heading", &[]);
        let subtitle = tr(cx, "plugins-sync-remote-file-subtitle", &[]);
        let mut card = div()
            .id("plugins-sync-remote-file-card")
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(8.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(c.field)
            .border_1()
            .border_color(c.line)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.muted)
                    .child(SharedString::from(heading)),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(c.muted)
                    .child(SharedString::from(subtitle)),
            );

        for item in remote_files {
            let label = format!("{} {} ({})", item.name, item.version, item.id);
            card = card.child(
                div()
                    .text_size(px(12.0))
                    .text_color(c.muted)
                    .truncate()
                    .child(SharedString::from(label)),
            );
        }
        container = container.child(card);
    }

    Some(container.into_any_element())
}

/// Informational note shown in plugin details for locally file-installed plugins when sync is active.
pub(crate) fn local_file_sync_note(plugin: &ManagedPluginSnapshot, cx: &App) -> Option<AnyElement> {
    if plugin.from_marketplace || plugin.is_dev {
        return None;
    }
    let handle = plugin_sync_approval_controller(cx)?;
    if !handle.read(cx).sync_active() {
        return None;
    }
    let note = tr(cx, "plugins-sync-local-file-note", &[]);
    Some(
        div()
            .text_size(px(12.0))
            .text_color(Colours::active(cx).muted)
            .child(SharedString::from(note))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use gpui::TestAppContext;
    use hikari_plugin_runtime::sync_bridge::{SyncedPluginEntry, SyncedPluginSource};
    use serde_json::Map;

    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hikari-plugins-ui-sync-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[gpui::test]
    fn approval_controller_queues_pending_skips_and_cancels_on_sign_out(cx: &mut TestAppContext) {
        let user_root = temp_dir("user");
        let cache_dir = temp_dir("cache");
        let bridge = Arc::new(PluginSyncBridge::new(&cache_dir));

        let mut active = BTreeMap::new();
        active.insert(
            "org.example.one".to_owned(),
            SyncedPluginEntry {
                source: SyncedPluginSource::Marketplace,
                name: "One".to_owned(),
                version: "1.0.0".to_owned(),
                enabled: true,
                auto_update: true,
                source_url: None,
                settings: Map::new(),
            },
        );
        active.insert(
            "org.example.two".to_owned(),
            SyncedPluginEntry {
                source: SyncedPluginSource::Marketplace,
                name: "Two".to_owned(),
                version: "2.0.0".to_owned(),
                enabled: true,
                auto_update: true,
                source_url: None,
                settings: Map::new(),
            },
        );
        active.insert(
            "org.local.file".to_owned(),
            SyncedPluginEntry {
                source: SyncedPluginSource::File,
                name: "Local File".to_owned(),
                version: "0.5.0".to_owned(),
                enabled: true,
                auto_update: false,
                source_url: None,
                settings: Map::new(),
            },
        );
        bridge
            .apply_synced_entries(&user_root, 1, &active, &BTreeSet::new())
            .unwrap();

        let ctrl = cx.update(|cx| install_plugin_sync_approval(Arc::clone(&bridge), cx));
        cx.update(|cx| {
            let state = ctrl.read(cx);
            assert_eq!(state.pending().len(), 2);
            assert_eq!(state.remote_files().len(), 1);
            assert_eq!(state.remote_files()[0].id, "org.local.file");
            assert_eq!(state.session_generation(), 0);
        });

        cx.update(|cx| {
            ctrl.update(cx, |this, cx| {
                this.skip_pending("org.example.one".to_owned(), cx);
            });
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let state = ctrl.read(cx);
            assert_eq!(state.pending().len(), 1);
            assert_eq!(state.pending()[0].id, "org.example.two");
            assert!(bridge.preserves_uninstalled_key("org.example.one"));
        });

        cx.update(|cx| {
            ctrl.update(cx, |this, cx| this.handle_sign_out(cx));
        });
        cx.update(|cx| {
            let state = ctrl.read(cx);
            assert_eq!(state.session_generation(), 1);
            assert!(state.pending().is_empty());
            assert!(state.remote_files().is_empty());
            assert!(!state.sync_active());
        });

        let _ = fs::remove_dir_all(&user_root);
        let _ = fs::remove_dir_all(&cache_dir);
    }
}
