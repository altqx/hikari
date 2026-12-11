#![forbid(unsafe_code)]

use hikari_ai::ApiCaller;
use hikari_ai::inline::{Action, Ask, Neighbours, Outcome, Prepared, prepare};
use hikari_ai::inline_run::*;
use hikari_ai::providers::{
    Config, ConfigStore, ErrorKind, KeyError, KeyStore, Model, ModelRef, Preset, Price, Providers,
    Role, preset_provider,
};
use hikari_ai::requests::AiRequests;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_subtitle::Line;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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

// parity: InlineRequest.CarriesNoToolsAndOnlyThePreparedText
#[test]
fn inline_request_carries_no_tools_and_only_prepared_text() {
    let p = prep("{\\i1}hello{\\i0} world");
    let req = inline_request(&p);
    assert!(req.get("tools").is_none());
    assert_eq!(req["system"], json!(p.system));
    assert_eq!(req["messages"][0]["parts"][0]["text"], json!(p.user));
    assert_eq!(req["maxOutputTokens"], json!(1024));
}

// parity: InlineRunTest.EachLineIsItsOwnRequestAndKeepsItsTags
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
            line_done: Some(Arc::new(move |r| results_c.lock().unwrap().push(r.clone()))),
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

// parity: InlineRunTest.AnAnswerThatDropsATagIsntUsed
#[test]
fn inline_run_dropped_tag_answer_not_used() {
    let (host, providers, reqs, dir) = make_setup("droptag", "inline-drop-tag", None);
    let results = Arc::new(Mutex::new(Vec::new()));
    let results_c = Arc::clone(&results);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = InlineRun::new(
        Role::Translator,
        vec![InlineJob {
            key: 1,
            prepared: prep("hello {\\i1}mid{\\i0} world"),
        }],
        InlineWiring {
            requests: Some(reqs),
            config: Some(Arc::new(move || {
                Some(p_cfg.lock().unwrap().config().clone())
            })),
            line_done: Some(Arc::new(move |r| results_c.lock().unwrap().push(r.clone()))),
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
    assert_eq!(got[0].answer.outcome, Outcome::DroppedTag);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: InlineRunTest.AFailedRequestFailsOnlyItsLine
#[test]
fn inline_run_failed_request_fails_only_its_line() {
    let (host, providers, reqs, dir) = make_setup("fail-one", "inline-fail-second", None);
    let results = Arc::new(Mutex::new(Vec::new()));
    let results_c = Arc::clone(&results);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = InlineRun::new(
        Role::Translator,
        vec![
            InlineJob {
                key: 1,
                prepared: prep("ok line"),
            },
            InlineJob {
                key: 2,
                prepared: prep("please FAIL this"),
            },
            InlineJob {
                key: 3,
                prepared: prep("also ok"),
            },
        ],
        InlineWiring {
            requests: Some(reqs),
            config: Some(Arc::new(move || {
                Some(p_cfg.lock().unwrap().config().clone())
            })),
            line_done: Some(Arc::new(move |r| results_c.lock().unwrap().push(r.clone()))),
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
    assert_eq!(got.len(), 3);
    assert!(got.iter().find(|r| r.key == 1).unwrap().error.is_none());
    assert_eq!(
        got.iter()
            .find(|r| r.key == 2)
            .unwrap()
            .error
            .as_ref()
            .unwrap()
            .kind,
        ErrorKind::RateLimited
    );
    assert!(got.iter().find(|r| r.key == 3).unwrap().error.is_none());
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: InlineRunTest.StopCancelsTheRunningRequestsAndSendsNoMore
#[test]
fn inline_run_stop_cancels_running_and_sends_no_more() {
    let (host, providers, reqs, dir) = make_setup("stop", "hang", None);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = InlineRun::new(
        Role::Translator,
        (1..=6)
            .map(|k| InlineJob {
                key: k,
                prepared: prep("line"),
            })
            .collect(),
        InlineWiring {
            requests: Some(reqs),
            config: Some(Arc::new(move || {
                Some(p_cfg.lock().unwrap().config().clone())
            })),
            finished: Some(Arc::new(move |end| {
                let _ = tx.send(end);
            })),
            parallel: 2,
            ..InlineWiring::default()
        },
    );
    run.start();
    std::thread::sleep(Duration::from_millis(60));
    run.stop();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        InlineEnd::Stopped
    );
    assert!(!run.running());
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: InlineRunTest.TheDailyCapStopsTheRun
#[test]
fn inline_run_daily_cap_stops_run() {
    let (host, providers, reqs, dir) = make_setup(
        "cap",
        "inline-upper",
        Some(Price {
            input: 100.0,
            output: 100.0,
            ..Price::default()
        }),
    );
    let capped = Arc::new(AtomicBool::new(false));
    let cap_read = Arc::clone(&capped);
    let cap_write = Arc::clone(&capped);
    let delivered = Arc::new(AtomicUsize::new(0));
    let delivered_c = Arc::clone(&delivered);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = InlineRun::new(
        Role::Translator,
        (1..=5)
            .map(|k| InlineJob {
                key: k,
                prepared: prep("line"),
            })
            .collect(),
        InlineWiring {
            requests: Some(reqs),
            config: Some(Arc::new(move || {
                Some(p_cfg.lock().unwrap().config().clone())
            })),
            spend: Some(Arc::new(move |_| cap_write.store(true, Ordering::SeqCst))),
            over_daily_cap: Some(Arc::new(move || cap_read.load(Ordering::SeqCst))),
            line_done: Some(Arc::new(move |_| {
                delivered_c.fetch_add(1, Ordering::SeqCst);
            })),
            finished: Some(Arc::new(move |end| {
                let _ = tx.send(end);
            })),
            parallel: 1,
            ..InlineWiring::default()
        },
    );
    run.start();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        InlineEnd::DailyCap
    );
    assert_eq!(delivered.load(Ordering::SeqCst), 1);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: InlineRunTest.ADroppedLineIsNotSent
#[test]
fn inline_run_dropped_line_is_not_sent() {
    let (host, providers, reqs, dir) = make_setup("drop-line", "inline-upper", None);
    let keys_done = Arc::new(Mutex::new(Vec::new()));
    let keys_c = Arc::clone(&keys_done);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = InlineRun::new(
        Role::Translator,
        vec![
            InlineJob {
                key: 1,
                prepared: prep("a"),
            },
            InlineJob {
                key: 2,
                prepared: prep("b"),
            },
        ],
        InlineWiring {
            requests: Some(reqs),
            config: Some(Arc::new(move || {
                Some(p_cfg.lock().unwrap().config().clone())
            })),
            line_done: Some(Arc::new(move |r| keys_c.lock().unwrap().push(r.key))),
            finished: Some(Arc::new(move |end| {
                let _ = tx.send(end);
            })),
            parallel: 1,
            ..InlineWiring::default()
        },
    );
    run.drop_line(2);
    run.start();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        InlineEnd::Done
    );
    assert_eq!(*keys_done.lock().unwrap(), vec![1]);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: InlineRunTest.WithoutAModelNothingIsSent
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

// parity: InlineRunTest.AModelWithoutAPriceMarksTheCostUnknown
#[test]
fn inline_run_model_without_price_marks_cost_unknown() {
    let (host, providers, reqs, dir) = make_setup("noprice", "inline-upper", None);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = InlineRun::new(
        Role::Translator,
        vec![InlineJob {
            key: 1,
            prepared: prep("hello"),
        }],
        InlineWiring {
            requests: Some(reqs),
            config: Some(Arc::new(move || {
                Some(p_cfg.lock().unwrap().config().clone())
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
    assert!(!run.cost_known());
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: InlineRunTest.ThePipelineSendsEveryLineMaskedInOneRequestAndTagsComeBack
#[test]
fn translation_pipeline_sends_masked_and_restores_tags() {
    let (host, providers, reqs, dir) = make_setup("pipe-tags", "inline-upper", None);
    let results = Arc::new(Mutex::new(Vec::new()));
    let results_c = Arc::clone(&results);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = TranslationRun::new(
        vec![
            TranslationJob {
                key: 10,
                prepared: prep("{\\i1}hello{\\i0}"),
                start_ms: 0,
                end_ms: 900,
                actor: String::new(),
                style: "Default".to_owned(),
            },
            TranslationJob {
                key: 20,
                prepared: prep("hi {\\b1}mid{\\b0} end"),
                start_ms: 1000,
                end_ms: 1900,
                actor: String::new(),
                style: "Default".to_owned(),
            },
        ],
        TranslationWiring {
            lines: InlineWiring {
                requests: Some(reqs),
                config: Some(Arc::new(move || {
                    Some(p_cfg.lock().unwrap().config().clone())
                })),
                lines_done: Some(Arc::new(move |batch| {
                    results_c.lock().unwrap().extend_from_slice(batch)
                })),
                finished: Some(Arc::new(move |end| {
                    let _ = tx.send(end);
                })),
                ..InlineWiring::default()
            },
            translator: Some(ModelRef::new("oa", "inline-upper")),
            reviewer: None,
            target_language: "French".to_owned(),
            source_language: String::new(),
            progressed: None,
            project_changed: None,
        },
    );
    run.start();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        InlineEnd::Done
    );
    let got = results.lock().unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].answer.text, "{\\i1}HELLO{\\i0}");
    assert_eq!(got[1].answer.text, "HI {\\b1}MID{\\b0} END");
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: InlineRunTest.ThePipelineSendsTheSourceLanguageWhenOneIsSet
#[test]
fn translation_pipeline_sends_source_language() {
    let (host, providers, reqs, dir) = make_setup("pipe-src", "inline-upper", None);
    let results = Arc::new(Mutex::new(Vec::new()));
    let results_c = Arc::clone(&results);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = TranslationRun::new(
        vec![TranslationJob {
            key: 1,
            prepared: prep("hello"),
            start_ms: 0,
            end_ms: 900,
            actor: String::new(),
            style: "Default".to_owned(),
        }],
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
            translator: Some(ModelRef::new("oa", "inline-upper")),
            reviewer: None,
            target_language: "English".to_owned(),
            source_language: "Japanese".to_owned(),
            progressed: None,
            project_changed: None,
        },
    );
    run.start();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        InlineEnd::Done
    );
    assert!(
        results.lock().unwrap()[0]
            .answer
            .text
            .contains("[Japanese]")
    );
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: InlineRunTest.StoppingThePipelineCancelsItsOneRequest
#[test]
fn translation_pipeline_stop_cancels_request() {
    let (host, providers, reqs, dir) = make_setup("pipe-stop", "hang", None);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = TranslationRun::new(
        vec![TranslationJob {
            key: 1,
            prepared: prep("hello"),
            start_ms: 0,
            end_ms: 900,
            actor: String::new(),
            style: "Default".to_owned(),
        }],
        TranslationWiring {
            lines: InlineWiring {
                requests: Some(reqs),
                config: Some(Arc::new(move || {
                    Some(p_cfg.lock().unwrap().config().clone())
                })),
                finished: Some(Arc::new(move |end| {
                    let _ = tx.send(end);
                })),
                ..InlineWiring::default()
            },
            translator: Some(ModelRef::new("oa", "hang")),
            reviewer: None,
            target_language: "French".to_owned(),
            source_language: String::new(),
            progressed: None,
            project_changed: None,
        },
    );
    run.start();
    std::thread::sleep(Duration::from_millis(60));
    run.stop();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        InlineEnd::Stopped
    );
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: InlineRunTest.ThePipelineWithoutATranslatorModelEndsAtOnce
#[test]
fn translation_pipeline_without_translator_model_ends_at_once() {
    let (tx, rx) = std::sync::mpsc::channel();
    let run: TranslationRun<MemConfig, MemKeys> = TranslationRun::new(
        vec![TranslationJob {
            key: 1,
            prepared: prep("hello"),
            start_ms: 0,
            end_ms: 900,
            actor: String::new(),
            style: "Default".to_owned(),
        }],
        TranslationWiring {
            lines: InlineWiring {
                finished: Some(Arc::new(move |end| {
                    let _ = tx.send(end);
                })),
                ..InlineWiring::default()
            },
            translator: None,
            reviewer: None,
            target_language: "French".to_owned(),
            source_language: String::new(),
            progressed: None,
            project_changed: None,
        },
    );
    run.start();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        InlineEnd::NoModel
    );
}

// parity: InlineRunTest.ThePipelineHandlesLargeBatchAndDroppedKeys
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
            style: "Default".to_owned(),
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

// parity: InlineRunTest.ThePipelinePrefersBatchLinesDoneCallback
#[test]
fn translation_pipeline_prefers_batch_lines_done_callback() {
    let (host, providers, reqs, dir) = make_setup("pipe-batch-cb", "inline-upper", None);
    let single_calls = Arc::new(AtomicUsize::new(0));
    let single_c = Arc::clone(&single_calls);
    let batch_calls = Arc::new(AtomicUsize::new(0));
    let batch_c = Arc::clone(&batch_calls);
    let (tx, rx) = std::sync::mpsc::channel();
    let p_cfg = Arc::clone(&providers);
    let run = TranslationRun::new(
        (1..=10)
            .map(|k| TranslationJob {
                key: k,
                prepared: prep("hello"),
                start_ms: 0,
                end_ms: 900,
                actor: String::new(),
                style: "Default".to_owned(),
            })
            .collect(),
        TranslationWiring {
            lines: InlineWiring {
                requests: Some(reqs),
                config: Some(Arc::new(move || {
                    Some(p_cfg.lock().unwrap().config().clone())
                })),
                line_done: Some(Arc::new(move |_| {
                    single_c.fetch_add(1, Ordering::SeqCst);
                })),
                lines_done: Some(Arc::new(move |b| {
                    assert_eq!(b.len(), 10);
                    batch_c.fetch_add(1, Ordering::SeqCst);
                })),
                finished: Some(Arc::new(move |end| {
                    let _ = tx.send(end);
                })),
                ..InlineWiring::default()
            },
            translator: Some(ModelRef::new("oa", "inline-upper")),
            reviewer: None,
            target_language: "French".to_owned(),
            source_language: String::new(),
            progressed: None,
            project_changed: None,
        },
    );
    run.start();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        InlineEnd::Done
    );
    assert_eq!(batch_calls.load(Ordering::SeqCst), 1);
    assert_eq!(single_calls.load(Ordering::SeqCst), 0);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
