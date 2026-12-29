mod karaoke_support;

use hikari_ass::{KARA_FROM_KEY, extradata_value, load_ass};
use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, LuaScriptHost, RunOutcome, ScriptHostEvent, ScriptHostState,
    apply_macro_result, snapshot_for_macro,
};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_hss::{
    CompileError, CompileOptions, GeneratedAssLine, GeneratorFailure, HssBlock, HssDocument, HssId,
    ImportOptions, NoopGeneratorProvider, compile_to_ass, encode_hss, import_ass, parse_hss,
};
use hikari_hss_generate::{Generators, Inputs, LuaHelper, LuaPermission, Services, generated_line};
use hikari_lua_protocol::{HostService, HostServiceReply, HostServiceRequest};
use hikari_subtitle::LineId;
use karaoke_support::{
    FakeMeasure, corpus_dir, encode_ass_text, fake_measure_reply, helper_path, include_dir,
    load_ass_text, without_karaoke_marks,
};
use serde_json::Value as JsonValue;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const APPLY: &str = "Apply karaoke template";
const UPSTREAM_KARAOK_APPLY: &str = "Apply karaoke template (modded with furigana)";
const UPSTREAM_KARAOK_NO_FURI: &str = "Apply karaoke template (modded)";

fn pristine_script() -> String {
    corpus_dir()
        .join("kara-templater-aegisub-3.2.2.lua")
        .to_string_lossy()
        .into_owned()
}

fn karaok_dir() -> PathBuf {
    corpus_dir().join("karaok")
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

#[test]
fn karaoke_templater_stock_documents_match_aegisub_322_byte_for_byte() {
    let mut h = KtHarness::new();
    let docs = list_corpus(&corpus_dir());
    assert_eq!(docs.len(), 9);
    let pristine = pristine_script();
    let bundled_before = corpus_dir().join("kara-templater-hikari.lua");
    let scripts = [
        pristine.as_str(),
        bundled_before.to_str().unwrap(),
        BUILTIN_KARAOKE_TEMPLATER,
    ];
    for name in docs {
        let doc = corpus_dir().join(&name);
        let golden = golden_of(&doc);
        for script in scripts {
            assert_eq!(
                h.templated_file(&doc, script, APPLY),
                golden,
                "{script} mismatch on {name}"
            );
        }
    }
}

#[test]
fn karaoke_templater_departures_match_their_goldens() {
    let mut h = KtHarness::new();
    for (dir, count) in [(corpus_dir(), 3), (karaok_dir(), 16)] {
        let dir = dir.join("departures");
        let docs = list_corpus(&dir);
        assert_eq!(docs.len(), count);
        for name in docs {
            let doc = dir.join(&name);
            let made = h.templated_file(&doc, BUILTIN_KARAOKE_TEMPLATER, APPLY);
            assert_eq!(made, golden_of(&doc), "{name}");
        }
    }
}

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

fn hss_of(ass: &str) -> HssDocument {
    let options = ImportOptions {
        source_filename: None,
        seed: HssId::parse("a2b3c4d5").ok(),
        generators_as_lines: false,
    };
    let imported = import_ass(ass.as_bytes(), &options).expect("it imports");
    parse_hss(&encode_hss(&imported.document)).document
}

fn compiled_hss(file: &HssDocument, lua: LuaPermission) -> Result<SubtitleDocument, CompileError> {
    compiled_hss_with_timeout(file, lua, None)
}

fn compiled_hss_with_timeout(
    file: &HssDocument,
    lua: LuaPermission,
    lua_timeout: Option<std::time::Duration>,
) -> Result<SubtitleDocument, CompileError> {
    let generators = Generators {
        inputs: Inputs {
            lua,
            lua_timeout,
            services: Services {
                text: Some(Arc::new(FakeMeasure)),
                templater: Some(LuaHelper {
                    path: helper_path(),
                    include: include_dir(),
                }),
                ..Services::default()
            },
            ..Inputs::default()
        },
    };
    let compiled = compile_to_ass(file, None, &generators, &CompileOptions::default())?;
    let mut document = SubtitleDocument::new(load_ass(&compiled.ass_bytes).document);
    document.remove_lines_if(|line| extradata_value(line.extra(), KARA_FROM_KEY).is_none());
    Ok(document)
}

fn effect_lines(document: &SubtitleDocument) -> Vec<GeneratedAssLine> {
    document
        .lines()
        .filter(|line| !line.comment && line.effect == b"fx")
        .map(|line| GeneratedAssLine {
            extradata: Vec::new(),
            ..generated_line(line)
        })
        .collect()
}

fn aegisub_sources(file: &HssDocument) -> String {
    let options = CompileOptions {
        include_sources_for_aegisub: true,
        ..CompileOptions::default()
    };
    let compiled = compile_to_ass(file, None, &NoopGeneratorProvider, &options).unwrap();
    let text = String::from_utf8(compiled.ass_bytes).unwrap();
    let sources = text.lines().filter(|line| !line.starts_with("Dialogue:"));
    sources.collect::<Vec<_>>().join("\n")
}

#[test]
fn templates_of_a_hss_make_the_lines_they_make_in_an_ass() {
    let mut h = KtHarness::new();
    for (name, keeps_the_karaoke_exactly) in [
        ("late-template.ass", true),
        ("stock-furigana.ass", false),
        ("stock-inline-fx.ass", false),
        ("karaok/code-units.ass", false),
        ("karaok/furigana.ass", true),
        ("karaok/leading-text.ass", false),
        ("karaok/ln-kara.ass", false),
        ("karaok/style.ass", true),
        ("km-minimal.ass", false),
        ("stock-environment.ass", false),
        ("stock-modifiers.ass", false),
        ("stock-tutorials.ass", false),
        ("karaok/classes.ass", false),
        ("karaok/environment.ass", false),
    ] {
        let path = corpus_dir().join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        let without_chance = text.replace("math.random(", "math.max(");
        let lines = without_chance.split_inclusive('\n');
        let not_run_yet: String = lines.filter(|line| !line.contains(",fx,")).collect();
        let file = hss_of(&not_run_yet);
        let made = compiled_hss(&file, LuaPermission::Allowed).unwrap();
        let wanted = if keeps_the_karaoke_exactly {
            golden_of(&path)
        } else {
            h.templated_text(&aegisub_sources(&file), BUILTIN_KARAOKE_TEMPLATER, APPLY)
        };
        let (made, wanted) = (effect_lines(&made), effect_lines(&load_ass_text(&wanted)));
        assert!(!wanted.is_empty(), "{name}");
        for (made, wanted) in made.iter().zip(&wanted) {
            assert_eq!(made, wanted, "{name}");
        }
        assert_eq!(made.len(), wanted.len(), "{name}");
    }
}

#[test]
fn a_hss_template_that_fails_stops_the_compile_and_is_named() {
    let text = std::fs::read_to_string(corpus_dir().join("errors.ass")).unwrap();
    let file = hss_of(&text);
    let Err(CompileError::Generator { block, failure, .. }) =
        compiled_hss(&file, LuaPermission::Allowed)
    else {
        panic!("it compiled");
    };
    assert!(
        matches!(failure, GeneratorFailure::Script(_)),
        "{failure:?}"
    );
    let failed = file.blocks.iter().find_map(|found| match found {
        HssBlock::Template(template) if template.id == block => Some(template),
        _ => None,
    });
    assert!(failed.unwrap().body[0].contains("function (broken"));
}

#[test]
fn a_hss_template_without_end_is_stopped_and_named() {
    let run = |kind: &str, body: &str| {
        let text = format!(
            "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1280 720\n\n[style Song]\nfont: 60 Arial\n\n\
             [karaoke k7d4n2ce] 0:01 0:05\nstyle: Song\n~ 0 ho\n\n\
             [template t2k2m7qa]\nclass: syl\nstyle: Song\nbody:\n  {{\\an5}}\n\n\
             [template t5k2m7qa]\nclass: syl\nstyle: Song\nkind: {kind}\nloop: 4000000000\nbody:\n  {body}\n"
        );
        compiled_hss(&parse_hss(text.as_bytes()).document, LuaPermission::Allowed)
    };
    for (kind, body) in [("code", "x = 1"), ("template", &"x".repeat(1 << 16))] {
        let Err(CompileError::Generator { block, failure, .. }) = run(kind, body) else {
            panic!("it compiled");
        };
        assert_eq!(block.to_string(), "t5k2m7qa");
        let too_many = GeneratorFailure::Tool("hss-failure-too-many-lines");
        assert_eq!(failure, too_many);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_helper_of_a_hss_has_a_memory_limit() {
    let text = "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1280 720\n\n[style Song]\nfont: 60 Arial\n\n\
         [karaoke k7d4n2ce] 0:01 0:05\nstyle: Song\n~ 0 ho\n\n\
         [template t5k2m7qa]\nclass: syl\nstyle: Song\nnoblank\nbody:\n  \
         !_G.io.open('/proc/self/limits'):read('*a'):match('Max data size%s+(%d+)')!|\n";
    let file = parse_hss(text.as_bytes()).document;
    let made = effect_lines(&compiled_hss(&file, LuaPermission::Allowed).unwrap());
    assert_eq!(made[0].text, "4294967296|ho");
}

#[test]
fn templates_of_a_hss_run_in_file_order_and_once_without_others() {
    let run = |templates: &str| {
        let text = format!(
            "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1280 720\n\n[style Song]\nfont: 60 Arial\n\n\
             [karaoke k7d4n2ce] 0:01 0:05\nstyle: Song\n~ 0 ho\n\n{templates}"
        );
        compiled_hss(&parse_hss(text.as_bytes()).document, LuaPermission::Allowed)
    };
    let template = |id: &str, templater: &str, text: &str| {
        format!(
            "[template {id}]\ntemplater: {templater}\nstyle: Song\nnotext\nnoblank\nbody:\n  {text}\n\n"
        )
    };
    let mixed = [
        template("t2k2m7qa", "karaok", "first"),
        template("t3k2m7qa", "aegisub", "second"),
        template("t4k2m7qa", "karaok", "third"),
    ];
    let made = effect_lines(&run(&mixed.concat()).unwrap());
    let texts: Vec<&str> = made.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts, ["first", "third", "second"]);

    let once = "[template t5k2m7qa]\nkind: code\nclass: once\nbody:\n  _G.error('it ran')\n";
    let Err(CompileError::Generator { failure, .. }) = run(once) else {
        panic!("the code did not run");
    };
    assert!(
        matches!(&failure, GeneratorFailure::Script(words) if words.contains("it ran")),
        "{failure:?}"
    );
}

#[test]
fn syllables_of_a_hss_stand_side_by_side() {
    let text = "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1280 720\n\n\
         [style Song]\nfont: 60 Arial\nalign: 8\nmargins: 40 40 60\n\n\
         [karaoke k7d4n2ce] 0:01 0:05\nstyle: Song\n~ 0 ho\n~ 60 shi\n~ 120 no\n\n\
         [template t5k2m7qa]\nclass: syl\nstyle: Song\nnoblank\nbody:\n  {\\pos($sleft,$sright)}\n";
    let file = parse_hss(text.as_bytes()).document;
    let made = effect_lines(&compiled_hss(&file, LuaPermission::Denied).unwrap());
    let edges: Vec<(i32, i32)> = made
        .iter()
        .map(|line| {
            let pos = line.text.split_once("\\pos(").unwrap().1;
            let (left, right) = pos.split_once(')').unwrap().0.split_once(',').unwrap();
            (left.parse().unwrap(), right.parse().unwrap())
        })
        .collect();
    assert_eq!(edges.len(), 3);
    assert!(
        edges.windows(2).all(|two| two[0].1 == two[1].0),
        "{edges:?}"
    );
    assert!((edges[0].0 + edges[2].1 - 1280).abs() <= 1, "{edges:?}");
}

#[test]
fn a_hss_line_keeps_its_random_effect_when_another_line_changes() {
    let file = |other: &str| {
        let text = format!(
            "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1280 720\n\n[style Romaji]\nfont: 40 Arial\n\n\
             [karaoke k7d4n2ce] 0:01 0:03\nstyle: Romaji\n~ 0 {other}\n\n\
             [karaoke k7d4n2cf] 0:04 0:06\nstyle: Romaji\n~ 0 hi\n~ 50 ka\n\n\
             [template t5k2m7qa]\nclass: syl\nstyle: Romaji\nbody:\n  {{\\frz!math.random(1000000)!}}\n"
        );
        let file = parse_hss(text.as_bytes()).document;
        effect_lines(&compiled_hss(&file, LuaPermission::Allowed).unwrap())
    };
    let (one, two) = (file("a"), file("a\n~ 30 b\n~ 60 c"));
    let last = |lines: &[GeneratedAssLine]| lines[lines.len() - 2..].to_vec();
    assert_eq!(last(&one), last(&two));
    let turn = |line: &GeneratedAssLine| line.text.split('}').next().unwrap().to_owned();
    assert_ne!(turn(&last(&one)[0]), turn(&last(&one)[1]));
}

#[test]
fn a_change_finds_its_template_line_by_unit_and_loop_pass() {
    let changed = |templater: &str, class: &str, change: &str| {
        let (fields, was) = change.split_once('|').unwrap();
        let text = format!(
            "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1280 720\n\n[style Romaji]\nfont: 40 Arial\n\n\
             [style Kanji]\nfont: 40 Arial\n\n\
             [karaoke k7d4n2cf] 0:04 0:06\nstyle: Romaji\n~ 0 hi\n~ 50 kano\n  + 80\n  + 90\n\
             kanji-style: Kanji\nkanji:\n  1 日\n  1 本\n\n\
             [template t5k2m7qa]\n{class}\ntemplater: {templater}\nstyle: Romaji\nstyle: Kanji\nbody:\n  {{\\an5}}\n\n\
             [change c3p6m2qa]\nsource: k7d4n2cf\nby: t5k2m7qa\n{fields}was-text: {was}\n> found\n"
        );
        let parsed = parse_hss(text.as_bytes());
        assert!(!parsed.document.is_read_only(), "{:?}", parsed.diagnostics);
        let lines = effect_lines(&compiled_hss(&parsed.document, LuaPermission::Allowed).unwrap());
        let found: Vec<usize> = (0..lines.len())
            .filter(|at| lines[*at].text == "found")
            .collect();
        found
    };
    for (templater, class, change, at) in [
        ("karaok", "class: line", "|{\\an5}hikano", 0),
        (
            "aegisub",
            "class: syl\nloop: 2",
            "at: syl 2 loop 2\nunit: kano\n|{\\an5}kano",
            5,
        ),
        (
            "karaok",
            "class: syl\nloop: 2",
            "at: syl 2 loop 2\nunit: kano\n|{\\an5}kano",
            3,
        ),
        (
            "aegisub",
            "class: syl\nchar",
            "at: syl 2 char 3\nunit: kano\n|{\\an5}n",
            4,
        ),
        (
            "aegisub",
            "class: syl\nmulti",
            "at: highlight 3\nunit: kano\n|{\\an5}kano",
            3,
        ),
        ("karaok", "class: char", "at: char 4\nunit: a\n|{\\an5}a", 3),
        (
            "aegisub",
            "class: syl",
            "at: kanji syl 2\nunit: 本\n|{\\an5}本",
            5,
        ),
    ] {
        assert_eq!(changed(templater, class, change), [at], "{class} {change}");
    }
}

#[test]
fn lua_infinite_loop_in_template_aborts_on_timeout() {
    let cases = [
        (
            "plain_loop",
            "!(function() local i=0; while true do i=i+1 end; return i end)()!",
        ),
        (
            "pcall_loop",
            "!(function() local function spin() while true do end end; while true do _G.pcall(spin) end end)()!",
        ),
        (
            "pcall_swallow",
            "!(function() local function spin() while true do end end; _G.pcall(spin); return 'escaped' end)()!",
        ),
        (
            "xpcall_swallow",
            "!(function() local function spin() while true do end end; _G.xpcall(spin, function() return 'benign' end); return 'escaped' end)()!",
        ),
        (
            "jit_reenable",
            "!(function() if _G.jit and _G.jit.on then _G.jit.on() end; local i=0; while true do i=i+1 end; return i end)()!",
        ),
    ];
    for (name, expr) in cases {
        let text = format!(
            "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1280 720\n\n[style Song]\nfont: 60 Arial\n\n\
             [karaoke k7d4n2ce] 0:01 0:05\nstyle: Song\n~ 0 ho\n\n\
             [template t5k2m7qa]\nclass: syl\nstyle: Song\nbody:\n  {expr}\n"
        );
        let file = parse_hss(text.as_bytes()).document;
        let result = compiled_hss_with_timeout(
            &file,
            LuaPermission::Allowed,
            Some(std::time::Duration::from_millis(150)),
        );
        let Err(CompileError::Generator { block, failure, .. }) = result else {
            panic!("{name}: infinite Lua loop should have timed out");
        };
        assert_eq!(block.to_string(), "t5k2m7qa", "{name}");
        assert!(
            matches!(&failure, GeneratorFailure::Script(msg) if msg.contains("timed out")),
            "{name}: expected timeout failure, got {failure:?}"
        );
    }
}

#[test]
fn karaok_char_noblank_preserves_thai_graphemes_and_skips_ass_linebreaks() {
    let text = "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1280 720\n\n[style Song]\nfont: 60 Arial\n\n\
         [karaoke k7d4n2ce] 0:01 0:05\nstyle: Song\n~ 0 กิ้\\Nน้ำ\\n\\h\n\n\
         [template t5k2m7qa]\ntemplater: karaok\nclass: char\nstyle: Song\nnoblank\nbody:\n  {\\an5}\n";
    let file = parse_hss(text.as_bytes()).document;
    let made = effect_lines(&compiled_hss(&file, LuaPermission::Denied).unwrap());
    let texts: Vec<&str> = made.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts, ["{\\an5}กิ้", "{\\an5}น้ำ"]);
}

#[test]
fn hikari_templater_runs_variables_without_trust_and_rejects_lua() {
    let plain = "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1280 720\n\n[style Song]\nfont: 60 Arial\n\n\
         [karaoke k7d4n2ce] 0:01 0:05\nstyle: Song\n~ 0 ki\n~ 50 mi\n\n\
         [template t5k2m7qa]\ntemplater: hikari\nclass: syl\nstyle: Song\nnoblank\nbody:\n  {\\pos($scenter,$smiddle)}\n";
    let doc = parse_hss(plain.as_bytes()).document;
    let made = effect_lines(&compiled_hss(&doc, LuaPermission::Denied).unwrap());
    assert_eq!(made.len(), 2);
    assert!(made[0].text.ends_with("ki") && made[0].text.contains("\\pos("));
    assert!(made[1].text.ends_with("mi") && made[1].text.contains("\\pos("));

    let with_lua = plain.replace("{\\pos($scenter,$smiddle)}", "{\\frz!syl.i!}");
    let doc_lua = parse_hss(with_lua.as_bytes()).document;
    let Err(CompileError::Generator { failure, .. }) =
        compiled_hss(&doc_lua, LuaPermission::Allowed)
    else {
        panic!("hikari templater must reject Lua expressions");
    };
    assert!(
        matches!(&failure, GeneratorFailure::Script(msg) if msg.contains("Lua-free")),
        "{failure:?}"
    );
}
