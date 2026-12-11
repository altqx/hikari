/// Case-insensitive family name filter ranking exact, prefix, then substring matches.
#[derive(Clone, Debug, Default)]
pub struct FontFamilyFilter {
    families: Vec<String>,
    folded: Vec<String>,
    text: String,
    matches: Vec<String>,
    reset_count: u64,
}

fn fold_case(s: &str) -> String {
    s.to_lowercase()
}

impl FontFamilyFilter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn families(&self) -> &[String] {
        &self.families
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn matches(&self) -> &[String] {
        &self.matches
    }

    pub fn len(&self) -> usize {
        self.matches.len()
    }

    pub fn is_empty(&self) -> bool {
        self.matches.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&str> {
        self.matches.get(index).map(String::as_str)
    }

    /// Number of times `matches` actually changed and required a list reset.
    pub fn reset_count(&self) -> u64 {
        self.reset_count
    }

    /// Replaces the unfiltered family list and returns `true` if `matches` changed.
    pub fn set_families(&mut self, families: Vec<String>) -> bool {
        if self.families == families {
            return false;
        }
        self.folded = families.iter().map(|f| fold_case(f)).collect();
        self.families = families;
        self.refilter()
    }

    /// Updates the filter term and returns `true` if `matches` changed.
    pub fn set_text(&mut self, text: impl Into<String>) -> bool {
        let next = text.into();
        if self.text == next {
            return false;
        }
        self.text = next;
        self.refilter()
    }

    /// Returns the index of `family` in the currently shown matches, ignoring surrounding spaces and case.
    pub fn row(&self, family: &str) -> Option<usize> {
        let target = fold_case(family.trim());
        self.matches.iter().position(|m| fold_case(m) == target)
    }

    fn refilter(&mut self) -> bool {
        let term = fold_case(self.text.trim());
        let mut exact = Vec::new();
        let mut prefix = Vec::new();
        let mut inside = Vec::new();
        for (family, folded) in self.families.iter().zip(self.folded.iter()) {
            if term.is_empty() {
                inside.push(family.clone());
            } else if *folded == term {
                exact.push(family.clone());
            } else if folded.starts_with(&term) {
                prefix.push(family.clone());
            } else if folded.contains(&term) {
                inside.push(family.clone());
            }
        }
        let mut next = Vec::with_capacity(exact.len() + prefix.len() + inside.len());
        next.extend(exact);
        next.extend(prefix);
        next.extend(inside);
        if next == self.matches {
            return false;
        }
        self.matches = next;
        self.reset_count += 1;
        true
    }
}
