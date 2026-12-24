use crate::{ASS, Project};
use hikari_document::SubtitleDocument;
use hikari_export::ExportOptions;
use hikari_hss::{
    CompileError, EffectBlock, GeneratedAssLine, GeneratorContext, GeneratorFailure,
    GeneratorProvider, GraphBlock, HssBlock, HssId, KaraokeBlock, LineBlock, MadePlace,
    TemplateBlock,
};
use hikari_hss_compile::{CompileJob, LiveLines, compile_document};
use hikari_hss_session::{
    BlockFailure, SourceState, compiled_line_counts, open_hss_file, with_generated_lines,
};
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const FILE: &str = "HikariSub Source 1

[style Sign]
font: 50 Arial

[style Drawn]
font: 50 Arial

@aaaaaaaa 0:01.000 0:02.000
style: Sign
> gradient

@bbbbbbbb 0:02.000 0:03.000
style: Sign
> layers

@hhhhhhhh 0:02.000 0:03.000
style: Drawn
> graph

@cccccccc 0:03.000 0:04.000
style: Sign
> fails

@dddddddd 0:04.000 0:05.000
style: Sign
> plain

[graph jjjjjjjj] Dots
style: Drawn
body:
  {\"nodes\": []}

[effect eeeeeeee] gradient
source: aaaaaaaa

[effect ffffffff] layers
source: bbbbbbbb

[effect gggggggg] gradient
source: cccccccc
";

/// Makes two Lines, unless the source says it fails.
#[derive(Default)]
struct Two(Mutex<Vec<String>>);

fn placed(source: &LineBlock, by: &HssId, nth: usize) -> GeneratedAssLine {
    GeneratedAssLine {
        place: Some(MadePlace::new(by.clone()).number("glow", nth)),
        ..made(source, nth as i64)
    }
}

fn made(source: &LineBlock, nth: i64) -> GeneratedAssLine {
    GeneratedAssLine {
        comment: false,
        layer: nth,
        start: source.start,
        end: source.end,
        style: source.style.clone(),
        actor: String::new(),
        margin_left: 0,
        margin_right: 0,
        margin_vertical: 0,
        effect: String::new(),
        text: format!("made {nth}"),
        extradata: Vec::new(),
        place: None,
    }
}

impl GeneratorProvider for Two {
    fn run_effect(
        &self,
        effect: &EffectBlock,
        source: &HssBlock,
        _: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        let HssBlock::Line(line) = source else {
            return Ok(None);
        };
        self.0.lock().unwrap().push(line.id.to_string());
        if line.text == "nothing" {
            return Ok(Some(Vec::new()));
        }
        if line.id.as_str() == "cccccccc" {
            return Err(CompileError::Generator {
                block: effect.id.clone(),
                source: line.id.clone(),
                failure: GeneratorFailure::LuaNotAllowed,
            });
        }
        let made = |nth| placed(line, &effect.id, nth);
        Ok(Some(vec![made(1), made(2)]))
    }

    fn run_graph(
        &self,
        _: &GraphBlock,
        source: &HssBlock,
        _: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        let HssBlock::Line(line) = source else {
            return Ok(None);
        };
        Ok(Some(vec![made(line, 3)]))
    }
}

#[test]
fn the_picture_has_the_lines_of_a_compile_and_a_failing_block_takes_only_its_own_away() {
    let two = Two::default();
    let project = Project::new("live", &[("ep.hss", FILE)]);
    let file = project.0.join("ep.hss");
    let opened = open_hss_file(FILE.as_bytes(), &file, Some(&project.0));
    let document = SubtitleDocument::new(opened.document);
    let job = CompileJob {
        file: &file,
        project: Some(&project.0),
        output: &file,
        target: ASS,
        forced_only: false,
        no_sdh: false,
        app_version: "test",
        export: ExportOptions::default(),
        generators: &two,
    };

    let live = LiveLines::default()
        .next(&document, &job, &[], &mut |_| {})
        .expect("it compiles")
        .expect("nothing stopped it");
    let view = &live.view;
    let shown: Vec<String> = with_generated_lines(&document, view, &BTreeSet::new())
        .lines()
        .map(|line| String::from_utf8_lossy(&line.text).into_owned())
        .collect();
    assert_eq!(
        shown,
        [
            "made 1", "made 2", "made 1", "made 2", "made 3", "fails", "plain"
        ]
    );
    let id = |id| HssId::parse(id).expect("an id");
    assert_eq!(
        view.sources[&id("cccccccc")],
        SourceState::Failed(vec![BlockFailure {
            block: id("gggggggg"),
            failure: GeneratorFailure::LuaNotAllowed,
        }])
    );
    assert!(compile_document(&document, &job).is_err());

    let mended = FILE.replace("[effect gggggggg] gradient\nsource: cccccccc\n", "");
    let opened = open_hss_file(mended.as_bytes(), &file, Some(&project.0));
    let document = SubtitleDocument::new(opened.document);
    let compiled = compile_document(&document, &job).expect("it compiles");
    let compiled = SubtitleDocument::new(hikari_ass::load_ass(&compiled.bytes).document);
    let compiled: Vec<String> = compiled
        .lines()
        .filter(|line| !line.comment)
        .map(|line| String::from_utf8_lossy(&line.text).into_owned())
        .collect();
    assert_eq!(shown, compiled);
    let counts = compiled_line_counts(&document, view, false);
    assert_eq!(counts.values().sum::<usize>(), compiled.len());
    assert_eq!(
        document.lines().count(),
        5,
        "the file's own Lines are as they were"
    );
}

#[test]
fn an_edit_makes_only_what_it_changed() {
    let two = Two::default();
    let project = Project::new("live-edit", &[("ep.hss", FILE)]);
    let file = project.0.join("ep.hss");
    let job = CompileJob {
        file: &file,
        project: Some(&project.0),
        output: &file,
        target: ASS,
        forced_only: false,
        no_sdh: false,
        app_version: "test",
        export: ExportOptions::default(),
        generators: &two,
    };
    let next = |before: &LiveLines, text: &str, first: &[HssId]| {
        two.0.lock().unwrap().clear();
        let opened = open_hss_file(text.as_bytes(), &file, Some(&project.0));
        let document = SubtitleDocument::new(opened.document);
        let made = before.next(&document, &job, first, &mut |_| {});
        let made = made.expect("it compiles").expect("nothing stopped it");
        (made, two.0.lock().unwrap().clone())
    };
    let id = |id| HssId::parse(id).expect("an id");
    let without_graph = FILE.replace("style: Drawn\nbody", "style: Nothing\nbody");
    let looked_at = [id("bbbbbbbb")];
    let (made, ran) = next(&LiveLines::default(), &without_graph, &looked_at);
    assert_eq!(ran, ["bbbbbbbb", "aaaaaaaa", "cccccccc"]);

    let ordinary = format!("# moved\n{without_graph}").replace("> plain", "> typed");
    let ordinary = ordinary.replace(
        "# moved\nHikariSub Source 1\n",
        "HikariSub Source 1\n# moved\n",
    );
    let (made, ran) = next(&made, &ordinary, &[]);
    assert_eq!(ran, [""; 0], "an ordinary Line and a comment");

    let (made, ran) = next(&made, &ordinary.replace("> layers", "> other"), &[]);
    assert_eq!(ran, ["bbbbbbbb"]);
    assert_eq!(made.view.lines[&id("aaaaaaaa")].len(), 2);

    let change = "\n[change kkkkkkkk]\nsource: aaaaaaaa\nby: eeeeeeee\nat: glow 2\nwas-text: made 2\n> by hand\n";
    let texts = |made: &LiveLines| -> Vec<String> {
        let lines = made.view.lines[&id("aaaaaaaa")].iter();
        lines.map(|line| line.text.clone()).collect()
    };
    let changed = format!("{ordinary}{change}");
    let (made, ran) = next(&made, &changed, &[]);
    assert_eq!(texts(&made), ["made 1", "by hand"]);
    let origins = &made.view.made[&id("aaaaaaaa")].origins;
    assert_eq!(origins[1].change, Some(id("kkkkkkkk")));
    let (made, ran_again) = next(&made, &changed.replace("by hand", "other"), &[]);
    assert_eq!(texts(&made), ["made 1", "other"]);
    let (made, ran_last) = next(&made, &ordinary, &[]);
    assert_eq!(texts(&made), ["made 1", "made 2"]);
    assert_eq!([ran, ran_again, ran_last].concat(), ["bbbbbbbb"]);

    let (made, ran) = next(&made.with_other_permission(), &ordinary, &[]);
    assert_eq!(ran, ["cccccccc"], "only what waited for the user's yes");

    let restyled = ordinary.replace("50 Arial", "60 Arial");
    let (_, ran) = next(&made, &restyled, &[]);
    assert_eq!(ran, ["aaaaaaaa", "bbbbbbbb", "cccccccc"]);

    let between = ordinary.replace("source: aaaaaaaa", "source: aaaaaaaa\nsource: dddddddd");
    let (made, ran) = next(&made, &between, &[]);
    assert_eq!(ran, ["aaaaaaaa", "dddddddd"]);
    let (made, ran) = next(&made, &between.replace("> gradient", "> other"), &[]);
    assert_eq!(ran, ["aaaaaaaa", "dddddddd"], "each Line of one gradient");
    let (_, ran) = next(&made, &between.replace("> layers", "> other"), &[]);
    assert_eq!(ran, ["aaaaaaaa", "bbbbbbbb", "dddddddd"]);

    let two_sources = ordinary.replace("source: cccccccc", "source: cccccccc\nsource: dddddddd");
    let nothing = two_sources.replace("> fails", "> nothing");
    let (made, _) = next(&LiveLines::default(), &nothing, &[]);
    let shows_itself = |made: &LiveLines| !made.view.lines.contains_key(&id("cccccccc"));
    assert!(!shows_itself(&made));
    let (failed, _) = next(&made, &two_sources, &[]);
    assert!(
        !shows_itself(&failed),
        "the other Line still has their strips"
    );
    let (failed, _) = next(&made, &ordinary, &[]);
    assert!(shows_itself(&failed), "nothing else shows its text");
}

const SONG: &str = "HikariSub Source 1

[style Song]
font: 50 Arial

[style Sign]
font: 50 Arial

[karaoke kkkkkkkk] 0:01 0:02
style: Song
~ 0 ka

@aaaaaaaa 0:01.000 0:02.000
style: Sign
> gradient

[template tttttttt]
style: Song
body:
  fx

[effect eeeeeeee] gradient
source: aaaaaaaa
";

/// Its templates end only after an effect did.
struct SlowTemplates {
    effect_is_made: Sender<()>,
    effects: Mutex<Receiver<()>>,
}

impl GeneratorProvider for SlowTemplates {
    fn run_templates(
        &self,
        _: &[&TemplateBlock],
        _: &KaraokeBlock,
        _: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        let effect = self.effects.lock().unwrap();
        let effect = effect.recv_timeout(Duration::from_secs(10));
        effect.expect("the effect doesn't wait for the templates");
        Ok(Some(Vec::new()))
    }

    fn run_effect(
        &self,
        _: &EffectBlock,
        _: &HssBlock,
        _: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        self.effect_is_made.send(()).unwrap();
        Ok(Some(Vec::new()))
    }
}

#[test]
fn a_sign_does_not_wait_for_the_templates_of_the_song() {
    let project = Project::new("live-song", &[("ep.hss", SONG)]);
    let file = project.0.join("ep.hss");
    let opened = open_hss_file(SONG.as_bytes(), &file, Some(&project.0));
    let document = SubtitleDocument::new(opened.document);
    let (effect_is_made, effects) = channel();
    let slow = SlowTemplates {
        effect_is_made,
        effects: Mutex::new(effects),
    };
    let job = CompileJob {
        file: &file,
        project: Some(&project.0),
        output: &file,
        target: ASS,
        forced_only: false,
        no_sdh: false,
        app_version: "test",
        export: ExportOptions::default(),
        generators: &slow,
    };
    let song = HssId::parse("kkkkkkkk").unwrap();
    let live = LiveLines::default().next(&document, &job, &[song], &mut |_| {});
    let sources = live.unwrap().unwrap().view.sources;
    assert_eq!(sources.len(), 2);
    assert!(sources.values().all(|state| *state == SourceState::Ready));
}
