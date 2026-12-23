use std::cell::RefCell;
use std::rc::Rc;

use gpui::App;
use hikari_plugin_protocol::manifest::Manifest;
use hikari_plugin_runtime::process::Ask;
use hikari_plugin_runtime::suggestions::{
    Completion, HoverText, MAX_COMPLETIONS, read_completions, read_hover,
};
use serde_json::{Value, json};

use crate::processes::ask_plugin;
use crate::runtime::PluginRuntimeGlobal;

/// The place in the line editor that plugins are asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorPlace {
    pub document: u64,
    pub line: u64,
    /// `text`, `translation`, `actor` or `effect`, as in the manifest's `fields`.
    pub field: String,
    pub text: String,
    /// In UTF-16 units.
    pub offset: usize,
}

impl EditorPlace {
    fn length(&self) -> usize {
        self.text.encode_utf16().count()
    }

    fn request(&self, trigger: Option<&str>) -> Value {
        json!({
            "document": self.document,
            "line": self.line,
            "field": self.field,
            "text": self.text,
            "offset": self.offset,
            "trigger": trigger,
        })
    }
}

struct Provider {
    plugin: String,
    name: String,
}

/// The plugins that are on and that `answers` accepts, in the order they were installed.
fn providers(answers: impl Fn(&Manifest) -> bool, cx: &App) -> Vec<Provider> {
    let Some(runtime) = cx.try_global::<PluginRuntimeGlobal>() else {
        return Vec::new();
    };
    runtime.with_state(|state| {
        let mut plugins: Vec<_> = state
            .plugins
            .values()
            .filter(|plugin| state.offers_content(plugin) && answers(&plugin.manifest))
            .collect();
        plugins.sort_by_key(|plugin| plugin.installed);
        let providers = plugins.into_iter().map(|plugin| Provider {
            plugin: plugin.id.clone(),
            name: plugin.name.clone(),
        });
        providers.collect()
    })
}

fn completes(manifest: &Manifest, field: &str, trigger: Option<&str>) -> bool {
    manifest.completion.as_ref().is_some_and(|completion| {
        let has = |list: &[String], wanted: &str| list.iter().any(|known| known == wanted);
        has(&completion.fields, field)
            && trigger.is_none_or(|trigger| has(&completion.triggers, trigger))
    })
}

fn hovers(manifest: &Manifest, field: &str) -> bool {
    let hover = manifest.hover.as_ref();
    hover.is_some_and(|hover| hover.fields.iter().any(|known| known == field))
}

/// Whether typing `trigger` in `field` asks a plugin; without a trigger, whether Ctrl+Space does.
pub fn plugins_complete(field: &str, trigger: Option<&str>, cx: &App) -> bool {
    !providers(|manifest| completes(manifest, field, trigger), cx).is_empty()
}

pub fn plugins_hover(field: &str, cx: &App) -> bool {
    !providers(|manifest| hovers(manifest, field), cx).is_empty()
}

type AllAnswered<T> = Box<dyn FnOnce(Vec<T>, &mut App)>;

struct Answers<T> {
    given: Vec<Option<T>>,
    waiting: usize,
    done: Option<AllAnswered<T>>,
}

/// Asks every provider at once. `done` gets the answers in the providers' order when all have
/// answered; a plugin that is too late or can't answer counts as answered.
fn ask_all<T: 'static>(
    providers: Vec<Provider>,
    ask: impl Fn() -> Ask,
    read: impl Fn(&Value, &str) -> T + 'static,
    done: impl FnOnce(Vec<T>, &mut App) + 'static,
    cx: &mut App,
) {
    let answers = Rc::new(RefCell::new(Answers {
        given: providers.iter().map(|_| None).collect(),
        waiting: providers.len() + 1,
        done: Some(Box::new(done)),
    }));
    let read = Rc::new(read);
    for (at, provider) in providers.into_iter().enumerate() {
        let (answers, read) = (Rc::clone(&answers), Rc::clone(&read));
        let refused = Rc::clone(&answers);
        let answered = move |answer: Result<Value, String>, cx: &mut App| {
            let given = answer.ok().map(|answer| read(&answer, &provider.name));
            answers.borrow_mut().given[at] = given;
            settle(&answers, cx);
        };
        if ask_plugin(&provider.plugin, ask(), Box::new(answered), cx).is_err() {
            settle(&refused, cx);
        }
    }
    settle(&answers, cx);
}

fn settle<T>(answers: &RefCell<Answers<T>>, cx: &mut App) {
    let mut now = answers.borrow_mut();
    now.waiting -= 1;
    if now.waiting > 0 {
        return;
    }
    let given = std::mem::take(&mut now.given);
    let done = now.done.take();
    drop(now);
    if let Some(done) = done {
        done(given.into_iter().flatten().collect(), cx);
    }
}

/// Asks the plugins for completions at `place`; `trigger` is the character that was just typed.
pub fn complete_with_plugins(
    place: &EditorPlace,
    trigger: Option<&str>,
    done: impl FnOnce(Vec<Completion>, &mut App) + 'static,
    cx: &mut App,
) {
    let asked = providers(|manifest| completes(manifest, &place.field, trigger), cx);
    let request = place.request(trigger);
    let (length, caret) = (place.length(), place.offset);
    ask_all(
        asked,
        || Ask::Completion(request.clone()),
        move |answer, source| read_completions(answer, length, caret, source),
        |answers, cx| {
            let items = answers.into_iter().flatten();
            done(items.take(MAX_COMPLETIONS).collect(), cx);
        },
        cx,
    );
}

/// Asks the plugins about the text at `place`; the first plugin with an answer is shown.
pub fn hover_with_plugins(
    place: &EditorPlace,
    done: impl FnOnce(Option<HoverText>, &mut App) + 'static,
    cx: &mut App,
) {
    let asked = providers(|manifest| hovers(manifest, &place.field), cx);
    let request = place.request(None);
    let length = place.length();
    ask_all(
        asked,
        || Ask::Hover(request.clone()),
        move |answer, source| read_hover(answer, length, source),
        |answers, cx| done(answers.into_iter().flatten().next(), cx),
        cx,
    );
}
