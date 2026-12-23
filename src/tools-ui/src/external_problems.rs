use std::collections::{BTreeMap, BTreeSet};

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global};
use hikari_tools::problems::{Problem, Problems};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExternalSetKey {
    pub source: String,
    pub document: u64,
    pub set: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalSet {
    pub owner: String,
    pub name: String,
    pub problems: Vec<Problem>,
}

/// Problems set by app services outside the panel, such as plugin language servers.
///
/// The service paints its own markers; the Problems panel lists them.
#[derive(Default)]
pub struct ExternalProblems {
    sets: BTreeMap<ExternalSetKey, ExternalSet>,
}

#[derive(Clone, Debug)]
pub struct ExternalProblemsChanged(pub Vec<ExternalSetKey>);

impl EventEmitter<ExternalProblemsChanged> for ExternalProblems {}

struct ExternalProblemsHandle(Entity<ExternalProblems>);

impl Global for ExternalProblemsHandle {}

/// The app's one [`ExternalProblems`], created on first use.
pub fn external_problems(cx: &mut App) -> Entity<ExternalProblems> {
    if let Some(handle) = cx.try_global::<ExternalProblemsHandle>() {
        return handle.0.clone();
    }
    let external = cx.new(|_| ExternalProblems::default());
    cx.set_global(ExternalProblemsHandle(external.clone()));
    external
}

impl ExternalProblems {
    pub fn set(&mut self, key: ExternalSetKey, set: ExternalSet, cx: &mut Context<Self>) {
        if set.problems.is_empty() {
            self.sets.remove(&key);
        } else {
            self.sets.insert(key.clone(), set);
        }
        cx.emit(ExternalProblemsChanged(vec![key]));
    }

    pub fn clear(
        &mut self,
        source: &str,
        document: Option<u64>,
        set: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let gone: Vec<ExternalSetKey> = self
            .sets
            .keys()
            .filter(|k| {
                k.source == source
                    && document.is_none_or(|d| d == k.document)
                    && set.is_none_or(|s| s == k.set)
            })
            .cloned()
            .collect();
        for key in &gone {
            self.sets.remove(key);
        }
        if !gone.is_empty() {
            cx.emit(ExternalProblemsChanged(gone));
        }
    }

    pub fn get(&self, key: &ExternalSetKey) -> Option<&ExternalSet> {
        self.sets.get(key)
    }

    pub fn keys(&self) -> Vec<ExternalSetKey> {
        self.sets.keys().cloned().collect()
    }

    pub fn sources(&self) -> BTreeSet<String> {
        self.sets.keys().map(|k| k.source.clone()).collect()
    }

    pub fn copy_into(&self, keys: &[ExternalSetKey], store: &mut Problems) {
        for key in keys {
            match self.sets.get(key) {
                Some(set) => {
                    store.set(
                        &set.owner,
                        &key.source,
                        &set.name,
                        key.document,
                        &key.set,
                        set.problems.clone(),
                    );
                }
                None => {
                    store.clear(&key.source, Some(key.document), Some(&key.set));
                }
            }
        }
    }
}

pub fn external_sources(cx: &App) -> BTreeSet<String> {
    cx.try_global::<ExternalProblemsHandle>()
        .map(|h| h.0.read(cx).sources())
        .unwrap_or_default()
}
