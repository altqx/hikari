#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConditionFacts {
    pub document: bool,
    pub selected_lines: usize,
    pub video: bool,
    pub audio: bool,
    pub karaoke: bool,
    pub translation: bool,
}

fn holds(name: &str, facts: &ConditionFacts) -> bool {
    match name {
        "document" => facts.document,
        "selection" => facts.selected_lines >= 1,
        "multipleLines" => facts.selected_lines >= 2,
        "video" => facts.video,
        "audio" => facts.audio,
        "karaoke" => facts.karaoke,
        "translation" => facts.translation,
        _ => false,
    }
}

/// Returns the first condition in `conditions` that does not hold, or `None` if all hold.
pub fn failing_condition<'a>(conditions: &'a [String], facts: &ConditionFacts) -> Option<&'a str> {
    for cond in conditions {
        let (negated, name) = match cond.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, cond.as_str()),
        };
        let value = holds(name, facts);
        if value == negated {
            return Some(cond.as_str());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    // parity: PluginConditions.EveryConditionMustHold
    #[test]
    fn every_condition_must_hold() {
        let mut facts = ConditionFacts {
            document: true,
            selected_lines: 1,
            ..Default::default()
        };
        assert_eq!(failing_condition(&[], &facts), None);
        assert_eq!(
            failing_condition(&list(&["document", "selection"]), &facts),
            None
        );
        assert_eq!(
            failing_condition(&list(&["document", "multipleLines"]), &facts),
            Some("multipleLines")
        );
        facts.selected_lines = 2;
        assert_eq!(failing_condition(&list(&["multipleLines"]), &facts), None);
        facts.selected_lines = 0;
        assert_eq!(
            failing_condition(&list(&["selection"]), &facts),
            Some("selection")
        );
    }

    // parity: PluginConditions.ABangNegatesOne
    #[test]
    fn a_bang_negates_one() {
        let facts = ConditionFacts {
            video: true,
            ..Default::default()
        };
        assert_eq!(
            failing_condition(&list(&["!audio", "!video"]), &facts),
            Some("!video")
        );
        assert_eq!(failing_condition(&list(&["video", "!audio"]), &facts), None);
    }

    // parity: PluginConditions.EachFactBacksItsCondition
    #[test]
    fn each_fact_backs_its_condition() {
        type Setter = fn(&mut ConditionFacts);
        let cases: &[(&str, Setter)] = &[
            ("document", |f| f.document = true),
            ("video", |f| f.video = true),
            ("audio", |f| f.audio = true),
            ("karaoke", |f| f.karaoke = true),
            ("translation", |f| f.translation = true),
        ];
        for &(name, set) in cases {
            let mut facts = ConditionFacts::default();
            assert_eq!(failing_condition(&list(&[name]), &facts), Some(name));
            set(&mut facts);
            assert_eq!(failing_condition(&list(&[name]), &facts), None);
        }
    }
}
