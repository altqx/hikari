use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_settings::write_file_atomically;
use serde::{Deserialize, Serialize};

use crate::client::{AccountClient, ConditionalGet, Precondition};
use crate::error::AccountError;
use crate::state::SyncBadgeStatus;
use crate::store::unix_now;
use crate::sync::history::{
    HistoryList, HistorySnapshot, ResetSyncResponse, fetch_history_version, list_history,
    reset_sync,
};
use crate::sync::merge::{
    ConflictResolution, MergePolicy, SyncConflict, SyncConflictEntry, apply_conflict_resolution,
    build_local_payload_with, merge_payloads,
};
use crate::sync::{MAX_RETRY_412, SyncKind, SyncKindId, SyncPayload};

const SYNC_STATE_FILE: &str = "sync-state.json";

/// Resource summary entry returned by `GET /v1/sync/manifest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestResource {
    pub etag: String,
    pub version_id: String,
    pub updated_at: u64,
    #[serde(default)]
    pub bytes: u64,
}

/// Cloud styles summary entry returned by `GET /v1/sync/manifest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestCloudStyles {
    pub etag: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default = "default_cloud_limit")]
    pub limit: u32,
    #[serde(default)]
    pub updated_at: u64,
}

const fn default_cloud_limit() -> u32 {
    100
}

/// Server manifest returned by `GET /v1/sync/manifest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncManifest {
    pub sync_epoch: String,
    #[serde(default)]
    pub resources: BTreeMap<String, ManifestResource>,
    #[serde(default)]
    pub cloud_styles: Option<ManifestCloudStyles>,
}

/// Per-machine sync opt-in and enabled kind toggles (never synced across machines).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPreferences {
    pub opt_in_completed: bool,
    pub enabled: bool,
    pub enabled_kinds: BTreeSet<SyncKindId>,
}

impl Default for SyncPreferences {
    fn default() -> Self {
        Self {
            opt_in_completed: false,
            enabled: false,
            enabled_kinds: SyncKindId::ALL.into_iter().collect(),
        }
    }
}

/// Last-sync baseline, ETag, version id, applied epoch, and any pending conflict for one kind.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KindSyncState {
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub updated_at: Option<u64>,
    #[serde(default)]
    pub applied_epoch: Option<String>,
    #[serde(default)]
    pub base: SyncPayload,
    #[serde(default)]
    pub conflict: Option<SyncConflict>,
}

/// Persistent client sync state stored under `<cache_dir>/account/sync-state.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SyncState {
    #[serde(default)]
    pub preferences: SyncPreferences,
    #[serde(default)]
    pub sync_epoch: Option<String>,
    #[serde(default)]
    pub manifest_etag: Option<String>,
    #[serde(default)]
    pub last_synced_at: Option<u64>,
    #[serde(default)]
    pub kinds: BTreeMap<SyncKindId, KindSyncState>,
}

impl SyncState {
    pub fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), AccountError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| AccountError::LocalStorage(e.to_string()))?;
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
        write_file_atomically(path, &bytes, None)
            .map_err(|e| AccountError::LocalStorage(e.to_string()))
    }
}

/// Outcome of syncing one kind during a sync cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KindSyncOutcome {
    UpToDate,
    Pulled {
        version_id: Option<String>,
    },
    Pushed {
        etag: Option<String>,
        version_id: Option<String>,
    },
    MergedAndPushed {
        etag: Option<String>,
        version_id: Option<String>,
    },
    Conflict {
        count: usize,
    },
    Deferred412,
    Disabled,
}

/// Summary returned by [`SyncEngine::sync_now`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncCycleReport {
    pub manifest_not_modified: bool,
    pub epoch_changed: bool,
    pub outcomes: BTreeMap<SyncKindId, KindSyncOutcome>,
}

struct FetchedLatest {
    etag: Option<String>,
    version_id: Option<String>,
    payload: SyncPayload,
}

#[derive(Deserialize)]
struct PutSyncResponse {
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    version_id: Option<String>,
    #[serde(default)]
    updated_at: Option<u64>,
}

fn read_local_payload(
    adapter: &dyn SyncKind,
    snapshot: &SyncPayload,
    now: u64,
) -> Result<SyncPayload, AccountError> {
    let current = adapter.read_local()?;
    Ok(build_local_payload_with(snapshot, &current, now, |key| {
        adapter.preserves_unknown_base_key(key)
    }))
}

fn apply_keeping_later_edits(
    adapter: &dyn SyncKind,
    snapshot: &SyncPayload,
    target: &SyncPayload,
    target_etag: Option<&str>,
    now: u64,
) -> Result<Option<SyncConflict>, AccountError> {
    let local = read_local_payload(adapter, snapshot, now)?;
    let outcome = merge_payloads(snapshot, &local, target, adapter.merge_policy());
    if !outcome.is_clean() {
        return Ok(Some(SyncConflict {
            kind: adapter.kind_id(),
            remote_etag: target_etag.map(str::to_owned),
            merged_clean: outcome.merged,
            local,
            remote: target.clone(),
            entries: outcome.conflicts,
        }));
    }
    if !outcome.merged.same_content(&local) {
        adapter.apply_local(&outcome.merged)?;
    }
    Ok(None)
}

struct RefreshedConflict {
    conflict: SyncConflict,
    has_undecided_entries: bool,
}

fn refresh_conflict(
    adapter: &dyn SyncKind,
    mut conflict: SyncConflict,
    now: u64,
) -> Result<RefreshedConflict, AccountError> {
    let local = read_local_payload(adapter, &conflict.local, now)?;
    let later = merge_payloads(
        &conflict.local,
        &local,
        &conflict.merged_clean,
        adapter.merge_policy(),
    );
    let undecided: Vec<SyncConflictEntry> = later
        .conflicts
        .into_iter()
        .filter(|found| conflict.entries.iter().all(|known| known.key != found.key))
        .collect();
    for entry in &mut conflict.entries {
        entry.local = local.entries.get(&entry.key).cloned();
    }
    let has_undecided_entries = !undecided.is_empty();
    conflict.entries.extend(undecided);
    conflict.merged_clean = later.merged;
    conflict.local = local;
    Ok(RefreshedConflict {
        conflict,
        has_undecided_entries,
    })
}

/// Coordinates optimistic-concurrency sync, 3-way merge, conflicts, history, and Reset sync.
pub struct SyncEngine {
    client: Arc<AccountClient>,
    state_path: PathBuf,
    state: SyncState,
    kinds: BTreeMap<SyncKindId, Arc<dyn SyncKind>>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    session_generation: Option<Arc<AtomicU64>>,
}

impl SyncEngine {
    pub fn new(client: Arc<AccountClient>, cache_dir: &Path) -> Self {
        let state_path = cache_dir.join("account").join(SYNC_STATE_FILE);
        let state = SyncState::load(&state_path);
        Self {
            client,
            state_path,
            state,
            kinds: BTreeMap::new(),
            clock: Arc::new(unix_now),
            session_generation: None,
        }
    }

    /// Overrides the wall clock for deterministic tests.
    pub fn with_clock(mut self, clock: Arc<dyn Fn() -> u64 + Send + Sync>) -> Self {
        self.clock = clock;
        self
    }

    /// Attaches a session generation counter so sign-out aborts in-flight writes cleanly.
    pub fn with_session_generation(mut self, generation: Arc<AtomicU64>) -> Self {
        self.session_generation = Some(generation);
        self
    }

    fn current_generation(&self) -> u64 {
        self.session_generation
            .as_ref()
            .map_or(0, |g| g.load(Ordering::Acquire))
    }

    fn check_generation(&self, expected: u64) -> Result<(), AccountError> {
        if self
            .session_generation
            .as_ref()
            .is_some_and(|g| g.load(Ordering::Acquire) != expected)
        {
            Err(AccountError::Unauthorized)
        } else {
            Ok(())
        }
    }

    /// Registers a [`SyncKind`] adapter (used by Stream (c) kinds and Stream (e) Plugin Sync).
    pub fn register_kind(&mut self, adapter: Arc<dyn SyncKind>) {
        self.kinds.insert(adapter.kind_id(), adapter);
    }

    pub fn registered_kinds(&self) -> Vec<SyncKindId> {
        self.kinds.keys().copied().collect()
    }

    pub fn client(&self) -> &Arc<AccountClient> {
        &self.client
    }

    pub fn state(&self) -> &SyncState {
        &self.state
    }

    pub fn state_path(&self) -> &Path {
        &self.state_path
    }

    pub fn preferences(&self) -> &SyncPreferences {
        &self.state.preferences
    }

    pub fn needs_opt_in_prompt(&self) -> bool {
        !self.state.preferences.opt_in_completed
    }

    /// Records the user's one-time first sign-in opt-in decision (Q1005).
    pub fn complete_opt_in(
        &mut self,
        enable: bool,
        enabled_kinds: BTreeSet<SyncKindId>,
    ) -> Result<(), AccountError> {
        self.state.preferences.opt_in_completed = true;
        self.state.preferences.enabled = enable;
        self.state.preferences.enabled_kinds = enabled_kinds;
        self.state.manifest_etag = None;
        self.persist()
    }

    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), AccountError> {
        self.state.preferences.opt_in_completed = true;
        self.state.preferences.enabled = enabled;
        self.persist()
    }

    pub fn set_kind_enabled(
        &mut self,
        kind: SyncKindId,
        enabled: bool,
    ) -> Result<(), AccountError> {
        if enabled {
            self.state.preferences.enabled_kinds.insert(kind);
            self.state.manifest_etag = None;
        } else {
            self.state.preferences.enabled_kinds.remove(&kind);
        }
        self.persist()
    }

    pub fn forget_baseline(&mut self, kind: SyncKindId) -> Result<(), AccountError> {
        if self.state.kinds.remove(&kind).is_none() {
            return Ok(());
        }
        self.state.manifest_etag = None;
        self.persist()
    }

    /// Returns all currently unresolved conflicts across synced kinds.
    pub fn conflicts(&self) -> Vec<SyncConflict> {
        self.state
            .kinds
            .values()
            .filter_map(|k| k.conflict.clone())
            .collect()
    }

    pub fn conflict_for(&self, kind: SyncKindId) -> Option<&SyncConflict> {
        self.state
            .kinds
            .get(&kind)
            .and_then(|k| k.conflict.as_ref())
    }

    /// Computes the high-level [`SyncBadgeStatus`] for the title bar and account menu.
    pub fn badge_status(&self) -> SyncBadgeStatus {
        if self.state.kinds.values().any(|k| k.conflict.is_some()) {
            SyncBadgeStatus::Conflict
        } else if !self.state.preferences.enabled {
            SyncBadgeStatus::Off
        } else {
            SyncBadgeStatus::Idle {
                last_synced_at: self.state.last_synced_at,
            }
        }
    }

    /// Runs a full manifest check + per-kind 3-way merge & ETag push cycle.
    pub fn sync_now(&mut self) -> Result<SyncCycleReport, AccountError> {
        let mut report = SyncCycleReport::default();
        if !self.state.preferences.enabled {
            return Ok(report);
        }
        let start_gen = self.current_generation();

        let manifest_res = self
            .client
            .get_with_etag("/v1/sync/manifest", self.state.manifest_etag.as_deref())?;
        self.check_generation(start_gen)?;

        let (manifest, fetched_manifest_etag) = match manifest_res {
            ConditionalGet::NotModified => {
                report.manifest_not_modified = true;
                (None, self.state.manifest_etag.clone())
            }
            ConditionalGet::Ok(res) => {
                let parsed: SyncManifest = serde_json::from_slice(&res.body).map_err(|e| {
                    AccountError::InvalidResponse(format!("invalid sync manifest JSON: {e}"))
                })?;
                (Some(parsed), res.etag)
            }
        };

        let target_epoch = manifest
            .as_ref()
            .map(|m| m.sync_epoch.clone())
            .or_else(|| self.state.sync_epoch.clone());
        let manifest_epoch_changed = manifest.as_ref().is_some_and(|m| {
            self.state
                .sync_epoch
                .as_deref()
                .is_some_and(|prev| prev != m.sync_epoch)
        });
        if manifest_epoch_changed {
            report.epoch_changed = true;
        }

        let registered: Vec<(SyncKindId, Arc<dyn SyncKind>)> = self
            .kinds
            .iter()
            .map(|(&id, adapter)| (id, Arc::clone(adapter)))
            .collect();

        let mut invalidate_manifest_etag = false;
        let mut local_failure = None;
        for (kind_id, adapter) in registered {
            if !self.state.preferences.enabled_kinds.contains(&kind_id) {
                report.outcomes.insert(kind_id, KindSyncOutcome::Disabled);
                continue;
            }
            self.check_generation(start_gen)?;
            let remote_meta = manifest
                .as_ref()
                .and_then(|m| m.resources.get(kind_id.api_name()));
            let reset_detected = match target_epoch.as_deref() {
                Some(epoch) => {
                    let already_at_epoch = self
                        .state
                        .kinds
                        .get(&kind_id)
                        .and_then(|ks| ks.applied_epoch.as_deref())
                        == Some(epoch);
                    if already_at_epoch {
                        false
                    } else {
                        manifest_epoch_changed
                            || self.state.kinds.get(&kind_id).is_some_and(|ks| {
                                ks.applied_epoch.as_deref().is_some_and(|ae| ae != epoch)
                            })
                    }
                }
                None => false,
            };
            if reset_detected {
                report.epoch_changed = true;
            }
            let outcome = match self.sync_kind(
                kind_id,
                &adapter,
                remote_meta,
                reset_detected,
                target_epoch.as_deref(),
                start_gen,
            ) {
                Ok(outcome) => outcome,
                Err(err @ AccountError::LocalStorage(_)) => {
                    local_failure.get_or_insert(err);
                    continue;
                }
                Err(err) => return Err(err),
            };
            if matches!(
                outcome,
                KindSyncOutcome::Pushed { .. }
                    | KindSyncOutcome::MergedAndPushed { .. }
                    | KindSyncOutcome::Deferred412
            ) {
                invalidate_manifest_etag = true;
            }
            report.outcomes.insert(kind_id, outcome);
            self.check_generation(start_gen)?;
            self.persist()?;
        }

        self.check_generation(start_gen)?;
        if let Some(err) = local_failure {
            return Err(err);
        }
        if let Some(epoch) = target_epoch {
            self.state.sync_epoch = Some(epoch);
        }
        self.state.manifest_etag = if invalidate_manifest_etag {
            None
        } else {
            fetched_manifest_etag
        };
        self.state.last_synced_at = Some((self.clock)());
        self.persist()?;
        Ok(report)
    }

    fn record_conflict(&mut self, kind: SyncKindId, conflict: SyncConflict) -> KindSyncOutcome {
        let count = conflict.entries.len();
        self.state.kinds.entry(kind).or_default().conflict = Some(conflict);
        KindSyncOutcome::Conflict { count }
    }

    /// Resolves a stored conflict for `kind`, pushes first when required, and applies locally after push succeeds.
    pub fn resolve_conflict(
        &mut self,
        kind: SyncKindId,
        resolution: ConflictResolution,
    ) -> Result<KindSyncOutcome, AccountError> {
        let start_gen = self.current_generation();
        let adapter = self.kinds.get(&kind).cloned().ok_or_else(|| {
            AccountError::NotFound(format!("unregistered kind {}", kind.api_name()))
        })?;
        let conflict = self
            .state
            .kinds
            .get(&kind)
            .and_then(|k| k.conflict.clone())
            .ok_or_else(|| AccountError::NotFound("no pending conflict for kind".to_owned()))?;

        let now = (self.clock)();
        let RefreshedConflict {
            conflict,
            has_undecided_entries,
        } = refresh_conflict(&*adapter, conflict, now)?;
        if has_undecided_entries {
            let outcome = self.record_conflict(kind, conflict);
            self.persist()?;
            return Ok(outcome);
        }
        let resolved =
            adapter.sanitize_remote(&apply_conflict_resolution(&conflict, &resolution, now));

        if resolved.same_content(&conflict.remote) {
            self.check_generation(start_gen)?;
            self.state.manifest_etag = None;
            if let Some(later) = apply_keeping_later_edits(
                &*adapter,
                &conflict.local,
                &resolved,
                conflict.remote_etag.as_deref(),
                (self.clock)(),
            )? {
                let outcome = self.record_conflict(kind, later);
                self.persist()?;
                return Ok(outcome);
            }
            let entry = self.state.kinds.entry(kind).or_default();
            entry.etag = conflict.remote_etag;
            entry.base = resolved;
            entry.conflict = None;
            entry.applied_epoch = self.state.sync_epoch.clone();
            let version_id = entry.version_id.clone();
            self.state.last_synced_at = Some(now);
            self.persist()?;
            return Ok(KindSyncOutcome::Pulled { version_id });
        }

        let mut expected_etag = conflict.remote_etag;
        let mut candidate = resolved;
        let mut merge_base = conflict.remote;
        let on_disk = conflict.local;

        for attempt in 0..=MAX_RETRY_412 {
            self.check_generation(start_gen)?;
            let precondition = match expected_etag.as_deref() {
                Some(etag) => Precondition::IfMatch(etag),
                None => Precondition::IfNoneMatchAny,
            };
            match self.put_resource(kind, precondition, &candidate) {
                Ok(pushed) => {
                    self.check_generation(start_gen)?;
                    self.state.manifest_etag = None;
                    if let Some(later) = apply_keeping_later_edits(
                        &*adapter,
                        &on_disk,
                        &candidate,
                        pushed.etag.as_deref(),
                        (self.clock)(),
                    )? {
                        let outcome = self.record_conflict(kind, later);
                        self.persist()?;
                        return Ok(outcome);
                    }
                    let entry = self.state.kinds.entry(kind).or_default();
                    entry.etag = pushed.etag.clone();
                    entry.version_id = pushed.version_id.clone();
                    entry.updated_at = pushed.updated_at.or(Some(now));
                    entry.base = candidate;
                    entry.conflict = None;
                    entry.applied_epoch = self.state.sync_epoch.clone();
                    self.state.last_synced_at = Some(now);
                    self.persist()?;
                    return Ok(if attempt > 0 {
                        KindSyncOutcome::MergedAndPushed {
                            etag: pushed.etag,
                            version_id: pushed.version_id,
                        }
                    } else {
                        KindSyncOutcome::Pushed {
                            etag: pushed.etag,
                            version_id: pushed.version_id,
                        }
                    });
                }
                Err(AccountError::PreconditionFailed { .. }) if attempt < MAX_RETRY_412 => {
                    let (latest_etag, latest_version, latest_remote) =
                        match self.fetch_latest(kind)? {
                            Some(FetchedLatest {
                                etag,
                                version_id,
                                payload,
                            }) => (etag, version_id, adapter.sanitize_remote(&payload)),
                            None => (None, None, SyncPayload::default()),
                        };
                    self.check_generation(start_gen)?;
                    let outcome = merge_payloads(
                        &merge_base,
                        &candidate,
                        &latest_remote,
                        adapter.merge_policy(),
                    );
                    if !outcome.is_clean() {
                        let reopened = self.record_conflict(
                            kind,
                            SyncConflict {
                                kind,
                                remote_etag: latest_etag,
                                merged_clean: outcome.merged,
                                local: on_disk,
                                remote: latest_remote,
                                entries: outcome.conflicts,
                            },
                        );
                        self.state.manifest_etag = None;
                        self.persist()?;
                        return Ok(reopened);
                    }
                    let mut merged = outcome.merged;
                    merged.prune_tombstones(now);
                    if merged.same_content(&latest_remote) {
                        self.state.manifest_etag = None;
                        if let Some(later) = apply_keeping_later_edits(
                            &*adapter,
                            &on_disk,
                            &merged,
                            latest_etag.as_deref(),
                            (self.clock)(),
                        )? {
                            let outcome = self.record_conflict(kind, later);
                            self.persist()?;
                            return Ok(outcome);
                        }
                        let entry = self.state.kinds.entry(kind).or_default();
                        entry.etag = latest_etag;
                        entry.version_id = latest_version.clone();
                        entry.base = merged;
                        entry.conflict = None;
                        entry.applied_epoch = self.state.sync_epoch.clone();
                        self.state.last_synced_at = Some(now);
                        self.persist()?;
                        return Ok(KindSyncOutcome::Pulled {
                            version_id: latest_version,
                        });
                    }
                    candidate = merged;
                    merge_base = latest_remote;
                    expected_etag = latest_etag;
                }
                Err(AccountError::PreconditionFailed { .. }) => {
                    return Ok(KindSyncOutcome::Deferred412);
                }
                Err(err) => return Err(err),
            }
        }
        Ok(KindSyncOutcome::Deferred412)
    }

    /// Lists up to 20 server-side historical versions for `kind`.
    pub fn list_history(&self, kind: SyncKindId) -> Result<HistoryList, AccountError> {
        list_history(&self.client, kind)
    }

    /// Fetches one historical snapshot for preview or comparison.
    pub fn fetch_history_version(
        &self,
        kind: SyncKindId,
        version_id: &str,
    ) -> Result<HistorySnapshot, AccountError> {
        fetch_history_version(&self.client, kind, version_id)
    }

    /// Pushes a historical version as a new monotonic version with `If-Match`, then applies locally.
    pub fn restore_history_version(
        &mut self,
        kind: SyncKindId,
        version_id: &str,
    ) -> Result<KindSyncOutcome, AccountError> {
        let start_gen = self.current_generation();
        let adapter = self.kinds.get(&kind).cloned().ok_or_else(|| {
            AccountError::NotFound(format!("unregistered kind {}", kind.api_name()))
        })?;
        let snapshot = fetch_history_version(&self.client, kind, version_id)?;
        self.check_generation(start_gen)?;
        let now = (self.clock)();
        let mut restored = adapter.sanitize_remote(&snapshot.payload);
        for entry in restored.entries.values_mut() {
            entry.updated_at = now;
        }
        let on_disk = read_local_payload(&*adapter, &SyncPayload::default(), now)?;

        let mut expected_etag = self
            .state
            .kinds
            .get(&kind)
            .and_then(|k| k.etag.clone())
            .or_else(|| {
                self.fetch_latest(kind)
                    .ok()
                    .flatten()
                    .and_then(|latest| latest.etag)
            });

        for attempt in 0..=MAX_RETRY_412 {
            self.check_generation(start_gen)?;
            let precondition = match expected_etag.as_deref() {
                Some(etag) => Precondition::IfMatch(etag),
                None => Precondition::IfNoneMatchAny,
            };
            match self.put_resource(kind, precondition, &restored) {
                Ok(pushed) => {
                    self.check_generation(start_gen)?;
                    self.state.manifest_etag = None;
                    if let Some(later) = apply_keeping_later_edits(
                        &*adapter,
                        &on_disk,
                        &restored,
                        pushed.etag.as_deref(),
                        (self.clock)(),
                    )? {
                        let outcome = self.record_conflict(kind, later);
                        self.persist()?;
                        return Ok(outcome);
                    }
                    let entry = self.state.kinds.entry(kind).or_default();
                    entry.etag = pushed.etag.clone();
                    entry.version_id = pushed.version_id.clone();
                    entry.updated_at = pushed.updated_at.or(Some(now));
                    entry.base = restored;
                    entry.conflict = None;
                    entry.applied_epoch = self.state.sync_epoch.clone();
                    self.state.last_synced_at = Some(now);
                    self.persist()?;
                    return Ok(KindSyncOutcome::Pushed {
                        etag: pushed.etag,
                        version_id: pushed.version_id,
                    });
                }
                Err(AccountError::PreconditionFailed { current_etag, .. })
                    if attempt < MAX_RETRY_412 =>
                {
                    expected_etag = current_etag.or_else(|| {
                        self.fetch_latest(kind)
                            .ok()
                            .flatten()
                            .and_then(|latest| latest.etag)
                    });
                }
                Err(AccountError::PreconditionFailed { .. }) => {
                    return Ok(KindSyncOutcome::Deferred412);
                }
                Err(err) => return Err(err),
            }
        }
        Ok(KindSyncOutcome::Deferred412)
    }

    /// Runs Reset sync (`POST /v1/sync/reset`), clears stored kind state, and uploads this machine's local state.
    pub fn reset_sync(
        &mut self,
        kinds: Option<&[SyncKindId]>,
    ) -> Result<ResetSyncResponse, AccountError> {
        let start_gen = self.current_generation();
        let resp = reset_sync(&self.client, kinds)?;
        self.check_generation(start_gen)?;
        self.state.sync_epoch = Some(resp.sync_epoch.clone());
        self.state.manifest_etag = None;

        match kinds {
            Some(list) if !list.is_empty() => {
                for kind_id in list {
                    self.state.kinds.remove(kind_id);
                    if let Some(adapter) = self.kinds.get(kind_id) {
                        adapter.on_clear_sync_state();
                    }
                }
            }
            _ => {
                self.state.kinds.clear();
                for adapter in self.kinds.values() {
                    adapter.on_clear_sync_state();
                }
            }
        }
        self.persist()?;

        let target_kinds: Vec<SyncKindId> = match kinds {
            Some(list) if !list.is_empty() => list.to_vec(),
            _ => self
                .kinds
                .keys()
                .copied()
                .filter(|k| self.state.preferences.enabled_kinds.contains(k))
                .collect(),
        };

        let now = (self.clock)();
        for kind_id in target_kinds {
            self.check_generation(start_gen)?;
            let Some(adapter) = self.kinds.get(&kind_id).cloned() else {
                continue;
            };
            let current = adapter.read_local()?;
            let empty_base = SyncPayload::default();
            let baseline = build_local_payload_with(&empty_base, &current, now, |key| {
                adapter.preserves_unknown_base_key(key)
            });
            let pushed = self.put_resource(kind_id, Precondition::IfNoneMatchAny, &baseline)?;
            self.check_generation(start_gen)?;
            let entry = self.state.kinds.entry(kind_id).or_default();
            entry.etag = pushed.etag;
            entry.version_id = pushed.version_id;
            entry.updated_at = pushed.updated_at.or(Some(now));
            entry.applied_epoch = Some(resp.sync_epoch.clone());
            entry.base = baseline;
            entry.conflict = None;
            self.persist()?;
        }
        self.check_generation(start_gen)?;
        self.state.last_synced_at = Some(now);
        self.persist()?;
        Ok(resp)
    }

    /// Removes cached sync state on sign-out without modifying any user config files.
    pub fn clear_on_sign_out(&mut self) {
        self.state = SyncState::default();
        let _ = fs::remove_file(&self.state_path);
        for adapter in self.kinds.values() {
            adapter.on_clear_sync_state();
        }
    }

    fn sync_kind(
        &mut self,
        kind: SyncKindId,
        adapter: &Arc<dyn SyncKind>,
        remote_meta: Option<&ManifestResource>,
        reset_detected: bool,
        target_epoch: Option<&str>,
        start_gen: u64,
    ) -> Result<KindSyncOutcome, AccountError> {
        let now = (self.clock)();
        let mut existing_state = self.state.kinds.get(&kind).cloned().unwrap_or_default();

        if existing_state.conflict.is_some() && !reset_detected {
            let count = existing_state
                .conflict
                .as_ref()
                .map_or(0, |c| c.entries.len());
            return Ok(KindSyncOutcome::Conflict { count });
        }

        let current_local = adapter.read_local()?;
        let mut base = existing_state.base.clone();
        let local_vs_old_base = build_local_payload_with(&base, &current_local, now, |key| {
            adapter.preserves_unknown_base_key(key)
        });
        let local_dirty = !local_vs_old_base.same_content(&base);

        if reset_detected {
            base = SyncPayload::default();
            existing_state.base = SyncPayload::default();
            existing_state.etag = None;
            existing_state.version_id = None;
            existing_state.conflict = None;
            if let Some(FetchedLatest {
                etag: remote_etag,
                version_id: remote_ver,
                payload: remote_payload,
            }) = self.fetch_latest(kind)?
            {
                self.check_generation(start_gen)?;
                let remote_sanitized = adapter.sanitize_remote(&remote_payload);
                if local_dirty {
                    let local_fresh = build_local_payload_with(
                        &SyncPayload::default(),
                        &current_local,
                        now,
                        |k| adapter.preserves_unknown_base_key(k),
                    );
                    let outcome = merge_payloads(
                        &SyncPayload::default(),
                        &local_fresh,
                        &remote_sanitized,
                        MergePolicy::Composite,
                    );
                    if !outcome.is_clean() {
                        let count = outcome.conflicts.len();
                        let entry = self.state.kinds.entry(kind).or_default();
                        entry.base = SyncPayload::default();
                        entry.etag = None;
                        entry.version_id = None;
                        entry.applied_epoch = target_epoch.map(str::to_owned);
                        entry.conflict = Some(SyncConflict {
                            kind,
                            remote_etag,
                            merged_clean: outcome.merged,
                            local: local_fresh,
                            remote: remote_sanitized,
                            entries: outcome.conflicts,
                        });
                        return Ok(KindSyncOutcome::Conflict { count });
                    }
                } else {
                    let conflict = apply_keeping_later_edits(
                        &**adapter,
                        &local_vs_old_base,
                        &remote_sanitized,
                        remote_etag.as_deref(),
                        (self.clock)(),
                    )?;
                    let entry = self.state.kinds.entry(kind).or_default();
                    if let Some(conflict) = conflict {
                        entry.base = SyncPayload::default();
                        entry.etag = None;
                        entry.version_id = None;
                        entry.applied_epoch = target_epoch.map(str::to_owned);
                        return Ok(self.record_conflict(kind, conflict));
                    }
                    entry.etag = remote_etag;
                    entry.version_id = remote_ver.clone();
                    entry.updated_at = remote_meta.map(|m| m.updated_at).or(Some(now));
                    entry.applied_epoch = target_epoch.map(str::to_owned);
                    entry.base = remote_sanitized;
                    entry.conflict = None;
                    return Ok(KindSyncOutcome::Pulled {
                        version_id: remote_ver,
                    });
                }
            }
        }

        let local_payload = build_local_payload_with(&base, &current_local, now, |key| {
            adapter.preserves_unknown_base_key(key)
        });
        let local_changed = !local_payload.same_content(&base);
        let remote_etag_known = remote_meta.map(|m| m.etag.as_str());
        let remote_changed = match (remote_etag_known, existing_state.etag.as_deref()) {
            (Some(rem), Some(loc)) => rem != loc || reset_detected,
            (Some(_), None) => true,
            (None, _) => false,
        };

        if !local_changed && !remote_changed {
            if reset_detected {
                let entry = self.state.kinds.entry(kind).or_default();
                entry.base = SyncPayload::default();
                entry.etag = None;
                entry.version_id = None;
                entry.conflict = None;
                entry.applied_epoch = target_epoch.map(str::to_owned);
            } else if let Some(epoch) = target_epoch {
                self.state.kinds.entry(kind).or_default().applied_epoch = Some(epoch.to_owned());
            }
            return Ok(KindSyncOutcome::UpToDate);
        }

        let mut must_fetch_remote = remote_changed || (reset_detected && local_dirty);
        let mut current_remote_etag = existing_state.etag.clone();
        let mut current_remote_version = existing_state.version_id.clone();

        for attempt in 0..=MAX_RETRY_412 {
            self.check_generation(start_gen)?;
            let remote_payload = if must_fetch_remote {
                match self.fetch_latest(kind)? {
                    Some(FetchedLatest {
                        etag,
                        version_id,
                        payload,
                    }) => {
                        current_remote_etag = etag;
                        current_remote_version = version_id;
                        adapter.sanitize_remote(&payload)
                    }
                    None => {
                        current_remote_etag = None;
                        current_remote_version = None;
                        SyncPayload::default()
                    }
                }
            } else {
                base.clone()
            };

            let outcome = merge_payloads(
                &base,
                &local_payload,
                &remote_payload,
                adapter.merge_policy(),
            );
            if !outcome.is_clean() {
                let count = outcome.conflicts.len();
                let entry = self.state.kinds.entry(kind).or_default();
                entry.applied_epoch = target_epoch.map(str::to_owned);
                entry.conflict = Some(SyncConflict {
                    kind,
                    remote_etag: current_remote_etag,
                    merged_clean: outcome.merged,
                    local: local_payload,
                    remote: remote_payload,
                    entries: outcome.conflicts,
                });
                return Ok(KindSyncOutcome::Conflict { count });
            }

            let mut merged = outcome.merged;
            merged.prune_tombstones(now);

            let local_needs_apply = !merged.same_content(&local_payload);
            let remote_needs_push = !merged.same_content(&remote_payload)
                || (current_remote_etag.is_none() && !merged.entries.is_empty());

            if !remote_needs_push {
                self.check_generation(start_gen)?;
                let conflict = if local_needs_apply {
                    apply_keeping_later_edits(
                        &**adapter,
                        &local_payload,
                        &merged,
                        current_remote_etag.as_deref(),
                        (self.clock)(),
                    )?
                } else {
                    None
                };
                let entry = self.state.kinds.entry(kind).or_default();
                if let Some(conflict) = conflict {
                    entry.applied_epoch = target_epoch.map(str::to_owned);
                    return Ok(self.record_conflict(kind, conflict));
                }
                entry.etag = current_remote_etag;
                entry.version_id = current_remote_version.clone();
                entry.updated_at = remote_meta.map(|m| m.updated_at).or(Some(now));
                entry.applied_epoch = target_epoch.map(str::to_owned);
                entry.base = merged;
                entry.conflict = None;
                return Ok(KindSyncOutcome::Pulled {
                    version_id: current_remote_version,
                });
            }

            let precondition = match current_remote_etag.as_deref() {
                Some(etag) => Precondition::IfMatch(etag),
                None => Precondition::IfNoneMatchAny,
            };

            match self.put_resource(kind, precondition, &merged) {
                Ok(pushed) => {
                    self.check_generation(start_gen)?;
                    let conflict = if local_needs_apply {
                        apply_keeping_later_edits(
                            &**adapter,
                            &local_payload,
                            &merged,
                            pushed.etag.as_deref(),
                            (self.clock)(),
                        )?
                    } else {
                        None
                    };
                    let entry = self.state.kinds.entry(kind).or_default();
                    if let Some(conflict) = conflict {
                        entry.applied_epoch = target_epoch.map(str::to_owned);
                        return Ok(self.record_conflict(kind, conflict));
                    }
                    entry.etag = pushed.etag.clone();
                    entry.version_id = pushed.version_id.clone();
                    entry.updated_at = pushed.updated_at.or(Some(now));
                    entry.applied_epoch = target_epoch.map(str::to_owned);
                    entry.base = merged;
                    entry.conflict = None;
                    return Ok(if local_needs_apply || must_fetch_remote {
                        KindSyncOutcome::MergedAndPushed {
                            etag: pushed.etag,
                            version_id: pushed.version_id,
                        }
                    } else {
                        KindSyncOutcome::Pushed {
                            etag: pushed.etag,
                            version_id: pushed.version_id,
                        }
                    });
                }
                Err(AccountError::PreconditionFailed { .. }) if attempt < MAX_RETRY_412 => {
                    must_fetch_remote = true;
                }
                Err(AccountError::PreconditionFailed { .. }) => {
                    return Ok(KindSyncOutcome::Deferred412);
                }
                Err(err) => return Err(err),
            }
        }

        Ok(KindSyncOutcome::Deferred412)
    }

    fn fetch_latest(&self, kind: SyncKindId) -> Result<Option<FetchedLatest>, AccountError> {
        let path = format!("/v1/sync/resources/{}/latest", kind.api_name());
        match self.client.get_with_etag(&path, None) {
            Ok(ConditionalGet::Ok(res)) => {
                let payload: SyncPayload = serde_json::from_slice(&res.body).map_err(|e| {
                    AccountError::InvalidResponse(format!("invalid sync payload JSON: {e}"))
                })?;
                Ok(Some(FetchedLatest {
                    etag: res.etag,
                    version_id: res.version_id,
                    payload,
                }))
            }
            Ok(ConditionalGet::NotModified) => Ok(None),
            Err(AccountError::NotFound(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }

    fn put_resource(
        &self,
        kind: SyncKindId,
        precondition: Precondition<'_>,
        payload: &SyncPayload,
    ) -> Result<PutSyncResponse, AccountError> {
        let path = format!("/v1/sync/resources/{}", kind.api_name());
        let body = serde_json::to_vec(payload)
            .map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
        let res = self.client.put_with_if_match(&path, precondition, &body)?;
        let mut parsed =
            serde_json::from_slice::<PutSyncResponse>(&res.body).unwrap_or(PutSyncResponse {
                etag: None,
                version_id: None,
                updated_at: None,
            });
        if parsed.etag.is_none() {
            parsed.etag = res.etag;
        }
        if parsed.version_id.is_none() {
            parsed.version_id = res.version_id;
        }
        Ok(parsed)
    }

    fn persist(&self) -> Result<(), AccountError> {
        self.state.save(&self.state_path)
    }
}
