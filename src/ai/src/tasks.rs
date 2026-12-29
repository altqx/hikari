use crate::policy::{AgentMode, agent_mode_rank, asks_permission, string_at};
use crate::swarm::SwarmScope;
use hikari_document::{DocumentId, LineId};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt::Write as _;

pub const MAX_RUNNING_CHILDREN: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmLease {
    pub swarm_id: String,
    pub worker: String,
    pub scope: SwarmScope,
    pub owned: BTreeSet<(DocumentId, LineId)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskScope {
    pub document: DocumentId,
    pub lines: Vec<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskStatus {
    Running,
    Done,
    Failed,
    Stopped,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskRefusal {
    Depth,
    TooManyChildren,
    ModeEscalation,
    CostCap,
    DailyCap,
    ScopeOverlap,
    InvalidScope,
    NoTarget,
    Declined,
    NotFound,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTask {
    pub parent: String,
    pub id: String,
    pub brief: String,
    pub role: String,
    pub client_request_id: String,
    pub parent_turn: u64,
    pub document_title: String,
    pub lines: Vec<i64>,
    pub status: TaskStatus,
    pub stopped_for: String,
    pub summary: String,
    pub target: String,
    pub scope: Option<TaskScope>,
    pub swarm: Option<SwarmLease>,
}

impl Default for AgentTask {
    fn default() -> Self {
        Self {
            parent: String::new(),
            id: String::new(),
            brief: String::new(),
            role: String::new(),
            client_request_id: String::new(),
            parent_turn: 0,
            document_title: String::new(),
            lines: Vec::new(),
            status: TaskStatus::Running,
            stopped_for: String::new(),
            summary: String::new(),
            target: String::new(),
            scope: None,
            swarm: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TaskAsk {
    pub from_child: bool,
    pub running: usize,
    pub parent_mode: AgentMode,
    pub mode: Option<AgentMode>,
    pub over_cap: bool,
    pub over_daily_cap: bool,
    pub scope: TaskScope,
    pub running_scopes: Vec<TaskScope>,
}

pub fn task_status_id(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Running => "running",
        TaskStatus::Done => "done",
        TaskStatus::Failed => "failed",
        TaskStatus::Stopped => "stopped",
        TaskStatus::Interrupted => "interrupted",
    }
}

pub fn task_status_from_id(id: &str) -> Option<TaskStatus> {
    match id {
        "running" => Some(TaskStatus::Running),
        "done" => Some(TaskStatus::Done),
        "failed" => Some(TaskStatus::Failed),
        "stopped" => Some(TaskStatus::Stopped),
        "interrupted" => Some(TaskStatus::Interrupted),
        _ => None,
    }
}

pub fn task_refusal_id(refusal: TaskRefusal) -> &'static str {
    match refusal {
        TaskRefusal::Depth => "depth",
        TaskRefusal::TooManyChildren => "too_many_children",
        TaskRefusal::ModeEscalation => "mode_escalation_denied",
        TaskRefusal::CostCap => "cost_cap",
        TaskRefusal::DailyCap => "daily_cap",
        TaskRefusal::ScopeOverlap => "scope_overlap",
        TaskRefusal::InvalidScope => "invalid_scope",
        TaskRefusal::NoTarget => "no_target",
        TaskRefusal::Declined => "declined",
        TaskRefusal::NotFound => "not_found",
        TaskRefusal::Stopped => "stopped",
    }
}

pub fn scopes_overlap(a: &TaskScope, b: &TaskScope) -> bool {
    if a.document != b.document {
        return false;
    }
    if a.lines.is_empty() || b.lines.is_empty() {
        return true;
    }
    a.lines.iter().any(|id| b.lines.contains(id))
}

fn contains_line(lines: &[i64], value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_i64)
        .is_some_and(|id| lines.contains(&id))
}

fn lines_text(lines: &[i64]) -> String {
    let mut out = String::new();
    for (i, id) in lines.iter().take(50).enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "{id}");
    }
    if lines.len() > 50 {
        let _ = write!(out, ", and {} more", lines.len() - 50);
    }
    out
}

pub fn outside_scope(
    scope: &TaskScope,
    operation: &str,
    params: &Value,
    editing_target: Option<DocumentId>,
) -> Option<String> {
    if !asks_permission(operation) {
        return None;
    }
    if operation != "document.apply" {
        return Some(
            "A sub-agent changes subtitles only with document_apply, inside its scope.".to_owned(),
        );
    }
    let document = params
        .get("document")
        .and_then(Value::as_i64)
        .filter(|&d| d >= 0)
        .map(|d| DocumentId(d as u64))
        .or(editing_target);
    if document != Some(scope.document) {
        return Some("A sub-agent may change only the Document its task names.".to_owned());
    }
    if scope.lines.is_empty() {
        return None;
    }
    let outside = format!(
        "That edit is outside this sub-agent's Lines ({}).",
        lines_text(&scope.lines)
    );
    let edits = params.get("edits").and_then(Value::as_array)?;
    for edit in edits {
        let op = string_at(edit, "op");
        if op == "set_line" || op == "delete_line" {
            if !contains_line(&scope.lines, edit.get("line")) {
                return Some(outside);
            }
        } else if op == "move_line" {
            if !contains_line(&scope.lines, edit.get("line"))
                || !contains_line(&scope.lines, edit.get("before"))
            {
                return Some(outside);
            }
        } else if op == "insert_line" {
            if !contains_line(&scope.lines, edit.get("after"))
                && !contains_line(&scope.lines, edit.get("before"))
            {
                return Some(outside);
            }
        } else {
            return Some(
                "A sub-agent with a set of Lines can't change Styles or Script Info.".to_owned(),
            );
        }
    }
    None
}

pub fn check_task(ask: &TaskAsk) -> Result<AgentMode, TaskRefusal> {
    if ask.from_child {
        return Err(TaskRefusal::Depth);
    }
    if ask.running >= MAX_RUNNING_CHILDREN {
        return Err(TaskRefusal::TooManyChildren);
    }
    let mode = ask.mode.unwrap_or(ask.parent_mode);
    if agent_mode_rank(mode) > agent_mode_rank(ask.parent_mode) {
        return Err(TaskRefusal::ModeEscalation);
    }
    if ask.over_cap {
        return Err(TaskRefusal::CostCap);
    }
    if ask.over_daily_cap {
        return Err(TaskRefusal::DailyCap);
    }
    for running in &ask.running_scopes {
        if scopes_overlap(running, &ask.scope) {
            return Err(TaskRefusal::ScopeOverlap);
        }
    }
    Ok(mode)
}

pub fn task_to_json(task: &AgentTask) -> Value {
    json!({
        "parent": task.parent,
        "id": task.id,
        "brief": task.brief,
        "role": task.role,
        "clientRequestId": task.client_request_id,
        "parentTurn": task.parent_turn as i64,
        "documentTitle": task.document_title,
        "lines": task.lines,
        "status": task_status_id(task.status),
        "stoppedFor": task.stopped_for,
        "summary": task.summary,
        "target": task.target,
    })
}

pub fn task_from_json(json: &Value) -> Option<AgentTask> {
    if !json.is_object() {
        return None;
    }
    let parent = string_at(json, "parent");
    let id = string_at(json, "id");
    if parent.is_empty() || id.is_empty() {
        return None;
    }
    let lines = json
        .get("lines")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let mut status =
        task_status_from_id(string_at(json, "status")).unwrap_or(TaskStatus::Interrupted);
    if status == TaskStatus::Running {
        status = TaskStatus::Interrupted;
    }
    let parent_turn = json
        .get("parentTurn")
        .and_then(Value::as_i64)
        .filter(|&v| v >= 0)
        .unwrap_or(0) as u64;
    Some(AgentTask {
        parent: parent.to_owned(),
        id: id.to_owned(),
        brief: string_at(json, "brief").to_owned(),
        role: string_at(json, "role").to_owned(),
        client_request_id: string_at(json, "clientRequestId").to_owned(),
        parent_turn,
        document_title: string_at(json, "documentTitle").to_owned(),
        lines,
        status,
        stopped_for: string_at(json, "stoppedFor").to_owned(),
        summary: string_at(json, "summary").to_owned(),
        target: string_at(json, "target").to_owned(),
        scope: None,
        swarm: None,
    })
}

pub fn worker_system(task: &AgentTask, lease: &SwarmLease) -> String {
    let mut text = format!(
        "You are the worker \"{}\" in a swarm that another agent coordinates; the user didn't write the messages you get.",
        lease.worker
    );
    if !task.role.is_empty() {
        let _ = write!(text, " Act as its {}.", task.role);
    }
    match lease.scope {
        SwarmScope::ReadOnly => text.push_str(" You only read: HikariSub refuses every write."),
        _ => {
            let _ = write!(
                text,
                " Change only {}: HikariSub refuses any other write.",
                lease.scope.label()
            );
        }
    }
    text.push_str(
        " Each message holds the new posts on the swarm's board. Do your part, then end your turn with a short report of what you changed and what is still open; it is posted to the board for you. A post that mentions a member, such as @coordinator, wakes them, so mention someone only when you need them. You sleep until someone mentions you: don't wait or poll.",
    );
    text
}

pub fn child_system(task: &AgentTask, document_title: &str) -> String {
    let mut text = String::from(
        "You are a sub-agent. Another agent gave you the task in the next message; the user didn't write it.",
    );
    if !task.role.is_empty() {
        let _ = write!(text, " Act as the {} sub-agent for this task.", task.role);
    }
    let title = if document_title.is_empty() {
        "the Document the task names"
    } else {
        document_title
    };
    let _ = write!(text, " Change only {title}");
    if let Some(scope) = &task.scope {
        let _ = write!(text, " (Document {})", scope.document.0);
    }
    if !task.lines.is_empty() {
        let _ = write!(text, ", Lines {}", lines_text(&task.lines));
    }
    text.push_str(
        ": HikariSub refuses any other write. Do the work yourself; you can't hand it to another agent. End with a short report for that agent: what you changed, and anything left open.",
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::judge_request;
    use crate::thread::AgentThread;

    const DOC: DocumentId = DocumentId(1);

    fn task_ask() -> TaskAsk {
        TaskAsk {
            from_child: false,
            running: 0,
            parent_mode: AgentMode::Auto,
            mode: None,
            over_cap: false,
            over_daily_cap: false,
            scope: TaskScope {
                document: DOC,
                lines: vec![1],
            },
            running_scopes: Vec::new(),
        }
    }

    fn line_edit(op: &str, line: i64) -> Value {
        json!({"op": op, "line": line, "fields": {"text": "x"}})
    }

    fn apply_to(document: i64, edits: Value) -> Value {
        json!({"document": document, "revision": 1, "name": "n", "edits": edits})
    }

    #[test]
    fn agent_tasks_refuses_depth_fifth_child_broader_mode_caps_and_overlap() {
        assert_eq!(check_task(&task_ask()), Ok(AgentMode::Auto));

        let mut ask = task_ask();
        ask.mode = Some(AgentMode::Manual);
        assert_eq!(check_task(&ask), Ok(AgentMode::Manual));

        ask.mode = Some(AgentMode::FullAccess);
        assert_eq!(check_task(&ask), Err(TaskRefusal::ModeEscalation));

        let mut ask = task_ask();
        ask.from_child = true;
        assert_eq!(check_task(&ask), Err(TaskRefusal::Depth));

        let mut ask = task_ask();
        ask.running = MAX_RUNNING_CHILDREN;
        assert_eq!(check_task(&ask), Err(TaskRefusal::TooManyChildren));

        let mut ask = task_ask();
        ask.over_cap = true;
        assert_eq!(check_task(&ask), Err(TaskRefusal::CostCap));

        let mut ask = task_ask();
        ask.over_daily_cap = true;
        assert_eq!(check_task(&ask), Err(TaskRefusal::DailyCap));

        let mut ask = task_ask();
        ask.running_scopes = vec![
            TaskScope {
                document: DOC,
                lines: vec![2, 3],
            },
            TaskScope {
                document: DocumentId(2),
                lines: Vec::new(),
            },
        ];
        assert_eq!(check_task(&ask), Ok(AgentMode::Auto));

        ask.running_scopes.push(TaskScope {
            document: DOC,
            lines: Vec::new(),
        });
        assert_eq!(check_task(&ask), Err(TaskRefusal::ScopeOverlap));

        assert!(scopes_overlap(
            &TaskScope {
                document: DOC,
                lines: vec![1, 2]
            },
            &TaskScope {
                document: DOC,
                lines: vec![2]
            }
        ));
        assert!(!scopes_overlap(
            &TaskScope {
                document: DOC,
                lines: vec![1]
            },
            &TaskScope {
                document: DOC,
                lines: vec![2]
            }
        ));
    }

    #[test]
    fn agent_tasks_child_writes_only_its_lines_of_its_document() {
        let scope = TaskScope {
            document: DOC,
            lines: vec![1, 2],
        };
        assert_eq!(
            outside_scope(
                &scope,
                "document.apply",
                &apply_to(1, json!([line_edit("set_line", 1)])),
                Some(DOC)
            ),
            None
        );
        assert_eq!(
            outside_scope(&scope, "lines.list", &json!({}), Some(DOC)),
            None
        );
        assert_eq!(
            outside_scope(&scope, "selection.set", &json!({}), Some(DOC)),
            None
        );
        assert!(
            outside_scope(
                &scope,
                "document.apply",
                &apply_to(1, json!([line_edit("set_line", 3)])),
                Some(DOC)
            )
            .is_some()
        );
        assert!(
            outside_scope(
                &scope,
                "document.apply",
                &apply_to(2, json!([line_edit("set_line", 1)])),
                Some(DOC)
            )
            .is_some()
        );

        let no_document =
            json!({"revision": 1, "name": "n", "edits": [line_edit("delete_line", 2)]});
        assert_eq!(
            outside_scope(&scope, "document.apply", &no_document, Some(DOC)),
            None
        );
        assert!(
            outside_scope(&scope, "document.apply", &no_document, Some(DocumentId(2))).is_some()
        );

        assert!(
            outside_scope(
                &scope,
                "document.apply",
                &apply_to(1, json!([{"op": "set_style", "name": "Default"}])),
                Some(DOC)
            )
            .is_some()
        );
        assert_eq!(
            outside_scope(
                &TaskScope {
                    document: DOC,
                    lines: Vec::new()
                },
                "document.apply",
                &apply_to(1, json!([{"op": "set_style", "name": "Default"}])),
                Some(DOC)
            ),
            None
        );
        assert_eq!(
            outside_scope(
                &scope,
                "document.apply",
                &apply_to(1, json!([{"op": "insert_line", "after": 2}])),
                Some(DOC)
            ),
            None
        );
        assert!(
            outside_scope(
                &scope,
                "commands.run",
                &json!({"command": "GLOBAL_SAVE_SUBS"}),
                Some(DOC)
            )
            .is_some()
        );
        assert!(
            outside_scope(
                &scope,
                "settings.set",
                &json!({"setting": "video.zoom"}),
                Some(DOC)
            )
            .is_some()
        );
    }

    #[test]
    fn agent_tasks_judge_sees_child_brief_as_agents_words() {
        let sent = judge_request(
            "document.apply",
            &json!({"name": "n"}),
            &["Translate it"],
            "Translate Lines 1-3",
        )
        .to_string();
        assert!(sent.contains("Translate it"));
        assert!(sent.contains("Another AI agent wrote its task, not the user"));
        assert!(sent.contains("Translate Lines 1-3"));
        let root_sent = judge_request("document.apply", &json!({}), &["x"], "").to_string();
        assert!(!root_sent.contains("sub-agent"));
    }

    #[test]
    fn agent_tasks_child_thread_keeps_parent_and_running_comes_back_interrupted() {
        let t = AgentThread {
            id: "c1".to_owned(),
            task: Some(AgentTask {
                parent: "p1".to_owned(),
                id: "t2".to_owned(),
                brief: "Do it".to_owned(),
                role: "translator".to_owned(),
                lines: vec![4, 5],
                status: TaskStatus::Running,
                summary: "half".to_owned(),
                target: "Codex".to_owned(),
                scope: Some(TaskScope {
                    document: DOC,
                    lines: vec![4, 5],
                }),
                ..AgentTask::default()
            }),
            ..AgentThread::default()
        };
        let back = AgentThread::from_json(&t.to_json()).expect("round trip");
        let task = back.task.expect("task present");
        assert_eq!(task.parent, "p1");
        assert_eq!(task.id, "t2");
        assert_eq!(task.brief, "Do it");
        assert_eq!(task.lines, vec![4, 5]);
        assert_eq!(task.target, "Codex");
        assert_eq!(task.status, TaskStatus::Interrupted);
        assert_eq!(task.scope, None);
    }
}
