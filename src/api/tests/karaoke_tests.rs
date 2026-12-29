use std::collections::BTreeMap;

use hikari_api::{
    AiReviewHost, AlignRequest, AlignResult, AlignedWord, Api, ApiHost, ApiResult, Caller,
    DocumentHost, KaraokeHost, KaraokeTemplaterHost, StagedFile, TemplatePreviewOutcome,
    WorkspaceDocument, errors, validate,
};
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_automation::SharedLuaTrust;
use hikari_document::{ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_lua_protocol::{MacroResult, MacroSnapshot};
use hikari_subtitle::decode_styles;
use serde_json::{Value, json};

const SONG: &[u8] = include_bytes!("../../../tests/fixtures/karaoke/song.ass");

fn ai_caller() -> Caller {
    Caller {
        id: "test.ai".to_owned(),
        label: "Test AI".to_owned(),
        all_documents: true,
        skills: true,
        ..Caller::default()
    }
}

struct FakeDocs {
    session: DocumentSession,
}

impl FakeDocs {
    fn new() -> Self {
        Self {
            session: DocumentSession::from_loaded(load_ass(SONG)),
        }
    }
}

impl DocumentHost for FakeDocs {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        vec![WorkspaceDocument {
            id: DocumentId(1),
            title: "a.ass".to_owned(),
            path: Some("/subs/a.ass".to_owned()),
            plugin_format: None,
        }]
    }

    fn editing_target(&self) -> Option<DocumentId> {
        Some(DocumentId(1))
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        (document == DocumentId(1)).then_some(&self.session)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        (document == DocumentId(1)).then_some(&mut self.session)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        if document == DocumentId(1) {
            self.session.set_selection(selection);
            true
        } else {
            false
        }
    }

    fn committed(&mut self, _document: DocumentId) {}
}

struct FakeTemplater {
    loaded: bool,
    error: String,
    previews: usize,
}

impl Default for FakeTemplater {
    fn default() -> Self {
        Self {
            loaded: true,
            error: String::new(),
            previews: 0,
        }
    }
}

impl KaraokeTemplaterHost for FakeTemplater {
    fn available(&self) -> bool {
        self.loaded
    }

    fn preview(&mut self, snapshot: &MacroSnapshot) -> TemplatePreviewOutcome {
        self.previews += 1;
        if !self.error.is_empty() {
            return TemplatePreviewOutcome {
                result: None,
                error: self.error.clone(),
            };
        }
        let mut dialogues = snapshot.dialogues.clone();
        let first = (snapshot.info.len() + snapshot.styles.len() + 1) as i32;
        for &index in &snapshot.selected {
            let from = &snapshot.dialogues[(index - first) as usize];
            let mut generated = from.clone();
            generated.id = 0;
            generated.generated_from = from.id;
            generated.layer = 1;
            generated.effect = "fx".to_owned();
            generated.text = format!("{{\\fad(100,100)}}{}", from.text);
            dialogues.push(generated);
        }
        TemplatePreviewOutcome {
            result: Some(MacroResult {
                valid: true,
                info: snapshot.info.clone(),
                styles: snapshot.styles.clone(),
                dialogues,
                selected: Some(snapshot.selected.clone()),
                active: Some(snapshot.active),
                ..MacroResult::default()
            }),
            error: String::new(),
        }
    }
}

#[derive(Default)]
struct FakeKaraoke {
    found: Option<Vec<i32>>,
    templater: FakeTemplater,
    asked: Option<AlignRequest>,
    aligned: AlignResult,
    trust: SharedLuaTrust,
}

impl KaraokeHost for FakeKaraoke {
    fn onsets(&mut self) -> Option<Vec<i32>> {
        self.found.clone()
    }

    fn templater(&mut self) -> Option<&mut dyn KaraokeTemplaterHost> {
        Some(&mut self.templater)
    }

    fn lua_trust(&self) -> SharedLuaTrust {
        self.trust.clone()
    }

    fn align(&mut self, request: &AlignRequest) -> AlignResult {
        self.asked = Some(request.clone());
        self.aligned.clone()
    }
}

#[derive(Default)]
struct FakeReview {
    changes: Vec<String>,
}

impl AiReviewHost for FakeReview {
    fn stage_file(&mut self, _file: StagedFile<'_>) {}

    fn staged(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }

    fn record_document_edit(
        &mut self,
        _document: DocumentId,
        _caller_id: &str,
        _caller_label: &str,
        name: &str,
        _before: &SubtitleDocument,
        _previous: ContentId,
        _session: &DocumentSession,
    ) {
        self.changes.push(name.to_owned());
    }
}

struct Harness {
    api: Api,
    docs: FakeDocs,
    karaoke: FakeKaraoke,
    review: FakeReview,
    use_karaoke: bool,
}

impl Harness {
    fn new() -> Self {
        Self {
            api: Api::new(),
            docs: FakeDocs::new(),
            karaoke: FakeKaraoke::default(),
            review: FakeReview::default(),
            use_karaoke: true,
        }
    }

    fn call_as(&mut self, caller: &Caller, op: &str, params: Value) -> ApiResult {
        let mut host = ApiHost {
            documents: Some(&mut self.docs),
            karaoke: self
                .use_karaoke
                .then_some(&mut self.karaoke as &mut dyn KaraokeHost),
            review: Some(&mut self.review),
            ..ApiHost::default()
        };
        let result = self.api.call(&mut host, caller, op, &params);
        if let Ok(ref value) = result {
            let reg = Api::registry();
            if let Some(spec) = reg.find(op)
                && let Some(failure) = validate(&spec.result, value, reg.defs())
            {
                panic!(
                    "result schema mismatch for {op}: {} ({}) in {value}",
                    failure.path, failure.message
                );
            }
        }
        result
    }

    fn call(&mut self, op: &str, params: Value) -> ApiResult {
        self.call_as(&ai_caller(), op, params)
    }

    fn lines(&mut self, op: &str, params: Value) -> BTreeMap<u64, String> {
        let res = self.call(op, params).unwrap();
        res["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                (
                    l["line"].as_u64().unwrap(),
                    l["text"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    fn write(&mut self, texts: &[(u64, String)]) {
        let edits: Vec<Value> = texts
            .iter()
            .map(|(id, text)| {
                json!({
                    "op": "set_line",
                    "line": id,
                    "fields": { "text": text },
                })
            })
            .collect();
        let rev = self.docs.session.revision();
        self.call(
            "document.apply",
            json!({ "revision": rev, "name": "Karaoke", "edits": edits }),
        )
        .unwrap();
    }
}

#[test]
fn a_fixture_song_is_split_snapped_and_timed_through_the_tools() {
    let mut h = Harness::new();
    let split = h.lines(
        "karaoke.split",
        json!({ "lines": [1, 2], "bySyllable": false }),
    );
    assert_eq!(split.len(), 2);
    assert_eq!(split[&1], "{\\k100}Twinkle {\\k100}twinkle");
    assert_eq!(split[&2], "{\\k120}little {\\k80}star");
    h.write(&[(1, split[&1].clone()), (2, split[&2].clone())]);

    h.karaoke.found = Some(vec![2000, 4250, 9000]);
    let snapped = h.call("karaoke.snap", json!({ "lines": [1, 2] })).unwrap();
    let moved = snapped["lines"].as_array().unwrap();
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0]["line"], json!(2));
    assert_eq!(moved[0]["text"], json!("{\\k125}little {\\k75}star"));
    assert_eq!(moved[0]["moved"], json!(1));

    let timed = h
        .call("karaoke.time", json!({ "line": 1, "ends": [2000, 3000] }))
        .unwrap();
    assert_eq!(timed["text"], json!("{\\k100}Twinkle {\\k100}twinkle"));
    h.write(&[
        (1, timed["text"].as_str().unwrap().to_owned()),
        (2, moved[0]["text"].as_str().unwrap().to_owned()),
    ]);

    let syllables = h.call("karaoke.syllables", json!({ "line": 2 })).unwrap();
    let list = syllables["syllables"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["stripped"], json!("little "));
    assert_eq!(list[0]["start"], json!(3000));
    assert_eq!(list[0]["end"], json!(4250));
    assert_eq!(list[1]["end"], json!(5000));

    let checked = h.call("karaoke.check", json!({})).unwrap();
    assert!(
        checked["problems"].as_array().unwrap().is_empty(),
        "{checked}"
    );
}

#[test]
fn an_untagged_line_is_one_syllable_with_the_lines_times() {
    let mut h = Harness::new();
    let syllables = h.call("karaoke.syllables", json!({ "line": 1 })).unwrap();
    let list = syllables["syllables"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["start"], json!(1000));
    assert_eq!(list[0]["end"], json!(3000));
}

#[test]
fn timing_needs_one_ascending_end_per_syllable() {
    let mut h = Harness::new();
    let count = h
        .call("karaoke.time", json!({ "line": 3, "ends": [5500] }))
        .unwrap_err();
    assert_eq!(count.code, errors::INVALID_PARAMS);

    let order = h
        .call(
            "karaoke.time",
            json!({ "line": 3, "ends": [5500, 5400, 6000, 7000] }),
        )
        .unwrap_err();
    assert_eq!(order.code, errors::INVALID_PARAMS);

    let whole = h
        .call("karaoke.time", json!({ "line": 1, "ends": [2500] }))
        .unwrap();
    assert_eq!(whole["text"], json!("{\\k150}Twinkle twinkle"));
}

#[test]
fn snapping_skips_onsets_that_leave_a_syllable_under_ten_ms() {
    let mut h = Harness::new();
    h.karaoke.found = Some(vec![5995]);
    let snapped = h.lines("karaoke.snap", json!({ "lines": [3], "window": 600 }));
    assert_eq!(snapped[&3], "{\\k50}ki{\\k49}ra{\\k50}ki{\\k50}ra");
}

#[test]
fn onsets_need_audio() {
    let mut h = Harness::new();
    let none = h
        .call("karaoke.onsets", json!({ "start": 0, "end": 10000 }))
        .unwrap_err();
    assert_eq!(none.data["reason"], json!("no_audio"));

    h.karaoke.found = Some(vec![100, 2000, 4000]);
    let some = h
        .call("karaoke.onsets", json!({ "start": 1000, "end": 3000 }))
        .unwrap();
    assert_eq!(some["onsets"], json!([2000]));
}

#[test]
fn the_kanji_timer_copies_the_romaji_syllables() {
    let mut h = Harness::new();
    let result = h
        .call("karaoke.kanji", json!({ "romaji": 3, "kanji": 4 }))
        .unwrap();
    assert_eq!(result["line"], json!(4));
    assert!(result["text"].as_str().unwrap().contains("\\k"));
}

#[test]
fn furigana_needs_a_dictionary() {
    let mut h = Harness::new();
    let err = h
        .call("karaoke.furigana", json!({ "line": 4 }))
        .unwrap_err();
    assert_eq!(err.data["reason"], json!("no_dictionary"));
}

#[test]
fn the_template_preview_changes_nothing() {
    let mut h = Harness::new();
    let revision = h.docs.session.revision();
    let result = h
        .call("karaoke.template_preview", json!({ "line": 3 }))
        .unwrap();
    let generated = result["lines"].as_array().unwrap();
    assert_eq!(generated.len(), 1);
    assert_eq!(generated[0]["effect"], json!("fx"));
    assert_eq!(
        generated[0]["text"],
        json!("{\\fad(100,100)}{\\k50}ki{\\k50}ra{\\k50}ki{\\k50}ra")
    );
    assert_eq!(h.docs.session.revision(), revision);
}

#[test]
fn applying_the_template_is_one_reviewed_step() {
    let mut h = Harness::new();
    let mut reviewed = ai_caller();
    reviewed.reviewed = true;
    let line_count = h.docs.session.document().lines().count();
    let revision = h.docs.session.revision();
    let result = h
        .call_as(
            &reviewed,
            "karaoke.apply_template",
            json!({ "revision": revision, "lines": [3] }),
        )
        .unwrap();
    assert_eq!(result["changed"], json!(true));
    assert_eq!(h.docs.session.document().lines().count(), line_count + 1);
    assert_eq!(h.review.changes.len(), 1);
}

#[test]
fn applying_the_template_refuses_a_stale_revision_or_a_failed_run() {
    let mut h = Harness::new();
    let stale = h
        .call("karaoke.apply_template", json!({ "revision": 999 }))
        .unwrap_err();
    assert_eq!(stale.code, errors::STALE_REVISION);
    assert_eq!(h.karaoke.templater.previews, 0);

    h.karaoke.templater.error = "line 3: bad template".to_owned();
    let rev = h.docs.session.revision();
    let failed = h
        .call("karaoke.apply_template", json!({ "revision": rev }))
        .unwrap_err();
    assert_eq!(failed.data["reason"], json!("templater_failed"));

    h.karaoke.templater.loaded = false;
    let missing = h
        .call("karaoke.template_preview", json!({ "line": 3 }))
        .unwrap_err();
    assert_eq!(missing.data["reason"], json!("no_templater"));
}

fn song_with(lines: &str) -> Harness {
    let mut h = Harness::new();
    let mut song = SONG.to_vec();
    song.extend_from_slice(lines.as_bytes());
    h.docs.session = DocumentSession::from_loaded(load_ass(&song));
    h
}

fn run_templater(h: &mut Harness) -> [ApiResult; 2] {
    let preview = h.call("karaoke.template_preview", json!({ "line": 3 }));
    let revision = h.docs.session.revision();
    let apply = h.call(
        "karaoke.apply_template",
        json!({ "revision": revision, "lines": [3] }),
    );
    [preview, apply]
}

#[test]
fn templates_with_lua_run_only_in_a_document_the_user_trusts() {
    for lines in [
        "Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,code once,x = 1\n",
        "Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\frz!syl.i!}\n",
        "Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,$actor\n\
         Dialogue: 0,0:00:07.00,0:00:08.00,Default,!x!,0,0,0,,{\\k50}la\n",
    ] {
        let mut h = song_with(lines);
        let revision = h.docs.session.revision();
        for result in run_templater(&mut h) {
            let refused = result.unwrap_err();
            assert_eq!(refused.code, errors::REFUSED, "{lines}");
            assert_eq!(refused.data["reason"], json!("lua_not_trusted"), "{lines}");
        }
        assert_eq!(h.karaoke.templater.previews, 0, "{lines}");
        assert_eq!(h.docs.session.revision(), revision, "{lines}");

        h.karaoke.trust.borrow_mut().trust(&h.docs.session);
        for result in run_templater(&mut h) {
            assert!(result.is_ok(), "{lines}: {result:?}");
        }
        assert_eq!(h.karaoke.templater.previews, 2, "{lines}");

        h.docs.session = song_with(lines).docs.session;
        assert!(run_templater(&mut h).iter().all(Result::is_err), "{lines}");
    }
}

#[test]
fn templates_without_lua_run_without_trust() {
    let mut h =
        song_with("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\fad(9,9)}\n");
    for result in run_templater(&mut h) {
        assert!(result.is_ok(), "{result:?}");
    }

    h.docs.session.set_protected(true);
    let [_, applied] = run_templater(&mut h);
    assert_eq!(applied.unwrap_err().code, errors::PROTECTED);
}

#[test]
fn align_sends_the_lines_words_and_span() {
    let mut h = Harness::new();
    h.karaoke.aligned = AlignResult {
        outcome: "aligned".to_owned(),
        message: String::new(),
        words: vec![
            AlignedWord {
                text: "Twinkle".to_owned(),
                start_ms: 1100,
                end_ms: 1800,
            },
            AlignedWord {
                text: "twinkle".to_owned(),
                start_ms: 1900,
                end_ms: 2900,
            },
        ],
    };
    let result = h
        .call(
            "karaoke.align",
            json!({ "lines": [1, 2], "program": "whisperx", "language": "en" }),
        )
        .unwrap();
    let asked = h.karaoke.asked.as_ref().unwrap();
    assert_eq!(asked.start_ms, 1000);
    assert_eq!(asked.end_ms, 5000);
    assert_eq!(asked.text, "Twinkle twinkle\nlittle star");
    assert_eq!(asked.language, "en");
    let words = result["words"].as_array().unwrap();
    assert_eq!(words.len(), 2);
    assert_eq!(words[1]["start"], json!(1900));

    let broken =
        "Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,{\\k50}first\\Nsecond\\hthird\n";
    let mut h = song_with(broken);
    let line = h.docs.session.document().lines().last().unwrap().id.0;
    h.karaoke.aligned.outcome = "aligned".to_owned();
    h.call(
        "karaoke.align",
        json!({ "lines": [line], "program": "whisperx" }),
    )
    .unwrap();
    let asked = h.karaoke.asked.as_ref().unwrap();
    assert_eq!(asked.text, "first second third");
}

#[test]
fn align_names_a_missing_program_and_checks_mfas_models() {
    let mut h = Harness::new();
    let mfa = h
        .call("karaoke.align", json!({ "lines": [1], "program": "mfa" }))
        .unwrap_err();
    assert_eq!(mfa.code, errors::INVALID_PARAMS);

    let flag = h
        .call(
            "karaoke.align",
            json!({ "lines": [1], "program": "whisperx", "language": "--model" }),
        )
        .unwrap_err();
    assert_eq!(flag.code, errors::INVALID_PARAMS);

    h.karaoke.aligned = AlignResult {
        outcome: "missing".to_owned(),
        message: "WhisperX is not installed.".to_owned(),
        words: Vec::new(),
    };
    let missing = h
        .call(
            "karaoke.align",
            json!({ "lines": [1], "program": "whisperx" }),
        )
        .unwrap_err();
    assert_eq!(missing.code, errors::UNAVAILABLE);
    assert_eq!(missing.data["reason"], json!("missing"));
}

#[test]
fn without_the_app_the_tools_that_need_it_are_unavailable() {
    let mut h = Harness::new();
    h.use_karaoke = false;
    let err = h
        .call("karaoke.onsets", json!({ "start": 0, "end": 1 }))
        .unwrap_err();
    assert_eq!(err.code, errors::UNAVAILABLE);
    assert!(h.call("karaoke.split", json!({ "lines": [1] })).is_ok());
}

#[test]
fn karaoke_template_preview_runs_hss_templates_with_trust_gate() {
    use hikari_api::{
        HssTemplateEvalOutcome, HssTemplateEvalRequest, HssTemplateHost, HssTemplatePreviewOutcome,
    };
    use hikari_hss_session::open_hss;
    use hikari_subtitle::Line;

    struct StubHssPreview {
        trusted: bool,
    }
    impl HssTemplateHost for StubHssPreview {
        fn evaluate_templates(
            &mut self,
            _request: HssTemplateEvalRequest<'_>,
        ) -> Option<HssTemplateEvalOutcome> {
            Some(HssTemplateEvalOutcome::Untrusted)
        }

        fn preview_karaoke_line(
            &mut self,
            _document: DocumentId,
            _source: &[u8],
            _file_path: Option<&std::path::Path>,
            _project_root: Option<&std::path::Path>,
            _resolver: &dyn hikari_hss::IncludeResolver,
            _block_id: Option<&hikari_hss::HssId>,
        ) -> Option<HssTemplatePreviewOutcome> {
            if !self.trusted {
                return Some(HssTemplatePreviewOutcome::Untrusted);
            }
            let line = Line {
                start: hikari_subtitle::TimeField::canonical(1000),
                end: hikari_subtitle::TimeField::canonical(2000),
                style: b"Default".to_vec().into(),
                effect: b"fx".to_vec(),
                text: b"{\\fad(100,100)}Generated syl".to_vec(),
                ..Line::default()
            };
            Some(HssTemplatePreviewOutcome::Lines(vec![line]))
        }
    }

    let hss = "\
HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

[template k2m3n4p5]
match: syl
lua:
    return {}

@k3m5x2qa 1 2
style: Default
> {\\k50}Ge{\\k50}n
";
    let mut docs = FakeDocs {
        session: DocumentSession::new(
            SubtitleDocument::new(open_hss(hss.as_bytes(), None).document),
            false,
        ),
    };
    let line_id = docs.session.document().lines().next().unwrap().id.0;
    let mut api = Api::new();
    let caller = ai_caller();

    let mut untrusted = StubHssPreview { trusted: false };
    let err = {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            hss_templates: Some(&mut untrusted),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "karaoke.template_preview",
            &json!({ "line": line_id }),
        )
        .unwrap_err()
    };
    assert_eq!(err.code, errors::REFUSED);
    assert_eq!(err.data["reason"], json!("lua_not_trusted"));

    let mut trusted = StubHssPreview { trusted: true };
    let res = {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            hss_templates: Some(&mut trusted),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "karaoke.template_preview",
            &json!({ "line": line_id }),
        )
        .unwrap()
    };
    assert_eq!(res["lines"].as_array().unwrap().len(), 1);
    assert_eq!(res["lines"][0]["effect"], json!("fx"));
    assert_eq!(
        res["lines"][0]["text"],
        json!("{\\fad(100,100)}Generated syl")
    );
}

#[test]
fn applied_values_stay_in_their_own_column_when_the_file_is_reopened() {
    let mut h = Harness::new();
    let lines = h.docs.session.document().lines().count();
    let styles = decode_styles(h.docs.session.document()).len();
    let rev = h.docs.session.revision();
    let forged = "x\nDialogue: 0,0:00:09.00,0:00:10.00,Default,,0,0,0,,forged";
    h.call(
        "document.apply",
        json!({ "revision": rev, "name": "Edit", "edits": [
            { "op": "set_line", "line": 1, "fields": {
                "text": "Hello\r\nWorld",
                "actor": "Smith, Ann\nB",
                "effect": "Banner,20",
                "style": "Sign\nA, B"
            } },
            { "op": "set_line", "line": 2, "fields": { "text": forged } },
            { "op": "set_style", "name": "Sign\nA, B", "fields": { "fontname": "Arial, Sans\nX" } },
            { "op": "set_info", "key": "Title", "value": "One\nPlayResX: 1" }
        ] }),
    )
    .unwrap();
    let saved = encode_ass(h.docs.session.document().parts(), SaveOptions::default());
    let reopened = SubtitleDocument::new(load_ass(&saved).document);

    assert_eq!(reopened.lines().count(), lines);
    let first = reopened.lines().next().unwrap();
    assert_eq!(first.text, b"Hello\\NWorld");
    assert_eq!(first.actor, b"Smith; Ann B");
    assert_eq!(first.effect, b"Banner;20");
    assert_eq!(first.style.as_slice(), b"Sign A; B");
    let reopened_styles = decode_styles(&reopened);
    assert_eq!(reopened_styles.len(), styles + 1);
    let added = reopened_styles.last().unwrap();
    assert_eq!(added.name, b"Sign A; B");
    assert_eq!(added.fontname, b"Arial; Sans X");
    assert_eq!(added.fontsize, b"48");
    assert_eq!(
        reopened.script_info(b"Title"),
        Some(&b"One PlayResX: 1"[..])
    );
}
