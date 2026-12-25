use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::sync::{
    SCALAR_CONFLICT_WINDOW_SECS, SyncEntry, SyncKindId, SyncPayload, entry_content_eq,
};

/// Conflict detection rule for two-sided divergent edits (`docs/accounts.md` §5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergePolicy {
    /// Newest timestamp wins automatically when edits are more than 60 seconds apart.
    Scalar,
    /// Divergent edits on composite documents always produce a visible conflict entry.
    Composite,
}

/// One conflicting key recorded during 3-way merge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncConflictEntry {
    pub key: String,
    #[serde(default)]
    pub base: Option<SyncEntry>,
    #[serde(default)]
    pub local: Option<SyncEntry>,
    #[serde(default)]
    pub remote: Option<SyncEntry>,
}

/// Pending conflict state for one synced kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncConflict {
    pub kind: SyncKindId,
    #[serde(default)]
    pub remote_etag: Option<String>,
    pub merged_clean: SyncPayload,
    pub local: SyncPayload,
    pub remote: SyncPayload,
    pub entries: Vec<SyncConflictEntry>,
}

/// Per-entry user decision in the Compare dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictChoice {
    Local,
    Remote,
}

/// User resolution action for a [`SyncConflict`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictResolution {
    KeepLocal,
    KeepRemote,
    PerEntry(BTreeMap<String, ConflictChoice>),
}

/// Output of [`merge_payloads`].
#[derive(Debug, Clone, PartialEq)]
pub struct MergeOutcome {
    pub merged: SyncPayload,
    pub conflicts: Vec<SyncConflictEntry>,
}

impl MergeOutcome {
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty()
    }
}

/// Builds a timestamped local [`SyncPayload`] by diffing `current` against the last-sync `base`.
pub fn build_local_payload(
    base: &SyncPayload,
    current: &BTreeMap<String, Value>,
    now: u64,
) -> SyncPayload {
    build_local_payload_with(base, current, now, |_| false)
}

/// Builds a timestamped local [`SyncPayload`], carrying forward unknown base entries for which `preserve_unknown` returns `true`.
pub fn build_local_payload_with(
    base: &SyncPayload,
    current: &BTreeMap<String, Value>,
    now: u64,
    preserve_unknown: impl Fn(&str) -> bool,
) -> SyncPayload {
    let mut entries = BTreeMap::new();
    for (key, value) in current {
        let entry = match base.entries.get(key) {
            Some(prev) if !prev.deleted && prev.value == *value => prev.clone(),
            _ => SyncEntry::active(value.clone(), now),
        };
        entries.insert(key.clone(), entry);
    }
    for (key, prev) in &base.entries {
        if current.contains_key(key) {
            continue;
        }
        if prev.deleted || preserve_unknown(key) {
            entries.insert(key.clone(), prev.clone());
        } else {
            entries.insert(key.clone(), SyncEntry::tombstone(now));
        }
    }
    SyncPayload::new(entries)
}

/// Runs a per-entry 3-way merge of `(base, local, remote)` according to `policy`.
pub fn merge_payloads(
    base: &SyncPayload,
    local: &SyncPayload,
    remote: &SyncPayload,
    policy: MergePolicy,
) -> MergeOutcome {
    let mut all_keys = BTreeSet::new();
    all_keys.extend(base.entries.keys().cloned());
    all_keys.extend(local.entries.keys().cloned());
    all_keys.extend(remote.entries.keys().cloned());

    let mut merged = BTreeMap::new();
    let mut conflicts = Vec::new();

    for key in all_keys {
        let b = base.entries.get(&key);
        let l = local.entries.get(&key);
        let r = remote.entries.get(&key);

        if entry_content_eq(l, r) {
            if let Some(winner) = pick_newer_entry(l, r) {
                merged.insert(key, winner);
            }
            continue;
        }
        if entry_content_eq(r, b) {
            if let Some(local_entry) = l {
                merged.insert(key, local_entry.clone());
            }
            continue;
        }
        if entry_content_eq(l, b) {
            if let Some(remote_entry) = r {
                merged.insert(key, remote_entry.clone());
            }
            continue;
        }

        if policy == MergePolicy::Scalar
            && let (Some(le), Some(re)) = (l, r)
            && le.updated_at.abs_diff(re.updated_at) > SCALAR_CONFLICT_WINDOW_SECS
        {
            let winner = if le.updated_at >= re.updated_at {
                le.clone()
            } else {
                re.clone()
            };
            merged.insert(key, winner);
            continue;
        }

        conflicts.push(SyncConflictEntry {
            key,
            base: b.cloned(),
            local: l.cloned(),
            remote: r.cloned(),
        });
    }

    MergeOutcome {
        merged: SyncPayload::new(merged),
        conflicts,
    }
}

/// Produces the final [`SyncPayload`] after applying the user's [`ConflictResolution`].
pub fn apply_conflict_resolution(
    conflict: &SyncConflict,
    resolution: &ConflictResolution,
    now: u64,
) -> SyncPayload {
    let mut resolved = conflict.merged_clean.clone();
    for entry in &conflict.entries {
        let choice = match resolution {
            ConflictResolution::KeepLocal => ConflictChoice::Local,
            ConflictResolution::KeepRemote => ConflictChoice::Remote,
            ConflictResolution::PerEntry(map) => map
                .get(&entry.key)
                .copied()
                .unwrap_or(ConflictChoice::Local),
        };
        let picked = match choice {
            ConflictChoice::Local => entry.local.clone(),
            ConflictChoice::Remote => entry.remote.clone(),
        };
        match picked {
            Some(mut item) => {
                item.updated_at = item.updated_at.max(now);
                resolved.entries.insert(entry.key.clone(), item);
            }
            None => {
                resolved
                    .entries
                    .insert(entry.key.clone(), SyncEntry::tombstone(now));
            }
        }
    }
    resolved.prune_tombstones(now);
    resolved
}

fn pick_newer_entry(l: Option<&SyncEntry>, r: Option<&SyncEntry>) -> Option<SyncEntry> {
    match (l, r) {
        (Some(le), Some(re)) => Some(if le.updated_at >= re.updated_at {
            le.clone()
        } else {
            re.clone()
        }),
        (Some(le), None) => Some(le.clone()),
        (None, Some(re)) => Some(re.clone()),
        (None, None) => None,
    }
}
