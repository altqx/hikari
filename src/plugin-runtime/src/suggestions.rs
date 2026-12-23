use serde_json::Value;

pub const MAX_COMPLETIONS: usize = 200;

/// A text that a plugin offers for the line editor. Offsets count UTF-16 units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub insert: String,
    pub detail: String,
    pub source: String,
    pub from: usize,
    pub to: usize,
    /// `insert` holds tab stops.
    pub is_snippet: bool,
}

/// What a plugin says about the text under the pointer. Offsets count UTF-16 units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoverText {
    pub text: String,
    pub source: String,
    pub from: usize,
    pub to: usize,
}

fn text(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or_default()
}

/// Both of `from` and `to` inside a text of `length`, or `otherwise` when the plugin gave neither.
fn range(item: &Value, length: usize, otherwise: (usize, usize)) -> Option<(usize, usize)> {
    let (from, to) = (item.get("from"), item.get("to"));
    if from.is_none() && to.is_none() {
        return Some(otherwise);
    }
    let offset = |value: Option<&Value>| usize::try_from(value?.as_u64()?).ok();
    let (from, to) = (offset(from)?, offset(to)?);
    (from <= to && to <= length).then_some((from, to))
}

/// The usable items of a completion answer, `{"items": […]}` or the bare list.
pub fn read_completions(
    answer: &Value,
    length: usize,
    caret: usize,
    source: &str,
) -> Vec<Completion> {
    let read = |item: &Value| {
        let label = text(item.get("label")).to_owned();
        let (from, to) = range(item, length, (caret, caret))?;
        let insert = match item.get("insert") {
            Some(insert) => insert.as_str()?.to_owned(),
            None => label.clone(),
        };
        let is_snippet = match item.get("snippet") {
            Some(snippet) => snippet.as_bool()?,
            None => false,
        };
        (!label.is_empty()).then(|| Completion {
            label,
            insert,
            detail: text(item.get("detail")).to_owned(),
            source: source.to_owned(),
            from,
            to,
            is_snippet,
        })
    };
    let listed = answer.get("items").unwrap_or(answer);
    let items = listed.as_array().into_iter().flatten();
    items.filter_map(read).take(MAX_COMPLETIONS).collect()
}

/// A hover answer for a text of `length`, if it is one.
pub fn read_hover(answer: &Value, length: usize, source: &str) -> Option<HoverText> {
    let (from, to) = range(answer, length, (0, 0))?;
    let text = text(answer.get("text"));
    (!text.is_empty()).then(|| HoverText {
        text: text.to_owned(),
        source: source.to_owned(),
        from,
        to,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_answers_that_fit_the_text_are_used() {
        let answer = json!([
            { "label": "\\fad", "insert": "\\fad(${1:200})", "from": 1, "to": 3, "snippet": true },
            { "label": "here" },
            { "label": "past the end", "from": 2, "to": 9 },
            { "label": "backwards", "from": 3, "to": 1 },
            { "label": "half a range", "from": 1 },
            { "label": "negative", "from": -1, "to": 2 },
            { "label": "wrong text", "insert": 5 },
            { "insert": "no label" },
            "not an item",
        ]);
        let read = read_completions(&answer, 5, 4, "Tags");
        let places: Vec<_> = read
            .iter()
            .map(|item| (item.label.as_str(), item.from, item.to, item.is_snippet))
            .collect();
        assert_eq!(places, [("\\fad", 1, 3, true), ("here", 4, 4, false)]);
        assert_eq!(read[1].insert, "here");
        let documented = json!({ "items": answer });
        assert_eq!(read_completions(&documented, 5, 4, "Tags"), read);

        let many = Value::from(vec![json!({ "label": "x" }); MAX_COMPLETIONS + 1]);
        assert_eq!(read_completions(&many, 5, 4, "").len(), MAX_COMPLETIONS);

        let hover = json!({ "text": "Fade", "from": 1, "to": 6 });
        assert_eq!(read_hover(&hover, 5, "Tags"), None);
        assert!(read_hover(&hover, 6, "Tags").is_some());
        assert_eq!(read_hover(&json!(null), 6, "Tags"), None);
    }
}
