use crate::policy::string_at;
use crate::thread::AgentThread;
use serde_json::Value;
use std::collections::HashMap;

pub fn apply_compaction(thread: &mut AgentThread, update: &Value) {
    let mut stubs: HashMap<String, String> = HashMap::new();
    if let Some(list) = update.get("stubs").and_then(Value::as_array) {
        for stub in list {
            stubs.insert(
                string_at(stub, "callId").to_owned(),
                string_at(stub, "content").to_owned(),
            );
        }
    }
    if !stubs.is_empty() {
        for message in &mut thread.history {
            if let Some(parts) = message.get_mut("parts").and_then(Value::as_array_mut) {
                for part in parts {
                    if string_at(part, "type") == "toolResult"
                        && let Some(content) = stubs.get(string_at(part, "callId"))
                        && let Some(obj) = part.as_object_mut()
                    {
                        obj.insert("content".to_owned(), Value::String(content.clone()));
                    }
                }
            }
        }
    }

    let Some(summary_msg) = update.get("message").filter(|m| m.is_object()) else {
        return;
    };
    let Some(head_end) = update.get("headEnd").and_then(Value::as_i64) else {
        return;
    };
    let Some(kept_from) = update.get("keptFrom").and_then(Value::as_i64) else {
        return;
    };
    let len = thread.history.len() as i64;
    if head_end < 0 || kept_from < head_end || kept_from > len {
        return;
    }

    let head = head_end as usize;
    let kept = kept_from as usize;
    let old = std::mem::take(&mut thread.history);
    let mut replayed = Vec::with_capacity(head + 1 + (old.len() - kept));
    let mut iter = old.into_iter();
    replayed.extend(iter.by_ref().take(head));
    replayed.push(summary_msg.clone());
    replayed.extend(iter.skip(kept - head));
    thread.history = replayed;

    for item in &mut thread.items {
        if string_at(item, "kind") != "user" {
            continue;
        }
        let Some(index) = item.get("history").and_then(Value::as_i64) else {
            continue;
        };
        if index < head_end {
            continue;
        }
        if let Some(obj) = item.as_object_mut() {
            if index < kept_from {
                obj.remove("history");
            } else {
                obj.insert(
                    "history".to_owned(),
                    Value::from(index - kept_from + head_end + 1),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text_message(author: &str, text: &str) -> Value {
        json!({"author": author, "parts": [{"type": "text", "text": text}]})
    }

    fn read_call(call_id: &str) -> Value {
        json!({"author": "assistant", "parts": [{"type": "toolCall", "callId": call_id, "name": "lines_list"}]})
    }

    fn read_result(call_id: &str, content: &str) -> Value {
        json!({"author": "user", "parts": [{"type": "toolResult", "callId": call_id, "content": content}]})
    }

    fn user_item(history_index: i64) -> Value {
        json!({"kind": "user", "history": history_index})
    }

    fn compacted_update(summary: &str, head_end: i64, kept_from: i64) -> Value {
        json!({
            "sessionUpdate": "compacted",
            "stage": 2,
            "headEnd": head_end,
            "keptFrom": kept_from,
            "message": text_message("assistant", &format!("Summary of the conversation so far\n\n{summary}")),
        })
    }

    // parity: AgentCompaction.StubsAndTheSummaryReplaceOnlyTheMiddleAndUserItemsFollowTheirMessages
    #[test]
    fn agent_compaction_stubs_and_summary_replace_only_middle_and_remap_user_items() {
        let mut t = AgentThread {
            history: vec![
                text_message("user", "first"),
                read_call("c1"),
                read_result("c1", "a long read"),
                text_message("assistant", "one"),
                text_message("user", "second"),
                read_call("c2"),
                read_result("c2", "kept read"),
                text_message("user", "third"),
                text_message("assistant", "three"),
            ],
            items: vec![
                user_item(0),
                user_item(4),
                user_item(7),
                json!({"kind": "text", "text": "one"}),
            ],
            ..AgentThread::default()
        };
        let original = t.history.clone();

        apply_compaction(
            &mut t,
            &json!({
                "sessionUpdate": "compacted",
                "stage": 1,
                "stubs": [{"callId": "c1", "content": "[Cleared]"}]
            }),
        );
        assert_eq!(t.history.len(), 9);
        assert_eq!(t.history[2]["parts"][0]["content"], "[Cleared]");
        assert_eq!(t.history[6], original[6]);

        apply_compaction(&mut t, &compacted_update("## Goal\n- QC", 1, 4));
        assert_eq!(t.history.len(), 7);
        assert_eq!(t.history[0], original[0]);
        assert_eq!(
            t.history[1],
            text_message(
                "assistant",
                "Summary of the conversation so far\n\n## Goal\n- QC"
            )
        );
        for i in 4..original.len() {
            assert_eq!(t.history[i - 2], original[i]);
        }
        assert_eq!(t.items.len(), 4);
        assert_eq!(t.items[0]["history"], 0);
        assert_eq!(t.items[1]["history"], 2);
        assert_eq!(t.items[2]["history"], 5);

        apply_compaction(&mut t, &compacted_update("second", 1, 5));
        assert_eq!(t.history.len(), 4);
        assert!(t.items[1].get("history").is_none());
        assert_eq!(t.items[2]["history"], 2);
        assert_eq!(t.items[3]["text"], "one");
    }
}
