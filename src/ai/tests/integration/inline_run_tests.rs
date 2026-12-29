use hikari_ai::ApiCaller;
use hikari_ai::inline::{Action, Ask, Neighbours, Outcome, Prepared, prepare};
use hikari_ai::inline_run::*;
use hikari_ai::providers::{
    Config, ConfigStore, KeyError, KeyStore, Model, ModelRef, Preset, Price, Providers, Role,
    preset_provider,
};
use hikari_ai::requests::AiRequests;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_subtitle::Line;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct MemConfig(Config);
impl ConfigStore for MemConfig {
    fn load(&self) -> Config {
        self.0.clone()
    }
    fn save(&mut self, config: &Config) -> bool {
        self.0 = config.clone();
        true
    }
}

#[derive(Default)]
struct MemKeys(HashMap<String, String>);
impl KeyStore for MemKeys {
    fn read(&mut self, id: &str) -> Result<String, KeyError> {
        self.0.get(id).cloned().ok_or(KeyError::NotFound)
    }
    fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
        self.0.insert(id.to_owned(), key.to_owned());
        Ok(())
    }
    fn remove(&mut self, id: &str) -> Result<(), KeyError> {
        self.0.remove(id);
        Ok(())
    }
}

type SharedProviders = Arc<Mutex<Providers<MemConfig, MemKeys>>>;
type SharedRequests = Arc<AiRequests<MemConfig, MemKeys>>;

fn make_setup(
    tag: &str,
    model_id: &str,
    price: Option<Price>,
) -> (AiSidecarHost, SharedProviders, SharedRequests, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "hikari-inline-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let providers = Arc::new(Mutex::new(Providers::new(
        MemConfig::default(),
        MemKeys::default(),
    )));
    let mut p = preset_provider(Preset::OpenAI, "oa", "OpenAI");
    p.models = vec![Model {
        id: model_id.to_owned(),
        name: model_id.to_owned(),
        price,
        ..Model::default()
    }];
    providers.lock().unwrap().add(p, "sk-inline").unwrap();
    let opts = SidecarOptions {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        working_directory: Some(dir.clone()),
        ..SidecarOptions::default()
    };
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    let weak = host.weak();
    let reqs = Arc::new(AiRequests::new(
        Arc::clone(&providers),
        Arc::new(move || Some(weak.clone())),
    ));
    (host, providers, reqs, dir)
}

fn prep(text: &str) -> Prepared {
    let line = Line {
        text: text.as_bytes().to_vec(),
        ..Line::default()
    };
    prepare(
        &Ask {
            action: Action::Translate,
            language: "French".to_owned(),
            ..Ask::default()
        },
        &line,
        &Neighbours::default(),
        None,
    )
}

#[test]
fn inline_request_carries_no_tools_and_only_prepared_text() {
    let p = prep("{\\i1}hello{\\i0} world");
    let req = inline_request(&p);
    assert!(req.get("tools").is_none());
    assert_eq!(req["system"], json!(p.system));
    assert_eq!(req["messages"][0]["parts"][0]["text"], json!(p.user));
    assert_eq!(req["maxOutputTokens"], json!(1024));
}

#[test]
fn inline_run_each_line_is_its_own_request_and_keeps_tags() {
    let (host, providers, reqs, dir) = make_setup(
        "tags",
        "inline-upper",
        Some(Price {
            input: 1.0,
            output: 2.0,
            ..Price::default()
        }),
    );
    let results = Arc::new(Mutex::new(Vec::new()));
    let results_c = Arc::clone(&results);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = InlineRun::new(
        Role::Translator,
        vec![
            InlineJob {
                key: 1,
                prepared: prep("{\\i1}hello{\\i0}"),
            },
            InlineJob {
                key: 2,
                prepared: prep("hi {\\b1}there{\\b0}"),
            },
        ],
        InlineWiring {
            requests: Some(reqs),
            config: Some(Arc::new(move || {
                Some(p_cfg.lock().unwrap().config().clone())
            })),
            lines_done: Some(Arc::new(move |b| {
                results_c.lock().unwrap().extend_from_slice(b)
            })),
            finished: Some(Arc::new(move |end| {
                let _ = tx.send(end);
            })),
            ..InlineWiring::default()
        },
    );
    run.start();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        InlineEnd::Done
    );
    let got = results.lock().unwrap();
    assert_eq!(got.len(), 2);
    let r1 = got.iter().find(|r| r.key == 1).unwrap();
    assert_eq!(r1.answer.outcome, Outcome::Changed);
    assert!(r1.answer.text.starts_with("{\\i1}"));
    assert!(r1.answer.text.ends_with("{\\i0}"));
    assert!(run.cost_known());
    assert!(run.cost() > 0.0);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inline_run_without_model_nothing_sent() {
    let (tx, rx) = std::sync::mpsc::channel();
    let run: InlineRun<MemConfig, MemKeys> = InlineRun::new(
        Role::Translator,
        vec![InlineJob {
            key: 1,
            prepared: prep("hello"),
        }],
        InlineWiring {
            config: Some(Arc::new(|| Some(Config::default()))),
            finished: Some(Arc::new(move |end| {
                let _ = tx.send(end);
            })),
            ..InlineWiring::default()
        },
    );
    run.start();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        InlineEnd::NoModel
    );
}

#[test]
fn inline_run_with_no_sidecar_fails_every_line_of_a_large_selection() {
    const LINES: u64 = 20_000;
    let providers = Arc::new(Mutex::new(Providers::new(
        MemConfig::default(),
        MemKeys::default(),
    )));
    let mut provider = preset_provider(Preset::OpenAI, "oa", "OpenAI");
    provider.models = vec![Model {
        id: "m".to_owned(),
        ..Model::default()
    }];
    providers
        .lock()
        .unwrap()
        .add(provider, "sk-inline")
        .unwrap();
    let config = providers.lock().unwrap().config().clone();
    let prepared = prep("hello");
    let jobs = (1..=LINES).map(|key| InlineJob {
        key,
        prepared: prepared.clone(),
    });
    let failed = Arc::new(Mutex::new(Vec::new()));
    let ended = Arc::new(Mutex::new(None));
    let (failed_c, ended_c) = (Arc::clone(&failed), Arc::clone(&ended));
    let run = InlineRun::new(
        Role::Translator,
        jobs.collect(),
        InlineWiring {
            requests: Some(Arc::new(AiRequests::new(providers, Arc::new(|| None)))),
            config: Some(Arc::new(move || Some(config.clone()))),
            lines_done: Some(Arc::new(move |lines| {
                let failed = lines.iter().filter(|line| line.error.is_some());
                failed_c.lock().unwrap().extend(failed.map(|line| line.key));
            })),
            finished: Some(Arc::new(move |end| *ended_c.lock().unwrap() = Some(end))),
            ..InlineWiring::default()
        },
    );
    run.start();
    assert_eq!(*ended.lock().unwrap(), Some(InlineEnd::Done));
    assert!(failed.lock().unwrap().iter().copied().eq(1..=LINES));
}

#[test]
fn translation_pipeline_handles_large_batch_and_dropped_keys() {
    let (host, providers, reqs, dir) = make_setup("pipe-large", "inline-upper", None);
    let jobs: Vec<TranslationJob> = (1..=500)
        .map(|k| TranslationJob {
            key: k,
            prepared: prep(&format!("line {k}")),
            start_ms: (k as i64) * 1000,
            end_ms: (k as i64) * 1000 + 900,
            actor: String::new(),
        })
        .collect();
    let results = Arc::new(Mutex::new(Vec::new()));
    let results_c = Arc::clone(&results);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = TranslationRun::new(
        jobs,
        TranslationWiring {
            lines: InlineWiring {
                requests: Some(reqs),
                config: Some(Arc::new(move || {
                    Some(p_cfg.lock().unwrap().config().clone())
                })),
                lines_done: Some(Arc::new(move |b| {
                    results_c.lock().unwrap().extend_from_slice(b)
                })),
                finished: Some(Arc::new(move |end| {
                    let _ = tx.send(end);
                })),
                ..InlineWiring::default()
            },
            document: None,
            before: Vec::new(),
            translator: Some(ModelRef::new("oa", "inline-upper")),
            reviewer: None,
            target_language: "French".to_owned(),
            source_language: String::new(),
            progressed: None,
            project_changed: None,
        },
    );
    run.drop_line(10);
    run.drop_line(250);
    run.start();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        InlineEnd::Done
    );
    let got = results.lock().unwrap();
    assert_eq!(got.len(), 498);
    assert!(got.iter().all(|r| r.key != 10 && r.key != 250));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
