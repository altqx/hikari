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

// parity: KaraokeTemplater.BuiltinTemplaterMatchesAegisub322ByteForByte
#[test]
fn karaoke_templater_builtin_templater_matches_aegisub322_byte_for_byte() {
    let mut h = KtHarness::new();
    let pristine = pristine_script();
    let oracle = oracle_script();
    for name in list_corpus(&corpus_dir()) {
        let doc = corpus_dir().join(&name);
        let reference = h.templated_file(&doc, &pristine, APPLY);
        let golden = golden_of(&doc);
        assert_eq!(reference, golden, "3.2.2 mismatch on {name}");
        assert_eq!(
            h.templated_file(&doc, &oracle, APPLY),
            golden,
            "oracle mismatch on {name}"
        );
        assert_eq!(
            h.templated_file(&doc, BUILTIN_KARAOKE_TEMPLATER, APPLY),
            golden,
            "builtin mismatch on {name}"
        );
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

// parity: KaraokeTemplater.KaraOKDeparturesDifferFromUpstreamKaraOK
#[test]
fn karaoke_templater_karaok_departures_differ_from_upstream_karaok() {
    let mut h = KtHarness::new();
    let dir = karaok_dir().join("departures");
    let docs = list_corpus(&dir);
    assert_eq!(docs.len(), 16);
    let upstream = upstream_karaok();
    for name in docs {
        let doc = dir.join(&name);
        let builtin = h.templated_file(&doc, BUILTIN_KARAOKE_TEMPLATER, APPLY);
        assert_eq!(builtin, golden_of(&doc), "departure mismatch on {name}");
        assert_ne!(
            h.templated_file(&doc, &upstream, UPSTREAM_KARAOK_APPLY),
            builtin,
            "departure {name} matches upstream"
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

// parity: KaraokeTemplater.LnKaraLoadsTheShippedCopyBeforeTheUsersOwn
#[test]
fn karaoke_templater_ln_kara_loads_the_shipped_copy_before_the_users_own() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("hk-ln-kara-{}-{stamp}", std::process::id()));
    let ln_dir = dir.join("ln");
    std::fs::create_dir_all(&ln_dir).unwrap();
    std::fs::write(
        ln_dir.join("kara.lua"),
        "return { init = function() error('the user copy loaded') end }\n",
    )
    .unwrap();
    let includes = format!("{}\n{}", dir.display(), include_dir());
    let host = LuaScriptHost::new(helper_path(), BUILTIN_KARAOKE_TEMPLATER, includes, 3);
    host.set_service_handler(Some(Arc::new(|r, reply| {
        reply(fake_measure_reply(&r));
    })));
    let log = Arc::new(Mutex::new(String::new()));
    let log_ref = log.clone();
    host.set_listener(Arc::new(move |ev| {
        if let ScriptHostEvent::Logged { text, .. } = ev {
            log_ref.lock().unwrap().push_str(&text);
        }
    }));
    host.load();
    assert_eq!(
        host.wait_loaded(Duration::from_secs(10)),
        ScriptHostState::Ready
    );
    let mut session = DocumentSession::new(load_ass_file(&karaok_dir().join("ln-kara.ass")), false);
    let snapshot = snapshot_for_macro(&mut session).unwrap();
    let idx = KtHarness::macro_index(&host, APPLY);
    assert!(host.run(idx, &snapshot, false));
    assert!(host.wait_finished(Duration::from_secs(30)).is_some());
    let _ = std::fs::remove_dir_all(&dir);
    let log_text = log.lock().unwrap().clone();
    assert!(!log_text.contains("the user copy loaded"), "{log_text}");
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

// parity: KaraokeTemplater.SelectingEveryLineOfAKaraOKDocumentGivesTheWholeRun
#[test]
fn karaoke_templater_selecting_every_line_of_a_karaok_document_gives_the_whole_run() {
    let mut h = KtHarness::new();
    for dir in [karaok_dir(), karaok_dir().join("departures")] {
        for name in list_corpus(&dir) {
            let path = dir.join(&name);
            let mut session = DocumentSession::new(load_ass_file(&path), false);
            let all: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
            select(&mut session, &all);
            assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
            assert_eq!(saved(&session), golden_of(&path), "{name}");
        }
    }
}

// parity: KaraokeTemplater.RegenerateSelectedInAKaraOKDocumentReplacesOnlyItsOutput
#[test]
fn karaoke_templater_regenerate_selected_in_a_karaok_document_replaces_only_its_output() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(load_ass_file(&karaok_dir().join("classes.ass")), false);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let source_id = line_with_text(session.document(), "{\\k30}ki{\\k0}ra{\\k20}ri", "karaoke")
        .expect("source line");
    assert!(edit_text(
        &mut session,
        source_id,
        "{\\k30}KI{\\k0}ra{\\k20}ri"
    ));
    let steps = session.history_size();
    select(&mut session, &[source_id]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
    let edited = edited_corpus(
        "karaok/classes.ass",
        &[(",,{\\k30}ki{\\k0}ra", ",,{\\k30}KI{\\k0}ra")],
    );
    assert_eq!(
        saved(&session),
        h.templated_text(&edited, BUILTIN_KARAOKE_TEMPLATER, APPLY)
    );
    assert_eq!(session.history_size(), steps + 1);
}

// parity: KaraokeTemplater.KaraOKOnlySyntaxChoosesKaraOKModeWithoutTheModeLine
#[test]
fn karaoke_templater_karaok_only_syntax_chooses_karaok_mode_without_the_mode_line() {
    let mut h = KtHarness::new();
    let doc = karaok_dir().join("classes.ass");
    let golden = golden_of(&doc);
    let detected = edited_corpus("karaok/classes.ass", &[("Karaoke Templater: karaOK\n", "")]);
    let expected = golden.replacen("Karaoke Templater: karaOK\n", "", 1);
    assert_eq!(
        h.templated_text(&detected, BUILTIN_KARAOKE_TEMPLATER, APPLY),
        expected
    );
    let stock = edited_corpus(
        "karaok/classes.ass",
        &[("Templater: karaOK", "Templater: Aegisub 3.2.2")],
    );
    let karaok_golden = golden.replacen("karaOK\n", "Aegisub 3.2.2\n", 1);
    assert_ne!(
        h.templated_text(&stock, BUILTIN_KARAOKE_TEMPLATER, APPLY),
        karaok_golden
    );
}

// parity: KaraokeTemplater.NativeKaraskelTablesEqualKaraskelLuasFieldForField
#[test]
fn karaoke_templater_native_karaskel_tables_equal_karaskel_luas_field_for_field() {
    let mut h = KtHarness::new();
    let parity = corpus_dir()
        .join("karaskel-parity.lua")
        .to_string_lossy()
        .into_owned();
    let mut docs = list_corpus(&corpus_dir());
    docs.push("departures/named-line-templates.ass".to_owned());
    for name in docs {
        let text = std::fs::read_to_string(corpus_dir().join(&name)).unwrap();
        let mut s_lua = DocumentSession::new(load_ass_text(&text), false);
        assert!(h.apply(&mut s_lua, &parity, "Lua karaskel"), "{name}");
        let lua_dump = h
            .report
            .get("dump")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_owned();
        assert!(!lua_dump.is_empty(), "{name}");
        assert_eq!(
            h.report.get("native_head").and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            h.report.get("native_lines").and_then(JsonValue::as_i64),
            Some(0)
        );

        let mut s_nat = DocumentSession::new(load_ass_text(&text), false);
        assert!(h.apply(&mut s_nat, &parity, "Native karaskel"), "{name}");
        let nat_dump = h
            .report
            .get("dump")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_owned();
        assert_eq!(nat_dump, lua_dump, "{name}");
        assert_eq!(
            h.report.get("native_head").and_then(JsonValue::as_bool),
            Some(true)
        );
        assert!(
            h.report
                .get("native_lines")
                .and_then(JsonValue::as_i64)
                .unwrap_or(0)
                > 0
        );
    }
}

// parity: KaraokeTemplater.KaraskelPreprocLineRunsNativelyWithTheLuasTablesInTheirPairsOrder
#[test]
fn karaoke_templater_karaskel_preproc_line_runs_natively_with_the_luas_tables_in_their_pairs_order()
{
    let mut h = KtHarness::new();
    let routing = karaskel_dir()
        .join("routing.lua")
        .to_string_lossy()
        .into_owned();
    for path in [
        karaskel_dir().join("routing.ass"),
        corpus_dir().join("ke4.ass"),
        corpus_dir().join("stock-furigana.ass"),
        corpus_dir().join("departures/thai.ass"),
    ] {
        let mut session = DocumentSession::new(load_ass_file(&path), false);
        assert!(h.apply(&mut session, &routing, "Every line"));
        assert_eq!(strings_of(h.report.get("mismatches")).join("\n"), "");
        let runs = strings_of(h.report.get("runs"));
        assert!(!runs.is_empty());
        for r in runs {
            assert!(r.ends_with(":native"), "{}: {r}", path.display());
        }
    }
}

// parity: KaraokeTemplater.KaraskelPreprocLineFallsBackToLuaWhereTheTablesOrHostWereChanged
#[test]
fn karaoke_templater_karaskel_preproc_line_falls_back_to_lua_where_the_tables_or_host_were_changed()
{
    let mut h = KtHarness::new();
    let routing = karaskel_dir()
        .join("routing.lua")
        .to_string_lossy()
        .into_owned();
    let mut session =
        DocumentSession::new(load_ass_file(&karaskel_dir().join("routing.ass")), false);
    assert!(h.apply(&mut session, &routing, "Cases"));
    assert_eq!(strings_of(h.report.get("mismatches")).join("\n"), "");
    let expected = [
        "plain:native",
        "extra style field:native",
        "missing style field:lua",
        "style without class:lua",
        "style fontsize text:lua",
        "style margins apart:lua",
        "style align text:lua",
        "style align outside:lua",
        "style edited:native",
        "style not found:native",
        "style not a table:lua",
        "styles with a metatable:lua",
        "meta res text:lua",
        "meta factor edited:native",
        "line time fraction:lua",
        "line margins apart:lua",
        "line already sized:lua",
        "line already parsed:lua",
        "line not dialogue:lua",
        "text_extents wrapped:lua",
        "debug.out wrapped:lua",
        "stage replaced:lua",
        "stage replaced:replaced stage ran",
    ]
    .join("\n");
    assert_eq!(strings_of(h.report.get("runs")).join("\n"), expected);
}

// parity: KaraokeTemplater.AegisubUtilGivesTheLuasResultsWithTheHelpersFunctions
#[test]
fn karaoke_templater_aegisub_util_gives_the_luas_results_with_the_helpers_functions() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(load_ass_file(&corpus_dir().join("ke4.ass")), false);
    let util_parity = karaskel_dir()
        .join("util-parity.lua")
        .to_string_lossy()
        .into_owned();
    assert!(h.apply(&mut session, &util_parity, "Compare"));
    assert_eq!(
        h.report.get("native").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert!(
        h.report
            .get("compared")
            .and_then(JsonValue::as_i64)
            .unwrap_or(0)
            > 30_000
    );
    assert_eq!(strings_of(h.report.get("mismatches")).join("\n"), "");
}

// parity: KaraokeTemplater.KaraskelTimings
#[test]
fn karaoke_templater_karaskel_timings() {
    let bench = karaskel_dir().join("bench.lua");
    assert!(bench.exists());
    if std::env::var_os("HIKARI_KARASKEL_BENCH").is_none() {
        return;
    }
    let mut h = KtHarness::new();
    let bench_s = bench.to_string_lossy().into_owned();
    for path in [
        corpus_dir().join("ke4.ass"),
        corpus_dir().join("departures/thai.ass"),
        karaskel_dir().join("routing.ass"),
    ] {
        let mut session = DocumentSession::new(load_ass_file(&path), false);
        assert!(h.apply(&mut session, &bench_s, "Time karaskel"));
    }
}

// parity: KaraokeTemplater.UtilTimings
#[test]
fn karaoke_templater_util_timings() {
    let bench = karaskel_dir().join("bench.lua");
    assert!(bench.exists());
    if std::env::var_os("HIKARI_KARASKEL_BENCH").is_none() {
        return;
    }
    let mut h = KtHarness::new();
    let bench_s = bench.to_string_lossy().into_owned();
    let mut session = DocumentSession::new(load_ass_file(&corpus_dir().join("ke4.ass")), false);
    assert!(h.apply(&mut session, &bench_s, "Time util"));
}

// parity: KaraokeTemplater.NamedLineTemplatesRunAfterUnnamedOnesInTheOrderTheirNamesFirstAppear
#[test]
fn karaoke_templater_named_line_templates_run_after_unnamed_ones_in_the_order_their_names_first_appear()
 {
    let mut h = KtHarness::new();
    let doc = corpus_dir().join("departures/named-line-templates.ass");
    let builtin = h.templated_file(&doc, BUILTIN_KARAOKE_TEMPLATER, APPLY);
    assert_eq!(builtin, golden_of(&doc));
    let positions: Vec<usize> = [
        ",fx,{\\be1}",
        ",fx,{\\bord3}",
        ",fx,{\\an5}{\\fad(100,100)}",
        ",fx,{\\blur2}",
        ",fx,{\\shad2}",
        ",fx,{\\i1}",
        ",fx,{\\u1}",
    ]
    .iter()
    .map(|pat| builtin.find(pat).unwrap_or_else(|| panic!("missing {pat}")))
    .collect();
    assert!(positions.windows(2).all(|w| w[0] <= w[1]), "{positions:?}");
}

// parity: KaraokeTemplater.CharTemplatesWalkGraphemeClusters
#[test]
fn karaoke_templater_char_templates_walk_grapheme_clusters() {
    let mut h = KtHarness::new();
    let doc = corpus_dir().join("departures/thai.ass");
    let oracle = h.templated_file(&doc, &oracle_script(), APPLY);
    assert_eq!(oracle, golden_of(&doc));
    assert_eq!(
        h.templated_file(&doc, BUILTIN_KARAOKE_TEMPLATER, APPLY),
        oracle
    );
    assert_ne!(oracle, h.templated_file(&doc, &pristine_script(), APPLY));
}

// parity: KaraokeTemplater.GraphemesFalseSplitsCharsByCodePointAsAegisubDoes
#[test]
fn karaoke_templater_graphemes_false_splits_chars_by_code_point_as_aegisub_does() {
    let mut h = KtHarness::new();
    let text = edited_corpus(
        "departures/thai.ass",
        &[(
            "Comment: 0,0:00:00.00,0:00:05.00,Thai,,0,0,0,template",
            "Comment: 0,0:00:00.00,0:00:05.00,Thai,,0,0,0,code once,graphemes = false\nComment: 0,0:00:00.00,0:00:05.00,Thai,,0,0,0,template",
        )],
    );
    let stock = h.templated_text(&text, &pristine_script(), APPLY);
    assert_eq!(h.templated_text(&text, &oracle_script(), APPLY), stock);
    assert_eq!(
        h.templated_text(&text, BUILTIN_KARAOKE_TEMPLATER, APPLY),
        stock
    );
}

// parity: KaraokeTemplater.LineKaraOnAnUntaggedLineIsLineRelative
#[test]
fn karaoke_templater_line_kara_on_an_untagged_line_is_line_relative() {
    let mut h = KtHarness::new();
    let doc = CHAR_TEMPLATE_DOC
        .replacen(
            "karaoke,{\\k20}ka{\\k20}ra{\\k20}o{\\k20}ke",
            "karaoke,no tags",
            1,
        )
        .replacen("0:00:01.00,0:00:03.00", "0:00:06.31,0:00:09.31", 1);
    let mut session = DocumentSession::new(load_ass_text(&doc), false);
    let script = karaskel_dir()
        .join("untagged.lua")
        .to_string_lossy()
        .into_owned();
    assert!(h.apply(&mut session, &script, "Kara times"));
    assert_eq!(
        strings_of(h.report.get("times")).join(" "),
        "0:0-0 1:0-5000 0:0-0 1:0-3000 0:0-0 1:0-200 2:200-400 3:400-600 4:600-800"
    );
}

// parity: KaraokeTemplater.CharTemplatesMeasureEachTextOnceARun
#[test]
fn karaoke_templater_char_templates_measure_each_text_once_a_run() {
    let mut h = KtHarness::new();
    let oracle = oracle_script();
    let batched = h.templated_text(CHAR_TEMPLATE_DOC, &oracle, APPLY);
    assert_eq!(h.asked_count(HostService::TextExtentsMany), 2);
    assert_eq!(h.asked_count(HostService::TextExtents), 4);

    h.answer = Arc::new(|r| {
        if r.service == HostService::TextExtentsMany {
            HostServiceReply::unavailable()
        } else {
            fake_measure_reply(r)
        }
    });
    h.clear_asked();
    assert_eq!(h.templated_text(CHAR_TEMPLATE_DOC, &oracle, APPLY), batched);
    assert_eq!(h.asked_count(HostService::TextExtentsMany), 1);
    assert_eq!(h.asked_count(HostService::TextExtents), 10);
}

// parity: KaraokeTemplater.TheBuiltinMeasuresEachTextOnceARunWithTheScriptsItRuns
#[test]
fn karaoke_templater_the_builtin_measures_each_text_once_a_run_with_the_scripts_it_runs() {
    let mut h = KtHarness::new();
    let oracle = h.templated_text(CHAR_TEMPLATE_DOC, &oracle_script(), APPLY);
    h.answer = Arc::new(|r| {
        if r.service == HostService::TextExtentsMany {
            HostServiceReply::unavailable()
        } else {
            fake_measure_reply(r)
        }
    });
    h.clear_asked();
    assert_eq!(
        h.templated_text(CHAR_TEMPLATE_DOC, BUILTIN_KARAOKE_TEMPLATER, APPLY),
        oracle
    );
    assert_eq!(h.asked_count(HostService::TextExtents), 10);
}

// parity: KaraokeTemplater.TextTheHostCannotMeasureIsAProblemAndCountsAsZeroWide
#[test]
fn karaoke_templater_text_the_host_cannot_measure_is_a_problem_and_counts_as_zero_wide() {
    let mut h = KtHarness::new();
    h.answer = Arc::new(|r| {
        if matches!(
            r.service,
            HostService::TextExtents | HostService::TextExtentsMany
        ) {
            HostServiceReply::unavailable()
        } else {
            fake_measure_reply(r)
        }
    });
    let doc = CHAR_TEMPLATE_DOC.replacen("template char", "template syl", 1);
    let out = h.templated_text(&doc, BUILTIN_KARAOKE_TEMPLATER, APPLY);
    assert!(out.contains("{\\pos(640,"), "{out}");
    assert!(
        h.log
            .contains("could not measure text in the Style \"Default\"; it counts as 0 wide."),
        "{}",
        h.log
    );
}

// parity: KaraokeTemplater.AReopenedFileKnowsWhichKaraokeLineEachLineCameFrom
#[test]
fn karaoke_templater_a_reopened_file_knows_which_karaoke_line_each_line_came_from() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(
        load_ass_file(&corpus_dir().join("stock-tutorials.ass")),
        false,
    );
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let lines: Vec<_> = session.document().lines().cloned().collect();
    let encoded = encode_ass(session.document().parts(), SaveOptions::default());
    let reopened_doc = SubtitleDocument::new(load_ass(&encoded).document);
    let reopened: Vec<_> = reopened_doc.lines().cloned().collect();
    assert_eq!(reopened.len(), lines.len());
    let row_of: BTreeMap<LineId, usize> =
        lines.iter().enumerate().map(|(i, l)| (l.id, i)).collect();
    let mut generated = 0usize;
    for (i, line) in lines.iter().enumerate() {
        if line.generated_from.0 == 0 {
            assert_eq!(reopened[i].generated_from.0, 0, "line {i}");
            continue;
        }
        generated += 1;
        assert_eq!(
            reopened[i].generated_from, reopened[row_of[&line.generated_from]].id,
            "line {i}"
        );
    }
    assert!(generated > 10);
}

// parity: KaraokeTemplater.MacroIsOfferedWhereverTheTemplateIs
#[test]
fn karaoke_templater_macro_is_offered_wherever_the_template_is() {
    let mut h = KtHarness::new();
    let path = corpus_dir().join("late-template.ass");
    let mut s1 = DocumentSession::new(load_ass_file(&path), false);
    assert_ne!(
        h.validate_of(&mut s1, &pristine_script(), APPLY),
        RunOutcome::Ok
    );
    let mut s2 = DocumentSession::new(load_ass_file(&path), false);
    assert_eq!(
        h.validate_of(&mut s2, BUILTIN_KARAOKE_TEMPLATER, APPLY),
        RunOutcome::Ok
    );
}

// parity: KaraokeTemplater.CodeLinesAloneDoNotOfferTheMacro
#[test]
fn karaoke_templater_code_lines_alone_do_not_offer_the_macro() {
    let mut h = KtHarness::new();
    let text = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Err,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,code once,n = 1\nDialogue: 0,0:00:01.00,0:00:03.00,Err,,0,0,0,,{\\k50}ha{\\k50}ru\n";
    for script in [pristine_script(), BUILTIN_KARAOKE_TEMPLATER.to_owned()] {
        let mut session = DocumentSession::new(load_ass_text(text), false);
        assert_eq!(
            h.validate_of(&mut session, &script, APPLY),
            RunOutcome::NotValid,
            "{script}"
        );
    }
}

// parity: KaraokeTemplater.MacroIsNotOfferedWithoutATemplate
#[test]
fn karaoke_templater_macro_is_not_offered_without_a_template() {
    let mut h = KtHarness::new();
    let mut text = std::fs::read_to_string(corpus_dir().join("late-template.ass")).unwrap();
    let at = text
        .find("Comment: 0,0:00:00.00,0:00:05.00,Late,,0,0,0,template syl")
        .unwrap();
    text.truncate(at);
    let mut session = DocumentSession::new(load_ass_text(&text), false);
    assert_eq!(
        h.validate_of(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY),
        RunOutcome::NotValid
    );
}

// parity: KaraokeTemplater.KaraEffectorLoadsOnlyWhenATemplateUsesIt
#[test]
fn karaoke_templater_kara_effector_loads_only_when_a_template_uses_it() {
    let h = KtHarness::new();
    let (host, _) = h.load_host(&oracle_script());
    assert_eq!(
        host.state(),
        ScriptHostState::Ready,
        "{}",
        host.last_error()
    );
    let loaded = |name: &str| {
        host.info()
            .loaded_files
            .iter()
            .any(|f| Path::new(f).file_name().is_some_and(|n| n == name))
    };
    assert!(loaded("utils.lua"));
    assert!(!loaded("effector-auto4.lua"));
}

// parity: KaraokeTemplater.TemplateProblemsNameAndSelectTheirLines
#[test]
fn karaoke_templater_template_problems_name_and_select_their_lines() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(load_ass_file(&corpus_dir().join("errors.ass")), false);
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let problems: BTreeSet<LineId> = ids[0..9].iter().copied().collect();
    assert_eq!(session.selection().selected, problems);
    assert_eq!(session.selection().active, Some(ids[0]));
    assert!(h.log.contains("Failed to parse Lua code: "));
    for number in 1..=9 {
        let name = if number <= 2 {
            format!("Code Line: {number}\n")
        } else {
            format!("Template Line: {number}\n")
        };
        assert!(h.log.contains(&name), "missing `{name}` in {}", h.log);
    }
    assert!(!h.log.contains("Line: 10\n"));
    assert!(h.log.contains("Runtime error in template expression: "));
    assert!(h.log.contains(
        "Expression producing error: nosuch.field\nTemplate with expression: {\\pos(!nosuch.field!,$y)}\nTemplate Line: 3\n\n"
    ));
    assert!(h.log.contains(
        "Unknown variable name: nosuchvar\nIn karaoke template: {\\pos($x,$nosuchvar)}\nTemplate Line: 5\n\n"
    ));
}

// parity: KaraokeTemplater.NamedTemplateProblemsNameTheLineTheyAreIn
#[test]
fn karaoke_templater_named_template_problems_name_the_line_they_are_in() {
    let mut h = KtHarness::new();
    let text = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Err,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,template line joined,{\\t($start,$end,\\fscx120)}\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,template line joined,{\\pos($x,$nosuchvar)}\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,template line joined,{\\fscy!nosuch.field!}\nDialogue: 0,0:00:01.00,0:00:03.00,Err,,0,0,0,,{\\k50}ha{\\k50}ru\n";
    let mut session = DocumentSession::new(load_ass_text(text), false);
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    assert_eq!(ids.len(), 4);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    assert!(h.log.contains("Unknown variable name: nosuchvar\n"));
    assert!(h.log.contains("Expression producing error: nosuch.field\n"));
    assert!(h.log.contains("Template Line: 2\n"));
    assert!(h.log.contains("Template Line: 3\n"));
    assert!(!h.log.contains("Template Line: 1\n"));
    assert_eq!(
        session.selection().selected,
        [ids[1], ids[2]].into_iter().collect()
    );
    assert_eq!(session.selection().active, Some(ids[1]));
    assert_eq!(
        saved(&session),
        h.templated_text(text, &pristine_script(), APPLY)
    );
}

// parity: KaraokeTemplater.CommentedFxLinesStayAndCount
#[test]
fn karaoke_templater_commented_fx_lines_stay_and_count() {
    let mut h = KtHarness::new();
    let text = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Err,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,fx,a note kept as fx\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,template syl,{\\pos($x,$nosuchvar)}\nDialogue: 0,0:00:01.00,0:00:03.00,Err,,0,0,0,,{\\k50}ha{\\k50}ru\n";
    let mut session = DocumentSession::new(load_ass_text(text), false);
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    assert_eq!(session.document().lines().next().unwrap().id, ids[0]);
    assert!(h.log.contains("Template Line: 2\n"));
    assert_eq!(session.selection().selected, [ids[1]].into_iter().collect());
}

// parity: KaraokeTemplater.StockTemplaterNamesNoLine
#[test]
fn karaoke_templater_stock_templater_names_no_line() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(load_ass_file(&corpus_dir().join("errors.ass")), false);
    let last = session.document().lines().last().unwrap().id;
    select(&mut session, &[last]);
    assert!(h.apply(&mut session, &pristine_script(), APPLY));
    assert_eq!(session.selection().selected, [last].into_iter().collect());
    assert!(!h.log.contains("Line: "));
}

// parity: KaraokeTemplater.CleanRunKeepsTheSelection
#[test]
fn karaoke_templater_clean_run_keeps_the_selection() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(
        load_ass_file(&corpus_dir().join("stock-tutorials.ass")),
        false,
    );
    let last = session.document().lines().last().unwrap().id;
    select(&mut session, &[last]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    assert_eq!(session.selection().active, Some(last));
    assert_eq!(session.selection().selected, [last].into_iter().collect());
    assert!(h.log.is_empty(), "{}", h.log);
}

// parity: KaraokeTemplater.WholeRunMarksGeneratedLinesWithTheirKaraokeLine
#[test]
fn karaoke_templater_whole_run_marks_generated_lines_with_their_karaoke_line() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(
        load_ass_file(&corpus_dir().join("stock-tutorials.ass")),
        false,
    );
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let by_id: BTreeMap<LineId, _> = session
        .document()
        .lines()
        .map(|l| (l.id, l.clone()))
        .collect();
    let mut generated: BTreeMap<LineId, usize> = BTreeMap::new();
    for l in session.document().lines() {
        if l.effect != b"fx" {
            assert_eq!(l.generated_from.0, 0);
            continue;
        }
        let source = by_id.get(&l.generated_from).expect("source exists");
        assert_eq!(source.effect, b"karaoke");
        assert_eq!(source.style, l.style);
        *generated.entry(l.generated_from).or_default() += 1;
    }
    assert_eq!(generated.len(), 6);
}

// parity: KaraokeTemplater.SelectingEveryLineGivesTheWholeRun
#[test]
fn karaoke_templater_selecting_every_line_gives_the_whole_run() {
    let mut h = KtHarness::new();
    for name in list_corpus(&corpus_dir()) {
        let path = corpus_dir().join(&name);
        let mut session = DocumentSession::new(load_ass_file(&path), false);
        let all: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        select(&mut session, &all);
        assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
        let golden = golden_of(&path);
        if name != "km-minimal.ass" {
            assert_eq!(saved(&session), golden, "{name}");
            continue;
        }
        fn sorted(text: &str) -> Vec<&str> {
            let mut v: Vec<&str> = text.split('\n').collect();
            v.sort_unstable();
            v
        }
        let got = saved(&session);
        assert_ne!(got, golden);
        assert_eq!(sorted(&got), sorted(&golden));
    }
}

// parity: KaraokeTemplater.RegenerateSelectedReplacesOnlyItsOutputAsOneUndoStep
#[test]
fn karaoke_templater_regenerate_selected_replaces_only_its_output_as_one_undo_step() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(
        load_ass_file(&corpus_dir().join("stock-tutorials.ass")),
        false,
    );
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let source_id = line_with_text(session.document(), FIRST_T1A, "karaoke").unwrap();
    let others: BTreeSet<LineId> = session
        .document()
        .lines()
        .filter(|l| l.generated_from != source_id)
        .map(|l| l.id)
        .collect();
    let edited = FIRST_T1A.replacen("{\\k32}ha", "{\\k32}HA", 1);
    assert!(edit_text(&mut session, source_id, &edited));
    let before = saved(&session);
    let steps = session.history_size();

    select(&mut session, &[source_id]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
    let expected_src = edited_corpus(
        "stock-tutorials.ass",
        &[("T1a,,0,0,0,,{\\k32}ha", "T1a,,0,0,0,,{\\k32}HA")],
    );
    assert_eq!(
        saved(&session),
        h.templated_text(&expected_src, BUILTIN_KARAOKE_TEMPLATER, APPLY)
    );
    let now: BTreeSet<LineId> = session.document().lines().map(|l| l.id).collect();
    for id in others {
        assert!(now.contains(&id));
    }
    assert!(h.log.is_empty(), "{}", h.log);
    assert_eq!(session.history_size(), steps + 1);
    assert!(session.undo());
    assert_eq!(saved(&session), before);
}

// parity: KaraokeTemplater.SelectingAGeneratedLineRegeneratesItsKaraokeLine
#[test]
fn karaoke_templater_selecting_a_generated_line_regenerates_its_karaoke_line() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(
        load_ass_file(&corpus_dir().join("stock-tutorials.ass")),
        false,
    );
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let source_id = line_with_text(session.document(), FIRST_T1A, "karaoke").unwrap();
    let edited = FIRST_T1A.replacen("{\\k32}ha", "{\\k32}HA", 1);
    assert!(edit_text(&mut session, source_id, &edited));
    let output = session
        .document()
        .lines()
        .find(|l| l.generated_from == source_id)
        .unwrap()
        .id;
    select(&mut session, &[output]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
    let expected_src = edited_corpus(
        "stock-tutorials.ass",
        &[("T1a,,0,0,0,,{\\k32}ha", "T1a,,0,0,0,,{\\k32}HA")],
    );
    assert_eq!(
        saved(&session),
        h.templated_text(&expected_src, BUILTIN_KARAOKE_TEMPLATER, APPLY)
    );
}

// parity: KaraokeTemplater.RegenerateSelectedKeepsStateCarriedAcrossLines
#[test]
fn karaoke_templater_regenerate_selected_keeps_state_carried_across_lines() {
    let mut h = KtHarness::new();
    let head = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: K,Arial,30,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,8,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:00.00,K,,0,0,0,code once,n = 0\nComment: 0,0:00:00.00,0:00:00.00,K,,0,0,0,code line,n = n + 1\nComment: 0,0:00:00.00,0:00:00.00,K,,0,0,0,template line,{\\pos(320,!n*40!)}\n";
    let doc_with = |third: &str| {
        format!(
            "{head}Dialogue: 0,0:00:01.00,0:00:02.00,K,,0,0,0,,{{\\k50}}a{{\\k50}}b\nDialogue: 0,0:00:03.00,0:00:04.00,K,,0,0,0,,{{\\k50}}c{{\\k50}}d\nDialogue: 0,0:00:05.00,0:00:06.00,K,,0,0,0,,{third}\n"
        )
    };
    let mut session = DocumentSession::new(load_ass_text(&doc_with("{\\k50}e{\\k50}f")), false);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let third = line_with_text(session.document(), "{\\k50}e{\\k50}f", "karaoke").unwrap();
    assert!(edit_text(&mut session, third, "{\\k50}E{\\k50}F"));
    select(&mut session, &[third]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
    let whole = h.templated_text(
        &doc_with("{\\k50}E{\\k50}F"),
        BUILTIN_KARAOKE_TEMPLATER,
        APPLY,
    );
    assert_eq!(saved(&session), whole);
    assert!(
        whole.contains("{\\pos(320,120)}E{\\pos(320,120)}F"),
        "{whole}"
    );
}

// parity: KaraokeTemplater.RegenerateSelectedWorksOnAnOpenedFile
#[test]
fn karaoke_templater_regenerate_selected_works_on_an_opened_file() {
    let mut h = KtHarness::new();
    let first = (
        "T1a,,0,0,0,karaoke,{\\k32}ha",
        "T1a,,0,0,0,karaoke,{\\k32}HA",
    );
    let second = (
        "T2c,,0,0,0,karaoke,{\\k32}ha{\\k28}ru",
        "T2c,,0,0,0,karaoke,{\\k32}ha{\\k14}r{\\k14}u",
    );
    let opened = edited_corpus("stock-tutorials.out.ass", &[first]);
    let mut session = DocumentSession::new(load_ass_text(&opened), false);
    let t1a_text = FIRST_T1A.replacen("{\\k32}ha", "{\\k32}HA", 1);
    let t1a_id = line_with_text(session.document(), &t1a_text, "karaoke").unwrap();
    select(&mut session, &[t1a_id]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
    let first_in = (
        first.0.replacen("karaoke", "", 1),
        first.1.replacen("karaoke", "", 1),
    );
    let second_in = (
        second.0.replacen("karaoke", "", 1),
        second.1.replacen("karaoke", "", 1),
    );
    assert_eq!(
        saved(&session),
        h.templated_text(
            &edited_corpus("stock-tutorials.ass", &[(&first_in.0, &first_in.1)]),
            BUILTIN_KARAOKE_TEMPLATER,
            APPLY
        )
    );

    let t2c_id = session
        .document()
        .lines()
        .find(|l| l.style == b"T2c" && l.effect == b"karaoke")
        .unwrap()
        .id;
    let t2c_edited = FIRST_T1A.replacen("{\\k28}ru", "{\\k14}r{\\k14}u", 1);
    assert!(edit_text(&mut session, t2c_id, &t2c_edited));
    select(&mut session, &[t2c_id]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
    assert_eq!(
        saved(&session),
        h.templated_text(
            &edited_corpus(
                "stock-tutorials.ass",
                &[(&first_in.0, &first_in.1), (&second_in.0, &second_in.1)]
            ),
            BUILTIN_KARAOKE_TEMPLATER,
            APPLY
        )
    );
}

// parity: KaraokeTemplater.RegenerateSelectedRefusesWhenTheRestCannotBeMatched
#[test]
fn karaoke_templater_regenerate_selected_refuses_when_the_rest_cannot_be_matched() {
    let mut h = KtHarness::new();
    let text = edited_corpus(
        "stock-tutorials.out.ass",
        &[(
            "T1a,,0,0,0,template line,{\\r\\t($start,$mid,\\fscy120)",
            "T1a,,0,0,0,template line,{\\r\\t($start,$mid,\\fscy130)",
        )],
    );
    let mut session = DocumentSession::new(load_ass_text(&text), false);
    let t2c = session
        .document()
        .lines()
        .find(|l| l.style == b"T2c" && l.effect == b"karaoke")
        .unwrap()
        .id;
    select(&mut session, &[t2c]);
    assert_eq!(
        h.outcome_of(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED),
        Some(RunOutcome::Cancelled)
    );
    assert!(
        h.log.contains("Cannot tell which generated lines"),
        "{}",
        h.log
    );
}

// parity: KaraokeTemplater.RegenerateSelectedTellsIdenticalOutputsApartByOrder
#[test]
fn karaoke_templater_regenerate_selected_tells_identical_outputs_apart_by_order() {
    let mut h = KtHarness::new();
    let again = "Dialogue: 0,0:00:01.85,0:00:09.06,T1a,,0,0,0,,{\\k32}ha{\\k28}ru{\\k0} {\\k41}no{\\k0} {\\k25}ka{\\k30}ze{\\k0} {\\k45}ga{\\k0} {\\k22}fu{\\k60}ku\n";
    let input = std::fs::read_to_string(corpus_dir().join("stock-tutorials.ass")).unwrap();
    assert!(input.contains(again));
    let both = h.templated_text(&format!("{input}{again}"), BUILTIN_KARAOKE_TEMPLATER, APPLY);
    let mut session = DocumentSession::new(load_ass_text(&both), false);
    let copies: Vec<LineId> = session
        .document()
        .lines()
        .filter(|l| l.text == FIRST_T1A.as_bytes() && l.effect == b"karaoke")
        .map(|l| l.id)
        .collect();
    assert!(copies.len() >= 2);
    let second_id = *copies.last().unwrap();
    assert_ne!(second_id, copies[0]);
    let edited_line = FIRST_T1A.replacen("{\\k32}ha", "{\\k32}HA", 1);
    assert!(edit_text(&mut session, second_id, &edited_line));
    select(&mut session, &[second_id]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
    let edited_again = again.replacen("{\\k32}ha", "{\\k32}HA", 1);
    assert_eq!(
        saved(&session),
        h.templated_text(
            &format!("{input}{edited_again}"),
            BUILTIN_KARAOKE_TEMPLATER,
            APPLY
        )
    );
}

// parity: KaraokeTemplater.RegenerateSelectedRefusesLinesLeftFromAnotherLine
#[test]
fn karaoke_templater_regenerate_selected_refuses_lines_left_from_another_line() {
    let mut h = KtHarness::new();
    let not_karaoke = |session: &mut DocumentSession, line: LineId| {
        select(session, &[line]);
        let change = DraftChange {
            effect: Some(Vec::new()),
            ..DraftChange::default()
        };
        session.edit_draft(line, &change) && session.commit_draft()
    };
    {
        let mut session = DocumentSession::new(
            load_ass_file(&corpus_dir().join("stock-tutorials.out.ass")),
            false,
        );
        let t2c = session
            .document()
            .lines()
            .find(|l| l.style == b"T2c" && l.effect == b"karaoke")
            .unwrap()
            .id;
        assert!(not_karaoke(&mut session, t2c));
        let first_t1a = line_with_text(session.document(), FIRST_T1A, "karaoke").unwrap();
        select(&mut session, &[first_t1a]);
        assert_eq!(
            h.outcome_of(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED),
            Some(RunOutcome::Cancelled)
        );
        assert!(h.log.contains("Cannot tell which generated lines"));
    }
    {
        let again = "Dialogue: 0,0:00:01.85,0:00:09.06,T1a,,0,0,0,,{\\k32}ha{\\k28}ru{\\k0} {\\k41}no{\\k0} {\\k25}ka{\\k30}ze{\\k0} {\\k45}ga{\\k0} {\\k22}fu{\\k60}ku\n";
        let input = std::fs::read_to_string(corpus_dir().join("stock-tutorials.ass")).unwrap();
        let both = h.templated_text(&format!("{input}{again}"), BUILTIN_KARAOKE_TEMPLATER, APPLY);
        let mut session = DocumentSession::new(load_ass_text(&both), false);
        let copies: Vec<LineId> = session
            .document()
            .lines()
            .filter(|l| {
                l.text == FIRST_T1A.as_bytes() && l.effect == b"karaoke" && l.style == b"T1a"
            })
            .map(|l| l.id)
            .collect();
        assert_eq!(copies.len(), 2);
        assert!(not_karaoke(&mut session, copies[0]));
        select(&mut session, &[copies[1]]);
        assert_eq!(
            h.outcome_of(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED),
            Some(RunOutcome::Cancelled)
        );
    }
}

// parity: KaraokeTemplater.RegenerateSelectedComparesTheOriginalToo
#[test]
fn karaoke_templater_regenerate_selected_compares_the_original_too() {
    let mut h = KtHarness::new();
    let edit_dual =
        |session: &mut DocumentSession, line: LineId, original: Vec<u8>, translation: Vec<u8>| {
            select(session, &[line]);
            let change = DraftChange {
                text: Some(original),
                translation: Some(translation),
                ..DraftChange::default()
            };
            session.edit_draft(line, &change) && session.commit_draft()
        };
    let mut run_case = |source_original: &str| {
        let mut session = DocumentSession::new(
            load_ass_file(&corpus_dir().join("stock-tutorials.out.ass")),
            false,
        );
        let source = session
            .document()
            .lines()
            .find(|l| l.text == FIRST_T1A.as_bytes() && l.effect == b"karaoke")
            .unwrap()
            .clone();
        let mut generated = Vec::new();
        let mut t2c = None;
        for l in session.document().lines() {
            if l.style == source.style && l.effect == b"fx" && l.start.value == source.start.value {
                generated.push((l.id, l.text.clone()));
            }
            if l.style == b"T2c" && l.effect == b"karaoke" {
                t2c = Some(l.id);
            }
        }
        assert!(!generated.is_empty());
        let t2c = t2c.unwrap();
        for (id, text) in generated {
            assert!(edit_dual(
                &mut session,
                id,
                FIRST_T1A.as_bytes().to_vec(),
                text
            ));
        }
        assert!(edit_dual(
            &mut session,
            source.id,
            source_original.as_bytes().to_vec(),
            FIRST_T1A.as_bytes().to_vec()
        ));
        select(&mut session, &[t2c]);
        h.outcome_of(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED)
    };
    assert_eq!(run_case(FIRST_T1A), Some(RunOutcome::Ok), "{}", h.log);
    let changed = FIRST_T1A.replacen("{\\k32}ha", "{\\k32}HA", 1);
    assert_eq!(run_case(&changed), Some(RunOutcome::Cancelled));
    assert!(h.log.contains("Cannot tell which generated lines"));
}

// parity: KaraokeTemplater.SelectedLinesMacroNeedsAKaraokeOrGeneratedLine
#[test]
fn karaoke_templater_selected_lines_macro_needs_a_karaoke_or_generated_line() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(
        load_ass_file(&corpus_dir().join("stock-tutorials.out.ass")),
        false,
    );
    let first = session.document().lines().next().unwrap().id;
    let kara = line_with_text(session.document(), FIRST_T1A, "karaoke").unwrap();
    let last = session.document().lines().last().unwrap().id;
    select(&mut session, &[first]);
    assert_ne!(
        h.validate_of(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED),
        RunOutcome::Ok
    );
    select(&mut session, &[kara]);
    assert_eq!(
        h.validate_of(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED),
        RunOutcome::Ok
    );
    select(&mut session, &[last]);
    assert_eq!(
        h.validate_of(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED),
        RunOutcome::Ok
    );
}

// parity: KaraokeTemplater.SelectedRunNamesProblemLinesByTheirNumbersAfterTheRun
#[test]
fn karaoke_templater_selected_run_names_problem_lines_by_their_numbers_after_the_run() {
    let mut h = KtHarness::new();
    let mut text = std::fs::read_to_string(corpus_dir().join("stock-tutorials.out.ass")).unwrap();
    text.push_str(
        "Comment: 0,0:00:00.00,0:00:05.00,T2c,,0,0,0,template syl,{\\pos(!nosuch.field!,$y)}\n",
    );
    let mut session = DocumentSession::new(load_ass_text(&text), false);
    let t2c = session
        .document()
        .lines()
        .find(|l| l.style == b"T2c" && l.effect == b"karaoke")
        .unwrap()
        .id;
    let broken = session.document().lines().last().unwrap().id;
    let count = session.document().lines().count();
    select(&mut session, &[t2c]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
    let lines: Vec<_> = session.document().lines().collect();
    assert!(lines.len() > count);
    let number = lines.iter().position(|l| l.id == broken).unwrap() + 1;
    assert_eq!(number, lines.len());
    assert!(
        h.log.contains(&format!("Template Line: {number}\n\n")),
        "{}",
        h.log
    );
    assert_eq!(session.selection().selected, [broken].into_iter().collect());
}

// parity: KaraokeTemplater.WholeRunReportsWhatEachTemplateCost
#[test]
fn karaoke_templater_whole_run_reports_what_each_template_cost() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(
        load_ass_file(&corpus_dir().join("stock-tutorials.ass")),
        false,
    );
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let generated = session
        .document()
        .lines()
        .filter(|l| l.effect == b"fx")
        .count() as i64;
    assert_eq!(h.report["report"], "karaoke-templater");
    assert_eq!(h.report["version"], 1);
    assert_eq!(h.report["mode"], "all");
    assert_eq!(h.report["karaoke_lines"], 6);
    assert_eq!(h.report["generated"], generated);
    assert_eq!(h.report["problems"], 0);
    assert!(h.report["seconds"].as_f64().unwrap() >= h.report["prepare_seconds"].as_f64().unwrap());
    let templates = h.report["templates"].as_array().unwrap();
    assert_eq!(templates.len(), 5);
    let mut sum = 0;
    for (k, t) in templates.iter().enumerate() {
        assert_eq!(t["line"], (k + 1) as i64);
        assert!(t["seconds"].as_f64().unwrap() >= 0.0);
        sum += t["generated"].as_i64().unwrap();
    }
    assert_eq!(sum, generated);
    assert_eq!(templates[0]["effect"], "template line");
    assert_eq!(templates[0]["style"], "T1a");
    assert_eq!(templates[4]["effect"], "template syl");
    assert_eq!(templates[4]["generated"], 13);
}

// parity: KaraokeTemplater.ReportCountsTheProblems
#[test]
fn karaoke_templater_report_counts_the_problems() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(load_ass_file(&corpus_dir().join("errors.ass")), false);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let log_count = h.log.matches(" Line: ").count() as i64;
    assert_eq!(h.report["problems"], log_count);
    assert!(h.report["problems"].as_i64().unwrap() > 9);
}

// parity: KaraokeTemplater.SelectedRunReportsTheSelectedLinesWork
#[test]
fn karaoke_templater_selected_run_reports_the_selected_lines_work() {
    let mut h = KtHarness::new();
    let mut text = std::fs::read_to_string(corpus_dir().join("stock-tutorials.out.ass")).unwrap();
    text.push_str(
        "Comment: 0,0:00:00.00,0:00:05.00,T2c,,0,0,0,template syl,{\\an5\\pos($scenter,!$smiddle+40!)}\n",
    );
    let mut session = DocumentSession::new(load_ass_text(&text), false);
    let t2c = session
        .document()
        .lines()
        .find(|l| l.style == b"T2c" && l.effect == b"karaoke")
        .unwrap()
        .id;
    let added = session.document().lines().last().unwrap().id;
    select(&mut session, &[t2c]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
    let generated = session
        .document()
        .lines()
        .filter(|l| l.generated_from == t2c)
        .count() as i64;
    assert_eq!(h.report["mode"], "selected");
    assert_eq!(h.report["karaoke_lines"], 1);
    assert_eq!(h.report["generated"], generated);
    assert_eq!(generated, 26);
    let templates = h.report["templates"].as_array().unwrap();
    assert_eq!(templates.len(), 6);
    let lines: Vec<_> = session.document().lines().collect();
    let last = templates.last().unwrap();
    assert_eq!(lines[last["line"].as_u64().unwrap() as usize - 1].id, added);
    assert_eq!(last["generated"], 13);
    assert_eq!(templates[0]["generated"], 0);
}

// parity: KaraokeTemplater.ReportedProblemsSayWhereInTheLineTheyAre
#[test]
fn karaoke_templater_reported_problems_say_where_in_the_line_they_are() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(load_ass_file(&corpus_dir().join("errors.ass")), false);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let issues = issues_of(&h.report);
    assert_eq!(issues[&3].len(), 1);
    let expr = &issues[&3][0];
    assert_eq!(expr.kind, "template");
    assert!(
        expr.message
            .starts_with("Runtime error in template expression: ")
    );
    assert!(
        expr.message
            .ends_with("Template with expression: {\\pos(!nosuch.field!,$y)}"),
        "{}",
        expr.message
    );
    assert_eq!(expr.start, 7);
    assert_eq!(expr.length, 14);
    assert_eq!(issues[&4].len(), 1);
    assert!(
        issues[&4][0]
            .message
            .starts_with("Error parsing expression: ")
    );
    assert_eq!(issues[&4][0].start, 7);
    assert_eq!(issues[&4][0].length, 5);
    assert_eq!(issues[&5].len(), 1);
    assert_eq!(
        issues[&5][0].message,
        "Unknown variable name: nosuchvar\nIn karaoke template: {\\pos($x,$nosuchvar)}"
    );
    assert_eq!(issues[&5][0].start, 10);
    assert_eq!(issues[&5][0].length, 10);
    assert!(!issues[&1].is_empty());
    assert_eq!(issues[&1][0].kind, "code");
    assert_eq!(issues[&1][0].start, 0);
    assert!(!issues[&6].is_empty());
    assert_eq!(issues[&6][0].start, 0);
    assert!(!issues.contains_key(&10) && !issues.contains_key(&11));
}

// parity: KaraokeTemplater.NamedTemplateProblemsArePlacedInTheirOwnLine
#[test]
fn karaoke_templater_named_template_problems_are_placed_in_their_own_line() {
    let mut h = KtHarness::new();
    let text = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Err,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,template line joined,{\\t($start,$end,\\fscx!100+20!)}\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,template line joined,{\\pos($x,$nosuchvar)}\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,template line joined,{\\fscy!nosuch.field!}\nDialogue: 0,0:00:01.00,0:00:03.00,Err,,0,0,0,,{\\k50}ha{\\k50}ru\n";
    let mut session = DocumentSession::new(load_ass_text(text), false);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let issues = issues_of(&h.report);
    assert!(!issues.contains_key(&1));
    assert_eq!(issues[&2].len(), 1);
    assert_eq!(issues[&2][0].start, 10);
    assert_eq!(issues[&2][0].length, 10);
    assert_eq!(issues[&3].len(), 1);
    assert_eq!(issues[&3][0].start, 7);
    assert_eq!(issues[&3][0].length, 14);
}

// parity: KaraokeTemplater.AnExpressionFromAVariableHasNoPlaceInTheText
#[test]
fn karaoke_templater_an_expression_from_a_variable_has_no_place_in_the_text() {
    let mut h = KtHarness::new();
    let text = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Err,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:05.00,Err,,0,0,0,template line,{$actor\\fscx!nosuch.field!}\nDialogue: 0,0:00:01.00,0:00:03.00,Err,!nosuch.actor!,0,0,0,,{\\k50}ha{\\k50}ru\n";
    let mut session = DocumentSession::new(load_ass_text(text), false);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
    let issues = issues_of(&h.report);
    assert_eq!(issues[&1].len(), 2);
    let mut by_expr: BTreeMap<String, IssueEntry> = BTreeMap::new();
    for item in &issues[&1] {
        let second_line = item.message.lines().nth(1).unwrap_or("").to_owned();
        by_expr.insert(second_line, item.clone());
    }
    let injected = &by_expr["Expression producing error: nosuch.actor"];
    assert_eq!(injected.start, 0);
    let written = &by_expr["Expression producing error: nosuch.field"];
    assert_eq!(written.start, 13);
    assert_eq!(written.length, 14);
}

// parity: KaraokeTemplater.SelectedRunPlacesProblemsInTheLinesAfterTheRun
#[test]
fn karaoke_templater_selected_run_places_problems_in_the_lines_after_the_run() {
    let mut h = KtHarness::new();
    let mut text = std::fs::read_to_string(corpus_dir().join("stock-tutorials.out.ass")).unwrap();
    text.push_str(
        "Comment: 0,0:00:00.00,0:00:05.00,T2c,,0,0,0,template syl,{\\pos(!nosuch.field!,$y)}\n",
    );
    let mut session = DocumentSession::new(load_ass_text(&text), false);
    let t2c = session
        .document()
        .lines()
        .find(|l| l.style == b"T2c" && l.effect == b"karaoke")
        .unwrap()
        .id;
    select(&mut session, &[t2c]);
    assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED));
    let issues = issues_of(&h.report);
    assert_eq!(issues.len(), 1);
    let (&line_no, entries) = issues.iter().next().unwrap();
    assert_eq!(line_no as usize, session.document().lines().count());
    assert_eq!(entries[0].start, 7);
}

// parity: KaraokeTemplater.StockTemplaterAttachesNoReport
#[test]
fn karaoke_templater_stock_templater_attaches_no_report() {
    let mut h = KtHarness::new();
    let mut session = DocumentSession::new(
        load_ass_file(&corpus_dir().join("stock-tutorials.ass")),
        false,
    );
    assert!(h.apply(&mut session, &pristine_script(), APPLY));
    assert!(h.report.is_null());
}

// parity: KaraokeTemplater.KanjiTimerHashSyllablesHighlightOncePerSyllable
#[test]
fn karaoke_templater_kanji_timer_hash_syllables_highlight_once_per_syllable() {
    let mut h = KtHarness::new();
    let mut highlights = |line_text: &str| {
        let text = format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Kanji,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:05.00,Kanji,,0,0,0,template syl multi,{{\\t($start,$end,\\bord5)}}\nDialogue: 0,0:00:01.00,0:00:02.15,Kanji,,0,0,0,,{line_text}\n"
        );
        let mut session = DocumentSession::new(load_ass_text(&text), false);
        assert!(h.apply(&mut session, BUILTIN_KARAOKE_TEMPLATER, APPLY));
        let mut out = Vec::new();
        for l in session.document().lines() {
            if l.effect != b"fx" {
                continue;
            }
            let fx = String::from_utf8_lossy(&l.text);
            let Some(t) = fx.find("\\t(") else {
                continue;
            };
            let comma = fx[t..].find(',').unwrap() + t;
            let comma2 = fx[comma + 1..].find(',').unwrap() + comma + 1;
            let shown = &fx[fx.rfind('}').unwrap() + 1..];
            if shown.is_empty() {
                continue;
            }
            out.push(format!("{} {shown}", &fx[t + 3..comma2]));
        }
        out
    };
    let multi = "{\\k15}外{\\k16}道{\\k13}攻{\\k9}撃、{\\k7}#{\\k6}腐{\\k9}#{\\k9}#{\\k12}蝕{\\k12}攻{\\k7}撃";
    let merged = "{\\k15}外{\\k16}道{\\k13}攻{\\k16}撃、{\\k24}腐{\\k12}蝕{\\k12}攻{\\k7}撃";
    assert_eq!(
        highlights(multi),
        vec![
            "0,150 外",
            "150,310 道",
            "310,440 攻",
            "440,530 撃、",
            "530,600 撃、",
            "600,660 腐",
            "660,750 腐",
            "750,840 腐",
            "840,960 蝕",
            "960,1080 攻",
            "1080,1150 撃",
        ]
    );
    assert_eq!(
        highlights(merged),
        vec![
            "0,150 外",
            "150,310 道",
            "310,440 攻",
            "440,600 撃、",
            "600,840 腐",
            "840,960 蝕",
            "960,1080 攻",
            "1080,1150 撃",
        ]
    );
}
