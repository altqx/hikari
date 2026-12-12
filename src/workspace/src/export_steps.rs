use hikari_automation::{
    AegisubFrameTimes, TIMECODES_DENOMINATOR, Timecodes, apply_macro_result, script_file_name,
    snapshot_for_macro,
};
use hikari_document::{DocumentSession, SharedLine, SubtitleDocument};
use hikari_editor_core::{
    BlockScope, CleanupOptions, TAG_FAMILY_COUNT, TagCleanupOptions, TagFamilies, TagFamily,
    decode_styles, tag_cleanup,
};
use hikari_lua_protocol::{
    DialogControl, DialogRequest, DialogValue, MacroResult, MacroSnapshot, ScriptState,
    ScriptStatus,
};
use hikari_subtitle::{DocumentTime, Line};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

pub const KARAOKE_TEMPLATE_STEP: &str = "karaoke-template";
pub const REMOVE_TAGS_STEP: &str = "remove-tags";
pub const TRANSFORM_FRAME_RATE_STEP: &str = "transform-frame-rate";
pub const FIX_STYLES_STEP: &str = "fix-styles";
pub const EXPORT_FILTERS_KEY: &[u8] = b"Export Filters";

const LUA_PREFIX: &str = "lua:";
const KARAOKE_TEMPLATE_FILTER: &str = "Karaoke template";

pub type ExportStepSettings = BTreeMap<String, DialogValue>;

#[derive(Debug, Clone, PartialEq)]
pub struct ExportStep {
    pub id: String,
    pub on: bool,
    pub settings: ExportStepSettings,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExportRecipe {
    pub steps: Vec<ExportStep>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableStep {
    pub id: String,
    pub name: String,
    pub aegisub_name: String,
    pub priority: i32,
    pub script: String,
    pub has_config: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportStepState {
    Done,
    Skipped,
    Failed,
    Stopped,
    NotRun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportStepProblem {
    None,
    NoTimecodes,
    BadFrameRate,
    Busy,
    ScriptError,
    NotApplied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportStepOutcome {
    pub id: String,
    pub name: String,
    pub state: ExportStepState,
    pub lines: usize,
    pub problem: ExportStepProblem,
    pub error: String,
}

impl ExportStepOutcome {
    fn new(id: String, name: String, state: ExportStepState) -> Self {
        Self {
            id,
            name,
            state,
            lines: 0,
            problem: ExportStepProblem::None,
            error: String::new(),
        }
    }
}

pub struct ExportStepsResult {
    pub document: SubtitleDocument,
    pub steps: Vec<ExportStepOutcome>,
    pub failed: bool,
    pub stopped: bool,
}

#[derive(Debug, Clone)]
pub struct FrameRateChange {
    pub input: AegisubFrameTimes,
    pub output: AegisubFrameTimes,
}

pub type FilterDone = Box<dyn FnOnce(Result<MacroResult, String>)>;
pub type DialogDone = Box<dyn FnOnce(Option<DialogRequest>)>;

/// Runs Lua export filters for Export as.
pub trait ExportFilterPort {
    fn available(&self, script_file: &str, filter_name: &str) -> bool;
    fn run(
        &self,
        script_file: &str,
        filter_name: &str,
        snapshot: &MacroSnapshot,
        settings: &DialogRequest,
        done: FilterDone,
    ) -> bool;
    fn configure(
        &self,
        script_file: &str,
        filter_name: &str,
        snapshot: &MacroSnapshot,
        done: DialogDone,
    ) -> bool;
    fn stop(&self);
}

pub type StartedCallback = Rc<RefCell<dyn FnMut(usize, usize, &str)>>;

#[derive(Default, Clone)]
pub struct ExportStepsContext {
    pub timecodes: Option<AegisubFrameTimes>,
    pub filters: Option<Rc<dyn ExportFilterPort>>,
    pub started: Option<StartedCallback>,
}

pub type StopExportSteps = Box<dyn Fn()>;

pub fn lua_step_id(script_file: &str, filter_name: &str) -> String {
    format!("{LUA_PREFIX}{script_file}/{filter_name}")
}

/// Returns `(script_file, filter_name)` for a `lua:` step id, or `None` for a built-in step id.
pub fn lua_step_parts(id: &str) -> Option<(&str, &str)> {
    let rest = id.strip_prefix(LUA_PREFIX)?;
    rest.split_once('/')
}

fn built_in_steps() -> Vec<AvailableStep> {
    vec![
        AvailableStep {
            id: KARAOKE_TEMPLATE_STEP.to_owned(),
            name: String::from("Apply karaoke template"),
            aegisub_name: KARAOKE_TEMPLATE_FILTER.to_owned(),
            priority: 2000,
            script: String::new(),
            has_config: false,
        },
        AvailableStep {
            id: TRANSFORM_FRAME_RATE_STEP.to_owned(),
            name: String::from("Transform frame rate"),
            aegisub_name: String::from("Transform Framerate"),
            priority: 1000,
            script: String::new(),
            has_config: true,
        },
        AvailableStep {
            id: REMOVE_TAGS_STEP.to_owned(),
            name: String::from("Remove tags"),
            aegisub_name: String::from("Clean Tags"),
            priority: 0,
            script: String::new(),
            has_config: true,
        },
        AvailableStep {
            id: FIX_STYLES_STEP.to_owned(),
            name: String::from("Set unknown styles to Default"),
            aegisub_name: String::from("Fix Styles"),
            priority: -5000,
            script: String::new(),
            has_config: false,
        },
    ]
}

/// Built-ins plus every Ready/Running script's export filters in Aegisub's priority order
/// (highest first, built-ins first among equals).
pub fn available_steps(scripts: &[ScriptStatus]) -> Vec<AvailableStep> {
    let mut steps = built_in_steps();
    let built_in_count = steps.len();
    let mut seen_ids = BTreeSet::new();
    for script in scripts {
        if !matches!(script.state, ScriptState::Ready | ScriptState::Running) {
            continue;
        }
        let file = script_file_name(&script.path);
        for filter in &script.info.filters {
            if let Some(built_in) = steps[..built_in_count]
                .iter_mut()
                .find(|s| s.aegisub_name == filter.name)
            {
                if built_in.id == KARAOKE_TEMPLATE_STEP && built_in.script.is_empty() {
                    built_in.script = file.to_owned();
                }
                continue;
            }
            let id = lua_step_id(file, &filter.name);
            if !seen_ids.insert(id.clone()) {
                continue;
            }
            steps.push(AvailableStep {
                id,
                name: filter.name.clone(),
                aegisub_name: filter.name.clone(),
                priority: filter.priority,
                script: file.to_owned(),
                has_config: filter.has_config,
            });
        }
    }
    steps.sort_by_key(|a| std::cmp::Reverse(a.priority));
    steps
}

pub fn find_step<'a>(available: &'a [AvailableStep], id: &str) -> Option<&'a AvailableStep> {
    available.iter().find(|s| s.id == id)
}

pub fn default_settings(id: &str) -> ExportStepSettings {
    let mut out = BTreeMap::new();
    if id == REMOVE_TAGS_STEP {
        out.insert(String::from("cleanTags"), DialogValue::Boolean(true));
        out.insert(
            String::from("scope"),
            DialogValue::Text(String::from("all")),
        );
    } else if id == TRANSFORM_FRAME_RATE_STEP {
        out.insert(String::from("input"), DialogValue::Number(23.976));
        out.insert(
            String::from("output"),
            DialogValue::Text(String::from("variable")),
        );
        out.insert(String::from("outputFps"), DialogValue::Number(23.976));
        out.insert(String::from("reverse"), DialogValue::Boolean(false));
    }
    out
}

pub fn new_step_list(available: &[AvailableStep]) -> ExportRecipe {
    ExportRecipe {
        steps: available
            .iter()
            .map(|step| ExportStep {
                id: step.id.clone(),
                on: false,
                settings: default_settings(&step.id),
            })
            .collect(),
    }
}

pub fn export_filter_names_from_line(line: &str) -> Vec<String> {
    line.split('|')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn export_filter_names(document: &SubtitleDocument) -> Vec<String> {
    let Some(raw) = document.project_garbage(EXPORT_FILTERS_KEY) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&raw);
    export_filter_names_from_line(&text)
}

pub fn recipe_from_export_filters(names: &[String], available: &[AvailableStep]) -> ExportRecipe {
    let mut recipe = ExportRecipe::default();
    let mut seen = BTreeSet::new();
    for name in names {
        let id = available
            .iter()
            .find(|step| step.aegisub_name == *name)
            .map(|step| step.id.clone())
            .unwrap_or_else(|| lua_step_id("", name));
        if seen.insert(id.clone()) {
            let settings = default_settings(&id);
            recipe.steps.push(ExportStep {
                id,
                on: true,
                settings,
            });
        }
    }
    recipe
}

pub fn export_filters_line(recipe: &ExportRecipe, available: &[AvailableStep]) -> String {
    let mut names = Vec::new();
    for step in &recipe.steps {
        if !step.on {
            continue;
        }
        let name = if let Some(found) = find_step(available, &step.id) {
            found.aegisub_name.as_str()
        } else if let Some((_, filter_name)) = lua_step_parts(&step.id) {
            filter_name
        } else {
            ""
        };
        if !name.is_empty() {
            names.push(name);
        }
    }
    names.join("|")
}

/// Aegisub's Fix Styles: replaces any line whose style is absent from the document (ASCII
/// case-insensitive) with `"Default"`. Returns the number of changed lines.
pub fn fix_unknown_styles(document: &mut SubtitleDocument) -> usize {
    let styles: BTreeSet<String> = decode_styles(document)
        .into_iter()
        .map(|s| s.name.to_ascii_lowercase())
        .collect();
    document.update_lines(|shared| {
        if shared.unparsed {
            return None;
        }
        let lowered = String::from_utf8_lossy(&shared.style).to_ascii_lowercase();
        if styles.contains(&lowered) {
            return None;
        }
        let mut edited = (**shared).clone();
        edited.style = b"Default".to_vec();
        Some(SharedLine::new(edited))
    })
}

/// Constant frame rate timecodes matching Aegisub's `agi::vfr::Framerate(double)`.
pub fn constant_frame_times(fps: f64) -> Option<AegisubFrameTimes> {
    if !fps.is_finite() || fps <= 0.0 || fps > 1000.0 {
        return None;
    }
    Some(AegisubFrameTimes::from_timecodes(Timecodes {
        starts_ms: vec![0],
        numerator: (fps * TIMECODES_DENOMINATOR as f64) as i64,
        last: 0,
    }))
}

/// Aegisub's Transform Framerate: remaps line times and `\t`, `\move`, `\fad`, `\fade`, and
/// karaoke tag times from `change.input` to `change.output`. Returns the number of changed lines.
pub fn transform_frame_rate(document: &mut SubtitleDocument, change: &FrameRateChange) -> usize {
    let mut transform = FrameRateTransform::new(&change.input, &change.output);
    document.update_lines(|shared| {
        if shared.unparsed {
            return None;
        }
        let before = (
            shared.start.value.microseconds(),
            shared.end.value.microseconds(),
            shared.text.as_slice(),
        );
        let mut edited = (**shared).clone();
        transform.line(&mut edited);
        let after = (
            edited.start.value.microseconds(),
            edited.end.value.microseconds(),
            edited.text.as_slice(),
        );
        (after != before).then(|| SharedLine::new(edited))
    })
}

pub fn settings_dialog(settings: &ExportStepSettings) -> DialogRequest {
    let mut request = DialogRequest::default();
    for (name, value) in settings {
        let mut control = DialogControl {
            name: name.clone(),
            ..DialogControl::default()
        };
        match value {
            DialogValue::Text(s) => {
                control.kind = String::from("edit");
                control.text = s.clone();
            }
            DialogValue::Integer(i) => {
                control.kind = String::from("intedit");
                control.int_value = *i;
            }
            DialogValue::Number(d) => {
                control.kind = String::from("floatedit");
                control.number = *d;
            }
            DialogValue::Boolean(b) => {
                control.kind = String::from("checkbox");
                control.checked = *b;
            }
            DialogValue::None => continue,
        }
        request.controls.push(control);
    }
    request
}

pub fn run_export_steps(
    document: SubtitleDocument,
    recipe: &ExportRecipe,
    available: &[AvailableStep],
    context: ExportStepsContext,
    done: impl FnOnce(ExportStepsResult) + 'static,
) -> StopExportSteps {
    let steps = recipe.steps.iter().filter(|s| s.on).cloned().collect();
    let run = Rc::new(RefCell::new(StepsRun {
        document: Some(document),
        steps,
        available: available.to_vec(),
        context,
        done: Some(Box::new(done)),
        outcomes: Vec::new(),
        next: 0,
        stopping: false,
        filter_running: false,
    }));
    StepsRun::advance(&run);
    let weak = Rc::downgrade(&run);
    Box::new(move || {
        if let Some(run) = weak.upgrade() {
            StepsRun::stop(&run);
        }
    })
}

struct StepsRun {
    document: Option<SubtitleDocument>,
    steps: Vec<ExportStep>,
    available: Vec<AvailableStep>,
    context: ExportStepsContext,
    done: Option<Box<dyn FnOnce(ExportStepsResult)>>,
    outcomes: Vec<ExportStepOutcome>,
    next: usize,
    stopping: bool,
    filter_running: bool,
}

impl StepsRun {
    fn name_of(&self, id: &str) -> String {
        if let Some(step) = find_step(&self.available, id) {
            return step.name.clone();
        }
        if let Some((_, filter_name)) = lua_step_parts(id) {
            return filter_name.to_owned();
        }
        id.to_owned()
    }

    fn finish(run: &Rc<RefCell<Self>>, failed: bool) {
        let (result, callback) = {
            let mut st = run.borrow_mut();
            let mut outcomes = std::mem::take(&mut st.outcomes);
            for k in st.next..st.steps.len() {
                let id = st.steps[k].id.clone();
                let name = st.name_of(&id);
                outcomes.push(ExportStepOutcome::new(id, name, ExportStepState::NotRun));
            }
            let result = ExportStepsResult {
                document: st.document.take().expect("document present"),
                steps: outcomes,
                failed,
                stopped: st.stopping && !failed,
            };
            (result, st.done.take())
        };
        if let Some(cb) = callback {
            cb(result);
        }
    }

    fn stop(run: &Rc<RefCell<Self>>) {
        let filters = {
            let mut st = run.borrow_mut();
            st.stopping = true;
            if st.filter_running {
                st.context.filters.clone()
            } else {
                None
            }
        };
        if let Some(filters) = filters {
            filters.stop();
        }
    }

    fn record(run: &Rc<RefCell<Self>>, outcome: ExportStepOutcome) {
        let failed = outcome.state == ExportStepState::Failed;
        {
            let mut st = run.borrow_mut();
            st.outcomes.push(outcome);
            st.next += 1;
        }
        if failed {
            Self::finish(run, true);
        } else {
            Self::advance(run);
        }
    }

    fn advance(run: &Rc<RefCell<Self>>) {
        let step_info = {
            let st = run.borrow();
            if st.next >= st.steps.len() || st.stopping {
                None
            } else {
                let step = st.steps[st.next].clone();
                let name = st.name_of(&step.id);
                let started = st.context.started.clone();
                Some((st.next, st.steps.len(), step, name, started))
            }
        };
        let Some((index, total, step, name, started)) = step_info else {
            Self::finish(run, false);
            return;
        };

        if let Some(cb) = started {
            (cb.borrow_mut())(index, total, &name);
        }

        let mut outcome = ExportStepOutcome::new(step.id.clone(), name, ExportStepState::Done);
        if step.id == FIX_STYLES_STEP {
            let lines = {
                let mut st = run.borrow_mut();
                let doc = st.document.as_mut().expect("document");
                fix_unknown_styles(doc)
            };
            outcome.lines = lines;
            Self::record(run, outcome);
            return;
        }
        if step.id == TRANSFORM_FRAME_RATE_STEP {
            let outcome = Self::run_transform(run, &step, outcome);
            Self::record(run, outcome);
            return;
        }
        if step.id == REMOVE_TAGS_STEP {
            let options = remove_tags_options(&step.settings);
            let lines = {
                let mut st = run.borrow_mut();
                let doc = st.document.as_mut().expect("document");
                apply_remove_tags(doc, options)
            };
            outcome.lines = lines;
            Self::record(run, outcome);
            return;
        }
        Self::run_filter(run, &step, outcome);
    }

    fn run_transform(
        run: &Rc<RefCell<Self>>,
        step: &ExportStep,
        mut outcome: ExportStepOutcome,
    ) -> ExportStepOutcome {
        let constant = setting_str(&step.settings, "output").unwrap_or("variable") == "constant";
        let input = constant_frame_times(setting_f64(&step.settings, "input").unwrap_or(0.0));
        let output = if constant {
            constant_frame_times(setting_f64(&step.settings, "outputFps").unwrap_or(0.0))
        } else {
            run.borrow().context.timecodes.clone()
        };
        let input_missing = input.is_none();
        let (Some(in_ft), Some(out_ft)) = (input, output) else {
            outcome.state = ExportStepState::Failed;
            outcome.problem = if input_missing || constant {
                ExportStepProblem::BadFrameRate
            } else {
                ExportStepProblem::NoTimecodes
            };
            return outcome;
        };
        let (in_ft, out_ft) = if setting_bool(&step.settings, "reverse").unwrap_or(false) {
            (out_ft, in_ft)
        } else {
            (in_ft, out_ft)
        };
        let lines = {
            let mut st = run.borrow_mut();
            let doc = st.document.as_mut().expect("document");
            transform_frame_rate(
                doc,
                &FrameRateChange {
                    input: in_ft,
                    output: out_ft,
                },
            )
        };
        outcome.lines = lines;
        outcome
    }

    fn run_filter(run: &Rc<RefCell<Self>>, step: &ExportStep, mut outcome: ExportStepOutcome) {
        let (script, filter, filters) = {
            let st = run.borrow();
            let (script, filter) = if step.id == KARAOKE_TEMPLATE_STEP {
                let script = find_step(&st.available, &step.id)
                    .map(|a| a.script.clone())
                    .unwrap_or_default();
                (script, KARAOKE_TEMPLATE_FILTER.to_owned())
            } else if let Some((s, f)) = lua_step_parts(&step.id) {
                (s.to_owned(), f.to_owned())
            } else {
                (String::new(), String::new())
            };
            (script, filter, st.context.filters.clone())
        };

        let Some(filters) = filters else {
            outcome.state = ExportStepState::Skipped;
            Self::record(run, outcome);
            return;
        };
        if script.is_empty() || !filters.available(&script, &filter) {
            outcome.state = ExportStepState::Skipped;
            Self::record(run, outcome);
            return;
        }

        let mut session = {
            let st = run.borrow();
            DocumentSession::new(st.document.as_ref().expect("document").clone(), false)
        };
        let Ok(snapshot) = snapshot_for_macro(&mut session) else {
            outcome.state = ExportStepState::Failed;
            outcome.problem = ExportStepProblem::NotApplied;
            Self::record(run, outcome);
            return;
        };
        let session = Rc::new(RefCell::new(session));
        let run_cb = Rc::clone(run);
        let karaoke = step.id == KARAOKE_TEMPLATE_STEP;
        let dialog = settings_dialog(&step.settings);
        let snap_for_cb = snapshot.clone();
        let mut cb_outcome = outcome.clone();

        run.borrow_mut().filter_running = true;
        let started = filters.run(
            &script,
            &filter,
            &snapshot,
            &dialog,
            Box::new(move |result| {
                let stopping = {
                    let mut st = run_cb.borrow_mut();
                    st.filter_running = false;
                    st.stopping
                };
                match result {
                    Err(_) if stopping => {
                        cb_outcome.state = ExportStepState::Stopped;
                        Self::record(&run_cb, cb_outcome);
                    }
                    Err(err) => {
                        cb_outcome.state = ExportStepState::Failed;
                        cb_outcome.problem = ExportStepProblem::ScriptError;
                        cb_outcome.error = err;
                        Self::record(&run_cb, cb_outcome);
                    }
                    Ok(macro_result) => {
                        if karaoke {
                            cb_outcome.lines =
                                macro_result.dialogues.iter().filter(|d| d.id == 0).count();
                        }
                        let applied = {
                            let mut sess = session.borrow_mut();
                            apply_macro_result(
                                &mut sess,
                                &snap_for_cb,
                                &macro_result,
                                &cb_outcome.name,
                                "",
                            )
                            .is_ok()
                        };
                        if !applied {
                            cb_outcome.state = ExportStepState::Failed;
                            cb_outcome.problem = ExportStepProblem::NotApplied;
                            Self::record(&run_cb, cb_outcome);
                            return;
                        }
                        run_cb.borrow_mut().document = Some(session.borrow().document().clone());
                        Self::record(&run_cb, cb_outcome);
                    }
                }
            }),
        );
        if !started {
            run.borrow_mut().filter_running = false;
            outcome.state = ExportStepState::Failed;
            outcome.problem = ExportStepProblem::Busy;
            Self::record(run, outcome);
        }
    }
}

fn setting_str<'a>(settings: &'a ExportStepSettings, name: &str) -> Option<&'a str> {
    match settings.get(name)? {
        DialogValue::Text(s) => Some(s.as_str()),
        _ => None,
    }
}

fn setting_bool(settings: &ExportStepSettings, name: &str) -> Option<bool> {
    match settings.get(name)? {
        DialogValue::Boolean(b) => Some(*b),
        _ => None,
    }
}

fn setting_f64(settings: &ExportStepSettings, name: &str) -> Option<f64> {
    match settings.get(name)? {
        DialogValue::Number(d) => Some(*d),
        DialogValue::Integer(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn tag_family_from_index(index: usize) -> Option<TagFamily> {
    const ALL: [TagFamily; TAG_FAMILY_COUNT] = [
        TagFamily::Colour,
        TagFamily::Alpha,
        TagFamily::Border,
        TagFamily::Shadow,
        TagFamily::Blur,
        TagFamily::Font,
        TagFamily::Scale,
        TagFamily::Spacing,
        TagFamily::Rotation,
        TagFamily::Shear,
        TagFamily::FontStyle,
        TagFamily::Position,
        TagFamily::Origin,
        TagFamily::Alignment,
        TagFamily::Clip,
        TagFamily::Fade,
        TagFamily::Transform,
        TagFamily::Karaoke,
        TagFamily::Reset,
        TagFamily::WrapStyle,
        TagFamily::Drawing,
        TagFamily::Other,
    ];
    ALL.get(index).copied()
}

fn remove_tags_options(settings: &ExportStepSettings) -> TagCleanupOptions {
    let mut families = TagFamilies::EMPTY;
    if let Some(raw) = setting_str(settings, "families") {
        for part in raw.split(',').filter(|p| !p.is_empty()) {
            if let Ok(idx) = part.trim().parse::<usize>()
                && let Some(family) = tag_family_from_index(idx)
            {
                families.insert(family);
            }
        }
    }
    let scope = match setting_str(settings, "scope").unwrap_or("all") {
        "start" => BlockScope::Start,
        "inline" => BlockScope::Inline,
        _ => BlockScope::All,
    };
    let flag = |name| setting_bool(settings, name).unwrap_or(false);
    TagCleanupOptions {
        families,
        scope,
        cleanup: CleanupOptions {
            remove_comments: flag("removeComments"),
            merge_blocks: flag("mergeBlocks"),
            drop_redundant: flag("dropRedundant"),
            clean_tags: flag("cleanTags"),
            delete_empty_lines: flag("deleteEmptyLines"),
        },
    }
}

fn apply_remove_tags(document: &mut SubtitleDocument, options: TagCleanupOptions) -> usize {
    let mut touched = document.update_lines(|shared| {
        if shared.unparsed {
            return None;
        }
        let text = String::from_utf8_lossy(&shared.text);
        let cleaned = tag_cleanup::apply(&text, options);
        if cleaned.as_bytes() == shared.text.as_slice() {
            return None;
        }
        let mut edited = (**shared).clone();
        edited.text = cleaned.into_bytes();
        Some(SharedLine::new(edited))
    });
    if options.cleanup.delete_empty_lines {
        touched += document.remove_lines_if(|line| !line.unparsed && line.text.is_empty());
    }
    touched
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParamClass {
    Other,
    Start,
    End,
    Karaoke,
}

struct FrameRateTransform<'a> {
    input: &'a AegisubFrameTimes,
    output: &'a AegisubFrameTimes,
    old_start: i64,
    old_end: i64,
    new_start: i64,
    new_end: i64,
    old_k: i64,
    new_k: i64,
}

impl<'a> FrameRateTransform<'a> {
    fn new(input: &'a AegisubFrameTimes, output: &'a AegisubFrameTimes) -> Self {
        Self {
            input,
            output,
            old_start: 0,
            old_end: 0,
            new_start: 0,
            new_end: 0,
            old_k: 0,
            new_k: 0,
        }
    }

    fn trunc_cs(ms: i64) -> i64 {
        ms / 10 * 10
    }

    fn convert(&self, ms: i64) -> i64 {
        let frame = self.output.frame_at(ms);
        let frame_start = self.output.start_of(frame);
        let frame_dur = self.output.start_of(frame + 1) - frame_start;
        let dist = (ms - frame_start) as f64 / frame_dur as f64;
        let new_start = self.input.start_of(frame);
        let new_dur = self.input.start_of(frame + 1) - new_start;
        (new_start as f64 + new_dur as f64 * dist) as i64
    }

    fn line(&mut self, line: &mut Line) {
        self.old_start = line.start.value.microseconds() / 1000;
        self.old_end = line.end.value.microseconds() / 1000;
        self.old_k = 0;
        self.new_k = 0;
        self.new_start = Self::trunc_cs(self.convert(self.old_start));
        self.new_end = Self::trunc_cs(self.convert(self.old_end) + 9);
        line.text = self.blocks(&line.text);
        line.start.value = DocumentTime::from_microseconds(self.new_start * 1000);
        line.start.lexeme.clear();
        line.end.value = DocumentTime::from_microseconds(self.new_end * 1000);
        line.end.lexeme.clear();
    }

    fn value(&mut self, kind: ParamClass, param: i64) -> i64 {
        match kind {
            ParamClass::Start => {
                let v = self.convert(Self::trunc_cs(self.old_start) + param) - self.new_start;
                if v == 0 && param != 0 { 1 } else { v }
            }
            ParamClass::End => self.new_end - self.convert(Self::trunc_cs(self.old_end) - param),
            ParamClass::Karaoke => {
                let start = self.old_start / 10 + self.old_k + param;
                let v = (self.convert(start * 10) - self.new_start) / 10 - self.new_k;
                self.old_k += param;
                self.new_k += v;
                v
            }
            ParamClass::Other => param,
        }
    }

    fn atoi_of(token: &[u8]) -> i64 {
        let mut i = 0;
        while i < token.len() && token[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        if i < token.len() && (token[i] == b'+' || token[i] == b'-') {
            i += 1;
        }
        while i < token.len() && token[i].is_ascii_digit() {
            i += 1;
        }
        std::str::from_utf8(&token[start..i])
            .ok()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
    }

    fn params(args: &[u8]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut depth = 0i32;
        let mut from = 0usize;
        let push = |out: &mut Vec<(usize, usize)>, from: usize, to: usize| {
            let mut a = from;
            let mut b = to;
            while a < b && (args[a] == b' ' || args[a] == b'\t') {
                a += 1;
            }
            while b > a && (args[b - 1] == b' ' || args[b - 1] == b'\t') {
                b -= 1;
            }
            out.push((a, b - a));
        };
        for (i, &c) in args.iter().enumerate() {
            if c == b'(' {
                depth += 1;
            } else if c == b')' {
                depth -= 1;
            } else if c == b',' && depth == 0 {
                push(&mut out, from, i);
                from = i + 1;
            }
        }
        push(&mut out, from, args.len());
        out
    }

    fn classes(tag: &[u8], count: usize) -> &'static [ParamClass] {
        use ParamClass::*;
        match tag {
            b"move" if count >= 6 => &[Other, Other, Other, Other, Start, Start],
            b"fad" => &[Start, End],
            b"fade" => &[Other, Other, Other, Start, Start, Start, Start],
            b"t" if count == 3 || count == 4 => &[Start, Start],
            _ => &[],
        }
    }

    fn block(&mut self, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(body.len());
        let mut i = 0;
        while i < body.len() {
            if body[i] != b'\\' {
                out.push(body[i]);
                i += 1;
                continue;
            }
            let is_transform = body[i + 1..].starts_with(b"t(");
            let mut end = i + 1;
            let mut depth = 0i32;
            while end < body.len() && (depth > 0 || body[end] != b'\\') {
                if is_transform {
                    if body[end] == b'(' {
                        depth += 1;
                    } else if body[end] == b')' {
                        depth -= 1;
                    }
                }
                end += 1;
            }
            out.extend_from_slice(&self.tag(&body[i..end]));
            i = end;
        }
        out
    }

    fn tag(&mut self, tag: &[u8]) -> Vec<u8> {
        let name = &tag[1..];
        for karaoke in [b"kf".as_slice(), b"ko", b"k", b"K"] {
            if !name.starts_with(karaoke) {
                continue;
            }
            let rest = &name[karaoke.len()..];
            if karaoke == b"k"
                && !rest.is_empty()
                && !(rest[0].is_ascii_digit() || rest[0] == b'-' || rest[0] == b' ')
            {
                break;
            }
            let v = self.value(ParamClass::Karaoke, Self::atoi_of(rest));
            let mut out = Vec::with_capacity(tag.len() + 8);
            out.push(b'\\');
            out.extend_from_slice(karaoke);
            out.extend_from_slice(v.to_string().as_bytes());
            return out;
        }
        for timed in [b"move".as_slice(), b"fade", b"fad", b"t"] {
            if !name.starts_with(timed) || name.len() <= timed.len() || name[timed.len()] != b'(' {
                continue;
            }
            let open = timed.len() + 1;
            let mut close = name.len();
            let mut depth = 0i32;
            for (k, &c) in name.iter().enumerate().skip(open) {
                if c == b'(' {
                    depth += 1;
                } else if c == b')' {
                    if depth == 0 {
                        close = k;
                        break;
                    }
                    depth -= 1;
                }
            }
            let args = &name[open..close];
            let spans = Self::params(args);
            let kinds = Self::classes(timed, spans.len());
            let mut inner = Vec::with_capacity(args.len() + 16);
            let mut copied = 0usize;
            for (k, (&kind, &(start, len))) in kinds.iter().zip(spans.iter()).enumerate() {
                let _ = k;
                if kind == ParamClass::Other || len == 0 {
                    continue;
                }
                inner.extend_from_slice(&args[copied..start]);
                let v = self.value(kind, Self::atoi_of(&args[start..start + len]));
                inner.extend_from_slice(v.to_string().as_bytes());
                copied = start + len;
            }
            inner.extend_from_slice(&args[copied..]);
            let mut out = Vec::with_capacity(tag.len() + 16);
            out.push(b'\\');
            out.extend_from_slice(timed);
            out.push(b'(');
            out.extend_from_slice(&inner);
            out.extend_from_slice(&name[close..]);
            return out;
        }
        tag.to_vec()
    }

    fn blocks(&mut self, line: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(line.len());
        let mut i = 0;
        while i < line.len() {
            let Some(rel_open) = line[i..].iter().position(|&b| b == b'{') else {
                out.extend_from_slice(&line[i..]);
                break;
            };
            let open = i + rel_open;
            let end = line[open..]
                .iter()
                .position(|&b| b == b'}')
                .map(|rel| open + rel)
                .unwrap_or(line.len());
            out.extend_from_slice(&line[i..=open]);
            out.extend_from_slice(&self.block(&line[open + 1..end]));
            i = end;
        }
        out
    }
}
