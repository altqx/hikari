mod karaoke_support;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, LuaScriptHost, RunOutcome, ScriptHostEvent, ScriptHostState,
    apply_macro_result, snapshot_for_macro,
};
use hikari_document::{DocumentSession, DraftChange, Selection, SubtitleDocument};
use hikari_lua_protocol::{HostService, HostServiceReply, HostServiceRequest};
use hikari_subtitle::LineId;
use karaoke_support::{
    corpus_dir, encode_ass_text, fake_measure_reply, helper_path, include_dir, load_ass_file,
    load_ass_text, without_karaoke_marks,
};
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const APPLY: &str = "Apply karaoke template";
const SELECTED: &str = "Apply karaoke template to selected lines";
const UPSTREAM_KARAOK_APPLY: &str = "Apply karaoke template (modded with furigana)";
const UPSTREAM_KARAOK_NO_FURI: &str = "Apply karaoke template (modded)";
const FIRST_T1A: &str = "{\\k32}ha{\\k28}ru{\\k0} {\\k41}no{\\k0} {\\k25}ka{\\k30}ze{\\k0} {\\k45}ga{\\k0} {\\k22}fu{\\k60}ku";

const CHAR_TEMPLATE_DOC: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,template char,{\\pos($x,$y)}\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,karaoke,{\\k20}ka{\\k20}ra{\\k20}o{\\k20}ke\nDialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,karaoke,{\\k20}ka{\\k20}ra{\\k20}ka{\\k20}ra\n";

fn pristine_script() -> String {
    corpus_dir()
        .join("kara-templater-aegisub-3.2.2.lua")
        .to_string_lossy()
        .into_owned()
}

fn oracle_script() -> String {
    corpus_dir()
        .join("kara-templater-hikari.lua")
        .to_string_lossy()
        .into_owned()
}

fn karaok_dir() -> PathBuf {
    corpus_dir().join("karaok")
}

fn karaskel_dir() -> PathBuf {
    corpus_dir().join("karaskel")
}

fn upstream_karaok() -> String {
    karaok_dir()
        .join("kara-templater-karaok.lua")
        .to_string_lossy()
        .into_owned()
}

fn includes_for(script: &str) -> String {
    let shipped = include_dir();
    if script == upstream_karaok() {
        format!("{shipped}\n{}", karaok_dir().join("include").display())
    } else {
        shipped
    }
}

fn list_corpus(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.ends_with(".ass") && !name.ends_with(".out.ass")).then_some(name)
        })
        .collect();
    out.sort();
    out
}

fn golden_of(document: &Path) -> String {
    let stem = document.file_stem().unwrap().to_string_lossy();
    let path = document.parent().unwrap().join(format!("{stem}.out.ass"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn edited_corpus(rel: &str, edits: &[(&str, &str)]) -> String {
    let path = corpus_dir().join(rel);
    let mut text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    for &(from, to) in edits {
        let at = text
            .find(from)
            .unwrap_or_else(|| panic!("missing `{from}` in {rel}"));
        text.replace_range(at..at + from.len(), to);
    }
    text
}

fn saved(session: &DocumentSession) -> String {
    encode_ass_text(&without_karaoke_marks(session.document()))
}

fn line_with_text(doc: &SubtitleDocument, text: &str, effect: &str) -> Option<LineId> {
    doc.lines()
        .find(|l| l.text == text.as_bytes() && l.effect == effect.as_bytes())
        .map(|l| l.id)
}

fn select(session: &mut DocumentSession, lines: &[LineId]) {
    session.set_selection(Selection {
        active: lines.first().copied(),
        selected: lines.iter().copied().collect(),
        ..Selection::default()
    });
}

fn edit_text(session: &mut DocumentSession, line: LineId, text: &str) -> bool {
    select(session, &[line]);
    session.edit_draft_text(line, text.as_bytes().to_vec()) && session.commit_draft()
}

fn strings_of(val: Option<&JsonValue>) -> Vec<String> {
    val.and_then(JsonValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(JsonValue::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

type AnswerFn = Arc<dyn Fn(&HostServiceRequest) -> HostServiceReply + Send + Sync>;

struct KtHarness {
    answer: AnswerFn,
    asked: Arc<Mutex<HashMap<HostService, usize>>>,
    log: String,
    report: JsonValue,
}

impl KtHarness {
    fn new() -> Self {
        Self {
            answer: Arc::new(fake_measure_reply),
            asked: Arc::new(Mutex::new(HashMap::new())),
            log: String::new(),
            report: JsonValue::Null,
        }
    }

    fn clear_asked(&self) {
        self.asked.lock().unwrap().clear();
    }

    fn asked_count(&self, svc: HostService) -> usize {
        self.asked.lock().unwrap().get(&svc).copied().unwrap_or(0)
    }

    fn load_host(&self, script: &str) -> (LuaScriptHost, Arc<Mutex<String>>) {
        let host = LuaScriptHost::new(helper_path(), script, includes_for(script), 3);
        let asked = self.asked.clone();
        let answer = self.answer.clone();
        host.set_service_handler(Some(Arc::new(move |r, reply| {
            *asked.lock().unwrap().entry(r.service).or_default() += 1;
            reply(answer(&r));
        })));
        let log = Arc::new(Mutex::new(String::new()));
        let log_ref = log.clone();
        host.set_listener(Arc::new(move |ev| {
            if let ScriptHostEvent::Logged { text, .. } = ev {
                log_ref.lock().unwrap().push_str(&text);
            }
        }));
        host.load();
        host.wait_loaded(Duration::from_secs(10));
        (host, log)
    }

    fn macro_index(host: &LuaScriptHost, name: &str) -> i32 {
        host.info()
            .macros
            .iter()
            .position(|m| m.name == name)
            .unwrap_or_else(|| panic!("no macro `{name}`")) as i32
    }

    fn apply(&mut self, session: &mut DocumentSession, script: &str, macro_name: &str) -> bool {
        let (host, log) = self.load_host(script);
        assert_eq!(
            host.state(),
            ScriptHostState::Ready,
            "{}",
            host.last_error()
        );
        let snapshot = snapshot_for_macro(session).expect("snapshot");
        let idx = Self::macro_index(&host, macro_name);
        if !host.run(idx, &snapshot, false) {
            return false;
        }
        let Some((outcome, msg)) = host.wait_finished(Duration::from_secs(50)) else {
            panic!("run did not finish");
        };
        self.log = log.lock().unwrap().clone();
        assert_eq!(outcome, RunOutcome::Ok, "{msg}\n{}", self.log);
        let res = host.last_result().expect("last result");
        self.report = if res.report.is_empty() {
            JsonValue::Null
        } else {
            serde_json::from_str(&res.report).unwrap_or(JsonValue::Null)
        };
        apply_macro_result(session, &snapshot, &res, macro_name, "").is_ok()
    }

    fn outcome_of(
        &mut self,
        session: &mut DocumentSession,
        script: &str,
        macro_name: &str,
    ) -> Option<RunOutcome> {
        let (host, log) = self.load_host(script);
        assert_eq!(
            host.state(),
            ScriptHostState::Ready,
            "{}",
            host.last_error()
        );
        let snapshot = snapshot_for_macro(session).ok()?;
        let idx = Self::macro_index(&host, macro_name);
        if !host.run(idx, &snapshot, false) {
            return None;
        }
        let (outcome, _) = host.wait_finished(Duration::from_secs(50))?;
        self.log = log.lock().unwrap().clone();
        Some(outcome)
    }

    fn validate_of(
        &mut self,
        session: &mut DocumentSession,
        script: &str,
        macro_name: &str,
    ) -> RunOutcome {
        let (host, log) = self.load_host(script);
        assert_eq!(
            host.state(),
            ScriptHostState::Ready,
            "{}",
            host.last_error()
        );
        let snapshot = snapshot_for_macro(session).expect("snapshot");
        let idx = Self::macro_index(&host, macro_name);
        assert!(host.validate(idx, &snapshot));
        let (outcome, _) = host
            .wait_finished(Duration::from_secs(20))
            .expect("validate");
        self.log = log.lock().unwrap().clone();
        outcome
    }

    fn templated_text(&mut self, text: &str, script: &str, macro_name: &str) -> String {
        let mut session = DocumentSession::new(load_ass_text(text), false);
        assert!(self.apply(&mut session, script, macro_name));
        saved(&session)
    }

    fn templated_file(&mut self, path: &Path, script: &str, macro_name: &str) -> String {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        self.templated_text(&text, script, macro_name)
    }
}

#[derive(Debug, Clone)]
struct IssueEntry {
    kind: String,
    message: String,
    start: i64,
    length: i64,
}

fn issues_of(report: &JsonValue) -> BTreeMap<i64, Vec<IssueEntry>> {
    let mut out: BTreeMap<i64, Vec<IssueEntry>> = BTreeMap::new();
    if let Some(arr) = report.get("issues").and_then(JsonValue::as_array) {
        for v in arr {
            let line = v.get("line").and_then(JsonValue::as_i64).unwrap_or(0);
            out.entry(line).or_default().push(IssueEntry {
                kind: v
                    .get("kind")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .to_owned(),
                message: v
                    .get("message")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .to_owned(),
                start: v.get("start").and_then(JsonValue::as_i64).unwrap_or(0),
                length: v.get("length").and_then(JsonValue::as_i64).unwrap_or(0),
            });
        }
    }
    out
}

// parity: KaraokeTemplater.CorpusCoversEveryKind
#[test]
fn karaoke_templater_corpus_covers_every_kind() {
    let files = list_corpus(&corpus_dir());
    for name in [
        "stock-tutorials.ass",
        "stock-modifiers.ass",
        "stock-environment.ass",
        "stock-furigana.ass",
        "stock-inline-fx.ass",
        "km-minimal.ass",
        "ke4.ass",
        "errors.ass",
        "late-template.ass",
    ] {
        assert!(files.iter().any(|f| f == name), "missing {name}");
    }
}

// parity: KaraokeTemplater.KaraOKDocumentsMatchUpstreamKaraOKByteForByte
#[test]
fn karaoke_templater_karaok_documents_match_upstream_karaok_byte_for_byte() {
    let mut h = KtHarness::new();
    let docs = list_corpus(&karaok_dir());
    assert_eq!(docs.len(), 7);
    let upstream = upstream_karaok();
    for name in docs {
        let doc = karaok_dir().join(&name);
        let up = h.templated_file(&doc, &upstream, UPSTREAM_KARAOK_APPLY);
        let golden = golden_of(&doc);
        assert_eq!(up, golden, "upstream karaOK mismatch on {name}");
        assert_eq!(
            h.templated_file(&doc, BUILTIN_KARAOKE_TEMPLATER, APPLY),
            golden,
            "builtin karaOK mismatch on {name}"
        );
    }
}

// parity: KaraokeTemplater.AFuricharReadingSitsAboveTheBaseLine
#[test]
fn karaoke_templater_a_furichar_reading_sits_above_the_base_line() {
    let mut h = KtHarness::new();
    let text = edited_corpus(
        "karaok/departures/furichar-positions.ass",
        &[(
            "{\\an5\\pos($center,$middle)}$top/$bottom/",
            "!$smiddle!/!$ltop!/!$sheight!",
        )],
    );
    let out = h.templated_text(&text, BUILTIN_KARAOKE_TEMPLATER, APPLY);
    let mut readings = 0;
    let marker = ",Default-furigana,,0,0,0,fx,";
    for line in out.lines() {
        let Some(at) = line.find(marker) else {
            continue;
        };
        if !line.starts_with("Dialogue: ") || line.contains("\\pos") {
            continue;
        }
        let mut parts = line[at + marker.len()..].split('/');
        let middle: f64 = parts.next().unwrap().trim().parse().unwrap();
        let top: f64 = parts.next().unwrap().trim().parse().unwrap();
        let height_tail = parts.next().unwrap().trim();
        let num_end = height_tail
            .bytes()
            .take_while(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'))
            .count();
        let height: f64 = height_tail[..num_end].parse().unwrap();
        assert!((middle - (top - height / 2.0)).abs() <= 0.05, "{line}");
        assert!(middle < top, "{line}");
        readings += 1;
    }
    assert_eq!(readings, 6, "{out}");
}

// parity: KaraokeTemplater.LnKaraKanjiposIn322ModeIsAProblemNamingKaraOKMode
#[test]
fn karaoke_templater_ln_kara_kanjipos_in_322_mode_is_a_problem_naming_karaok_mode() {
    let mut h = KtHarness::new();
    let text = edited_corpus(
        "karaok/ln-kara.ass",
        &[(
            "Karaoke Templater: karaOK",
            "Karaoke Templater: Aegisub 3.2.2",
        )],
    );
    let out = h.templated_text(&text, BUILTIN_KARAOKE_TEMPLATER, APPLY);
    assert!(!out.is_empty());
    assert!(
        h.log.contains("ln.tag.kanjipos works only in karaOK mode"),
        "{}",
        h.log
    );
}

// parity: KaraokeTemplater.FuriganaStylesFalseAddsNoFuriganaStylesAsUpstreamsFuriganaOffMacro
#[test]
fn karaoke_templater_furigana_styles_false_adds_no_furigana_styles_as_upstreams_furigana_off_macro()
{
    let mut h = KtHarness::new();
    let text = edited_corpus(
        "karaok/classes.ass",
        &[(
            "Comment: 0,0:00:00.00,0:00:05.00,Romaji,,0,0,0,template line,",
            "Comment: 0,0:00:00.00,0:00:05.00,Romaji,,0,0,0,code once,furigana_styles = false\nComment: 0,0:00:00.00,0:00:05.00,Romaji,,0,0,0,template line,",
        )],
    );
    let builtin = h.templated_text(&text, BUILTIN_KARAOKE_TEMPLATER, APPLY);
    assert!(!builtin.contains("-furigana"));
    let upstream = upstream_karaok();
    assert_eq!(
        builtin,
        h.templated_text(&text, &upstream, UPSTREAM_KARAOK_NO_FURI)
    );
    assert_ne!(
        h.templated_text(&text, &upstream, UPSTREAM_KARAOK_APPLY),
        builtin
    );
}

// parity: KaraokeTemplater.FuriganaStylesFalseKeepsTheProblemLinesSelected
#[test]
fn karaoke_templater_furigana_styles_false_keeps_the_problem_lines_selected() {
    let mut h = KtHarness::new();
    let text = edited_corpus(
        "errors.ass",
        &[(
            "Comment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,code once,function (broken",
            "Comment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,code once,furigana_styles = false\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,code once,function (broken",
        )],
    );
    let mut session = DocumentSession::new(load_ass_text(&text), false);
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let expected: BTreeSet<LineId> = ids[1..10].iter().copied().collect();
    assert_eq!(session.selection().selected, expected);
    assert_eq!(session.selection().active, Some(ids[1]));
    assert!(!saved(&session).contains("-furigana,"));
}

// parity: KaraokeTemplater.KaraOKAdditionsRunInStockModeWhere322OnlyWarned
#[test]
fn karaoke_templater_karaok_additions_run_in_stock_mode_where_322_only_warned() {
    let mut h = KtHarness::new();
    let doc = corpus_dir().join("departures/stock-additions.ass");
    let builtin = h.templated_file(&doc, BUILTIN_KARAOKE_TEMPLATER, APPLY);
    let builtin_log = h.log.clone();
    assert_eq!(builtin, golden_of(&doc));
    assert!(!builtin_log.contains("Unknown modifier"), "{builtin_log}");
    assert!(!builtin_log.contains("Runtime error"), "{builtin_log}");
    assert!(builtin.contains("Other,,0,0,0,fx,{\\1c&H0000FF&}"));
    assert!(!builtin.contains("Default,,0,0,0,fx,{\\1c&H0000FF&}"));
    assert!(builtin.contains(",fx,number/1/2/"));

    assert_ne!(h.templated_file(&doc, &pristine_script(), APPLY), builtin);
    let stock_log = h.log.clone();
    for warning in [
        "Unknown modifier in template: style",
        "Unknown modifier in template: lsyl",
        "Unknown modifier in template: lword",
        "Unknown modifier in template: lchar",
        "Unknown modifier in template: word",
        "Unknown modifier in template: furichar",
        "Unknown modifier in code template: word",
        "Unknown modifier in code template: char",
        "Unknown modifier in code template: furichar",
        "Runtime error in template code",
        "Runtime error in template expression",
    ] {
        assert!(
            stock_log.contains(warning),
            "missing `{warning}` in {stock_log}"
        );
    }
}

// parity: KaraokeTemplater.KaraOKCountVariablesStayTextInStockMode
#[test]
fn karaoke_templater_karaok_count_variables_stay_text_in_stock_mode() {
    let mut h = KtHarness::new();
    let doc = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\nKaraoke Templater: Aegisub 3.2.2\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,template syl,$len/$ci/$slen/$i\nComment: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,template line,$llen\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\k50}ka{\\k50}ra\n";
    let builtin = h.templated_text(doc, BUILTIN_KARAOKE_TEMPLATER, APPLY);
    assert!(builtin.contains(",fx,$len/$ci/$slen/1"), "{builtin}");
    assert!(builtin.contains(",fx,$llen"), "{builtin}");
    for name in ["len", "ci", "slen", "llen"] {
        assert!(
            h.log.contains(&format!("Unknown variable name: {name}\n")),
            "missing {name} in {}",
            h.log
        );
    }
}
