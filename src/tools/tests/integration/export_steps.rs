use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_tools::export_steps::{
    ExportFilterError, ExportFilterOutput, ExportFilterRunner, ExportRecipe, ExportScriptInfo,
    ExportStep, ExportStepProblem, ExportStepSettings, ExportStepState, ExportStepValue,
    ExportStepsContext, FrameRateChange, REMOVE_TAGS_STEP, ScriptFilterInfo, ScriptReadyState,
    available_steps, constant_frame_times, default_settings, export_filter_names,
    export_filters_line, fix_unknown_styles, new_step_list, recipe_from_export_filters,
    run_export_steps, transform_frame_rate,
};

fn document_with(events: &str, garbage: &str) -> SubtitleDocument {
    let mut data = String::from("[Script Info]\nScriptType: v4.00+\n\n");
    if !garbage.is_empty() {
        data.push_str("[Aegisub Project Garbage]\n");
        data.push_str(garbage);
        data.push_str("\n\n");
    }
    data.push_str(
        "[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, \
         Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, \
         Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
         Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    data.push_str(events);
    SubtitleDocument::new(load_ass(data.as_bytes()).document)
}

fn styles_of(d: &SubtitleDocument) -> Vec<String> {
    d.lines()
        .map(|l| String::from_utf8_lossy(&l.style).into_owned())
        .collect()
}

fn texts_of(d: &SubtitleDocument) -> Vec<String> {
    d.lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn times_of(d: &SubtitleDocument) -> Vec<i64> {
    let mut out = Vec::new();
    for l in d.lines() {
        out.push(l.start.value.microseconds() / 1000);
        out.push(l.end.value.microseconds() / 1000);
    }
    out
}

fn script(
    path: &str,
    filters: Vec<(&str, i32, bool)>,
    state: ScriptReadyState,
) -> ExportScriptInfo {
    ExportScriptInfo {
        path: path.to_owned(),
        state,
        filters: filters
            .into_iter()
            .map(|(name, priority, has_config)| ScriptFilterInfo {
                name: name.to_owned(),
                description: String::new(),
                priority,
                has_config,
            })
            .collect(),
    }
}

#[test]
fn built_ins_and_lua_filters_come_in_aegisubs_priority_order() {
    let steps = available_steps(&[
        script(
            "/shipped/cleantags-autoload.lua",
            vec![("Clean Tags", 0, false)],
            ScriptReadyState::Ready,
        ),
        script(
            "/project/sign-fx.lua",
            vec![("Sign blur pass", 500, true), ("Late", -10_000, false)],
            ScriptReadyState::Ready,
        ),
        script(
            "/shipped/kara-templater.lua",
            vec![("Karaoke template", 2000, false)],
            ScriptReadyState::Ready,
        ),
        script(
            "/broken.lua",
            vec![("Never", 9000, false)],
            ScriptReadyState::Other,
        ),
    ]);
    let ids: Vec<&str> = steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "karaoke-template",
            "transform-frame-rate",
            "lua:sign-fx.lua/Sign blur pass",
            "remove-tags",
            "fix-styles",
            "lua:sign-fx.lua/Late",
        ]
    );
    assert_eq!(steps[0].name, "Apply karaoke template");
    assert_eq!(steps[0].script, "kara-templater.lua");
    assert_eq!(steps[3].name, "Remove tags");
    assert!(steps[3].script.is_empty());
    assert_eq!(steps[4].name, "Set unknown styles to Default");
    assert_eq!(steps[2].script, "sign-fx.lua");
    assert!(steps[2].has_config);

    let list = new_step_list(&steps);
    assert_eq!(list.steps.len(), steps.len());
    assert!(list.steps.iter().all(|s| !s.on));
    assert_eq!(
        list.steps[3].settings.get("cleanTags"),
        Some(&ExportStepValue::Bool(true))
    );
}

#[test]
fn the_export_filters_line_reads_as_a_recipe_and_is_written_back() {
    let document = document_with(
        "",
        "Export Filters: Fix Styles|Sign blur pass||Transform Framerate|Gone",
    );
    let available = available_steps(&[script(
        "/p/sign-fx.lua",
        vec![("Sign blur pass", 500, true)],
        ScriptReadyState::Ready,
    )]);
    assert_eq!(
        export_filter_names(&document),
        vec![
            "Fix Styles",
            "Sign blur pass",
            "Transform Framerate",
            "Gone"
        ]
    );
    let mut recipe = recipe_from_export_filters(&export_filter_names(&document), &available);
    let ids: Vec<&str> = recipe.steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "fix-styles",
            "lua:sign-fx.lua/Sign blur pass",
            "transform-frame-rate",
            "lua:/Gone",
        ]
    );
    assert!(recipe.steps.iter().all(|s| s.on));
    assert_eq!(
        export_filters_line(&recipe, &available),
        "Fix Styles|Sign blur pass|Transform Framerate|Gone"
    );
    recipe.steps[1].on = false;
    assert_eq!(
        export_filters_line(&recipe, &available),
        "Fix Styles|Transform Framerate|Gone"
    );
    assert!(export_filter_names(&document_with("", "")).is_empty());
}

#[test]
fn unknown_styles_become_default_ignoring_case() {
    let mut document = document_with(
        "Dialogue: 0,0:00:01.00,0:00:02.00,sign,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Missing,,0,0,0,,b\n\
         Comment: 0,0:00:01.00,0:00:02.00,Gone,,0,0,0,,c\n",
        "",
    );
    assert_eq!(fix_unknown_styles(&mut document), 2);
    assert_eq!(styles_of(&document), vec!["sign", "Default", "Default"]);
}

#[test]
fn transform_frame_rate_moves_line_and_tag_times_as_aegisub_does() {
    let mut document = document_with(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\
         {\\fad(200,400)\\move(0,0,10,10,100,300)\\t(0,500,\\fs20)}{\\k50}a{\\k30}b{\\kt5\\move(1,2,3,4)}\n",
        "",
    );
    let output = constant_frame_times(25.0).expect("25fps");
    let input = constant_frame_times(50.0).expect("50fps");
    assert_eq!(
        transform_frame_rate(&mut document, &FrameRateChange { input, output }),
        1
    );
    assert_eq!(times_of(&document), vec![500, 1000]);
    assert_eq!(
        texts_of(&document)[0],
        "{\\fad(100,200)\\move(0,0,10,10,50,150)\\t(0,250,\\fs20)}{\\k25}a{\\k15}b{\\kt5\\move(1,2,3,4)}"
    );
    assert!(constant_frame_times(0.0).is_none());
    assert!(constant_frame_times(1001.0).is_none());
}

#[test]
fn each_step_that_runs_says_so_as_it_starts() {
    let mut started = Vec::new();
    let recipe = ExportRecipe {
        steps: vec![
            ExportStep {
                id: "fix-styles".to_owned(),
                on: true,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: "remove-tags".to_owned(),
                on: false,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: "transform-frame-rate".to_owned(),
                on: true,
                settings: BTreeMap::new(),
            },
        ],
    };
    let cancel = AtomicBool::new(false);
    let mut on_start = |step: usize, count: usize, name: &str| {
        started.push(format!("{}/{count} {name}", step + 1));
    };
    let _ = run_export_steps(
        document_with("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n", ""),
        &recipe,
        &available_steps(&[]),
        ExportStepsContext {
            started: Some(&mut on_start),
            ..ExportStepsContext::default()
        },
        &cancel,
    );
    assert_eq!(
        started,
        vec![
            "1/2 Set unknown styles to Default",
            "2/2 Transform frame rate",
        ]
    );
}

#[test]
fn transform_frame_rate_needs_timecodes_for_a_variable_output() {
    let mut recipe = ExportRecipe {
        steps: vec![ExportStep {
            id: "transform-frame-rate".to_owned(),
            on: true,
            settings: default_settings("transform-frame-rate"),
        }],
    };
    let line = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n";
    let cancel = AtomicBool::new(false);
    let result = run_export_steps(
        document_with(line, ""),
        &recipe,
        &available_steps(&[]),
        ExportStepsContext::default(),
        &cancel,
    );
    assert!(result.failed);
    assert_eq!(result.steps[0].problem, ExportStepProblem::NoTimecodes);

    let result = run_export_steps(
        document_with(line, ""),
        &recipe,
        &available_steps(&[]),
        ExportStepsContext {
            timecodes: constant_frame_times(23.976),
            ..ExportStepsContext::default()
        },
        &cancel,
    );
    assert!(!result.failed);

    recipe.steps[0].settings.insert(
        "output".to_owned(),
        ExportStepValue::Text("constant".to_owned()),
    );
    recipe.steps[0]
        .settings
        .insert("outputFps".to_owned(), ExportStepValue::Float(0.0));
    let result = run_export_steps(
        document_with(line, ""),
        &recipe,
        &available_steps(&[]),
        ExportStepsContext::default(),
        &cancel,
    );
    assert!(result.failed);
    assert_eq!(result.steps[0].problem, ExportStepProblem::BadFrameRate);
}

struct AcceptsEveryScript(Mutex<Vec<(String, String)>>);

impl ExportFilterRunner for AcceptsEveryScript {
    fn is_available(&self, _: &str, _: &str) -> bool {
        true
    }

    fn run_filter(
        &self,
        script_file: &str,
        filter_name: &str,
        document: &SubtitleDocument,
        _: &ExportStepSettings,
        _: &AtomicBool,
    ) -> Result<ExportFilterOutput, ExportFilterError> {
        let ran = (script_file.to_owned(), filter_name.to_owned());
        self.0.lock().expect("runs").push(ran);
        Ok(ExportFilterOutput {
            document: document.clone(),
            lines_changed: 0,
            warnings: Vec::new(),
        })
    }
}

#[test]
fn a_file_names_filters_of_loaded_scripts_and_never_a_script_to_run() {
    let garbage = "Export Filters: Glow|/tmp/other.lua|other.lua/Run|lua:/tmp/other.lua/Run|C:\\other.lua/Run|os.exit()";
    let document = document_with("", garbage);
    let available = available_steps(&[script(
        "/user/automation/autoload/glow.lua",
        vec![("Glow", 10, false)],
        ScriptReadyState::Ready,
    )]);
    let recipe = recipe_from_export_filters(&export_filter_names(&document), &available);
    assert_eq!(recipe.steps.len(), 6);

    let runner = AcceptsEveryScript(Mutex::default());
    let context = ExportStepsContext {
        filters: Some(&runner),
        ..ExportStepsContext::default()
    };
    let result = run_export_steps(
        document,
        &recipe,
        &available,
        context,
        &AtomicBool::new(false),
    );

    let ran = runner.0.into_inner().expect("runs");
    assert_eq!(ran, [("glow.lua".to_owned(), "Glow".to_owned())]);
    for step in &result.steps[1..] {
        assert_eq!(step.state, ExportStepState::Skipped, "{}", step.id);
    }
}

#[test]
fn remove_tags_runs_each_clean_up_its_settings_name() {
    let text = "{\\b1}{\\i1}{note}{\\bord1\\bord2}text";
    let clean = |keys: &[&str]| {
        let events = format!("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{text}\n");
        let available = available_steps(&[]);
        let settings = keys
            .iter()
            .map(|key| (key.to_string(), ExportStepValue::Bool(true)));
        let recipe = ExportRecipe {
            steps: vec![ExportStep {
                id: REMOVE_TAGS_STEP.to_owned(),
                on: true,
                settings: settings.collect(),
            }],
        };
        let document = document_with(&events, "");
        let never = AtomicBool::new(false);
        let context = ExportStepsContext::default();
        let ran = run_export_steps(document, &recipe, &available, context, &never);
        texts_of(&ran.document).remove(0)
    };
    assert_eq!(clean(&[]), text);
    for (key, expected) in [
        ("removeComments", "{\\b1}{\\i1}{\\bord1\\bord2}text"),
        ("mergeBlocks", "{\\b1\\i1}{note}{\\bord1\\bord2}text"),
        ("dropRedundant", "{\\b1}{\\i1}{note}{\\bord2}text"),
    ] {
        assert_eq!(clean(&[key]), expected, "{key}");
    }
    assert_ne!(clean(&["cleanTags"]), text);
}
