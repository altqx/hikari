use hikari_document::atomic_write;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::ThreadIndexRow;

pub const GROUPS_FILE: &str = "groups.json";
const GROUPS_VERSION: u32 = 1;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub project_root: String,
    #[serde(default)]
    pub linked_episode: Option<String>,
    #[serde(default = "default_true")]
    pub auto_tuck: bool,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub sort_order: i32,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupsFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    groups: Vec<ThreadGroup>,
}

/// Planned new groups and `(thread_id, group_id)` assignments produced by episode auto-grouping.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EpisodeGroupingPlan {
    pub created_groups: Vec<ThreadGroup>,
    pub assignments: Vec<(String, String)>,
}

pub fn is_valid_group_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
}

pub fn normalize_episode_key(file: &str) -> Option<String> {
    let trimmed = file.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed).trim();
    if base.is_empty() {
        return None;
    }
    Some(base.to_lowercase())
}

fn display_episode_name(file: &str) -> String {
    let trimmed = file.trim();
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_owned()
}

fn slug_for_group(project: &str, episode_key: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in project
        .as_bytes()
        .iter()
        .chain(b"\0")
        .chain(episode_key.as_bytes())
    {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let prefix: String = episode_key
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(24)
        .collect();
    if prefix.is_empty() {
        format!("ep:{hash:016x}")
    } else {
        format!("ep:{prefix}-{hash:08x}")
    }
}

/// Returns true when an auto-tuck group has at least one member and all members are archived.
pub fn is_group_tucked(group: &ThreadGroup, members: &[&ThreadIndexRow]) -> bool {
    group.auto_tuck && !members.is_empty() && members.iter().all(|row| row.archived)
}

/// Computes episode group creations and assignments for ungrouped threads sharing an episode file.
pub fn plan_episode_auto_grouping(
    rows: &[ThreadIndexRow],
    existing_groups: &[ThreadGroup],
    now_ms: i64,
) -> EpisodeGroupingPlan {
    let mut plan = EpisodeGroupingPlan::default();

    let mut existing_by_key: HashMap<(String, String), String> = HashMap::new();
    let mut existing_ids: HashSet<String> = HashSet::new();
    let mut next_order = 0i32;
    for group in existing_groups {
        existing_ids.insert(group.id.clone());
        next_order = next_order.max(group.sort_order.saturating_add(1));
        if let Some(ep) = group
            .linked_episode
            .as_deref()
            .and_then(normalize_episode_key)
        {
            existing_by_key.insert((group.project_root.clone(), ep), group.id.clone());
        }
    }

    let mut buckets: BTreeMap<(String, String), Vec<(String, String)>> = BTreeMap::new();
    for row in rows {
        if row.group_id.is_some() || !row.task_json.is_empty() {
            continue;
        }
        let Some(first_file) = row.files.first() else {
            continue;
        };
        let Some(ep_key) = normalize_episode_key(first_file) else {
            continue;
        };
        let key = (row.project.clone(), ep_key);
        if let Some(group_id) = existing_by_key.get(&key) {
            plan.assignments.push((row.id.clone(), group_id.clone()));
        } else {
            buckets
                .entry(key)
                .or_default()
                .push((row.id.clone(), display_episode_name(first_file)));
        }
    }

    for ((project, ep_key), members) in buckets {
        if members.len() < 2 {
            continue;
        }
        let mut group_id = slug_for_group(&project, &ep_key);
        let mut suffix = 1u32;
        while existing_ids.contains(&group_id) {
            group_id = format!("{}-{suffix}", slug_for_group(&project, &ep_key));
            suffix += 1;
        }
        existing_ids.insert(group_id.clone());
        let display_name = members
            .first()
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| ep_key.clone());
        plan.created_groups.push(ThreadGroup {
            id: group_id.clone(),
            name: display_name,
            project_root: project,
            linked_episode: Some(ep_key),
            auto_tuck: true,
            collapsed: false,
            sort_order: next_order,
            created_at: now_ms,
            updated_at: now_ms,
        });
        next_order = next_order.saturating_add(1);
        for (thread_id, _) in members {
            plan.assignments.push((thread_id, group_id.clone()));
        }
    }

    plan.assignments.sort();
    plan
}

pub(crate) fn read_groups_file(folder: &Path) -> Vec<ThreadGroup> {
    let Ok(bytes) = std::fs::read(folder.join(GROUPS_FILE)) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_slice::<GroupsFile>(&bytes) else {
        return Vec::new();
    };
    if parsed.version != 0 && parsed.version != GROUPS_VERSION {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(parsed.groups.len());
    for mut group in parsed.groups {
        group.name = group.name.trim().to_owned();
        if is_valid_group_id(&group.id) && !group.name.is_empty() && seen.insert(group.id.clone()) {
            out.push(group);
        }
    }
    sort_groups(&mut out);
    out
}

pub(crate) fn persist_groups(folder: &Path, groups: &[ThreadGroup]) -> bool {
    let mut sorted = groups.to_vec();
    sort_groups(&mut sorted);
    let file = GroupsFile {
        version: GROUPS_VERSION,
        groups: sorted,
    };
    match serde_json::to_vec(&file) {
        Ok(bytes) => atomic_write(&folder.join(GROUPS_FILE), &bytes, None).is_ok(),
        Err(_) => false,
    }
}

pub(crate) fn sort_groups(groups: &mut [ThreadGroup]) {
    groups.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, file: &str, project: &str) -> ThreadIndexRow {
        crate::extract_index_row(&serde_json::json!({
            "id": id, "files": [file], "project": project
        }))
        .expect("row")
    }

    #[test]
    fn episode_plan_folds_case_and_paths_per_project_and_joins_existing_groups() {
        let rows = [
            row("t1", "/shows/frieren/Ep04.ass", "/shows/frieren"),
            row("t2", "ep04.ass", "/shows/frieren"),
            row("t3", "ep05.ass", "/shows/frieren"),
            row("t4", "ep04.ass", "/shows/other"),
        ];
        let plan = plan_episode_auto_grouping(&rows, &[], 3000);
        assert_eq!(plan.created_groups.len(), 1);
        let group = &plan.created_groups[0];
        assert_eq!(group.linked_episode.as_deref(), Some("ep04.ass"));
        assert!(group.auto_tuck);
        let assigned = |id: &str| (id.to_owned(), group.id.clone());
        assert_eq!(plan.assignments, [assigned("t1"), assigned("t2")]);

        let late = [row("t5", "EP04.ASS", "/shows/frieren")];
        let joined = plan_episode_auto_grouping(&late, &plan.created_groups, 3200);
        assert!(joined.created_groups.is_empty());
        assert_eq!(joined.assignments, [assigned("t5")]);
    }
}
