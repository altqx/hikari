use crate::agent_threads_tests::{Harness, op_call, script};
use crate::support::{string_at, wait_for};
use hikari_ai::agent_threads::AgentAnswer;
use hikari_ai::policy::{AgentMode, Decision};
use hikari_ai::providers::{Model, ModelRef, Preset, Price, preset_provider};
use hikari_ai::tasks::TaskStatus;
use hikari_ai::thread::AgentThread;
use serde_json::{Value, json};
use std::fs;

fn task_harness(label: &str) -> Harness {
    let h = Harness::new(label);
    let mut other = preset_provider(Preset::OpenRouter, "or2", "Other");
    other.models = vec![Model {
        id: "m2".to_owned(),
        name: "M2".to_owned(),
        price: Some(Price {
            input: 1.0,
            output: 1.0,
            ..Default::default()
        }),
        ..Default::default()
    }];
    h.providers.lock().unwrap().add(other, "sk-2").unwrap();
    h
}

impl Harness {
    fn kids(&self, parent: &str) -> Vec<AgentThread> {
        self.threads.children(parent)
    }

    fn tool_output(&self, id: &str, index: usize) -> String {
        let tools = self.items(id, "tool");
        tools
            .get(index)
            .map(|t| string_at(t, "output").to_owned())
            .unwrap_or_default()
    }

    fn revision(&self) -> i64 {
        self.api_state.lock().unwrap().revision
    }
}

fn scope_of(lines: &[i64]) -> Value {
    json!({ "document": 1, "lines": lines })
}

fn delegate(brief: Value, scope: Value, extra: Value) -> Value {
    let mut obj = match extra {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    let task_str = match brief {
        Value::String(s) => s,
        other => serde_json::to_string(&other).unwrap(),
    };
    obj.insert("task".to_owned(), json!(task_str));
    obj.insert("scope".to_owned(), scope);
    json!({ "method": "_hikari/task.request", "params": Value::Object(obj) })
}

fn task_call(method: &str, task_id: &str, extra: Value) -> Value {
    let mut obj = match extra {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    obj.insert("taskId".to_owned(), json!(task_id));
    json!({ "method": method, "params": Value::Object(obj) })
}

fn set_line(revision: i64, line: i64, text: &str, name: &str) -> Value {
    json!({
        "operation": "document.apply",
        "params": {
            "revision": revision,
            "name": name,
            "edits": [{ "op": "set_line", "line": line, "fields": { "text": text } }]
        }
    })
}

fn hang_script() -> Value {
    json!({ "calls": [], "hang": true })
}

#[test]
fn two_children_on_other_providers_edit_disjoint_lines_under_parents_turn() {
    let h = task_harness("disjoint");
    let parent = h.with_mode(AgentMode::FullAccess);
    let r = h.revision();
    let first = json!({ "calls": [set_line(r, 1, "Hi", "Shortened 1")], "say": "Did 1." });
    let second = json!({ "calls": [set_line(r + 1, 3, "Hey", "Shortened 3")], "say": "Did 3." });
    h.threads.send(
        &parent,
        script(
            vec![
                delegate(
                    first,
                    scope_of(&[1]),
                    json!({ "title": "Part 1", "target": { "providerId": "or", "model": "m" } }),
                ),
                task_call("_hikari/task.wait", "t1", json!({ "timeoutMs": 20_000 })),
                delegate(
                    second,
                    scope_of(&[3]),
                    json!({ "title": "Part 3", "target": { "providerId": "or2", "model": "m2" } }),
                ),
            ],
            Value::Null,
        ),
    );
    assert!(wait_for(|| {
        let k = h.kids(&parent);
        k.len() == 2
            && k[0].task.as_ref().unwrap().status != TaskStatus::Running
            && k[1].task.as_ref().unwrap().status != TaskStatus::Running
    }));
    assert!(h.idle(&parent));
    let k = h.kids(&parent);
    assert_eq!(k[0].task.as_ref().unwrap().status, TaskStatus::Done);
    assert_eq!(k[1].task.as_ref().unwrap().status, TaskStatus::Done);
    assert_eq!(k[0].task.as_ref().unwrap().summary, "Did 1.");
    assert_eq!(k[1].model, Some(ModelRef::new("or2", "m2")));
    assert_eq!(k[1].task.as_ref().unwrap().target, "Hikari · M2");
    assert_eq!(h.threads.threads().len(), 1);
    assert!(h.tool_output(&parent, 1).contains("Did 1."));
    assert_eq!(h.line_text(1), "Hi");
    assert_eq!(h.line_text(3), "Hey");

    let st = h.api_state.lock().unwrap();
    assert_eq!(st.review_changes.len(), 2);
    assert_eq!(st.review_changes[0].caller, "Part 1");
    assert_eq!(st.review_changes[0].name, "Shortened 1");
    assert_eq!(st.review_changes[1].caller, "Part 3");
    assert_eq!(st.review_changes[1].name, "Shortened 3");
    let parent_turn = st.review_turns[0].id;
    let c1_turn = st
        .review_turns
        .iter()
        .find(|t| t.id == st.review_changes[0].turn_id)
        .unwrap();
    let c2_turn = st
        .review_turns
        .iter()
        .find(|t| t.id == st.review_changes[1].turn_id)
        .unwrap();
    assert_eq!(c1_turn.parent_turn, parent_turn);
    assert_eq!(c2_turn.parent_turn, parent_turn);
}

#[test]
fn child_reads_parents_project_skills_with_same_grant() {
    let h = task_harness("child-skills");
    let show = h.dir.join("show");
    fs::create_dir_all(show.join(".hikari/skills/honorifics")).unwrap();
    fs::write(
        show.join(".hikari/skills/honorifics/SKILL.md"),
        "---\nname: honorifics\ndescription: Honorifics.\n---\n",
    )
    .unwrap();
    *h.project.lock().unwrap() = show.to_string_lossy().into_owned();
    let parent = h.with_mode(AgentMode::FullAccess);
    h.project.lock().unwrap().clear();

    let child = json!({ "calls": [op_call("skills.list", json!({}))], "say": "Checked" });
    h.threads.send(
        &parent,
        script(
            vec![
                delegate(child, scope_of(&[1]), json!({ "title": "Skills" })),
                task_call("_hikari/task.wait", "t1", json!({ "timeoutMs": 20_000 })),
            ],
            Value::Null,
        ),
    );
    assert!(h.idle(&parent));
    let kids = h.kids(&parent);
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].project, show.to_string_lossy());
    assert!(h.tool_output(&kids[0].id, 0).contains("honorifics"));
}

#[test]
fn declining_estimate_refuses_third_child_and_rest_of_turn() {
    let h = task_harness("decline-estimate");
    let parent = h.with_mode(AgentMode::FullAccess);
    let calls: Vec<Value> = [1, 2, 3]
        .into_iter()
        .map(|line| delegate(json!("ok"), scope_of(&[line]), Value::Null))
        .collect();
    h.threads.send(&parent, script(calls, Value::Null));
    assert!(wait_for(|| !h.items(&parent, "estimate").is_empty()));
    let est_ask = h.items(&parent, "estimate")[0]
        .get("ask")
        .and_then(Value::as_u64)
        .unwrap();
    h.threads.answer(est_ask, AgentAnswer::Deny, "");
    assert!(wait_for(|| {
        let tools = h.items(&parent, "tool");
        tools.len() == 3 && string_at(&tools[2], "status") != "running"
    }));
    assert!(h.tool_output(&parent, 2).contains("declined"));
    assert_eq!(
        string_at(&h.items(&parent, "estimate")[0], "status"),
        "declined"
    );
    assert_eq!(h.kids(&parent).len(), 2);
}

#[test]
fn childs_question_is_users_and_judge_sees_roots_messages_and_brief() {
    let h = task_harness("child-judge");
    let parent = h.with_mode(AgentMode::Auto);
    let child = json!({ "calls": [set_line(h.revision(), 1, "Hi", "Fix")] });
    h.threads.send(
        &parent,
        script(
            vec![delegate(child, scope_of(&[1]), json!({ "mode": "manual" }))],
            Value::Null,
        ),
    );
    assert!(wait_for(|| !h.threads.asks().is_empty()));
    let asks = h.threads.asks();
    let (&ask_id, ask) = asks.iter().next().unwrap();
    let kids = h.kids(&parent);
    assert_eq!(kids.len(), 1);
    assert_eq!(ask.thread, kids[0].id);
    assert_eq!(ask.kind, Decision::Propose);
    h.threads.answer(ask_id, AgentAnswer::AllowOnce, "");
    assert!(wait_for(|| {
        h.kids(&parent)[0].task.as_ref().unwrap().status == TaskStatus::Done
    }));

    let judged = h.with_mode(AgentMode::Auto);
    let reads = json!({
        "calls": [
            op_call("lines.list", json!({})),
            set_line(h.revision(), 1, "Yo", "Fix")
        ]
    });
    h.threads.send(
        &judged,
        script(
            vec![delegate(
                reads,
                scope_of(&[1]),
                json!({ "title": "Judged" }),
            )],
            Value::Null,
        ),
    );
    assert!(wait_for(|| {
        let k = h.kids(&judged);
        k.len() == 1 && k[0].task.as_ref().unwrap().status != TaskStatus::Running
    }));
    let completes = h.received_as("_hikari/complete");
    let sent = serde_json::to_string(completes.last().unwrap()).unwrap();
    assert!(sent.contains("Another AI agent wrote its task"));
    assert!(sent.contains("_hikari/task.request"));
    assert!(!sent.contains("General Kenobi"));
}

#[test]
fn children_cost_counts_in_parents_meter_and_cap_and_crash_interrupts_them() {
    let h = task_harness("child-cost-crash");
    h.defaults.lock().unwrap().thread_cap = 1.0;
    let parent = h.with_mode(AgentMode::FullAccess);
    let costly = json!({
        "calls": [],
        "hang": true,
        "usage": { "inputTokens": 1, "reportedCost": 1.5 }
    });
    h.threads.send(
        &parent,
        script(
            vec![
                delegate(costly, scope_of(&[1]), Value::Null),
                delegate(hang_script(), scope_of(&[2]), Value::Null),
            ],
            json!({ "hang": true }),
        ),
    );
    assert!(wait_for(|| {
        let k = h.kids(&parent);
        k.len() == 1 && k[0].task.as_ref().unwrap().status == TaskStatus::Stopped
    }));
    assert!(h.idle(&parent));
    assert!((h.threads.thread(&parent).unwrap().cost - 1.5).abs() < 1e-9);
    assert_eq!(h.kids(&parent)[0].task.as_ref().unwrap().stopped_for, "cap");
    assert_eq!(h.notice(&parent), "cap");
    assert!(h.tool_output(&parent, 1).contains("cost_cap"));
    assert!((h.threads.spent_today() - 1.5).abs() < 1e-9);

    h.defaults.lock().unwrap().thread_cap = 0.0;
    let other = h.with_mode(AgentMode::FullAccess);
    let marker = h.dir.join("crashed.marker");
    let crash = json!({ "crashUnless": marker.to_string_lossy() });
    h.threads.send(
        &other,
        script(
            vec![
                delegate(hang_script(), scope_of(&[1]), Value::Null),
                delegate(crash, scope_of(&[3]), Value::Null),
            ],
            json!({ "hang": true }),
        ),
    );
    assert!(wait_for(|| {
        let k = h.kids(&other);
        k.len() == 2
            && k.iter()
                .all(|c| c.task.as_ref().unwrap().status == TaskStatus::Interrupted)
    }));
    assert!(h.idle(&other));
    assert_eq!(h.notice(&other), "lost");
    assert!(!h.threads.running(&h.kids(&other)[0].id));
}

fn worker_turn(worker: &str, prompt: &Value, lines: &[i64]) -> Value {
    json!({
        "method": "_hikari/swarm.turn",
        "params": {
            "swarmId": "s1",
            "worker": worker,
            "role": "Translator",
            "prompt": prompt.to_string(),
            "model": { "providerId": "or2", "model": "m2" },
            "mode": "fullAccess",
            "scope": { "kind": "lineField", "document": 1, "lines": lines, "fields": ["text"] },
        }
    })
}

#[test]
fn a_worker_edits_only_its_lease_and_its_next_turn_goes_on_in_the_same_thread() {
    let h = task_harness("swarm-lease");
    let parent = h.with_mode(AgentMode::FullAccess);
    let r = h.revision();
    let untouched = h.line_text(3);
    let first = json!({
        "calls": [set_line(r, 1, "Hi", "Mine"), set_line(r + 1, 3, "Hey", "Not mine")],
        "say": "Did 1.",
        "usage": { "inputTokens": 1_000_000, "outputTokens": 0 },
    });
    let second = json!({ "calls": [], "say": "Again." });
    h.threads.send(
        &parent,
        script(
            vec![
                worker_turn("tl", &first, &[1]),
                worker_turn("tl", &second, &[1]),
            ],
            Value::Null,
        ),
    );
    assert!(wait_for(
        || h.items(&parent, "tool").len() == 2 || h.kids(&parent).len() == 1
    ));
    assert!(h.idle(&parent));

    let kids = h.kids(&parent);
    assert_eq!(kids.len(), 1);
    let answers: Vec<Value> = (0..2)
        .map(|i| serde_json::from_str(&h.tool_output(&parent, i)).unwrap())
        .collect();
    assert_eq!(answers[0]["text"], "Did 1.");
    assert_eq!(answers[0]["usage"]["inputTokens"], 1_000_000);
    assert_eq!(answers[0]["costUsd"], 1.0);
    assert_eq!(answers[1]["text"], "Again.");
    assert_eq!(answers[1]["costUsd"], 0.0);
    assert_eq!(answers[1]["childSessionId"], json!(kids[0].id));
    assert_eq!(h.line_text(1), "Hi");
    assert_eq!(h.line_text(3), untouched);
}

#[test]
fn a_worker_cannot_overlap_a_running_lease_or_outrank_its_coordinator() {
    let h = task_harness("swarm-limits");
    let parent = h.with_mode(AgentMode::Manual);
    h.threads.send(
        &parent,
        script(
            vec![
                delegate(hang_script(), scope_of(&[1]), json!({})),
                worker_turn("overlaps", &json!("Hi"), &[1, 2]),
                worker_turn("outranks", &json!("Hi"), &[3]),
            ],
            Value::Null,
        ),
    );
    assert!(wait_for(|| h.kids(&parent).len() == 2));
    assert!(h.idle(&parent));
    assert!(h.tool_output(&parent, 1).contains("overlaps"));
    let worker = h.kids(&parent).remove(1);
    assert_eq!(worker.title, "outranks");
    assert_eq!(worker.mode, AgentMode::Manual);
}

#[test]
fn stopping_the_coordinator_stops_its_running_worker() {
    let h = task_harness("swarm-stop");
    let parent = h.with_mode(AgentMode::FullAccess);
    h.threads.send(
        &parent,
        script(vec![worker_turn("tl", &hang_script(), &[1])], Value::Null),
    );
    assert!(wait_for(|| {
        h.kids(&parent)
            .first()
            .is_some_and(|kid| h.threads.running(&kid.id))
    }));
    h.threads.stop(&parent);
    assert!(h.idle(&parent));
    let kid = h.kids(&parent).remove(0);
    assert!(h.idle(&kid.id));
    let task = h.threads.thread(&kid.id).unwrap().task.unwrap();
    assert_eq!(task.status, TaskStatus::Stopped);
    assert_eq!(task.stopped_for, "parent");
}

#[test]
fn stopping_the_only_worker_on_the_estimate_card_withdraws_the_card() {
    let h = task_harness("swarm-estimate");
    let parent = h.with_mode(AgentMode::FullAccess);
    let mut third = worker_turn("third", &json!("Hi"), &[3]);
    third["params"]["queued"] = json!([{
        "worker": "fourth",
        "prompt": "Hi",
        "model": { "providerId": "or2", "model": "m2" },
        "scope": { "kind": "readOnly" },
    }]);
    h.threads.send(
        &parent,
        script(
            vec![
                worker_turn("first", &json!("Hi"), &[1]),
                worker_turn("second", &json!("Hi"), &[2]),
                third,
            ],
            Value::Null,
        ),
    );
    assert!(wait_for(|| !h.items(&parent, "estimate").is_empty()));
    assert_eq!(h.items(&parent, "estimate")[0]["children"], 4);

    let stopper = json!({
        "method": "_hikari/swarm.turn_stop",
        "params": { "sessionId": parent, "swarmId": "s1", "worker": "third" }
    });
    let other = h.with_mode(AgentMode::FullAccess);
    h.threads.send(&other, script(vec![stopper], Value::Null));
    assert!(h.idle(&parent));
    assert_eq!(h.items(&parent, "estimate")[0]["status"], "withdrawn");
    assert_eq!(h.kids(&parent).len(), 2);
}

#[test]
fn an_approved_card_covers_its_queued_workers_in_later_coordinator_turns() {
    let h = task_harness("swarm-approved");
    let parent = h.with_mode(AgentMode::FullAccess);
    let listed = |worker: &str| {
        json!({
            "worker": worker,
            "prompt": "Hi",
            "model": { "providerId": "or2", "model": "m2" },
            "scope": { "kind": "readOnly" },
        })
    };
    let mut third = worker_turn("w3", &json!("Hi"), &[3]);
    third["params"]["queued"] = json!([listed("w4"), listed("w5"), listed("w6")]);
    let mut first_turn = vec![
        worker_turn("w1", &json!("Hi"), &[1]),
        worker_turn("w2", &json!("Hi"), &[2]),
    ];
    first_turn.push(third);
    h.threads.send(&parent, script(first_turn, Value::Null));
    assert!(wait_for(|| !h.items(&parent, "estimate").is_empty()));
    let card = &h.items(&parent, "estimate")[0];
    assert_eq!(card["children"], 6);
    h.threads
        .answer(card["ask"].as_u64().unwrap(), AgentAnswer::AllowOnce, "");
    assert!(h.idle(&parent));

    let later = ["w4", "w5", "w6"].map(|name| worker_turn(name, &json!("Hi"), &[1]));
    h.threads.send(&parent, script(later.to_vec(), Value::Null));
    assert!(wait_for(|| h.kids(&parent).len() == 6));
    assert!(h.idle(&parent));
    assert_eq!(h.items(&parent, "estimate").len(), 1);
}

#[test]
fn a_swarm_report_reaches_the_coordinator_as_a_turn_of_its_own() {
    let h = task_harness("swarm-report");
    let parent = h.with_mode(AgentMode::FullAccess);
    let report = json!({
        "method": "_hikari/swarm.report",
        "params": { "text": "#4 tl: Line 9 needs a decision." }
    });
    h.threads.send(&parent, script(vec![report], Value::Null));
    assert!(wait_for(|| {
        h.received_as("session/prompt").len() == 2 && !h.threads.running(&parent)
    }));
    let woken = h.received_as("session/prompt").remove(1);
    assert!(
        woken
            .to_string()
            .contains("#4 tl: Line 9 needs a decision.")
    );
}
