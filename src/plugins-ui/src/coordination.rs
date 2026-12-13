use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};

use hikari_i18n::{FluentArgs, I18n};
use hikari_plugin_protocol::conditions::{ConditionFacts, failing_condition};
use hikari_plugin_protocol::manifest::{AiTool, Manifest, TrustTier};
use hikari_plugin_protocol::text::{Catalog, localize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoStep {
    pub name: String,
    pub revision: u64,
    pub changes: Vec<String>,
}

/// Serializes concurrent plugin document edits, supports named grouped undo chains, and enforces
/// `documents.all` for non-active tabs.
#[derive(Default)]
pub struct EditTurnCoordinator {
    holder: Option<String>,
    waiters: VecDeque<String>,
    open_group: Option<(String, String, Vec<String>)>,
    revision: u64,
    undo_stack: Vec<UndoStep>,
}

impl EditTurnCoordinator {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn holder(&self) -> Option<&str> {
        self.holder.as_deref()
    }

    pub fn undo_stack(&self) -> &[UndoStep] {
        &self.undo_stack
    }

    pub fn try_acquire(&mut self, plugin_id: &str) -> bool {
        if self.holder.is_none() || self.holder.as_deref() == Some(plugin_id) {
            self.holder = Some(plugin_id.to_owned());
            true
        } else {
            if !self.waiters.iter().any(|w| w == plugin_id) {
                self.waiters.push_back(plugin_id.to_owned());
            }
            false
        }
    }

    pub fn give_up_waiting(&mut self, plugin_id: &str) -> Result<(), &'static str> {
        self.waiters.retain(|w| w != plugin_id);
        Err("busy")
    }

    pub fn release(&mut self, plugin_id: &str) -> Option<String> {
        if self.holder.as_deref() != Some(plugin_id) {
            return None;
        }
        self.close_open_group_if_held(plugin_id);
        self.holder = self.waiters.pop_front();
        self.holder.clone()
    }

    pub fn stop_plugin(&mut self, plugin_id: &str) -> Option<String> {
        self.waiters.retain(|w| w != plugin_id);
        self.release(plugin_id)
    }

    pub fn check_tab_access(
        &self,
        manifest: &Manifest,
        is_active_tab: bool,
    ) -> Result<(), &'static str> {
        if is_active_tab || manifest.permissions.all_documents.is_some() {
            Ok(())
        } else {
            Err("documents.all permission required for other tabs")
        }
    }

    pub fn apply_single(
        &mut self,
        plugin_id: &str,
        expected_revision: u64,
        step_name: &str,
        change: String,
    ) -> Result<u64, &'static str> {
        if self.holder.as_deref().is_some_and(|h| h != plugin_id) {
            return Err("busy");
        }
        if expected_revision != self.revision {
            return Err("stale");
        }
        self.revision += 1;
        if let Some((ref owner, _, ref mut changes)) = self.open_group
            && owner == plugin_id
        {
            changes.push(change);
            return Ok(self.revision);
        }
        self.undo_stack.push(UndoStep {
            name: step_name.to_owned(),
            revision: self.revision,
            changes: vec![change],
        });
        Ok(self.revision)
    }

    pub fn begin_group(&mut self, plugin_id: &str, name: &str) -> Result<(), &'static str> {
        if !self.try_acquire(plugin_id) {
            return Err("busy");
        }
        if self.open_group.is_some() {
            return Err("nested group");
        }
        self.open_group = Some((plugin_id.to_owned(), name.to_owned(), Vec::new()));
        Ok(())
    }

    pub fn end_group(&mut self, plugin_id: &str) {
        self.close_open_group_if_held(plugin_id);
    }

    pub fn finish_command(&mut self, plugin_id: &str) {
        self.close_open_group_if_held(plugin_id);
        self.release(plugin_id);
    }

    fn close_open_group_if_held(&mut self, plugin_id: &str) {
        if let Some((owner, name, changes)) = self.open_group.take() {
            if owner == plugin_id {
                if !changes.is_empty() {
                    self.undo_stack.push(UndoStep {
                        name,
                        revision: self.revision,
                        changes,
                    });
                }
            } else {
                self.open_group = Some((owner, name, changes));
            }
        }
    }
}

/// Validates plugin filesystem access strictly within owned/granted folders or picked files,
/// rejecting symlinks, junctions, and `..` escapes.
#[derive(Default)]
pub struct PluginFolderGate {
    owned_roots: BTreeMap<String, Vec<PathBuf>>,
    remembered_grants: BTreeMap<(String, String), (PathBuf, bool)>,
    picked_files: BTreeMap<String, BTreeSet<PathBuf>>,
    trusted_project: Option<PathBuf>,
}

impl PluginFolderGate {
    pub fn set_owned_roots(&mut self, plugin_id: &str, roots: Vec<PathBuf>) {
        self.owned_roots.insert(plugin_id.to_owned(), roots);
    }

    pub fn set_trusted_project(&mut self, root: Option<PathBuf>) {
        self.trusted_project = root;
    }

    pub fn grant_remembered_folder(
        &mut self,
        plugin_id: &str,
        handle: &str,
        folder: PathBuf,
        writable: bool,
    ) {
        self.remembered_grants.insert(
            (plugin_id.to_owned(), handle.to_owned()),
            (folder, writable),
        );
    }

    pub fn has_remembered_folder(&self, plugin_id: &str, handle: &str) -> bool {
        self.remembered_grants
            .contains_key(&(plugin_id.to_owned(), handle.to_owned()))
    }

    pub fn grant_picked_file(&mut self, plugin_id: &str, file: PathBuf) {
        self.picked_files
            .entry(plugin_id.to_owned())
            .or_default()
            .insert(file);
    }

    pub fn revoke_plugin(&mut self, plugin_id: &str) {
        self.owned_roots.remove(plugin_id);
        self.picked_files.remove(plugin_id);
        self.remembered_grants
            .retain(|(pid, _), _| pid != plugin_id);
    }

    pub fn check_path(
        &self,
        plugin_id: &str,
        target: &Path,
        write: bool,
    ) -> Result<PathBuf, String> {
        if let Some(files) = self.picked_files.get(plugin_id)
            && files.contains(target)
        {
            return verify_no_symlink_components(target.parent().unwrap_or(target), target);
        }

        let mut candidate_roots: Vec<(PathBuf, bool)> = Vec::new();
        if let Some(roots) = self.owned_roots.get(plugin_id) {
            for r in roots {
                candidate_roots.push((r.clone(), true));
            }
        }
        for ((pid, _), (folder, writable)) in &self.remembered_grants {
            if pid == plugin_id {
                candidate_roots.push((folder.clone(), *writable));
            }
        }
        if let Some(ref proj) = self.trusted_project {
            candidate_roots.push((proj.clone(), true));
        }

        for (root, can_write) in candidate_roots {
            if write && !can_write {
                continue;
            }
            if let Ok(rel) = target.strip_prefix(&root) {
                if rel.components().any(|c| {
                    matches!(
                        c,
                        Component::ParentDir | Component::RootDir | Component::Prefix(_)
                    )
                }) {
                    return Err("path escapes plugin folder".to_owned());
                }
                return verify_no_symlink_components(&root, target);
            }
        }
        Err(format!(
            "path {} is outside plugin folders",
            target.display()
        ))
    }
}

fn verify_no_symlink_components(root: &Path, target: &Path) -> Result<PathBuf, String> {
    let mut cur = root.to_path_buf();
    if let Ok(rel) = target.strip_prefix(root) {
        for comp in rel.components() {
            if let Component::Normal(part) = comp {
                cur.push(part);
                if let Ok(meta) = fs::symlink_metadata(&cur)
                    && meta.file_type().is_symlink()
                {
                    return Err("symlinks and junctions outside folder are refused".to_owned());
                }
            }
        }
    }
    if let Ok(canon_root) = fs::canonicalize(root)
        && let Ok(canon_target) = fs::canonicalize(target)
        && !canon_target.starts_with(&canon_root)
    {
        return Err("path resolves outside allowed folder".to_owned());
    }
    Ok(target.to_path_buf())
}

pub(crate) fn parse_url_authority(rest: &str) -> Option<(&str, Option<u16>)> {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty()
        || authority
            .chars()
            .any(|c| matches!(c, '@' | '\\') || c.is_whitespace() || c.is_control())
    {
        return None;
    }
    if let Some(after_open) = authority.strip_prefix('[') {
        let (host, tail) = after_open.split_once(']')?;
        if host.is_empty() {
            return None;
        }
        let port = if tail.is_empty() {
            None
        } else {
            let p = tail.strip_prefix(':')?;
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(p.parse::<u16>().ok()?)
        };
        return Some((host, port));
    }
    if let Some((host, port_str)) = authority.split_once(':') {
        if host.is_empty() || port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = port_str.parse::<u16>().ok()?;
        return Some((host, Some(port)));
    }
    Some((authority, None))
}

/// Checks plugin outbound network permission: global switch on, HTTPS scheme, and declared host.
pub fn check_plugin_network_request(
    network_enabled: bool,
    manifest: &Manifest,
    url: &str,
) -> Result<(), &'static str> {
    if !network_enabled {
        return Err("network_disabled");
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return Err("https_required");
    };
    let Some((host, _port)) = parse_url_authority(rest) else {
        return Err("host_not_declared");
    };
    if !manifest
        .permissions
        .network_hosts
        .iter()
        .any(|h| h.eq_ignore_ascii_case(host))
    {
        return Err("host_not_declared");
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedCompletionItem {
    pub label: String,
    pub insert: String,
    pub from: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedHover {
    pub text: String,
    pub from: usize,
    pub to: usize,
}

/// Validates a completion item JSON payload against the v1 provider contract.
pub fn validate_completion_item(item: &Value, text_len: usize) -> Option<ValidatedCompletionItem> {
    let label = item.get("label")?.as_str()?.trim();
    if label.is_empty() {
        return None;
    }
    let from = usize::try_from(item.get("from").and_then(Value::as_u64).unwrap_or(0)).ok()?;
    if from > text_len {
        return None;
    }
    let insert = item
        .get("insert")
        .and_then(Value::as_str)
        .unwrap_or(label)
        .to_owned();
    Some(ValidatedCompletionItem {
        label: label.to_owned(),
        insert,
        from,
    })
}

/// Validates a hover JSON payload against the v1 provider contract.
pub fn validate_hover(val: &Value, text_len: usize) -> Option<ValidatedHover> {
    let text = val.get("text")?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    let from = usize::try_from(val.get("from").and_then(Value::as_u64).unwrap_or(0)).ok()?;
    let to = usize::try_from(val.get("to").and_then(Value::as_u64).unwrap_or(from as u64)).ok()?;
    if from > to || to > text_len {
        return None;
    }
    Some(ValidatedHover {
        text: text.to_owned(),
        from,
        to,
    })
}

/// Evaluates whether a manifest command is enabled under the active `ConditionFacts`.
pub fn command_enabled_for_state(when: &[String], facts: &ConditionFacts) -> bool {
    failing_condition(when, facts).is_none()
}

/// Resolves localized manifest title/summary while keeping AI tool descriptions in English.
pub fn localized_manifest_and_ai_tools(
    manifest: &Manifest,
    catalog: &Catalog,
    english: &Catalog,
) -> (String, String, Vec<AiTool>) {
    let mut copy = manifest.clone();
    localize(&mut copy, catalog, english);
    (copy.name, copy.summary, copy.ai_tools)
}

/// Checks whether a plugin's live signing key still matches its pinned key and trust tier.
pub fn plugin_is_trusted(
    manifest: &Manifest,
    pinned_key: Option<&str>,
    current_key: Option<&str>,
) -> bool {
    if manifest.tier != TrustTier::Unrestricted {
        return true;
    }
    match (pinned_key, current_key) {
        (Some(p), Some(c)) => p == c,
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatAttemptError {
    pub plugin_id: String,
    pub format_id: String,
    pub reason: String,
}

impl std::fmt::Display for FormatAttemptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} ({}): {}",
            self.plugin_id, self.format_id, self.reason
        )
    }
}

/// Describes a disabled plugin's node retained in a node graph with a diagnostic naming the plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetainedNodeProblem {
    pub node_id: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub message: String,
}

pub fn retained_disabled_node_problem(
    i18n: &I18n,
    node_id: &str,
    plugin_id: &str,
    plugin_name: &str,
) -> RetainedNodeProblem {
    let mut args = FluentArgs::new();
    args.set("name", plugin_name);
    args.set("id", plugin_id);
    RetainedNodeProblem {
        node_id: node_id.to_owned(),
        plugin_id: plugin_id.to_owned(),
        plugin_name: plugin_name.to_owned(),
        message: i18n.format("plugins-node-plugin-turned-off", &args),
    }
}
