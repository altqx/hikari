use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_lua_protocol::{
    DialogRequest, DialogValue, MacroResult, MacroSnapshot, ScriptFilter, ScriptInfo, ScriptState,
    ScriptStatus,
};
use hikari_workspace::export_steps::{
    AvailableStep, ExportFilterPort, ExportRecipe, ExportStep, ExportStepOutcome,
    ExportStepProblem, ExportStepState, ExportStepsContext, ExportStepsResult, FilterDone,
    FrameRateChange, available_steps, constant_frame_times, default_settings, export_filter_names,
    export_filters_line, fix_unknown_styles, new_step_list, recipe_from_export_filters,
    run_export_steps, transform_frame_rate,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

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
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,\
         10,10,10,1\n\
         Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,\
         10,10,10,1\n\n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    data.push_str(events);
    SubtitleDocument::new(load_ass(data.as_bytes()).document)
}

fn texts(doc: &SubtitleDocument) -> Vec<String> {
    doc.lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn styles(doc: &SubtitleDocument) -> Vec<String> {
    doc.lines()
        .map(|l| String::from_utf8_lossy(&l.style).into_owned())
        .collect()
}

fn times(doc: &SubtitleDocument) -> Vec<i64> {
    let mut out = Vec::new();
    for line in doc.lines() {
        out.push(line.start.value.microseconds() / 1000);
        out.push(line.end.value.microseconds() / 1000);
    }
    out
}

fn script(path: &str, filters: Vec<ScriptFilter>, state: ScriptState) -> ScriptStatus {
    ScriptStatus {
        path: path.to_owned(),
        state,
        info: ScriptInfo {
            filters,
            ..ScriptInfo::default()
        },
        ..ScriptStatus::default()
    }
}

fn filter(name: &str, priority: i32, has_config: bool) -> ScriptFilter {
    ScriptFilter {
        name: name.to_owned(),
        description: String::new(),
        priority,
        has_config,
    }
}

fn ids(steps: &[AvailableStep]) -> Vec<&str> {
    steps.iter().map(|s| s.id.as_str()).collect()
}

struct FakeFiltersState {
    hold: bool,
    end_on_stop: bool,
    held: Option<Box<dyn FnOnce(bool)>>,
    stops: usize,
    loaded: BTreeMap<String, String>,
    refuse: bool,
    ran: Vec<String>,
    last_settings: DialogRequest,
}

struct FakeFilters {
    state: RefCell<FakeFiltersState>,
}

impl FakeFilters {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            state: RefCell::new(FakeFiltersState {
                hold: false,
                end_on_stop: true,
                held: None,
                stops: 0,
                loaded: BTreeMap::new(),
                refuse: false,
                ran: Vec::new(),
                last_settings: DialogRequest::default(),
            }),
        })
    }

    fn finish_held(&self, cancelled: bool) {
        let finish = self.state.borrow_mut().held.take();
        if let Some(finish) = finish {
            finish(cancelled);
        }
    }
}

impl ExportFilterPort for FakeFilters {
    fn available(&self, script_file: &str, filter_name: &str) -> bool {
        self.state
            .borrow()
            .loaded
            .contains_key(&format!("{script_file}/{filter_name}"))
    }

    fn run(
        &self,
        script_file: &str,
        filter_name: &str,
        snapshot: &MacroSnapshot,
        settings: &DialogRequest,
        done: FilterDone,
    ) -> bool {
        let (prefix, hold) = {
            let mut st = self.state.borrow_mut();
            if st.refuse {
                return false;
            }
            let key = format!("{script_file}/{filter_name}");
            st.ran.push(key.clone());
            st.last_settings = settings.clone();
            (st.loaded.get(&key).cloned().unwrap_or_default(), st.hold)
        };
        if prefix.is_empty() {
            done(Err(String::from("sign blur broke on line 1")));
            return true;
        }
        if hold {
            let snap = snapshot.clone();
            self.state.borrow_mut().held = Some(Box::new(move |cancelled| {
                if cancelled {
                    done(Err(String::from("cancelled")));
                    return;
                }
                let mut result = MacroResult {
                    valid: true,
                    info: snap.info,
                    styles: snap.styles,
                    dialogues: snap.dialogues,
                    ..MacroResult::default()
                };
                for d in &mut result.dialogues {
                    d.text = format!("{prefix}{}", d.text);
                }
                done(Ok(result));
            }));
            return true;
        }
        let mut result = MacroResult {
            valid: true,
            info: snapshot.info.clone(),
            styles: snapshot.styles.clone(),
            dialogues: snapshot.dialogues.clone(),
            ..MacroResult::default()
        };
        for d in &mut result.dialogues {
            d.text = format!("{prefix}{}", d.text);
        }
        if filter_name == "Karaoke template" {
            let mut made = result.dialogues[0].clone();
            made.id = 0;
            result.dialogues.push(made);
        }
        done(Ok(result));
        true
    }

    fn configure(
        &self,
        _script_file: &str,
        _filter_name: &str,
        _snapshot: &MacroSnapshot,
        _done: hikari_workspace::export_steps::DialogDone,
    ) -> bool {
        false
    }

    fn stop(&self) {
        let end_on_stop = {
            let mut st = self.state.borrow_mut();
            st.stops += 1;
            st.end_on_stop
        };
        if end_on_stop {
            self.finish_held(true);
        }
    }
}

fn run_sync(
    document: SubtitleDocument,
    recipe: &ExportRecipe,
    available: &[AvailableStep],
    context: ExportStepsContext,
) -> Option<ExportStepsResult> {
    let result = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&result);
    let _stop = run_export_steps(document, recipe, available, context, move |r| {
        *slot.borrow_mut() = Some(r);
    });
    result.borrow_mut().take()
}

// parity: ExportSteps.BuiltInsAndLuaFiltersComeInAegisubsPriorityOrder
#[test]
fn built_ins_and_lua_filters_come_in_aegisubs_priority_order() {
    let steps = available_steps(&[
        script(
            "/shipped/cleantags-autoload.lua",
            vec![filter("Clean Tags", 0, false)],
            ScriptState::Ready,
        ),
        script(
            "/project/sign-fx.lua",
            vec![
                filter("Sign blur pass", 500, true),
                filter("Late", -10000, false),
            ],
            ScriptState::Ready,
        ),
        script(
            "/shipped/kara-templater.lua",
            vec![filter("Karaoke template", 2000, false)],
            ScriptState::Ready,
        ),
        script(
            "/broken.lua",
            vec![filter("Never", 9000, false)],
            ScriptState::LoadFailed,
        ),
    ]);
    assert_eq!(
        ids(&steps),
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
        list.steps[3].settings["cleanTags"],
        DialogValue::Boolean(true)
    );
}

// parity: ExportSteps.TheExportFiltersLineReadsAsARecipeAndIsWrittenBack
#[test]
fn the_export_filters_line_reads_as_a_recipe_and_is_written_back() {
    let document = document_with(
        "",
        "Export Filters: Fix Styles|Sign blur pass||Transform Framerate|Gone",
    );
    let available = available_steps(&[script(
        "/p/sign-fx.lua",
        vec![filter("Sign blur pass", 500, true)],
        ScriptState::Ready,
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
    let step_ids: Vec<&str> = recipe.steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        step_ids,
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

// parity: ExportSteps.UnknownStylesBecomeDefaultIgnoringCase
#[test]
fn unknown_styles_become_default_ignoring_case() {
    let mut document = document_with(
        "Dialogue: 0,0:00:01.00,0:00:02.00,sign,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Missing,,0,0,0,,b\n\
         Comment: 0,0:00:01.00,0:00:02.00,Gone,,0,0,0,,c\n",
        "",
    );
    assert_eq!(fix_unknown_styles(&mut document), 2);
    assert_eq!(styles(&document), vec!["sign", "Default", "Default"]);
}

// parity: ExportSteps.TransformFrameRateMovesLineAndTagTimesAsAegisubDoes
#[test]
fn transform_frame_rate_moves_line_and_tag_times_as_aegisub_does() {
    let mut document = document_with(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\
         {\\fad(200,400)\\move(0,0,10,10,100,300)\\t(0,500,\\fs20)}{\\k50}a{\\k30}b{\\kt5\\move(1,2,3,4)}\n",
        "",
    );
    let output = constant_frame_times(25.0).unwrap();
    let input = constant_frame_times(50.0).unwrap();
    assert_eq!(
        transform_frame_rate(&mut document, &FrameRateChange { input, output }),
        1
    );
    assert_eq!(times(&document), vec![500, 1000]);
    assert_eq!(
        texts(&document)[0],
        "{\\fad(100,200)\\move(0,0,10,10,50,150)\\t(0,250,\\fs20)}{\\k25}a{\\k15}b{\\kt5\\move(1,2,3,4)}"
    );
    assert!(constant_frame_times(0.0).is_none());
    assert!(constant_frame_times(1001.0).is_none());
}

// parity: ExportSteps.StepsRunInOrderOnTheCopyAndAMissingScriptIsSkipped
#[test]
fn steps_run_in_order_on_the_copy_and_a_missing_script_is_skipped() {
    let filters = FakeFilters::new();
    filters.state.borrow_mut().loaded.insert(
        String::from("sign-fx.lua/Sign blur pass"),
        String::from("> "),
    );
    filters.state.borrow_mut().loaded.insert(
        String::from("kara.lua/Karaoke template"),
        String::from("k "),
    );
    let available = available_steps(&[
        script(
            "/p/sign-fx.lua",
            vec![filter("Sign blur pass", 500, true)],
            ScriptState::Ready,
        ),
        script(
            "/s/kara.lua",
            vec![filter("Karaoke template", 2000, false)],
            ScriptState::Ready,
        ),
    ]);
    let recipe = ExportRecipe {
        steps: vec![
            ExportStep {
                id: String::from("fix-styles"),
                on: true,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: String::from("karaoke-template"),
                on: true,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: String::from("lua:sign-fx.lua/Sign blur pass"),
                on: true,
                settings: BTreeMap::from([
                    (String::from("strength"), DialogValue::Integer(3)),
                    (String::from("label"), DialogValue::None),
                ]),
            },
            ExportStep {
                id: String::from("lua:gone.lua/Gone"),
                on: true,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: String::from("remove-tags"),
                on: false,
                settings: BTreeMap::new(),
            },
        ],
    };
    let result = run_sync(
        document_with(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Missing,,0,0,0,,{\\b1}a\n",
            "",
        ),
        &recipe,
        &available,
        ExportStepsContext {
            filters: Some(filters.clone()),
            ..ExportStepsContext::default()
        },
    )
    .expect("result");
    assert!(!result.failed);
    assert_eq!(texts(&result.document), vec!["> k {\\b1}a", "> k {\\b1}a"]);
    assert_eq!(styles(&result.document), vec!["Default", "Default"]);
    assert_eq!(
        filters.state.borrow().ran,
        vec!["kara.lua/Karaoke template", "sign-fx.lua/Sign blur pass"]
    );
    assert_eq!(filters.state.borrow().last_settings.controls.len(), 1);
    assert_eq!(
        filters.state.borrow().last_settings.controls[0].name,
        "strength"
    );
    assert_eq!(
        filters.state.borrow().last_settings.controls[0].int_value,
        3
    );
    assert_eq!(
        result.steps,
        vec![
            ExportStepOutcome {
                id: String::from("fix-styles"),
                name: String::from("Set unknown styles to Default"),
                state: ExportStepState::Done,
                lines: 1,
                problem: ExportStepProblem::None,
                error: String::new(),
            },
            ExportStepOutcome {
                id: String::from("karaoke-template"),
                name: String::from("Apply karaoke template"),
                state: ExportStepState::Done,
                lines: 1,
                problem: ExportStepProblem::None,
                error: String::new(),
            },
            ExportStepOutcome {
                id: String::from("lua:sign-fx.lua/Sign blur pass"),
                name: String::from("Sign blur pass"),
                state: ExportStepState::Done,
                lines: 0,
                problem: ExportStepProblem::None,
                error: String::new(),
            },
            ExportStepOutcome {
                id: String::from("lua:gone.lua/Gone"),
                name: String::from("Gone"),
                state: ExportStepState::Skipped,
                lines: 0,
                problem: ExportStepProblem::None,
                error: String::new(),
            },
        ]
    );
}

// parity: ExportSteps.EachStepThatRunsSaysSoAsItStarts
#[test]
fn each_step_that_runs_says_so_as_it_starts() {
    let started = Rc::new(RefCell::new(Vec::<String>::new()));
    let started_cb = Rc::clone(&started);
    let context = ExportStepsContext {
        started: Some(Rc::new(RefCell::new(
            move |step: usize, count: usize, name: &str| {
                started_cb
                    .borrow_mut()
                    .push(format!("{}/{count} {name}", step + 1));
            },
        ))),
        ..ExportStepsContext::default()
    };
    let recipe = ExportRecipe {
        steps: vec![
            ExportStep {
                id: String::from("fix-styles"),
                on: true,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: String::from("remove-tags"),
                on: false,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: String::from("transform-frame-rate"),
                on: true,
                settings: BTreeMap::new(),
            },
        ],
    };
    let result = run_sync(
        document_with("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n", ""),
        &recipe,
        &available_steps(&[]),
        context,
    );
    assert!(result.is_some());
    assert_eq!(
        *started.borrow(),
        vec![
            "1/2 Set unknown styles to Default",
            "2/2 Transform frame rate"
        ]
    );
}

// parity: ExportSteps.AFailingStepStopsTheRunAndTheRestDontRun
#[test]
fn a_failing_step_stops_the_run_and_the_rest_dont_run() {
    let filters = FakeFilters::new();
    filters
        .state
        .borrow_mut()
        .loaded
        .insert(String::from("sign-fx.lua/Sign blur pass"), String::new());
    let available = available_steps(&[script(
        "/p/sign-fx.lua",
        vec![filter("Sign blur pass", 500, true)],
        ScriptState::Ready,
    )]);
    let recipe = ExportRecipe {
        steps: vec![
            ExportStep {
                id: String::from("lua:sign-fx.lua/Sign blur pass"),
                on: true,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: String::from("fix-styles"),
                on: true,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: String::from("karaoke-template"),
                on: true,
                settings: BTreeMap::new(),
            },
        ],
    };
    let result = run_sync(
        document_with("Dialogue: 0,0:00:01.00,0:00:02.00,Missing,,0,0,0,,a\n", ""),
        &recipe,
        &available,
        ExportStepsContext {
            filters: Some(filters),
            ..ExportStepsContext::default()
        },
    )
    .expect("result");
    assert!(result.failed);
    assert_eq!(result.steps.len(), 3);
    assert_eq!(result.steps[0].state, ExportStepState::Failed);
    assert_eq!(result.steps[0].problem, ExportStepProblem::ScriptError);
    assert_eq!(result.steps[0].error, "sign blur broke on line 1");
    assert_eq!(result.steps[1].state, ExportStepState::NotRun);
    assert_eq!(result.steps[2].state, ExportStepState::NotRun);
    assert_eq!(styles(&result.document), vec!["Missing"]);
}

// parity: ExportSteps.StoppingARunningLuaStepEndsItAndRunsNoMore
#[test]
fn stopping_a_running_lua_step_ends_it_and_runs_no_more() {
    let filters = FakeFilters::new();
    filters.state.borrow_mut().loaded.insert(
        String::from("sign-fx.lua/Sign blur pass"),
        String::from("x"),
    );
    filters.state.borrow_mut().hold = true;
    let available = available_steps(&[script(
        "/p/sign-fx.lua",
        vec![filter("Sign blur pass", 500, false)],
        ScriptState::Ready,
    )]);
    let recipe = ExportRecipe {
        steps: vec![
            ExportStep {
                id: String::from("lua:sign-fx.lua/Sign blur pass"),
                on: true,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: String::from("fix-styles"),
                on: true,
                settings: BTreeMap::new(),
            },
        ],
    };
    let result = Rc::new(RefCell::new(None::<ExportStepsResult>));
    let slot = Rc::clone(&result);
    let stop = run_export_steps(
        document_with("Dialogue: 0,0:00:01.00,0:00:02.00,Missing,,0,0,0,,a\n", ""),
        &recipe,
        &available,
        ExportStepsContext {
            filters: Some(filters.clone()),
            ..ExportStepsContext::default()
        },
        move |r| *slot.borrow_mut() = Some(r),
    );
    assert!(result.borrow().is_none());
    stop();
    assert_eq!(filters.state.borrow().stops, 1);
    let res = result.borrow_mut().take().expect("result after stop");
    assert!(res.stopped);
    assert!(!res.failed);
    assert_eq!(res.steps.len(), 2);
    assert_eq!(res.steps[0].state, ExportStepState::Stopped);
    assert!(res.steps[0].error.is_empty());
    assert_eq!(res.steps[1].state, ExportStepState::NotRun);
    assert_eq!(styles(&res.document), vec!["Missing"]);
}

// parity: ExportSteps.StoppingBetweenStepsRunsNoLaterStep
#[test]
fn stopping_between_steps_runs_no_later_step() {
    let filters = FakeFilters::new();
    filters.state.borrow_mut().loaded.insert(
        String::from("sign-fx.lua/Sign blur pass"),
        String::from("x"),
    );
    filters.state.borrow_mut().hold = true;
    filters.state.borrow_mut().end_on_stop = false;
    let available = available_steps(&[script(
        "/p/sign-fx.lua",
        vec![filter("Sign blur pass", 500, false)],
        ScriptState::Ready,
    )]);
    let recipe = ExportRecipe {
        steps: vec![
            ExportStep {
                id: String::from("lua:sign-fx.lua/Sign blur pass"),
                on: true,
                settings: BTreeMap::new(),
            },
            ExportStep {
                id: String::from("fix-styles"),
                on: true,
                settings: BTreeMap::new(),
            },
        ],
    };
    let result = Rc::new(RefCell::new(None::<ExportStepsResult>));
    let slot = Rc::clone(&result);
    let stop = run_export_steps(
        document_with("Dialogue: 0,0:00:01.00,0:00:02.00,Missing,,0,0,0,,a\n", ""),
        &recipe,
        &available,
        ExportStepsContext {
            filters: Some(filters.clone()),
            ..ExportStepsContext::default()
        },
        move |r| *slot.borrow_mut() = Some(r),
    );
    stop();
    assert!(result.borrow().is_none());
    filters.finish_held(false);
    let res = result.borrow_mut().take().expect("result after finish");
    assert!(res.stopped);
    assert_eq!(res.steps[0].state, ExportStepState::Done);
    assert_eq!(res.steps[1].state, ExportStepState::NotRun);
    assert_eq!(styles(&res.document), vec!["Missing"]);
    stop();
    assert_eq!(filters.state.borrow().stops, 1);
}

// parity: ExportSteps.AScriptThatCantStartFailsAsBusy
#[test]
fn a_script_that_cant_start_fails_as_busy() {
    let filters = FakeFilters::new();
    filters.state.borrow_mut().loaded.insert(
        String::from("sign-fx.lua/Sign blur pass"),
        String::from("x"),
    );
    filters.state.borrow_mut().refuse = true;
    let available = available_steps(&[script(
        "/p/sign-fx.lua",
        vec![filter("Sign blur pass", 500, false)],
        ScriptState::Ready,
    )]);
    let recipe = ExportRecipe {
        steps: vec![ExportStep {
            id: String::from("lua:sign-fx.lua/Sign blur pass"),
            on: true,
            settings: BTreeMap::new(),
        }],
    };
    let result = run_sync(
        document_with("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n", ""),
        &recipe,
        &available,
        ExportStepsContext {
            filters: Some(filters),
            ..ExportStepsContext::default()
        },
    )
    .expect("result");
    assert!(result.failed);
    assert_eq!(result.steps[0].problem, ExportStepProblem::Busy);
}

// parity: ExportSteps.TransformFrameRateNeedsTimecodesForAVariableOutput
#[test]
fn transform_frame_rate_needs_timecodes_for_a_variable_output() {
    let mut recipe = ExportRecipe {
        steps: vec![ExportStep {
            id: String::from("transform-frame-rate"),
            on: true,
            settings: default_settings("transform-frame-rate"),
        }],
    };
    let line = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n";
    let result = run_sync(
        document_with(line, ""),
        &recipe,
        &available_steps(&[]),
        ExportStepsContext::default(),
    )
    .expect("result");
    assert!(result.failed);
    assert_eq!(result.steps[0].problem, ExportStepProblem::NoTimecodes);

    let result = run_sync(
        document_with(line, ""),
        &recipe,
        &available_steps(&[]),
        ExportStepsContext {
            timecodes: constant_frame_times(23.976),
            ..ExportStepsContext::default()
        },
    )
    .expect("result");
    assert!(!result.failed);

    recipe.steps[0].settings.insert(
        String::from("output"),
        DialogValue::Text(String::from("constant")),
    );
    recipe.steps[0]
        .settings
        .insert(String::from("outputFps"), DialogValue::Number(0.0));
    let result = run_sync(
        document_with(line, ""),
        &recipe,
        &available_steps(&[]),
        ExportStepsContext::default(),
    )
    .expect("result");
    assert_eq!(result.steps[0].problem, ExportStepProblem::BadFrameRate);
}
