use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use hikari_api::{
    Api, ApiHost, AppPlaces, Caller, DocumentHost, FileHost, GrammarFinding, GrammarHost,
    GrammarHostError, Problem, ProblemField, ProblemSeverity, Problems, ProjectHost, ProjectList,
    ProjectState, Registry, SettingInfo, SettingRefusal, SettingsHost, SpellingHost,
    SpellingHostError, WorkspaceDocument, errors, validate,
};
use hikari_ass::load_ass;
use hikari_document::{DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_seams::{
    MorphAnalyzer, MorphToken, ServiceError, SpellCheckStatus, SpellChecker as SeamsSpellChecker,
    SpellMark, SpellMarkKind, SpellWordTier,
};
use hikari_spelling::fake::FakeSpelling;
use hikari_spelling::{
    SpellChecker as CoreSpellChecker, SpellMarkKind as CoreSpellMarkKind, SpellMarks, SpellScratch,
    SpellStatus, legacy_spelling_text,
};
use hikari_subtitle::SubtitleFormat;
use serde_json::{Value, json};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-qc-ops-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let dst = self.path.join(rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&dst, bytes).unwrap();
        dst
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct TestDocs {
    docs: Vec<WorkspaceDocument>,
    sessions: HashMap<DocumentId, DocumentSession>,
    active: Option<DocumentId>,
}

impl TestDocs {
    fn from_ass(id: u64, title: &str, ass: &str) -> Self {
        let mut this = Self {
            docs: Vec::new(),
            sessions: HashMap::new(),
            active: Some(DocumentId(id)),
        };
        this.add_ass(id, title, ass);
        this
    }

    fn add_ass(&mut self, id: u64, title: &str, ass: &str) {
        let doc_id = DocumentId(id);
        let loaded = load_ass(ass.as_bytes());
        self.docs.push(WorkspaceDocument {
            id: doc_id,
            title: title.to_owned(),
            path: None,
            plugin_format: None,
        });
        self.sessions.insert(
            doc_id,
            DocumentSession::new(SubtitleDocument::new(loaded.document), false),
        );
    }
}

impl DocumentHost for TestDocs {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.docs.clone()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.active
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.sessions.get_mut(&document)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        let Some(session) = self.sessions.get_mut(&document) else {
            return false;
        };
        session.set_selection(selection);
        true
    }

    fn committed(&mut self, _document: DocumentId) {}
}

struct RealFiles;

impl FileHost for RealFiles {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        use std::io::Read as _;
        let file = fs::File::open(path).ok()?;
        let mut buf = Vec::new();
        file.take(at_most as u64).read_to_end(&mut buf).ok()?;
        Some(buf)
    }

    fn write(&mut self, _path: &str, _bytes: &[u8]) -> bool {
        false
    }

    fn app_places(&self) -> AppPlaces {
        AppPlaces::default()
    }
}

struct TestProject {
    root: PathBuf,
    kept: ProjectList,
}

impl ProjectHost for TestProject {
    fn project(&self) -> Option<ProjectState> {
        Some(ProjectState {
            name: "test".to_owned(),
            root: self.root.to_string_lossy().into_owned(),
            trusted: true,
        })
    }

    fn project_of(&self, _document: DocumentId) -> Option<ProjectState> {
        self.project()
    }

    fn kept_from_ai(&self, _folder: &Path) -> ProjectList {
        self.kept.clone()
    }

    fn unreadable_settings(&self, settings_file: &Path) -> String {
        format!("unreadable: {}", settings_file.display())
    }
}

struct TestSettings {
    entries: Vec<SettingInfo>,
}

impl SettingsHost for TestSettings {
    fn list(&self) -> Vec<SettingInfo> {
        self.entries.clone()
    }

    fn set(&mut self, _key: &str, _value: &Value) -> Result<(), SettingRefusal> {
        Err(SettingRefusal::Refused)
    }

    fn open(&mut self, _setting: &str, _project: bool) {}
}

struct WrappedSpelling {
    checker: Mutex<CoreSpellChecker>,
}

impl SeamsSpellChecker for WrappedSpelling {
    fn ready(&self) -> bool {
        self.checker.lock().unwrap().ready()
    }

    fn generation(&self) -> u64 {
        0
    }

    fn check_word(&self, word: &str) -> bool {
        self.checker.lock().unwrap().check_word(word, true)
    }

    fn check_text_into(
        &self,
        text: &str,
        format: SubtitleFormat,
        check_spelling: bool,
        wait: bool,
        out: &mut Vec<SpellMark>,
    ) -> SpellCheckStatus {
        let mut scratch = SpellScratch::new();
        let mut local = SpellMarks::default();
        let spelling_text = legacy_spelling_text(true);
        let _ = self.checker.lock().unwrap().editor_marks_into(
            text,
            format,
            &spelling_text,
            wait,
            &mut scratch,
            &mut local,
        );
        for mark in local.marks {
            if !check_spelling && matches!(mark.kind, CoreSpellMarkKind::Misspell(_)) {
                continue;
            }
            out.push(SpellMark {
                range: mark.range,
                kind: match mark.kind {
                    CoreSpellMarkKind::Misspell(_) => SpellMarkKind::Misspelled,
                    CoreSpellMarkKind::Bracket => SpellMarkKind::BracketError,
                },
            });
        }
        SpellCheckStatus::Ready
    }

    fn suggestions(&self, word: &str, neighbours: &[&str], max: usize) -> Vec<String> {
        let mut list = self.checker.lock().unwrap().suggestions(word, neighbours);
        if max > 0 && list.len() > max {
            list.truncate(max);
        }
        list
    }

    fn add_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
        false
    }

    fn remove_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
        false
    }

    fn available_languages(&self) -> Vec<String> {
        self.checker.lock().unwrap().available_languages()
    }

    fn active_language(&self) -> Option<String> {
        self.checker
            .lock()
            .unwrap()
            .active_language()
            .map(ToOwned::to_owned)
    }

    fn set_language(&self, _lang: &str) -> Result<(), ServiceError> {
        Err(ServiceError::new("read-only"))
    }
}

struct FixtureSpellingHost {
    _dir: TempDir,
    checker: Option<Arc<dyn SeamsSpellChecker>>,
    active: Option<String>,
    available: Vec<String>,
}

impl FixtureSpellingHost {
    fn with_words(lang: &str, words: &[&str]) -> Self {
        let dir = TempDir::new("spell-dict");
        dir.write(&format!("{lang}.aff"), b"SET UTF-8\n");
        let mut dic = format!("{}\n", words.len());
        for w in words {
            dic.push_str(w);
            dic.push('\n');
        }
        dir.write(&format!("{lang}.dic"), dic.as_bytes());
        let mut core =
            CoreSpellChecker::new(vec![dir.path.clone()], Some(FakeSpelling::loader(None)));
        assert_eq!(core.initialize(lang), SpellStatus::Ready);
        let available = core.available_languages();
        Self {
            _dir: dir,
            checker: Some(Arc::new(WrappedSpelling {
                checker: Mutex::new(core),
            })),
            active: Some(lang.to_owned()),
            available,
        }
    }

    fn unavailable() -> Self {
        Self {
            _dir: TempDir::new("spell-empty"),
            checker: None,
            active: None,
            available: Vec::new(),
        }
    }
}

impl SpellingHost for FixtureSpellingHost {
    fn active_language(&self) -> Option<String> {
        self.active.clone()
    }

    fn available_languages(&self) -> Vec<String> {
        self.available.clone()
    }

    fn checker_for(
        &self,
        language: Option<&str>,
    ) -> Result<Arc<dyn SeamsSpellChecker>, SpellingHostError> {
        if let Some(req) = language
            && self.active.as_deref() != Some(req)
        {
            return Err(SpellingHostError::UnknownLanguage {
                requested: req.to_owned(),
                available: self.available.clone(),
            });
        }
        self.checker.clone().ok_or_else(|| {
            SpellingHostError::Unavailable("No spelling dictionary installed.".to_owned())
        })
    }
}

struct FixtureGrammarHost {
    dialect: Option<String>,
    outcome: Result<Vec<Vec<GrammarFinding>>, GrammarHostError>,
    seen_texts: Vec<String>,
}

impl GrammarHost for FixtureGrammarHost {
    fn dialect(&self) -> Option<String> {
        self.dialect.clone()
    }

    fn check_texts(
        &mut self,
        texts: &[String],
        _dialect: Option<&str>,
    ) -> Result<Option<Vec<Vec<GrammarFinding>>>, GrammarHostError> {
        self.seen_texts = texts.to_vec();
        match &self.outcome {
            Ok(batch) => Ok(Some(batch.clone())),
            Err(err) => Err(err.clone()),
        }
    }
}

struct FixtureMorphAnalyzer {
    available: bool,
    lexicon: Vec<(&'static str, &'static str, &'static str, &'static str)>,
}

impl MorphAnalyzer for FixtureMorphAnalyzer {
    fn is_available(&self) -> bool {
        self.available
    }

    fn tokenize(&self, text: &str, out: &mut Vec<MorphToken>) {
        if !self.available {
            return;
        }
        let mut cursor = 0usize;
        while cursor < text.len() {
            let mut matched = None;
            for &(surface, reading, lemma, pos) in &self.lexicon {
                if text[cursor..].starts_with(surface) {
                    matched = Some((surface, reading, lemma, pos));
                    break;
                }
            }
            if let Some((surface, reading, lemma, pos)) = matched {
                let end = cursor + surface.len();
                out.push(MorphToken {
                    surface: surface.to_owned(),
                    reading: reading.to_owned(),
                    lemma: lemma.to_owned(),
                    pos: pos.to_owned(),
                    range: cursor..end,
                });
                cursor = end;
            } else {
                let ch = text[cursor..].chars().next().unwrap();
                let end = cursor + ch.len_utf8();
                out.push(MorphToken {
                    surface: ch.to_string(),
                    reading: String::new(),
                    lemma: ch.to_string(),
                    pos: "記号".to_owned(),
                    range: cursor..end,
                });
                cursor = end;
            }
        }
    }
}

fn assert_result_matches_schema(op_name: &str, result: &Value) {
    let registry = Registry::global();
    let spec = registry.find(op_name).expect("operation registered");
    assert_eq!(
        validate(&spec.result, result, registry.defs()),
        None,
        "result of {op_name} did not match schema: {result}"
    );
}

fn caller_ai(project: Option<&Path>) -> Caller {
    Caller {
        id: "ai:test".to_owned(),
        label: "AI".to_owned(),
        reviewed: true,
        project: project
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        ..Caller::default()
    }
}

#[test]
fn qc_audit_detects_every_category_and_respects_filters_and_caps() {
    let ass = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:00.50,Default,,0,0,0,,This line is far too fast to read comfortably
Dialogue: 0,0:00:01.00,0:00:04.00,Default,,0,0,0,,This single wrapped line is way longer than forty three characters in total
Dialogue: 0,0:00:05.00,0:00:08.00,Default,,0,0,0,,Line one\\NLine two\\NLine three
Dialogue: 0,0:00:09.00,0:00:09.10,Default,,0,0,0,,Flash
Dialogue: 0,0:00:10.00,0:00:10.50,Default,,0,0,0,,Short
Dialogue: 0,0:00:11.00,0:00:20.00,Default,,0,0,0,,Long duration line
Dialogue: 0,0:00:19.50,0:00:22.00,Default,,0,0,0,,Overlaps previous line
Dialogue: 0,0:00:23.00,0:00:25.00,Default,,0,0,0,,{\\i1unclosed tag here
Dialogue: 0,0:00:26.00,0:00:28.00,GhostStyle,,0,0,0,,Missing style
Dialogue: 0,0:00:29.00,0:00:31.00,Default,,0,0,0,,{\\pos(2100,500)}Off screen
Dialogue: 0,0:00:32.00,0:00:34.00,Default,,0,0,0,,Repeated dialogue
Dialogue: 0,0:00:35.00,0:00:37.00,Default,,0,0,0,,{\\i1}Repeated dialogue{\\i0}
";
    let mut docs = TestDocs::from_ass(1, "ep01.ass", ass);
    let first_line_id = docs
        .session(DocumentId(1))
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    let mut problems = Problems::new();
    problems.set(
        "plugin:qc",
        "qc-ext",
        "External QC",
        1,
        "default",
        vec![Problem {
            line: first_line_id,
            field: ProblemField::Text,
            from: None,
            to: None,
            severity: ProblemSeverity::Info,
            message: "Check speaker attribution".to_owned(),
            code: "QC01".to_owned(),
            fixes: Vec::new(),
            against: Vec::new(),
        }],
    );

    let mut api = Api::new();
    let caller = caller_ai(None);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        problems: Some(&mut problems),
        ..ApiHost::default()
    };

    let full = api
        .call(&mut host, &caller, "qc.audit", &json!({}))
        .expect("qc.audit succeeds");
    assert_result_matches_schema("qc.audit", &full);

    let cats: BTreeSet<String> = full["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["category"].as_str().unwrap().to_owned())
        .collect();
    for expected in [
        "cps",
        "cpl",
        "max_lines",
        "flash_duration",
        "short_duration",
        "long_duration",
        "overlap",
        "malformed_tags",
        "missing_style",
        "out_of_frame",
        "duplicate_consecutive",
        "problem",
    ] {
        assert!(
            cats.contains(expected),
            "missing category {expected} in {cats:?}"
        );
    }
    assert_eq!(full["inspectedLines"], 12);
    assert_eq!(full["truncated"], false);
    assert!(full["summary"]["bySeverity"]["error"].as_u64().unwrap() >= 3);

    let capped = api
        .call(
            &mut host,
            &caller,
            "qc.audit",
            &json!({ "maxFindings": 3, "minSeverity": "error" }),
        )
        .expect("capped qc.audit succeeds");
    assert_result_matches_schema("qc.audit", &capped);
    assert_eq!(capped["findings"].as_array().unwrap().len(), 3);
    assert_eq!(capped["truncated"], true);
    assert!(capped["totalFindings"].as_u64().unwrap() > 3);
    for f in capped["findings"].as_array().unwrap() {
        assert_eq!(f["severity"], "error");
    }

    let filtered = api
        .call(
            &mut host,
            &caller,
            "qc.audit",
            &json!({ "categories": ["out_of_frame", "missing_style"] }),
        )
        .expect("filtered qc.audit succeeds");
    assert_result_matches_schema("qc.audit", &filtered);
    let filtered_cats: Vec<&str> = filtered["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["category"].as_str().unwrap())
        .collect();
    assert_eq!(filtered_cats, vec!["missing_style", "out_of_frame"]);

    let comment_and_clip_ass = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:03.00,Default,,0,0,0,,{TL: :) }Clean dialogue
Dialogue: 0,0:00:04.00,0:00:07.00,Default,,0,0,0,,{\\clip(0,0}Broken clip
Dialogue: 0,0:00:08.00,0:00:08.10,Default,,0,0,0,,{\\p1}m 0 0 l 10 10{\\p0}Mixed drawing and text
Dialogue: 0,0:00:09.00,0:00:09.10,Default,,0,0,0,,{\\p1}m 0 0 l 100 0 100 100
";
    let mut edge_docs = TestDocs::from_ass(9, "edges.ass", comment_and_clip_ass);
    let mut edge_host = ApiHost {
        documents: Some(&mut edge_docs),
        ..ApiHost::default()
    };
    let edge_res = api
        .call(
            &mut edge_host,
            &caller,
            "qc.audit",
            &json!({ "categories": ["malformed_tags", "flash_duration"] }),
        )
        .expect("edge qc.audit succeeds");
    assert_result_matches_schema("qc.audit", &edge_res);
    let edge_findings = edge_res["findings"].as_array().unwrap();
    let malformed: Vec<u64> = edge_findings
        .iter()
        .filter(|f| f["category"] == "malformed_tags")
        .map(|f| f["lineIndex"].as_u64().unwrap())
        .collect();
    assert_eq!(malformed, vec![1]);
    let flashes: Vec<u64> = edge_findings
        .iter()
        .filter(|f| f["category"] == "flash_duration")
        .map(|f| f["lineIndex"].as_u64().unwrap())
        .collect();
    assert_eq!(flashes, vec![2]);
}

#[test]
fn spelling_check_strips_ass_tags_maps_utf8_offsets_and_handles_unavailable() {
    let ass = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:03.00,Default,,0,0,0,,{\\i1}café{\\i0} {\\b1}helo{\\b0}\\Nwrld
Dialogue: 0,0:00:03.00,0:00:05.00,Default,,0,0,0,,NASA hello world
Dialogue: 0,0:00:05.00,0:00:07.00,Default,,0,0,0,,he{\\b1}lo world
";
    let mut docs = TestDocs::from_ass(1, "spell.ass", ass);
    let spelling = FixtureSpellingHost::with_words("en_US", &["café", "hello", "world"]);
    let mut api = Api::new();
    let caller = caller_ai(None);

    let mut host = ApiHost {
        documents: Some(&mut docs),
        spelling: Some(&spelling),
        ..ApiHost::default()
    };
    let res = api
        .call(
            &mut host,
            &caller,
            "spelling.check",
            &json!({ "ignoreUppercase": true }),
        )
        .expect("spelling.check succeeds");
    assert_result_matches_schema("spelling.check", &res);
    assert_eq!(res["language"], "en_US");

    let findings = res["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 3, "findings: {findings:?}");

    let f0 = &findings[0];
    assert_eq!(f0["word"], "helo");
    assert_eq!(f0["start"], 5);
    assert_eq!(f0["end"], 9);
    assert_eq!(f0["byteStart"], 6);
    assert_eq!(f0["byteEnd"], 10);
    assert!(
        f0["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "hello"),
        "expected 'hello' in suggestions: {f0:?}"
    );

    let f1 = &findings[1];
    assert_eq!(f1["word"], "wrld");
    assert_eq!(f1["start"], 10);
    assert_eq!(f1["end"], 14);
    assert_eq!(f1["byteStart"], 11);
    assert_eq!(f1["byteEnd"], 15);
    assert!(
        f1["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "world")
    );

    let f2 = &findings[2];
    assert_eq!(f2["lineIndex"], 2);
    assert_eq!(f2["word"], "helo");
    assert_eq!(f2["start"], 0);
    assert_eq!(f2["end"], 4);
    assert_eq!(f2["byteStart"], 0);
    assert_eq!(f2["byteEnd"], 4);
    assert_eq!(f2["rawByteStart"], 0);
    assert_eq!(f2["rawByteEnd"], 9);
    assert!(
        f2["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "hello"),
        "expected 'hello' in merged mid-tag suggestions: {f2:?}"
    );

    let unknown_lang = api
        .call(
            &mut host,
            &caller,
            "spelling.check",
            &json!({ "language": "zz_ZZ" }),
        )
        .expect_err("unknown language must fail cleanly");
    assert_eq!(unknown_lang.code, errors::UNAVAILABLE);
    assert_eq!(unknown_lang.data["reason"], "language_unavailable");

    let empty_spelling = FixtureSpellingHost::unavailable();
    let mut empty_host = ApiHost {
        documents: Some(&mut docs),
        spelling: Some(&empty_spelling),
        ..ApiHost::default()
    };
    let unavail = api
        .call(&mut empty_host, &caller, "spelling.check", &json!({}))
        .expect_err("missing dictionary must return UNAVAILABLE");
    assert_eq!(unavail.code, errors::UNAVAILABLE);
    assert_eq!(unavail.data["reason"], "no_dictionary");
}

#[test]
fn grammar_check_maps_utf16_and_multibyte_utf8_offsets_and_handles_unavailable() {
    let ass = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:03.00,Default,,0,0,0,,{\\i1}🎵{\\i0} an apple
";
    let mut docs = TestDocs::from_ass(1, "gram.ass", ass);
    let mut grammar = FixtureGrammarHost {
        dialect: Some("en_US".to_owned()),
        outcome: Ok(vec![vec![
            GrammarFinding {
                start: 3,
                end: 5,
                rule: "AnA".to_owned(),
                message: "Use 'a' before a consonant sound.".to_owned(),
                suggestions: vec!["a".to_owned()],
                word: true,
            },
            GrammarFinding {
                start: 6,
                end: 11,
                rule: "OtherRule".to_owned(),
                message: "Filtered out.".to_owned(),
                suggestions: Vec::new(),
                word: true,
            },
        ]]),
        seen_texts: Vec::new(),
    };
    let mut api = Api::new();
    let caller = caller_ai(None);

    let mut host = ApiHost {
        documents: Some(&mut docs),
        grammar: Some(&mut grammar),
        ..ApiHost::default()
    };
    let res = api
        .call(
            &mut host,
            &caller,
            "grammar.check",
            &json!({ "rules": ["AnA"] }),
        )
        .expect("grammar.check succeeds");
    assert_result_matches_schema("grammar.check", &res);
    assert_eq!(grammar.seen_texts, vec!["🎵 an apple"]);
    let findings = res["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    let f = &findings[0];
    assert_eq!(f["ruleId"], "AnA");
    assert_eq!(f["text"], "an");
    assert_eq!(f["start"], 2);
    assert_eq!(f["end"], 4);
    assert_eq!(f["byteStart"], 5);
    assert_eq!(f["byteEnd"], 7);
    assert_eq!(f["rawByteStart"], 15);
    assert_eq!(f["rawByteEnd"], 17);
    assert_eq!(f["suggestions"], json!(["a"]));

    let mut disabled = FixtureGrammarHost {
        dialect: None,
        outcome: Err(GrammarHostError::Disabled(
            "Grammar is disabled.".to_owned(),
        )),
        seen_texts: Vec::new(),
    };
    let mut disabled_host = ApiHost {
        documents: Some(&mut docs),
        grammar: Some(&mut disabled),
        ..ApiHost::default()
    };
    let err = api
        .call(&mut disabled_host, &caller, "grammar.check", &json!({}))
        .expect_err("disabled grammar returns UNAVAILABLE");
    assert_eq!(err.code, errors::UNAVAILABLE);
    assert_eq!(err.data["reason"], "grammar_disabled");
}

#[test]
fn japanese_tokenize_returns_tokens_furigana_syllables_and_unavailable_when_missing() {
    let ass = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:03.00,Default,,0,0,0,,{\\k20}永遠{\\k10}に続い
";
    let mut docs = TestDocs::from_ass(1, "jp.ass", ass);
    let line_id = docs
        .session(DocumentId(1))
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    let morph = FixtureMorphAnalyzer {
        available: true,
        lexicon: vec![
            ("永遠", "エイエン", "永遠", "名詞"),
            ("に", "ニ", "に", "助詞"),
            ("続い", "ツヅイ", "続く", "動詞"),
        ],
    };
    let mut api = Api::new();
    let caller = caller_ai(None);

    let mut host = ApiHost {
        documents: Some(&mut docs),
        morph: Some(&morph),
        ..ApiHost::default()
    };
    let from_text = api
        .call(
            &mut host,
            &caller,
            "japanese.tokenize",
            &json!({ "text": "{\\i1}永遠に続い{\\i0}" }),
        )
        .expect("japanese.tokenize on text succeeds");
    assert_result_matches_schema("japanese.tokenize", &from_text);
    let item = &from_text["items"][0];
    assert_eq!(item["text"], "永遠に続い");
    let tokens = item["tokens"].as_array().unwrap();
    assert_eq!(tokens.len(), 3);
    assert_eq!(tokens[0]["surface"], "永遠");
    assert_eq!(tokens[0]["reading"], "エイエン");
    assert_eq!(tokens[0]["hiragana"], "えいえん");
    assert_eq!(tokens[0]["lemma"], "永遠");
    assert_eq!(tokens[0]["pos"], "名詞");
    assert_eq!(tokens[2]["surface"], "続い");
    assert_eq!(tokens[2]["lemma"], "続く");
    assert_eq!(tokens[2]["hiragana"], "つづい");
    assert!(!item["furigana"].as_array().unwrap().is_empty());
    assert_eq!(item["furigana"][0]["base"], "永遠");
    assert_eq!(item["furigana"][0]["reading"], "えいえん");
    assert!(!item["syllables"].as_array().unwrap().is_empty());

    let astral = api
        .call(
            &mut host,
            &caller,
            "japanese.tokenize",
            &json!({ "text": "🎵永遠" }),
        )
        .expect("japanese.tokenize with non-BMP prefix succeeds");
    assert_result_matches_schema("japanese.tokenize", &astral);
    assert_eq!(astral["items"][0]["tokens"][1]["start"], 1);
    assert_eq!(astral["items"][0]["tokens"][1]["end"], 3);
    assert_eq!(astral["items"][0]["furigana"][0]["start"], 1);
    assert_eq!(astral["items"][0]["furigana"][0]["end"], 3);

    let from_lines = api
        .call(
            &mut host,
            &caller,
            "japanese.tokenize",
            &json!({ "lineIds": [line_id.0] }),
        )
        .expect("japanese.tokenize on lineIds succeeds");
    assert_result_matches_schema("japanese.tokenize", &from_lines);
    assert_eq!(from_lines["items"][0]["lineId"], line_id.0);

    let unavailable_morph = FixtureMorphAnalyzer {
        available: false,
        lexicon: Vec::new(),
    };
    let mut no_morph_host = ApiHost {
        documents: Some(&mut docs),
        morph: Some(&unavailable_morph),
        ..ApiHost::default()
    };
    let err = api
        .call(
            &mut no_morph_host,
            &caller,
            "japanese.tokenize",
            &json!({ "text": "永遠" }),
        )
        .expect_err("unavailable MeCab returns UNAVAILABLE");
    assert_eq!(err.code, errors::UNAVAILABLE);
    assert_eq!(err.data["reason"], "mecab_unavailable");
}

#[test]
fn document_compare_diffs_open_tabs_and_enforces_workspace_confinement() {
    let base_ass = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Line one
Dialogue: 0,0:00:02.00,0:00:04.00,Default,,0,0,0,,Line two
Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,Line three
";
    let other_ass = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Line one
Dialogue: 0,0:00:02.00,0:00:04.50,Default,Bob,0,0,0,,Line two edited
Dialogue: 0,0:00:06.00,0:00:08.00,Default,,0,0,0,,Line four added
";

    let dir = TempDir::new("compare-proj");
    let outside = TempDir::new("compare-outside");
    dir.write("other.ass", other_ass.as_bytes());
    dir.write(".env", other_ass.as_bytes());
    dir.write("secret.ass", other_ass.as_bytes());
    dir.write("excluded_dir/inside.ass", other_ass.as_bytes());
    dir.write("subdir/placeholder.txt", b"x");
    let external_file = outside.write("escape.ass", other_ass.as_bytes());

    #[cfg(unix)]
    std::os::unix::fs::symlink(&external_file, dir.path.join("escape_link.ass")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path.join("other.ass"), dir.path.join("local_link.ass"))
        .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside.path, dir.path.join("dirlink_out")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path.join("excluded_dir"), dir.path.join("dirlink_excl"))
        .unwrap();

    let mut docs = TestDocs::from_ass(1, "base.ass", base_ass);
    docs.add_ass(2, "other_tab.ass", other_ass);

    let mut files = RealFiles;
    let project = TestProject {
        root: dir.path.clone(),
        kept: ProjectList::Globs(vec!["secret.ass".to_owned(), "excluded_dir/".to_owned()]),
    };
    let mut settings = TestSettings {
        entries: Vec::new(),
    };
    let mut api = Api::new();

    let mut unattached_caller = caller_ai(Some(&dir.path));
    let mut host = ApiHost {
        documents: Some(&mut docs),
        files: Some(&mut files),
        project: Some(&project),
        settings: Some(&mut settings),
        ..ApiHost::default()
    };

    let denied_tab = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({ "otherDocumentId": 2 }),
        )
        .expect_err("unattached tab must be denied");
    assert_eq!(denied_tab.code, errors::NOT_GRANTED);

    unattached_caller.attached.push(DocumentId(2));
    let tab_cmp = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({ "otherDocumentId": 2 }),
        )
        .expect("attached tab compare succeeds");
    assert_result_matches_schema("document.compare", &tab_cmp);
    assert_eq!(tab_cmp["summary"]["unchanged"], 1);
    assert_eq!(tab_cmp["summary"]["modified"], 2);
    assert_eq!(tab_cmp["changes"][0]["kind"], "modified");
    let field_names: Vec<&str> = tab_cmp["changes"][0]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert!(field_names.contains(&"end"));
    assert!(field_names.contains(&"actor"));
    assert!(field_names.contains(&"text"));
    assert!(tab_cmp["changes"][0]["textDiff"]["otherSpans"].is_array());

    let file_cmp = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({ "otherPath": "other.ass", "limit": 1 }),
        )
        .expect("confined workspace file compare succeeds");
    assert_result_matches_schema("document.compare", &file_cmp);
    assert_eq!(file_cmp["other"]["path"], "other.ass");
    assert_eq!(file_cmp["changes"].as_array().unwrap().len(), 1);
    assert_eq!(file_cmp["truncated"], true);

    let traversal = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({ "otherPath": "../escape.ass" }),
        )
        .expect_err("path traversal refused");
    assert_eq!(traversal.code, errors::NOT_GRANTED);

    let env_excluded = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({ "otherPath": ".env" }),
        )
        .expect_err(".env refused by AI_EXCLUDE_DEFAULTS");
    assert_eq!(env_excluded.code, errors::REFUSED);

    let project_excluded = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({ "otherPath": "secret.ass" }),
        )
        .expect_err("project ai.exclude glob refused");
    assert_eq!(project_excluded.code, errors::REFUSED);

    let dir_refused = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({ "otherPath": "subdir" }),
        )
        .expect_err("directory refused");
    assert_eq!(dir_refused.code, errors::REFUSED);

    #[cfg(unix)]
    {
        let symlink_escape = api
            .call(
                &mut host,
                &unattached_caller,
                "document.compare",
                &json!({ "otherPath": "escape_link.ass" }),
            )
            .expect_err("escaping symlink refused");
        assert!(matches!(
            symlink_escape.code.as_str(),
            errors::NOT_GRANTED | errors::REFUSED
        ));

        let local_symlink = api
            .call(
                &mut host,
                &unattached_caller,
                "document.compare",
                &json!({ "otherPath": "local_link.ass" }),
            )
            .expect_err("leaf symlink refused");
        assert_eq!(local_symlink.code, errors::REFUSED);
        assert_eq!(local_symlink.data["reason"], "symlink");

        let abs_dir_symlink_escape = api
            .call(
                &mut host,
                &unattached_caller,
                "document.compare",
                &json!({
                    "otherPath": dir.path.join("dirlink_out").join("escape.ass").to_string_lossy()
                }),
            )
            .expect_err("absolute path via intermediate escaping symlink refused");
        assert!(matches!(
            abs_dir_symlink_escape.code.as_str(),
            errors::NOT_GRANTED | errors::REFUSED
        ));

        let abs_dir_symlink_excl = api
            .call(
                &mut host,
                &unattached_caller,
                "document.compare",
                &json!({
                    "otherPath": dir.path.join("dirlink_excl").join("inside.ass").to_string_lossy()
                }),
            )
            .expect_err("absolute path via intermediate symlink to excluded dir refused");
        assert_eq!(abs_dir_symlink_excl.code, errors::REFUSED);
        assert_eq!(abs_dir_symlink_excl.data["reason"], "excluded");
    }

    let abs_excluded = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({
                "otherPath": dir.path.join("excluded_dir").join("inside.ass").to_string_lossy()
            }),
        )
        .expect_err("absolute path inside excluded dir refused");
    assert_eq!(abs_excluded.code, errors::REFUSED);

    let abs_parent_traversal = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({
                "otherPath": format!("{}/subdir/../other.ass", dir.path.display())
            }),
        )
        .expect_err("absolute path with .. component refused");
    assert_eq!(abs_parent_traversal.code, errors::NOT_GRANTED);

    let abs_allowed = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({ "otherPath": dir.path.join("other.ass").to_string_lossy() }),
        )
        .expect("absolute path directly inside project succeeds");
    assert_result_matches_schema("document.compare", &abs_allowed);

    let abs_outside = api
        .call(
            &mut host,
            &unattached_caller,
            "document.compare",
            &json!({ "otherPath": external_file.to_string_lossy() }),
        )
        .expect_err("absolute path outside project refused");
    assert_eq!(abs_outside.code, errors::NOT_GRANTED);
}

#[test]
fn document_compare_keeps_unchanged_lines_apart_from_many_scattered_edits() {
    let header = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    let row = |second: usize, text: String| {
        let (minutes, seconds) = (second / 60, second % 60);
        format!(
            "Dialogue: 0,0:{minutes:02}:{seconds:02}.00,0:{minutes:02}:{seconds:02}.50,Default,,0,0,0,,{text}\n"
        )
    };
    let mut base = header.to_owned();
    let mut other = header.to_owned();
    other.push_str(&row(0, "inserted".to_owned()));
    for i in 0..600 {
        base.push_str(&row(i + 1, format!("line {i}")));
        let edited = if i % 2 == 1 { " edited" } else { "" };
        other.push_str(&row(i + 1, format!("line {i}{edited}")));
    }
    let mut docs = TestDocs::from_ass(1, "base.ass", &base);
    docs.add_ass(2, "other.ass", &other);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        ..ApiHost::default()
    };
    let mut caller = caller_ai(None);
    caller.all_documents = true;
    let compared = Api::new()
        .call(
            &mut host,
            &caller,
            "document.compare",
            &json!({ "otherDocumentId": 2 }),
        )
        .unwrap();
    let counts = ["unchanged", "added", "removed", "modified"]
        .map(|kind| compared["summary"][kind].as_u64().unwrap());
    assert_eq!(counts, [300, 1, 0, 300]);
}

#[test]
fn qc_audit_reports_thai_unicode_defects_and_passes_schema() {
    let ass = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Noto Sans Thai Looped,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:03.00,Default,,0,0,0,,{\\i1}น้ัน{\\i0}
Dialogue: 0,0:00:03.00,0:00:06.00,Default,,0,0,0,,ยักษ์์
Dialogue: 0,0:00:06.00,0:00:09.00,Default,,0,0,0,,เเขาวงกต
Dialogue: 0,0:00:09.00,0:00:12.00,Default,,0,0,0,,ค\u{0E4D}\u{0E32}ตอบ
Dialogue: 0,0:00:12.00,0:00:15.00,Default,,0,0,0,,สวัสดี\\Nี่นาย
Dialogue: 0,0:00:15.00,0:00:18.00,Default,,0,0,0,,{TL: เเ น้ัน}น้ำที่ผู้เชี่ยวชาญกั้นยักษ์
";
    let mut docs = TestDocs::from_ass(42, "thai_qc.ass", ass);
    let mut api = Api::new();
    let caller = caller_ai(None);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        ..ApiHost::default()
    };

    let res = api
        .call(
            &mut host,
            &caller,
            "qc.audit",
            &json!({ "categories": ["problem"] }),
        )
        .expect("qc.audit succeeds");
    assert_result_matches_schema("qc.audit", &res);

    let findings = res["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 5, "findings: {findings:?}");

    let expected = [
        (0u64, "[thai_unicode.tone_before_vowel]", "นั้"),
        (1u64, "[thai_unicode.duplicate_combining_mark]", "U+0E4C"),
        (2u64, "[thai_unicode.double_sara_e]", "U+0E41"),
        (3u64, "[thai_unicode.decomposed_sara_am]", "U+0E33"),
        (
            4u64,
            "[thai_unicode.orphan_combining_mark]",
            "U+0E35 U+0E48",
        ),
    ];
    for (finding, (exp_idx, exp_code, exp_hint)) in findings.iter().zip(expected) {
        assert_eq!(finding["lineIndex"], json!(exp_idx));
        assert_eq!(finding["category"], json!("problem"));
        assert_eq!(finding["severity"], json!("warning"));
        let detail = finding["detail"].as_str().unwrap();
        assert!(detail.starts_with(exp_code), "detail: {detail}");
        assert!(detail.contains(exp_hint), "detail: {detail}");
    }
    assert!(
        !findings.iter().any(|f| f["lineIndex"] == json!(5)),
        "clean Thai line with ASS comment must produce zero findings"
    );
}

#[test]
fn qc_audit_filters_karaoke_drawings_signs_styles_and_compare_skips_group_headers() {
    let ass = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: OP,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:00.05,Default,,0,0,0,,{\\p1}m 0 0 l 100 0 100 100 0 100{\\p0}
Dialogue: 0,0:00:01.00,0:00:01.05,OP,,0,0,0,karaoke,{\\k5}ha{\\k5}shitte{\\k5}yuku{\\k5}yo
Dialogue: 0,0:00:02.00,0:00:02.20,Sign,,0,0,0,,{\\pos(100,100)}OPEN 24 HOURS SHOP SIGN BOARD
Dialogue: 0,0:00:03.00,0:00:03.20,Default,,0,0,0,,This dialogue line is intentionally way too fast to read
";
    let mut docs = TestDocs::from_ass(1, "filters.ass", ass);
    let mut api = Api::new();
    let caller = caller_ai(None);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        ..ApiHost::default()
    };

    let default_audit = api
        .call(
            &mut host,
            &caller,
            "qc.audit",
            &json!({ "categories": ["cps", "flash_duration"] }),
        )
        .unwrap();
    assert_result_matches_schema("qc.audit", &default_audit);
    let default_indices: BTreeSet<u64> = default_audit["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["lineIndex"].as_u64())
        .collect();
    assert!(
        !default_indices.contains(&0) && !default_indices.contains(&1),
        "drawings (0) and karaoke (1) must be excluded by default: {default_indices:?}"
    );
    assert!(default_indices.contains(&2));
    assert!(default_indices.contains(&3));

    let no_sign_audit = api
        .call(
            &mut host,
            &caller,
            "qc.audit",
            &json!({
                "categories": ["cps", "flash_duration"],
                "excludePositionedSigns": true,
                "excludeStyles": ["Default"]
            }),
        )
        .unwrap();
    assert!(
        no_sign_audit["findings"].as_array().unwrap().is_empty(),
        "positioned signs and excluded styles should filter all remaining findings"
    );

    let included_all = api
        .call(
            &mut host,
            &caller,
            "qc.audit",
            &json!({
                "categories": ["cps", "flash_duration"],
                "excludeKaraoke": false,
                "excludeDrawings": false
            }),
        )
        .unwrap();
    let all_indices: BTreeSet<u64> = included_all["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["lineIndex"].as_u64())
        .collect();
    assert!(all_indices.contains(&0) && all_indices.contains(&1));

    let hss_with_group = "\
HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

[group g2p4m6qa] Opening

@k3m5x2qa 1 3
style: Default
group: g2p4m6qa
> Same dialogue line
";
    let ass_plain = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Same dialogue line
";
    let hss_loaded = hikari_hss_session::open_hss(hss_with_group.as_bytes(), None);
    let mut cmp_docs = TestDocs {
        docs: vec![WorkspaceDocument {
            id: DocumentId(1),
            title: "grouped.hss".to_owned(),
            path: None,
            plugin_format: None,
        }],
        sessions: HashMap::from([(
            DocumentId(1),
            DocumentSession::new(SubtitleDocument::new(hss_loaded.document), false),
        )]),
        active: Some(DocumentId(1)),
    };
    cmp_docs.add_ass(2, "plain.ass", ass_plain);
    let mut cmp_host = ApiHost {
        documents: Some(&mut cmp_docs),
        ..ApiHost::default()
    };
    let mut cmp_caller = caller_ai(None);
    cmp_caller.all_documents = true;
    let cmp = api
        .call(
            &mut cmp_host,
            &cmp_caller,
            "document.compare",
            &json!({ "document": 1, "otherDocumentId": 2, "ignoreComments": false }),
        )
        .unwrap();
    assert_result_matches_schema("document.compare", &cmp);
    assert_eq!(cmp["summary"]["added"], json!(0));
    assert_eq!(cmp["summary"]["removed"], json!(0));
    assert_eq!(cmp["summary"]["modified"], json!(0));
}

#[test]
fn confined_path_qc_spelling_romaji_skip_and_grammar_language_awareness() {
    struct ThaiMockSpellChecker;
    impl SeamsSpellChecker for ThaiMockSpellChecker {
        fn ready(&self) -> bool {
            true
        }
        fn generation(&self) -> u64 {
            1
        }
        fn check_word(&self, word: &str) -> bool {
            word != "shite" && word != "คำผิด"
        }
        fn check_text_into(
            &self,
            text: &str,
            _format: SubtitleFormat,
            check_spelling: bool,
            _wait: bool,
            out: &mut Vec<SpellMark>,
        ) -> SpellCheckStatus {
            if check_spelling {
                let mut offset = 0usize;
                for part in text.split_whitespace() {
                    if let Some(pos) = text[offset..].find(part) {
                        let byte_start = offset + pos;
                        let byte_end = byte_start + part.len();
                        if part == "shite" || part == "คำผิด" {
                            out.push(SpellMark {
                                range: byte_start..byte_end,
                                kind: SpellMarkKind::Misspelled,
                            });
                        }
                        offset = byte_end;
                    }
                }
            }
            SpellCheckStatus::Ready
        }
        fn suggestions(&self, word: &str, _neighbours: &[&str], _max: usize) -> Vec<String> {
            if word == "คำผิด" {
                vec!["คำถูก".to_owned()]
            } else {
                vec!["bogus".to_owned()]
            }
        }
        fn add_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
            false
        }
        fn remove_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
            false
        }
        fn available_languages(&self) -> Vec<String> {
            vec!["th_TH".to_owned()]
        }
        fn active_language(&self) -> Option<String> {
            Some("th_TH".to_owned())
        }
        fn set_language(&self, _language: &str) -> Result<(), ServiceError> {
            Ok(())
        }
    }

    struct ThaiSpellingHost;
    impl SpellingHost for ThaiSpellingHost {
        fn active_language(&self) -> Option<String> {
            Some("th_TH".to_owned())
        }
        fn available_languages(&self) -> Vec<String> {
            vec!["th_TH".to_owned()]
        }
        fn checker_for(
            &self,
            _language: Option<&str>,
        ) -> Result<Arc<dyn SeamsSpellChecker>, SpellingHostError> {
            Ok(Arc::new(ThaiMockSpellChecker))
        }
    }

    let dir = TempDir::new("confined-qc");
    let outside = TempDir::new("confined-qc-out");
    let thai_ass = "\
[Script Info]
ScriptType: v4.00+
Language: th

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Noto Sans Thai,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,shite คำผิด
Dialogue: 0,0:00:02.00,0:00:02.10,Default,,0,0,0,,สวัสดีครับนี่คือประโยคที่สั้นมากและเร็วเกินไปจริงๆ
";
    dir.write("ep01.ass", thai_ass.as_bytes());
    dir.write(".env", b"SECRET=1\n");
    outside.write("leak.ass", thai_ass.as_bytes());
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path.join("leak.ass"), dir.path.join("escape.ass")).unwrap();

    let mut api = Api::new();
    api.grant_folder("ai:test", &dir.path.to_string_lossy(), false);
    let caller = caller_ai(Some(&dir.path));
    let project = TestProject {
        root: dir.path.clone(),
        kept: ProjectList::NoProject,
    };
    let mut settings = TestSettings {
        entries: vec![SettingInfo {
            key: "ai.exclude".to_owned(),
            value: json!([".env"]),
            ..Default::default()
        }],
    };
    let spelling = ThaiSpellingHost;
    let mut grammar = FixtureGrammarHost {
        dialect: Some("American".to_owned()),
        outcome: Ok(vec![vec![GrammarFinding {
            start: 0,
            end: 5,
            rule: "Spelling".to_owned(),
            word: true,
            message: "Unknown word".to_owned(),
            suggestions: vec!["site".to_owned()],
        }]]),
        seen_texts: Vec::new(),
    };
    let mut files = RealFiles;
    let mut host = ApiHost {
        project: Some(&project),
        settings: Some(&mut settings),
        files: Some(&mut files),
        spelling: Some(&spelling),
        grammar: Some(&mut grammar),
        ..ApiHost::default()
    };

    let qc_res = api
        .call(
            &mut host,
            &caller,
            "qc.audit",
            &json!({ "path": "ep01.ass", "categories": ["flash_duration"] }),
        )
        .unwrap();
    assert_result_matches_schema("qc.audit", &qc_res);
    assert_eq!(qc_res["path"], json!("ep01.ass"));
    assert_eq!(qc_res["document"], Value::Null);
    assert!(!qc_res["findings"].as_array().unwrap().is_empty());

    let spell_res = api
        .call(
            &mut host,
            &caller,
            "spelling.check",
            &json!({ "path": "ep01.ass", "language": "th_TH" }),
        )
        .unwrap();
    assert_result_matches_schema("spelling.check", &spell_res);
    let spell_words: Vec<&str> = spell_res["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["word"].as_str().unwrap())
        .collect();
    assert_eq!(spell_words, vec!["คำผิด"]);

    let gram_skipped = api
        .call(
            &mut host,
            &caller,
            "grammar.check",
            &json!({ "path": "ep01.ass" }),
        )
        .unwrap();
    assert_result_matches_schema("grammar.check", &gram_skipped);
    assert_eq!(gram_skipped["language"], json!("th"));
    assert_eq!(gram_skipped["skippedLines"], json!(2));
    assert_eq!(gram_skipped["inspectedLines"], json!(0));
    assert_eq!(gram_skipped["findings"], json!([]));

    let gram_forced = api
        .call(
            &mut host,
            &caller,
            "grammar.check",
            &json!({ "path": "ep01.ass", "force": true }),
        )
        .unwrap();
    assert_result_matches_schema("grammar.check", &gram_forced);
    assert!(!gram_forced["findings"].as_array().unwrap().is_empty());

    let outside_name = outside.path.file_name().unwrap().to_string_lossy();
    let traversal = format!("../{outside_name}/leak.ass");
    let mut refused = vec![
        (traversal.as_str(), errors::NOT_GRANTED),
        (".env", errors::REFUSED),
    ];
    if cfg!(unix) {
        refused.push(("escape.ass", errors::NOT_GRANTED));
    }
    for op in ["qc.audit", "spelling.check", "grammar.check"] {
        assert_eq!(
            api.call(
                &mut host,
                &caller,
                op,
                &json!({ "document": 1, "path": "ep01.ass" }),
            )
            .unwrap_err()
            .code,
            errors::INVALID_PARAMS,
            "{op} must reject document+path"
        );
        for &(bad, code) in &refused {
            assert_eq!(
                api.call(&mut host, &caller, op, &json!({ "path": bad }))
                    .unwrap_err()
                    .code,
                code,
                "{op} must refuse {bad}"
            );
        }
    }
}
