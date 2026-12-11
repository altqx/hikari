use hikari_grammar::{GrammarFinding, HarperClient, utf16_to_byte};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-harper-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn find_harper_ls() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("HIKARI_HARPER_LS") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        let exe = if cfg!(windows) {
            "harper-ls.exe"
        } else {
            "harper-ls"
        };
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join(exe);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let dev_cache = Path::new("/home/altq/Work/harper31-cmakefetch.g3P1/harper-ls-3.1.0/harper-ls");
    if dev_cache.is_file() {
        return Some(dev_cache.to_path_buf());
    }
    if std::env::var_os("HIKARI_REQUIRE_HARPER_LS").is_some() {
        panic!("HIKARI_REQUIRE_HARPER_LS is set but harper-ls was not found");
    }
    None
}

#[derive(Default)]
struct SharedEvents {
    results: BTreeMap<u64, Vec<GrammarFinding>>,
    failures: Vec<String>,
}

struct Checker {
    dir: TempDir,
    client: HarperClient,
    events: Arc<(Mutex<SharedEvents>, Condvar)>,
}

impl Checker {
    fn new(tag: &str) -> Option<Self> {
        let program = find_harper_ls()?;
        let dir = TempDir::new(tag);
        let client = HarperClient::new(program, dir.0.clone());
        let events = Arc::new((Mutex::new(SharedEvents::default()), Condvar::new()));
        let ev_checked = Arc::clone(&events);
        client.set_checked_handler(move |ticket, findings| {
            let (lock, cv) = &*ev_checked;
            lock.lock().unwrap().results.insert(ticket, findings);
            cv.notify_all();
        });
        let ev_failed = Arc::clone(&events);
        client.set_failed_handler(move |msg| {
            let (lock, cv) = &*ev_failed;
            lock.lock().unwrap().failures.push(msg);
            cv.notify_all();
        });
        Some(Self {
            dir,
            client,
            events,
        })
    }

    fn wait_for(&self, mut pred: impl FnMut(&SharedEvents) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(30);
        let (lock, cv) = &*self.events;
        let mut guard = lock.lock().unwrap();
        while !pred(&guard) {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return false;
            }
            let (next, _) = cv
                .wait_timeout(guard, Duration::from_millis(50).min(rem))
                .unwrap();
            guard = next;
        }
        true
    }

    fn check(&self, text: &str) -> Option<Vec<GrammarFinding>> {
        let ticket = self.client.check(text);
        if !self.wait_for(|e| e.results.contains_key(&ticket) || !e.failures.is_empty()) {
            return None;
        }
        self.events.0.lock().unwrap().results.get(&ticket).cloned()
    }

    fn find<'a>(
        findings: &'a [GrammarFinding],
        text: &str,
        on: &str,
    ) -> Option<&'a GrammarFinding> {
        findings.iter().find(|f| {
            let Some(s) = utf16_to_byte(text, f.start) else {
                return false;
            };
            let Some(e) = utf16_to_byte(text, f.end) else {
                return false;
            };
            s <= e && &text[s..e] == on
        })
    }

    fn settings(linters: Value, dialect: &str) -> Map<String, Value> {
        let mut map = Map::new();
        map.insert("dialect".to_owned(), json!(dialect));
        map.insert("linters".to_owned(), linters);
        map
    }
}

// parity: HarperClientTest.StartsOnTheFirstCheckAndFindsGrammarWithReplacements
#[test]
fn starts_on_the_first_check_and_finds_grammar_with_replacements() {
    let Some(c) = Checker::new("first") else {
        return;
    };
    assert!(!c.client.running());
    assert_eq!(c.client.starts(), 0);
    let text = "Their going to the store, I has a apple.";
    let findings = c.check(text).expect("harper-ls returned findings");
    assert!(c.client.running());
    assert_eq!(c.client.starts(), 1);

    let article = Checker::find(&findings, text, "a").expect("AnA finding");
    assert_eq!(article.rule, "AnA");
    assert!(!article.message.is_empty());
    assert_eq!(article.suggestions, vec!["an"]);
    assert!(!article.word);

    let their = Checker::find(&findings, text, "Their").expect("TheirToTheyre finding");
    assert_eq!(their.rule, "TheirToTheyre");
    assert_eq!(their.suggestions, vec!["They're"]);
    assert!(Checker::find(&findings, text, "has").is_some());

    let clean = c.check("This sentence is fine.").unwrap();
    assert!(clean.is_empty());
    assert_eq!(c.client.starts(), 1);
}

// parity: HarperClientTest.PositionsAreUtf16AndSpellingFindingsAreWords
#[test]
fn positions_are_utf16_and_spelling_findings_are_words() {
    let Some(c) = Checker::new("utf16") else {
        return;
    };
    let text = "\u{1F600} I like the color of tomorow.";
    let findings = c.check(text).unwrap();
    let word = Checker::find(&findings, text, "tomorow").expect("SpellCheck finding");
    assert_eq!(word.rule, "SpellCheck");
    assert!(word.word);
    assert!(word.suggestions.iter().any(|s| s == "tomorrow"));
}

// parity: HarperClientTest.SettingsSwitchRulesAndTheDialectAndRestart
#[test]
fn settings_switch_rules_and_the_dialect_and_restart() {
    let Some(c) = Checker::new("settings") else {
        return;
    };
    let text = "I like the color of tomorow.";
    c.client.set_settings(Checker::settings(
        json!({ "SpellCheck": false }),
        "American",
    ));
    let findings = c.check(text).unwrap();
    assert!(Checker::find(&findings, text, "tomorow").is_none());

    c.client
        .set_settings(Checker::settings(json!({}), "British"));
    assert!(!c.client.running());
    let findings = c.check(text).unwrap();
    assert_eq!(c.client.starts(), 2);
    let colour = Checker::find(&findings, text, "color").expect("British dialect finding");
    assert!(colour.suggestions.iter().any(|s| s == "colour"));
}

// parity: HarperClientTest.WordsInTheUserDictionaryAreAccepted
#[test]
fn words_in_the_user_dictionary_are_accepted() {
    let Some(c) = Checker::new("userdict") else {
        return;
    };
    let dictionary = c.dir.0.join("harper-words.txt");
    fs::write(&dictionary, "Hikari\ntomorow\n").unwrap();
    let mut settings = Checker::settings(json!({}), "American");
    settings.insert(
        "userDictPath".to_owned(),
        Value::String(dictionary.to_string_lossy().into_owned()),
    );
    c.client.set_settings(settings);
    let text = "Hikari will be here tomorow.";
    let findings = c.check(text).unwrap();
    assert!(Checker::find(&findings, text, "tomorow").is_none());
    assert!(Checker::find(&findings, text, "Hikari").is_none());
}

// parity: HarperClientTest.CancelledChecksAreDroppedAndStopEndsTheProcess
#[test]
fn cancelled_checks_are_dropped_and_stop_ends_the_process() {
    let Some(c) = Checker::new("cancel") else {
        return;
    };
    let first = c.client.check("I has a apple.");
    c.client.cancel(first);
    let second = c.check("This is is a test.").unwrap();
    assert!(!second.is_empty());
    assert!(!c.events.0.lock().unwrap().results.contains_key(&first));
    c.client.stop();
    assert!(!c.client.running());
    assert!(c.events.0.lock().unwrap().failures.is_empty());
}

// parity: HarperClientTest.ChecksInFlightTogetherEachGetTheirFindings
#[test]
fn checks_in_flight_together_each_get_their_findings() {
    let Some(c) = Checker::new("inflight") else {
        return;
    };
    let mut sent = Vec::new();
    for i in 0..24 {
        let text = if i % 3 == 0 {
            "I has a apple."
        } else {
            "This line is fine."
        };
        sent.push((c.client.check(text), text));
    }
    assert!(c.wait_for(|e| e.results.len() == sent.len() || !e.failures.is_empty()));
    let ev = c.events.0.lock().unwrap();
    assert!(ev.failures.is_empty(), "{:?}", ev.failures);
    for (ticket, text) in &sent {
        let findings = ev.results.get(ticket).expect("result for ticket");
        assert_eq!(
            Checker::find(findings, text, "a").is_some(),
            text.starts_with("I has")
        );
    }
    assert_eq!(c.client.starts(), 1);
}

// parity: HarperClientTest.ThirtyTextsAreOpenTogetherAndEachGetsItsFindings
#[test]
fn thirty_texts_are_open_together_and_each_gets_its_findings() {
    let Some(c) = Checker::new("thirty") else {
        return;
    };
    let mut sent = Vec::new();
    for i in 0..30 {
        let text = if i % 2 == 1 {
            format!("I has a apple, and this is is line {i}.")
        } else {
            format!("This line {i} is fine.")
        };
        let ticket = c.client.check(text.clone());
        sent.push((ticket, text));
    }
    let mut most_open = 0usize;
    let client_ref = &c.client;
    assert!(c.wait_for(|e| {
        most_open = most_open.max(client_ref.open_texts());
        e.results.len() == sent.len() || !e.failures.is_empty()
    }));
    let ev = c.events.0.lock().unwrap();
    assert!(ev.failures.is_empty(), "{:?}", ev.failures);
    assert!(most_open > 0);
    for (ticket, text) in &sent {
        let findings = ev.results.get(ticket).expect("result for ticket");
        assert_eq!(
            Checker::find(findings, text, "a").is_some(),
            text.starts_with("I has")
        );
    }
    assert_eq!(c.client.open_texts(), 0);
}

// parity: HarperClientTest.ChecksSentWhileOthersRunAllEnd
#[test]
fn checks_sent_while_others_run_all_end() {
    let Some(program) = find_harper_ls() else {
        return;
    };
    let dir = TempDir::new("stream");
    let client = HarperClient::new(program, dir.0.clone());
    let done = Arc::new((
        Mutex::new((0usize, 0usize, Vec::<String>::new())),
        Condvar::new(),
    ));

    let client_cb = client.clone();
    let done_cb = Arc::clone(&done);
    client.set_checked_handler(move |_ticket, _findings| {
        let next_to_send = {
            let (lock, cv) = &*done_cb;
            let mut guard = lock.lock().unwrap();
            guard.0 += 1;
            let send = if guard.1 < 80 {
                let idx = guard.1;
                guard.1 += 1;
                Some(idx)
            } else {
                None
            };
            cv.notify_all();
            send
        };
        if let Some(idx) = next_to_send {
            let text = if idx % 5 == 0 {
                "I has a apple."
            } else {
                "This line is fine."
            };
            client_cb.check(text);
        }
    });
    let done_fail = Arc::clone(&done);
    client.set_failed_handler(move |msg| {
        let (lock, cv) = &*done_fail;
        lock.lock().unwrap().2.push(msg);
        cv.notify_all();
    });

    {
        done.0.lock().unwrap().1 = 4;
    }
    for i in 0..4 {
        let text = if i % 5 == 0 {
            "I has a apple."
        } else {
            "This line is fine."
        };
        client.check(text);
    }

    let deadline = Instant::now() + Duration::from_secs(30);
    let (lock, cv) = &*done;
    let mut guard = lock.lock().unwrap();
    while guard.0 < 80 && guard.2.is_empty() {
        let rem = deadline.saturating_duration_since(Instant::now());
        assert!(!rem.is_zero(), "timed out at {} of 80", guard.0);
        let (next, _) = cv.wait_timeout(guard, rem).unwrap();
        guard = next;
    }
    assert_eq!(guard.0, 80);
    assert!(guard.2.is_empty(), "{:?}", guard.2);
    drop(guard);
    client.stop();
}

// parity: HarperClientTest.ChecksCancelledTogetherLetTheNextEnd
#[test]
fn checks_cancelled_together_let_the_next_end() {
    let Some(program) = find_harper_ls() else {
        return;
    };
    let dir = TempDir::new("cancel-wave");
    let client = HarperClient::new(program, dir.0.clone());

    #[derive(Default)]
    struct Wave {
        waiting: Vec<u64>,
        cancelled: BTreeSet<u64>,
        results: BTreeSet<u64>,
        ended: usize,
        failures: Vec<String>,
    }

    let state = Arc::new((Mutex::new(Wave::default()), Condvar::new()));
    let send_wave = |c: &HarperClient, st: &Arc<(Mutex<Wave>, Condvar)>| {
        let mut tickets = Vec::with_capacity(4);
        for i in 0..4 {
            let text = if i % 2 == 1 {
                "I has a apple."
            } else {
                "This line is fine."
            };
            tickets.push(c.check(text));
        }
        st.0.lock().unwrap().waiting.extend(tickets);
    };

    let client_cb = client.clone();
    let state_cb = Arc::clone(&state);
    client.set_checked_handler(move |ticket, _| {
        let to_cancel = {
            let (lock, cv) = &*state_cb;
            let mut guard = lock.lock().unwrap();
            guard.results.insert(ticket);
            guard.waiting.retain(|&t| t != ticket);
            guard.ended += 1;
            let should_wave = guard.ended < 20;
            let cancel_list = if should_wave {
                let drained = std::mem::take(&mut guard.waiting);
                for &t in &drained {
                    guard.cancelled.insert(t);
                }
                Some(drained)
            } else {
                None
            };
            cv.notify_all();
            cancel_list
        };
        if let Some(cancel_list) = to_cancel {
            for t in cancel_list {
                client_cb.cancel(t);
            }
            let mut tickets = Vec::with_capacity(4);
            for i in 0..4 {
                let text = if i % 2 == 1 {
                    "I has a apple."
                } else {
                    "This line is fine."
                };
                tickets.push(client_cb.check(text));
            }
            state_cb.0.lock().unwrap().waiting.extend(tickets);
        }
    });
    let state_fail = Arc::clone(&state);
    client.set_failed_handler(move |msg| {
        let (lock, cv) = &*state_fail;
        lock.lock().unwrap().failures.push(msg);
        cv.notify_all();
    });

    send_wave(&client, &state);
    let deadline = Instant::now() + Duration::from_secs(30);
    let (lock, cv) = &*state;
    let mut guard = lock.lock().unwrap();
    while guard.ended < 20 && guard.failures.is_empty() {
        let rem = deadline.saturating_duration_since(Instant::now());
        assert!(!rem.is_zero(), "timed out at {} of 20", guard.ended);
        let (next, _) = cv.wait_timeout(guard, rem).unwrap();
        guard = next;
    }
    assert!(guard.ended >= 20);
    assert!(guard.failures.is_empty(), "{:?}", guard.failures);
    for ticket in &guard.cancelled {
        assert!(
            !guard.results.contains(ticket),
            "cancelled ticket {ticket} produced a result"
        );
    }
    drop(guard);
    client.stop();
}

// parity: HarperClientTest.AMissingProgramFailsTheCheck
#[test]
fn a_missing_program_fails_the_check() {
    let client = HarperClient::new(PathBuf::from("/no/such/harper-ls"), PathBuf::new());
    let failures = Arc::new((Mutex::new(Vec::<String>::new()), Condvar::new()));
    let fail_cb = Arc::clone(&failures);
    client.set_failed_handler(move |msg| {
        let (lock, cv) = &*fail_cb;
        lock.lock().unwrap().push(msg);
        cv.notify_all();
    });
    client.check("text");
    let deadline = Instant::now() + Duration::from_secs(5);
    let (lock, cv) = &*failures;
    let mut guard = lock.lock().unwrap();
    while guard.is_empty() {
        let rem = deadline.saturating_duration_since(Instant::now());
        assert!(!rem.is_zero(), "expected failure callback");
        let (next, _) = cv.wait_timeout(guard, rem).unwrap();
        guard = next;
    }
    assert!(!guard.is_empty());
    assert!(!client.running());
}

#[test]
fn drop_stops_and_reaps_child_process() {
    let Some(c) = Checker::new("drop-reaps") else {
        return;
    };
    let ticket = c.client.check("I has a apple.");
    assert!(c.wait_for(|e| e.results.contains_key(&ticket) || !e.failures.is_empty()));
    let pid = c.client.child_pid().expect("running harper-ls pid");
    drop(c);
    #[cfg(target_os = "linux")]
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "harper-ls pid {pid} leaked after HarperClient drop"
    );
    #[cfg(not(target_os = "linux"))]
    let _ = pid;
}
