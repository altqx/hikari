use crate::rules_table::{GROUP_IDS, RULES};

/// One Harper linter rule entry: its identifier, curated group index, and Harper default state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub name: &'static str,
    pub group: u8,
    pub on: bool,
}

/// Curated Harper rule group IDs (`grammar.group.<id>` settings keys), in Harper's order.
pub fn group_ids() -> &'static [&'static str] {
    GROUP_IDS
}

/// Complete sorted table of Harper v3.1.0 rules.
pub fn rules() -> &'static [Rule] {
    RULES
}

/// Returns the group index for `rule`, or `None` if unknown.
pub fn group_of_rule(rule: &str) -> Option<usize> {
    RULES
        .binary_search_by_key(&rule, |r| r.name)
        .ok()
        .map(|idx| usize::from(RULES[idx].group))
}

/// Computes the full `linters` map for `harper-ls` given enabled groups and whether Hunspell is on.
/// `SentenceCapitalization` is always off; `SpellCheck` is off while Hunspell checks spelling.
pub fn linter_switches(groups_on: &[bool], hunspell_on: bool) -> Vec<(&'static str, bool)> {
    RULES
        .iter()
        .map(|rule| {
            let group_enabled = groups_on
                .get(usize::from(rule.group))
                .copied()
                .unwrap_or(false);
            let mut on = rule.on && group_enabled;
            if rule.name == "SentenceCapitalization" || (hunspell_on && rule.name == "SpellCheck") {
                on = false;
            }
            (rule.name, on)
        })
        .collect()
}
