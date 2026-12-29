use crate::checker::{SpellingBackend, SpellingBackendLoader};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Shared log of words added/removed on a [`FakeSpelling`] backend for assertions.
#[derive(Debug, Default)]
pub struct FakeSpellingLog {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

/// Plain word-list spelling backend with Levenshtein-2 suggestions for unit tests.
pub struct FakeSpelling {
    words: BTreeSet<String>,
    log: Option<Arc<Mutex<FakeSpellingLog>>>,
}

impl FakeSpelling {
    pub fn new(words: BTreeSet<String>, log: Option<Arc<Mutex<FakeSpellingLog>>>) -> Self {
        Self { words, log }
    }

    pub fn loader(log: Option<Arc<Mutex<FakeSpellingLog>>>) -> SpellingBackendLoader {
        let caller = std::thread::current().id();
        Arc::new(move |_aff: &Path, dic: &Path| {
            let bytes = fs::read(dic).ok()?;
            let text = String::from_utf8_lossy(&bytes);
            let mut words = BTreeSet::new();
            for (idx, raw) in text.split('\n').enumerate() {
                if idx == 0 {
                    continue;
                }
                let line = raw.strip_suffix('\r').unwrap_or(raw);
                let stem = line.split('/').next().unwrap_or("");
                if !stem.is_empty() {
                    words.insert(stem.to_owned());
                }
            }
            let record = if std::thread::current().id() == caller {
                log.clone()
            } else {
                None
            };
            Some(Box::new(FakeSpelling::new(words, record)))
        })
    }
}

impl SpellingBackend for FakeSpelling {
    fn spell(&mut self, word: &str) -> bool {
        self.words.contains(word)
    }

    fn suggest(&mut self, word: &str) -> Vec<String> {
        let mut scored: Vec<_> = self
            .words
            .iter()
            .map(|candidate| (edit_distance(word, candidate), candidate))
            .filter(|&(distance, _)| distance <= 2)
            .collect();
        scored.sort_unstable();
        scored.into_iter().map(|(_, word)| word.clone()).collect()
    }

    fn add(&mut self, word: &str) {
        self.words.insert(word.to_owned());
        if let Some(log) = &self.log {
            log.lock().unwrap().added.push(word.to_owned());
        }
    }

    fn remove(&mut self, word: &str) -> bool {
        if let Some(log) = &self.log {
            log.lock().unwrap().removed.push(word.to_owned());
        }
        self.words.remove(word)
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (0..=b.chars().count()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.chars().enumerate() {
            let substituted = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = substituted.min(diagonal + 1).min(row[j] + 1);
        }
    }
    row[b.chars().count()]
}
