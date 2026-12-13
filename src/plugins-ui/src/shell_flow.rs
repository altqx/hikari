use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use hikari_i18n::{FluentArgs, I18n};
use hikari_minisign::parse_public_key;
use hikari_plugin_protocol::manifest::TrustTier;
use hikari_plugin_protocol::registry::{InstalledPlugin, Revoked, Source};
use hikari_plugin_runtime::installer::{Change, InstallRefusal, InstallReview};
use hikari_plugin_runtime::marketplace::{ListedVersion, Listing};
use hikari_plugin_runtime::package::PackageFile;

use crate::manager::PluginManagerController;
use crate::marketplace::MarketplaceController;
use crate::runtime::PluginJobEntry;

fn fmt_1(i18n: &I18n, id: &str, arg1: &str) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", arg1);
    i18n.format(id, &args)
}

fn fmt_2(i18n: &I18n, id: &str, arg1: &str, arg2: &str) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", arg1);
    args.set("arg2", arg2);
    i18n.format(id, &args)
}

fn fmt_3(i18n: &I18n, id: &str, arg1: &str, arg2: &str, arg3: &str) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", arg1);
    args.set("arg2", arg2);
    args.set("arg3", arg3);
    i18n.format(id, &args)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PluginJobCardView {
    pub plugin_id: String,
    pub title: String,
    pub message: String,
    pub indeterminate: bool,
    pub progress: Option<f32>,
    pub progress_a11y_name: String,
}

impl PluginJobCardView {
    pub fn from_job(job: &PluginJobEntry, i18n: &I18n) -> Self {
        Self {
            plugin_id: job.plugin_id.clone(),
            title: fmt_2(i18n, "plugins-text-c31e6138", &job.plugin_name, &job.title),
            message: job.message.clone(),
            indeterminate: job.progress.is_none(),
            progress: job.progress,
            progress_a11y_name: i18n.get("plugins-progress").into_owned(),
        }
    }

    pub fn fill_width(&self, track_width: f32) -> f32 {
        match self.progress {
            Some(v) => v.clamp(0.0, 1.0) * track_width.max(0.0),
            None => 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMarkSpec {
    pub line_id: u64,
    pub colour: String,
    pub tooltip: String,
}

#[derive(Clone, Debug, Default)]
struct PluginDocumentMarks {
    plugin_name: String,
    doc_name: String,
    marks: Vec<LineMarkSpec>,
}

/// Projects plugin row marks into grid row-state text and plugin manager document summaries.
#[derive(Clone, Debug, Default)]
pub struct PluginMarksProjection {
    by_plugin_doc: BTreeMap<(String, u64), PluginDocumentMarks>,
}

impl PluginMarksProjection {
    pub fn set_marks(
        &mut self,
        plugin_id: impl Into<String>,
        plugin_name: impl Into<String>,
        doc_id: u64,
        doc_name: impl Into<String>,
        marks: Vec<LineMarkSpec>,
    ) {
        let key = (plugin_id.into(), doc_id);
        if marks.is_empty() {
            self.by_plugin_doc.remove(&key);
        } else {
            self.by_plugin_doc.insert(
                key,
                PluginDocumentMarks {
                    plugin_name: plugin_name.into(),
                    doc_name: doc_name.into(),
                    marks,
                },
            );
        }
    }

    pub fn clear_marks(&mut self, plugin_id: &str, doc_id: u64) {
        self.by_plugin_doc.remove(&(plugin_id.to_owned(), doc_id));
    }

    pub fn row_state_text(&self, doc_id: u64, line_id: u64, i18n: &I18n) -> String {
        let mut parts = Vec::new();
        for ((_, entry_doc), entry) in &self.by_plugin_doc {
            if *entry_doc != doc_id {
                continue;
            }
            for mark in &entry.marks {
                if mark.line_id == line_id {
                    let body = fmt_2(
                        i18n,
                        "plugins-text-c31e6138",
                        &entry.plugin_name,
                        &mark.tooltip,
                    );
                    parts.push(fmt_1(i18n, "grid-marked-by", &body));
                }
            }
        }
        parts.join(", ")
    }

    pub fn plugin_document_summary(
        &self,
        plugin_id: &str,
        doc_id: u64,
        i18n: &I18n,
    ) -> Option<String> {
        let entry = self.by_plugin_doc.get(&(plugin_id.to_owned(), doc_id))?;
        let mut args = FluentArgs::new();
        args.set("count", entry.marks.len() as i64);
        args.set("arg1", entry.doc_name.as_str());
        Some(i18n.format("plugins-marks-line-s-in", &args))
    }

    pub fn documents_marked_by(&self, plugin_id: &str) -> Vec<u64> {
        self.by_plugin_doc
            .keys()
            .filter(|(pid, _)| pid == plugin_id)
            .map(|(_, doc)| *doc)
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginToast {
    pub title: String,
    pub body: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginPromptKind {
    Install,
    Update,
    Refusal,
    Uninstall,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginPromptDialog {
    pub kind: PluginPromptKind,
    pub title: String,
    pub text: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRowActionsView {
    pub show_move_bar: bool,
    pub show_rollback: bool,
    pub rollback_label: Option<String>,
    pub show_auto_update: bool,
    pub show_held_bar: bool,
    pub show_revoked_bar: bool,
    pub install_last_good_label: Option<String>,
    pub enabled_interactive: bool,
    pub enabled_label: String,
    pub state_label: String,
    pub trust_label: String,
}

enum PendingAction {
    Install(Box<InstallReview>),
    Uninstall(String),
    NoticeOnly,
}

/// Shell-level dialog, prompt, and toast controller for the Plugins manager and Marketplace views.
pub struct PluginManagerShellFlow {
    manager: PluginManagerController,
    api_version: i64,
    dialog_open: bool,
    selected_plugin_id: Option<String>,
    active_prompt: Option<(PluginPromptDialog, PendingAction)>,
    toasts: Vec<PluginToast>,
}

impl PluginManagerShellFlow {
    pub fn new(user_folder: Option<PathBuf>, api_version: i64) -> Self {
        Self {
            manager: PluginManagerController::new(user_folder, api_version),
            api_version,
            dialog_open: false,
            selected_plugin_id: None,
            active_prompt: None,
            toasts: Vec::new(),
        }
    }

    pub fn manager(&self) -> &PluginManagerController {
        &self.manager
    }

    pub fn manager_mut(&mut self) -> &mut PluginManagerController {
        &mut self.manager
    }

    pub fn open_from_automation_menu(&mut self) {
        self.dialog_open = true;
    }

    pub fn show_plugin(&mut self, plugin_id: impl Into<String>) {
        self.dialog_open = true;
        self.selected_plugin_id = Some(plugin_id.into());
    }

    pub fn is_open(&self) -> bool {
        self.dialog_open
    }

    pub fn selected_plugin_id(&self) -> Option<&str> {
        self.selected_plugin_id.as_deref()
    }

    pub fn shows_empty_state(&mut self) -> bool {
        self.manager
            .registry()
            .map(|r| r.is_empty())
            .unwrap_or(false)
    }

    pub fn active_prompt(&self) -> Option<&PluginPromptDialog> {
        self.active_prompt.as_ref().map(|(d, _)| d)
    }

    pub fn toasts(&self) -> &[PluginToast] {
        &self.toasts
    }

    pub fn clear_toasts(&mut self) {
        self.toasts.clear();
    }

    pub fn review_file(
        &mut self,
        archive_bytes: &[u8],
        files: Vec<PackageFile>,
        signature: Option<&str>,
        i18n: &I18n,
    ) {
        match self.manager.review_package(archive_bytes, files, signature) {
            Ok(review) => {
                let dialog = build_install_prompt(&review, None, i18n);
                self.active_prompt = Some((dialog, PendingAction::Install(Box::new(review))));
            }
            Err(refusal) => {
                let dialog = build_refusal_prompt(&refusal, self.api_version(), i18n);
                self.active_prompt = Some((dialog, PendingAction::NoticeOnly));
            }
        }
    }

    pub fn begin_listed_install(
        &mut self,
        listing: &Listing,
        listed: &ListedVersion,
        files: Vec<PackageFile>,
        trust_if_needed: bool,
        i18n: &I18n,
    ) {
        let Some(inst) = self.manager.installer() else {
            return;
        };
        match inst.review_listed(files, listing, listed, trust_if_needed) {
            Ok(review) => {
                let dialog = build_install_prompt(&review, Some(&listing.author_name), i18n);
                self.active_prompt = Some((dialog, PendingAction::Install(Box::new(review))));
            }
            Err(refusal) => {
                let dialog = build_refusal_prompt(&refusal, self.api_version(), i18n);
                self.active_prompt = Some((dialog, PendingAction::NoticeOnly));
            }
        }
    }

    pub fn request_uninstall(&mut self, plugin_id: &str, display_name: &str, i18n: &I18n) {
        let dialog = PluginPromptDialog {
            kind: PluginPromptKind::Uninstall,
            title: i18n.get("plugins-uninstall-plugin").into_owned(),
            text: fmt_1(i18n, "plugins-uninstall-75389a99", display_name),
            detail: String::new(),
        };
        self.active_prompt = Some((dialog, PendingAction::Uninstall(plugin_id.to_owned())));
    }

    pub fn answer_prompt(&mut self, accept: bool, remove_data: bool) -> Result<(), String> {
        let Some((_, action)) = self.active_prompt.take() else {
            return Ok(());
        };
        if !accept {
            return Ok(());
        }
        match action {
            PendingAction::Install(review) => {
                let allow_retrust = review.needs_retrust;
                self.manager.install_reviewed(&review, allow_retrust)?;
                Ok(())
            }
            PendingAction::Uninstall(id) => self.manager.uninstall(&id, remove_data),
            PendingAction::NoticeOnly => Ok(()),
        }
    }

    pub fn toggle_enabled(&mut self, plugin_id: &str) -> Result<bool, String> {
        let reg = self.manager.registry()?;
        let next = !reg.get(plugin_id).is_some_and(|p| p.enabled);
        self.manager.set_enabled(plugin_id, next)?;
        Ok(next)
    }

    pub fn rollback_with_toast(
        &mut self,
        plugin_id: &str,
        display_name: &str,
        marketplace: &mut MarketplaceController,
        i18n: &I18n,
    ) -> Result<PluginToast, String> {
        let inst = self
            .manager
            .installer()
            .ok_or_else(|| "no user folder configured".to_owned())?;
        let left_version = inst.roll_back(plugin_id, true)?;
        let current_version = inst
            .registry()?
            .get(plugin_id)
            .map(|p| p.version.clone())
            .unwrap_or_default();
        marketplace.mark_rolled_back(plugin_id, &left_version);
        let toast = PluginToast {
            title: fmt_2(
                i18n,
                "plugins-rolled-back-to",
                display_name,
                &current_version,
            ),
            body: i18n
                .get("plugins-automatic-updates-skip-the-version")
                .into_owned(),
        };
        self.toasts.push(toast.clone());
        Ok(toast)
    }

    pub fn undo_rollback(
        &mut self,
        plugin_id: &str,
        marketplace: &mut MarketplaceController,
    ) -> Result<String, String> {
        let inst = self
            .manager
            .installer()
            .ok_or_else(|| "no user folder configured".to_owned())?;
        let _ = inst.roll_back(plugin_id, false)?;
        marketplace.clear_rollback_pin(plugin_id);
        Ok(inst
            .registry()?
            .get(plugin_id)
            .map(|p| p.version.clone())
            .unwrap_or_default())
    }

    pub fn apply_revocation_with_toast(
        &mut self,
        plugin_id: &str,
        display_name: &str,
        version: &str,
        reason: &str,
        last_good: &str,
        i18n: &I18n,
    ) -> Result<PluginToast, String> {
        let inst = self
            .manager
            .installer()
            .ok_or_else(|| "no user folder configured".to_owned())?;
        inst.edit(plugin_id, |p| {
            p.held.clear();
            p.enabled = false;
            p.revoked = Some(Revoked {
                reason: reason.to_owned(),
                last_good: last_good.to_owned(),
            });
        })?;
        let toast = PluginToast {
            title: fmt_1(i18n, "plugins-turned-off-104fb34a", display_name),
            body: fmt_2(
                i18n,
                "plugins-the-marketplace-revoked-version",
                version,
                reason,
            ),
        };
        self.toasts.push(toast.clone());
        Ok(toast)
    }

    pub fn row_actions(
        &mut self,
        plugin_id: &str,
        marketplace: Option<&MarketplaceController>,
        i18n: &I18n,
    ) -> Option<PluginRowActionsView> {
        let reg = self.manager.registry().ok()?;
        let entry = reg.get(plugin_id)?;
        Some(project_row_actions(plugin_id, entry, marketplace, i18n))
    }

    fn api_version(&self) -> i64 {
        self.api_version
    }
}

pub fn project_row_actions(
    plugin_id: &str,
    entry: &InstalledPlugin,
    marketplace: Option<&MarketplaceController>,
    i18n: &I18n,
) -> PluginRowActionsView {
    let show_move_bar = marketplace
        .and_then(|mp| mp.localized_listing(plugin_id).map(|l| (mp, l)))
        .is_some_and(|(mp, listing)| mp.can_offer_marketplace_move(entry, &listing));
    let is_marketplace = entry.source == Source::Marketplace;
    let is_revoked = entry.revoked.is_some();
    let show_rollback = !is_revoked && !entry.previous.is_empty();
    let rollback_label =
        show_rollback.then(|| fmt_1(i18n, "plugins-roll-back-to", &entry.previous));
    let show_held_bar = !is_revoked && !entry.held.is_empty();
    let install_last_good_label = entry
        .revoked
        .as_ref()
        .filter(|r| !r.last_good.is_empty())
        .map(|r| fmt_1(i18n, "plugins-install-cdc12bbe", &r.last_good));
    let state_label = if is_revoked {
        i18n.get("plugins-revoked").into_owned()
    } else if !entry.held.is_empty() {
        fmt_1(i18n, "plugins-waits-for-you", &entry.held)
    } else if entry.enabled {
        i18n.get("plugins-on").into_owned()
    } else {
        i18n.get("plugins-off").into_owned()
    };
    let trust_label = if is_marketplace {
        i18n.get("plugins-from-the-marketplace").into_owned()
    } else if let Some(ref key_text) = entry.key
        && let Some(pk) = parse_public_key(key_text)
    {
        fmt_1(i18n, "plugins-unverified-signed-by-key", &pk.id_text())
    } else {
        i18n.get("plugins-unverified-unsigned").into_owned()
    };
    PluginRowActionsView {
        show_move_bar,
        show_rollback,
        rollback_label,
        show_auto_update: is_marketplace,
        show_held_bar,
        show_revoked_bar: is_revoked,
        install_last_good_label,
        enabled_interactive: !is_revoked,
        enabled_label: if entry.enabled {
            i18n.get("plugins-on").into_owned()
        } else {
            i18n.get("plugins-off").into_owned()
        },
        state_label,
        trust_label,
    }
}

fn build_install_prompt(
    review: &InstallReview,
    marketplace_author: Option<&str>,
    i18n: &I18n,
) -> PluginPromptDialog {
    let manifest = &review.package.manifest;
    let (kind, title, text) = match review.change {
        Change::Update => (
            PluginPromptKind::Update,
            i18n.get("plugins-update-plugin").into_owned(),
            fmt_3(
                i18n,
                "plugins-update-from-to",
                &manifest.name,
                &review.installed_version,
                &manifest.version,
            ),
        ),
        _ => (
            PluginPromptKind::Install,
            i18n.get("plugins-install-plugin").into_owned(),
            fmt_2(
                i18n,
                "plugins-install-3654a168",
                &manifest.name,
                &manifest.version,
            ),
        ),
    };
    let detail = if review.needs_retrust {
        match (review.pinned, review.signer) {
            (Some(old_k), Some(new_k)) => fmt_2(
                i18n,
                "plugins-the-signing-key-changed-the",
                &old_k.id_text(),
                &new_k.id_text(),
            ),
            (Some(old_k), None) => {
                fmt_1(i18n, "plugins-this-package-isn-t-signed", &old_k.id_text())
            }
            _ => String::new(),
        }
    } else if manifest.tier == TrustTier::Unrestricted {
        let who = marketplace_author
            .or_else(|| manifest.authors.first().map(String::as_str))
            .unwrap_or("");
        fmt_1(i18n, "plugins-install-it-only-if-you", who)
    } else if let Some(author) = marketplace_author {
        fmt_1(i18n, "plugins-signed-by-and-checked-against", author)
    } else if let Some(pk) = review.signer {
        fmt_1(
            i18n,
            "plugins-unverified-source-signed-by-key",
            &pk.id_text(),
        )
    } else {
        i18n.get("plugins-unverified-the-package-isn-t")
            .into_owned()
    };
    PluginPromptDialog {
        kind,
        title,
        text,
        detail,
    }
}

fn build_refusal_prompt(
    refusal: &InstallRefusal,
    current_api: i64,
    i18n: &I18n,
) -> PluginPromptDialog {
    let text = if let Some(pkg) = refusal.package.as_deref()
        && let Some(m) = pkg.manifest.as_ref()
        && m.needed_api > 0
    {
        fmt_2(
            i18n,
            "plugins-this-plugin-needs-hikari-api",
            &m.needed_api.to_string(),
            &current_api.to_string(),
        )
    } else {
        PluginManagerController::refusal_reason(refusal)
    };
    PluginPromptDialog {
        kind: PluginPromptKind::Refusal,
        title: i18n.get("plugins-plugin-not-installed").into_owned(),
        text,
        detail: String::new(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderQuestionPrompt {
    pub plugin_id: String,
    pub plugin_name: String,
    pub grant_title: String,
    pub writable: bool,
    pub title: String,
    pub text: String,
    pub remember_checked: bool,
    pub remember_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveFilePrompt {
    pub plugin_id: String,
    pub title: String,
    pub directory: PathBuf,
    pub suggested_name: String,
    pub filters: Vec<String>,
    pub input_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActiveFilePrompt {
    Folder(FolderQuestionPrompt),
    Save(SaveFilePrompt),
}

/// Manages plugin folder-access consent prompts and save-file picker state.
#[derive(Clone, Debug, Default)]
pub struct PluginFilePromptState {
    active: Option<ActiveFilePrompt>,
}

impl PluginFilePromptState {
    pub fn active(&self) -> Option<&ActiveFilePrompt> {
        self.active.as_ref()
    }

    pub fn has_pending_request(&self) -> bool {
        self.active.is_some()
    }

    pub fn ask_folder(
        &mut self,
        plugin_id: impl Into<String>,
        plugin_name: impl Into<String>,
        grant_title: impl Into<String>,
        writable: bool,
        i18n: &I18n,
    ) -> &FolderQuestionPrompt {
        let plugin_name = plugin_name.into();
        let grant_title = grant_title.into();
        let text_key = if writable {
            "plugins-asks-for-a-folder-to-308d051e"
        } else {
            "plugins-asks-for-a-folder-to-b7bd0b0f"
        };
        let prompt = FolderQuestionPrompt {
            plugin_id: plugin_id.into(),
            title: plugin_name.clone(),
            text: fmt_2(i18n, text_key, &plugin_name, &grant_title),
            remember_checked: true,
            remember_label: fmt_1(i18n, "plugins-remember-this-folder-for", &plugin_name),
            plugin_name,
            grant_title,
            writable,
        };
        self.active = Some(ActiveFilePrompt::Folder(prompt));
        match self.active.as_ref() {
            Some(ActiveFilePrompt::Folder(f)) => f,
            _ => unreachable!(),
        }
    }

    pub fn ask_save(
        &mut self,
        plugin_id: impl Into<String>,
        title: impl Into<String>,
        directory: PathBuf,
        suggested_name: impl Into<String>,
        filters: Vec<String>,
    ) -> &SaveFilePrompt {
        let suggested = suggested_name.into();
        let prompt = SaveFilePrompt {
            plugin_id: plugin_id.into(),
            title: title.into(),
            directory,
            input_text: suggested.clone(),
            suggested_name: suggested,
            filters,
        };
        self.active = Some(ActiveFilePrompt::Save(prompt));
        match self.active.as_ref() {
            Some(ActiveFilePrompt::Save(s)) => s,
            _ => unreachable!(),
        }
    }

    pub fn set_save_input(&mut self, value: impl Into<String>) -> bool {
        let Some(ActiveFilePrompt::Save(save)) = self.active.as_mut() else {
            return false;
        };
        save.input_text = value.into();
        true
    }

    pub fn accept_save(&mut self) -> Result<PathBuf, &'static str> {
        let Some(ActiveFilePrompt::Save(save)) = self.active.take() else {
            return Err("no_pending_save");
        };
        resolve_save_target(&save.directory, &save.input_text)
    }

    pub fn cancel(&mut self) {
        self.active = None;
    }
}

/// Resolves a plugin save-dialog path: preserves a typed absolute path as-is, joins a
/// relative filename against `directory`, and rejects empty/NUL/traversal/symlink targets.
pub fn resolve_save_target(directory: &Path, input_text: &str) -> Result<PathBuf, &'static str> {
    let trimmed = input_text.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("invalid_path");
    }
    let typed = Path::new(trimmed);
    let candidate = if typed.is_absolute() {
        typed.to_path_buf()
    } else {
        if typed.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err("invalid_relative_path");
        }
        directory.join(typed)
    };
    if let Ok(meta) = fs::symlink_metadata(&candidate)
        && meta.file_type().is_symlink()
    {
        return Err("symlink_target_refused");
    }
    Ok(candidate)
}
