/// Case-insensitive family name filter ranking exact, prefix, then substring matches.
#[derive(Clone, Debug, Default)]
pub struct FontFamilyFilter {
    families: Vec<String>,
    folded: Vec<String>,
    text: String,
    matches: Vec<String>,
}

impl FontFamilyFilter {
    pub fn new() -> Self {
        Self::default()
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

    pub fn set_families(&mut self, families: Vec<String>) {
        if self.families == families {
            return;
        }
        self.folded = families.iter().map(|f| f.to_lowercase()).collect();
        self.families = families;
        self.refilter();
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        let next = text.into();
        if self.text == next {
            return;
        }
        self.text = next;
        self.refilter();
    }

    /// Returns the index of `family` in the currently shown matches, ignoring surrounding spaces and case.
    pub fn row(&self, family: &str) -> Option<usize> {
        let target = family.trim().to_lowercase();
        self.matches.iter().position(|m| m.to_lowercase() == target)
    }

    fn refilter(&mut self) {
        let term = self.text.trim().to_lowercase();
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
        exact.append(&mut prefix);
        exact.append(&mut inside);
        self.matches = exact;
    }
}
