use crate::checker::{SpellingBackend, SpellingBackendLoader};
use crate::segment::{CaseMapping, SpellingText, WordSegmenter};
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

    fn edit_distance(a: &str, b: &str) -> usize {
        let a: Vec<char> = a.chars().collect();
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, &ca) in a.iter().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, &cb) in b.iter().enumerate() {
                let kept = row[j + 1];
                let cost = usize::from(ca != cb);
                row[j + 1] = (row[j + 1] + 1).min(row[j] + 1).min(prev + cost);
                prev = kept;
            }
        }
        row[b.len()]
    }
}

impl SpellingBackend for FakeSpelling {
    fn spell(&mut self, word: &str) -> bool {
        self.words.contains(word)
    }

    fn suggest(&mut self, word: &str) -> Vec<String> {
        let mut scored: Vec<(usize, String)> = self
            .words
            .iter()
            .filter_map(|candidate| {
                let d = Self::edit_distance(word, candidate);
                (d <= 2).then(|| (d, candidate.clone()))
            })
            .collect();
        scored.sort();
        scored.into_iter().map(|(_, w)| w).collect()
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

/// ASCII word-segmentation + ASCII case-mapping configuration for deterministic tests.
pub fn ascii_spelling_text() -> SpellingText {
    SpellingText {
        segment: WordSegmenter::Ascii,
        cases: CaseMapping::Ascii,
    }
}
