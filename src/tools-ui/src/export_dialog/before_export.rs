use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Empty, Entity, FontWeight, IntoElement,
    KeyDownEvent, ParentElement as _, Pixels, SharedString, Styled as _, Window, div, prelude::*,
    px,
};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::Tier;
use hikari_shell::controls::{Button, CheckBox, TierChip, ToolButton};
use hikari_shell::{
    ContextMenuHost, ContextMenuSpec, I18nHandle, Keymap, KeymapHandle, LiteralMenuItem,
    LocaleDirectionExt as _, MenuItem, TypeRole, UiFont, active_theme, colour_to_rgba,
    document_settings_window, program_direction, show_context_menu,
};
use hikari_tools::export_steps::{
    AvailableStep, ExportScriptInfo, ExportStep, ExportStepOutcome, ExportStepSettings,
    ExportStepValue, FIX_STYLES_STEP, KARAOKE_TEMPLATE_STEP, REMOVE_TAGS_STEP,
    TRANSFORM_FRAME_RATE_STEP, available_steps, export_filter_names, export_filter_names_from_line,
    find_step, lua_step_parts, new_step_list, recipe_from_export_filters,
};
use serde_json::{Value, json};

use super::recipes::RecipePopover;
use super::step_settings::{
    CLEANUPS, RateFields, ScriptQuestion, flag, is_constant, number, tag_kinds,
};
use super::{ExportDialogView, ExportFiltersToSave, export_hint, loaded_scripts};
use crate::qt_controls::{icon, role_px};
use crate::style_catalogues::project_root;
use crate::style_manager_window::measured;

const HEADER_HEIGHT: f32 = 30.0;
const POPUP_RADIUS: f32 = 6.0;
const CHIP_HEIGHT: f32 = 24.0;
const ICON: f32 = 16.0;

const NO_STEPS: &str = "none";
const CHOOSE: &str = "choose";
const FROM_FILE: &str = "file";
const SAVE: &str = "save";
const MANAGE: &str = "manage";
const MOVE_UP: &str = "up";
const MOVE_DOWN: &str = "down";
const MOVE_TO_TOP: &str = "top";
const RESET: &str = "reset";

pub(super) fn text(key: &str, cx: &App) -> SharedString {
    crate::with_app_i18n(cx, |i18n| i18n.get(key).into_owned().into())
}

pub(super) fn text_1(key: &str, value: impl Into<String>, cx: &App) -> SharedString {
    crate::with_app_i18n(cx, |i18n| format_1(i18n, key, value).into())
}

fn format_1(i18n: &I18n, key: &str, value: impl Into<String>) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(value.into()));
    i18n.format(key, &args)
}

fn format_count(i18n: &I18n, key: &str, count: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("count", FluentValue::from(count as i64));
    i18n.format(key, &args)
}

pub(super) fn muted(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    div()
        .text_align_for(program_direction(cx))
        .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
        .child(text.into())
}

/// The steps an export runs before it writes, and where they came from.
#[derive(Clone, Debug, Default)]
pub struct BeforeExportState {
    pub available: Vec<AvailableStep>,
    pub steps: Vec<ExportStep>,
    pub steps_visible: bool,
    pub recipe: Option<(String, Tier)>,
    pub from_file: bool,
    pub settings_open: Option<usize>,
    /// What each step did in a run that a failed step ended.
    pub outcome: Vec<ExportStepOutcome>,
    saved: Option<Vec<ExportStep>>,
}

impl BeforeExportState {
    pub fn new(scripts: &[ExportScriptInfo]) -> Self {
        Self {
            available: available_steps(scripts),
            ..Self::default()
        }
    }

    pub fn add_steps(&mut self) {
        if self.steps.is_empty() {
            self.steps = new_step_list(&self.available).steps;
        }
        self.steps_visible = true;
    }

    pub fn choose_none(&mut self) {
        *self = Self {
            available: std::mem::take(&mut self.available),
            ..Self::default()
        };
    }

    fn choose(&mut self, steps: Vec<ExportStep>, recipe: Option<(String, Tier)>) {
        self.choose_none();
        self.steps = steps;
        self.saved = Some(self.steps.clone());
        self.from_file = recipe.is_none();
        self.recipe = recipe;
        self.steps_visible = true;
    }

    pub(super) fn source(&self) -> (Option<(String, Tier)>, bool) {
        (self.recipe.clone(), self.from_file)
    }

    pub(super) fn mark_saved(&mut self, name: String, tier: Tier, steps: Vec<ExportStep>) {
        self.recipe = Some((name, tier));
        self.from_file = false;
        self.saved = Some(steps);
    }

    fn is_recipe(&self, name: &str, tier: Tier) -> bool {
        (self.recipe.as_ref()).is_some_and(|(shown, of)| shown == name && *of == tier)
    }

    pub(super) fn rename_recipe(&mut self, tier: Tier, from: &str, to: String) {
        if self.is_recipe(from, tier) {
            self.recipe = Some((to, tier));
        }
    }

    pub(super) fn forget_recipe(&mut self, name: &str, tier: Tier) {
        if self.is_recipe(name, tier) {
            self.recipe = None;
            self.saved = None;
        }
    }

    pub(super) fn update_scripts(&mut self, scripts: &[ExportScriptInfo]) {
        self.available = available_steps(scripts);
    }

    pub fn is_changed(&self) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|saved| *saved != self.steps)
    }

    pub fn set_on(&mut self, index: usize, on: bool) -> bool {
        let Some(step) = self.steps.get(index) else {
            return false;
        };
        if on && self.is_missing(step) {
            return false;
        }
        self.steps[index].on = on;
        self.outcome.clear();
        true
    }

    pub(super) fn set_setting(&mut self, index: usize, key: &str, value: ExportStepValue) {
        if let Some(step) = self.steps.get_mut(index) {
            step.settings.insert(key.to_owned(), value);
            self.outcome.clear();
        }
    }

    pub(super) fn set_settings(&mut self, id: &str, settings: ExportStepSettings) {
        if let Some(step) = self.steps.iter_mut().find(|step| step.id == id)
            && step.settings != settings
        {
            step.settings = settings;
            self.outcome.clear();
        }
    }

    fn reset_settings(&mut self, index: usize) {
        if let Some(step) = self.steps.get_mut(index) {
            let fresh = new_step_list(&self.available).steps.into_iter();
            step.settings = fresh
                .into_iter()
                .find(|fresh| fresh.id == step.id)
                .map(|fresh| fresh.settings)
                .unwrap_or_default();
            self.outcome.clear();
        }
    }

    pub fn move_step(&mut self, from: usize, to: usize) -> bool {
        if from == to || from >= self.steps.len() || to >= self.steps.len() {
            return false;
        }
        let open = self.settings_open.map(|index| self.steps[index].id.clone());
        let step = self.steps.remove(from);
        self.steps.insert(to, step);
        self.settings_open = open.and_then(|id| self.steps.iter().position(|step| step.id == id));
        self.outcome.clear();
        true
    }

    fn is_missing(&self, step: &ExportStep) -> bool {
        lua_step_parts(&step.id).is_some() && find_step(&self.available, &step.id).is_none()
    }

    fn missing_count(&self) -> usize {
        (self.steps.iter())
            .filter(|step| self.is_missing(step))
            .count()
    }

    fn name_of(&self, step: &ExportStep) -> String {
        match (
            find_step(&self.available, &step.id),
            lua_step_parts(&step.id),
        ) {
            (Some(known), _) => known.name.clone(),
            (None, Some((_, filter))) => filter.to_owned(),
            (None, None) => step.id.clone(),
        }
    }

    pub(super) fn script_of(&self, id: &str) -> String {
        match (find_step(&self.available, id), lua_step_parts(id)) {
            (Some(known), _) => known.script.clone(),
            (None, Some((script, _))) => script.to_owned(),
            (None, None) => String::new(),
        }
    }

    fn has_settings(&self, id: &str) -> bool {
        find_step(&self.available, id).is_some_and(|step| step.has_config)
    }

    fn label(&self, i18n: &I18n) -> String {
        let key = match &self.recipe {
            Some((name, _)) => return name.clone(),
            None if self.from_file => "export-from-this-file-aegisub",
            None if self.steps.is_empty() => "export-no-steps",
            None => "export-unsaved-steps",
        };
        i18n.get(key).into_owned()
    }

    fn summary(&self, step: &ExportStep, i18n: &I18n) -> String {
        if self.is_missing(step) {
            let script = Some(self.script_of(&step.id)).filter(|script| !script.is_empty());
            let script = script.unwrap_or_else(|| self.name_of(step));
            return format_1(i18n, "export-isn-t-loaded-export-skips", script);
        }
        let words = |key: &str| i18n.get(key).into_owned();
        let settings = &step.settings;
        match step.id.as_str() {
            REMOVE_TAGS_STEP => {
                let kinds = tag_kinds(settings).len();
                let kinds = (kinds > 0).then(|| format_count(i18n, "export-tag-kind-s", kinds));
                let clean = (CLEANUPS.into_iter())
                    .filter(|(key, _)| flag(settings, key))
                    .map(|(_, label)| words(label));
                let parts: Vec<_> = kinds.into_iter().chain(clean).collect();
                if parts.is_empty() {
                    words("export-nothing-chosen")
                } else {
                    parts.join(" · ")
                }
            }
            TRANSFORM_FRAME_RATE_STEP => {
                let output = if is_constant(settings) {
                    number(settings, "outputFps").to_string()
                } else {
                    words("export-variable")
                };
                let mut args = FluentArgs::new();
                let input = number(settings, "input").to_string();
                args.set("arg1", FluentValue::from(input));
                args.set("arg2", FluentValue::from(output));
                let rates = i18n.format("export-text", &args);
                if flag(settings, "reverse") {
                    format_1(i18n, "export-reversed", rates)
                } else {
                    rates
                }
            }
            KARAOKE_TEMPLATE_STEP => words("export-templates-in-this-file"),
            FIX_STYLES_STEP => words("export-lines-whose-style-is-missing"),
            _ => String::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct StepsUi {
    menu: Option<Entity<ContextMenuHost>>,
    from_file: Vec<ExportStep>,
    recipe_button: Rc<Cell<Bounds<Pixels>>>,
    pub(super) popover: Option<RecipePopover>,
    pub(super) rates: Option<RateFields>,
    pub(super) script: Option<ScriptQuestion>,
    pub(super) asked: u64,
}

struct DraggedStep(usize);

fn menu_row(id: &'static str, key: &str, icon: &'static str, enabled: bool, cx: &App) -> MenuItem {
    LiteralMenuItem::new(id, text(key, cx))
        .icon(icon)
        .enabled(enabled)
        .into()
}

impl ExportDialogView {
    pub(super) fn load_before_export(&mut self, document: DocumentId, cx: &mut Context<Self>) {
        self.before_export = BeforeExportState::new(&loaded_scripts(cx).scripts);
        let recorded = (cx.try_global::<ExportFiltersToSave>())
            .and_then(|saved| saved.0.get(&document))
            .map(|line| export_filter_names_from_line(line));
        let names = recorded.unwrap_or_else(|| {
            (self.target_session(cx))
                .map(|session| export_filter_names(session.read(cx).document()))
                .unwrap_or_default()
        });
        let available = &self.before_export.available;
        self.steps_ui = StepsUi {
            menu: self.steps_ui.menu.take(),
            asked: self.steps_ui.asked,
            from_file: recipe_from_export_filters(&names, available).steps,
            ..StepsUi::default()
        };
        let project = project_root(document_settings_window(document, cx), cx);
        self.load_recipes(project, cx);
    }

    fn menu_host(&mut self, cx: &mut Context<Self>) -> Option<Entity<ContextMenuHost>> {
        if self.steps_ui.menu.is_none() {
            let i18n = cx.try_global::<I18nHandle>()?.0.clone();
            let keymap = cx
                .try_global::<KeymapHandle>()
                .map_or_else(Keymap::with_defaults, |k| k.0.read(cx).keymap().clone());
            self.steps_ui.menu = Some(cx.new(|_| ContextMenuHost::new(i18n, keymap)));
        }
        self.steps_ui.menu.clone()
    }

    fn forget_shown_settings(&mut self) {
        self.steps_ui.rates = None;
        self.steps_ui.script = None;
    }

    fn recipe_menu(&self, cx: &App) -> Vec<MenuItem> {
        let mut items = vec![
            menu_row(NO_STEPS, "export-no-steps", "clear", true, cx),
            MenuItem::Separator,
        ];
        let rows = self.recipes.rows();
        for (tier, id, heading) in [
            (Tier::Project, "project", "export-this-project"),
            (Tier::Mine, "mine", "export-yours"),
        ] {
            let mut of_tier = rows.iter().filter(|row| row.tier == tier).peekable();
            if of_tier.peek().is_some() {
                items.push(MenuItem::LabelOnly {
                    label_ftl: heading.into(),
                });
            }
            items.extend(of_tier.map(|row| {
                let name = row.name.replace('&', "&&");
                let mut item = LiteralMenuItem::new(CHOOSE, name)
                    .args(json!({ "name": row.name, "tier": id }))
                    .icon(id)
                    .enabled(true);
                if row.hidden {
                    item = item.description(text("export-hidden-by-the-project-s", cx));
                }
                MenuItem::from(item)
            }));
        }
        if !rows.is_empty() {
            items.push(MenuItem::Separator);
        }
        let has_steps = !self.before_export.steps.is_empty();
        let has_file = !self.steps_ui.from_file.is_empty();
        items.extend([
            menu_row(
                FROM_FILE,
                "export-from-this-file-aegisub",
                "import",
                has_file,
                cx,
            ),
            menu_row(
                SAVE,
                "export-save-recipe-cfd621c9",
                "save-as",
                has_steps,
                cx,
            ),
            menu_row(
                MANAGE,
                "export-manage-recipes-f9d92d18",
                "edit",
                !rows.is_empty(),
                cx,
            ),
        ]);
        items
    }

    fn open_recipe_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = self.steps_ui.recipe_button.get();
        let view = cx.entity().downgrade();
        let menu = ContextMenuSpec::new(bounds.bottom_left(), self.recipe_menu(cx))
            .below(bounds)
            .on_activate(move |id, args, window, cx| {
                let (id, args) = (id.to_owned(), args.clone());
                let _ = view.update(cx, |this, cx| {
                    this.run_recipe_menu(&id, &args, bounds, window, cx);
                });
                true
            });
        show_context_menu(window, cx, menu);
    }

    fn run_recipe_menu(
        &mut self,
        id: &str,
        args: &Value,
        button: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match id {
            NO_STEPS => {
                self.before_export.choose_none();
                self.forget_shown_settings();
            }
            CHOOSE => {
                let name = args["name"].as_str().unwrap_or_default();
                let tier = match args["tier"].as_str() {
                    Some("project") => Tier::Project,
                    _ => Tier::Mine,
                };
                if let Some(steps) = self.recipes.steps(name, tier) {
                    let recipe = Some((name.to_owned(), tier));
                    self.before_export.choose(steps, recipe);
                    self.forget_shown_settings();
                }
            }
            FROM_FILE => {
                let steps = self.steps_ui.from_file.clone();
                self.before_export.choose(steps, None);
                self.forget_shown_settings();
            }
            SAVE => self.open_save_recipe(button, window, cx),
            MANAGE => self.open_manage_recipes(button, window, cx),
            _ => {}
        }
        cx.notify();
    }

    fn move_step(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if self.before_export.move_step(from, to) {
            cx.notify();
        }
    }

    fn open_step_menu(
        &mut self,
        index: usize,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let last = self.before_export.steps.len() - 1;
        let items = vec![
            menu_row(MOVE_UP, "export-move-up", "move-up", index > 0, cx),
            menu_row(MOVE_DOWN, "export-move-down", "move-down", index < last, cx),
            menu_row(
                MOVE_TO_TOP,
                "export-move-to-top",
                "move-to-top",
                index > 0,
                cx,
            ),
            MenuItem::Separator,
            menu_row(RESET, "export-reset-settings", "restore-default", true, cx),
        ];
        let view = cx.entity().downgrade();
        let menu = ContextMenuSpec::new(bounds.bottom_left(), items)
            .below(bounds)
            .on_activate(move |id, _, window, cx| {
                let id = id.to_owned();
                let _ = view.update(cx, |this, cx| match id.as_str() {
                    MOVE_UP => this.move_step(index, index - 1, cx),
                    MOVE_DOWN => this.move_step(index, index + 1, cx),
                    MOVE_TO_TOP => this.move_step(index, 0, cx),
                    RESET => {
                        this.before_export.reset_settings(index);
                        if this.before_export.settings_open == Some(index) {
                            this.fill_settings(index, window, cx);
                        }
                        cx.notify();
                    }
                    _ => {}
                });
                true
            });
        show_context_menu(window, cx, menu);
    }

    pub(super) fn before_export_column(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.show_refused_names_again(window, cx);
        let menu = self.menu_host(cx);
        let state = &self.before_export;
        let mut column = div()
            .debug_selector(|| "beforeExport".into())
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(self.recipe_row(cx));
        if state.steps.is_empty() {
            column = column.child(export_hint(
                text("export-writes-the-document-as-it", cx),
                cx,
            ));
        } else if state.steps_visible {
            column = column.child(self.steps_panel(window, cx));
        }
        let missing = self.before_export.missing_count();
        let missing = (missing > 0).then(|| {
            let warning = |i18n: &I18n| format_count(i18n, "export-step-s-won-t-run", missing);
            crate::with_app_i18n(cx, warning).into()
        });
        let unread = (self.recipes.unreadable_file())
            .map(|file| text_1("export-project-recipes-unread", file, cx));
        let ink = colour_to_rgba(active_theme(cx).roles.warning());
        let warnings: Vec<_> = (missing.into_iter().chain(unread))
            .map(|warning: SharedString| export_hint(warning, cx).text_color(ink))
            .collect();
        let column = column.children(warnings);
        let popups = div()
            .absolute()
            .size_0()
            .children(self.recipe_popover(cx))
            .children(menu);
        column
            .children(self.failed_steps_panel(window, cx))
            .child(popups)
    }

    fn recipe_row(&self, cx: &mut Context<Self>) -> gpui::Div {
        let state = &self.before_export;
        let label = crate::with_app_i18n(cx, |i18n| state.label(i18n));
        let toggle = if state.steps.is_empty() {
            "export-add-steps"
        } else if state.steps_visible {
            "export-hide-steps"
        } else {
            "export-show-steps"
        };
        let recipe = Button::new("beforeExportRecipe", label.clone())
            .aria_label(text_1("export-before-export-b309536e", label, cx))
            .min_width(0.0)
            .disabled(self.reported)
            .on_click(cx.listener(|this, _, window, cx| this.open_recipe_menu(window, cx)));
        let tier = state.recipe.as_ref().map(|(_, tier)| *tier);
        let chip = tier
            .filter(|_| self.recipes.has_project())
            .zip(cx.try_global::<I18nHandle>())
            .map(|(tier, i18n)| TierChip::new("beforeExportTier", &i18n.0, tier));
        div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(8.0))
            .child(measured(
                &self.steps_ui.recipe_button,
                recipe.into_any_element(),
            ))
            .children(chip)
            .when(state.is_changed(), |row| {
                row.child(export_hint(text("export-changed", cx), cx).w_auto())
            })
            .child(div().flex_1())
            .child(
                Button::new("beforeExportToggle", text(toggle, cx))
                    .flat()
                    .disabled(self.reported)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let state = &mut this.before_export;
                        if state.steps.is_empty() {
                            state.add_steps();
                        } else {
                            state.steps_visible = !state.steps_visible;
                        }
                        cx.notify();
                    })),
            )
    }

    fn steps_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let bounds = Rc::<Cell<Bounds<Pixels>>>::default();
        let save = Button::new(
            "beforeExportSaveRecipe",
            text("export-save-recipe-cfd621c9", cx),
        )
        .flat()
        .disabled(self.reported)
        .on_click({
            let bounds = bounds.clone();
            cx.listener(move |this, _, window, cx| this.open_save_recipe(bounds.get(), window, cx))
        });
        let header = div()
            .h(px(HEADER_HEIGHT))
            .ps_for(dir, px(12.0))
            .pe_for(dir, px(4.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .rounded_t(px(POPUP_RADIUS - 1.0))
            .bg(colour_to_rgba(roles.raised()))
            .child(
                export_hint(text("export-run-in-this-order-on", cx), cx)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(measured(&bounds, save.into_any_element()));
        let rows: Vec<_> = (0..self.before_export.steps.len())
            .map(|index| self.step_row(index, window, cx))
            .collect();
        div()
            .rounded(px(POPUP_RADIUS))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .flex()
            .flex_col()
            .child(header)
            .children(rows)
    }

    fn step_row(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.before_export;
        let step = &state.steps[index];
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let small = role_px(TypeRole::SMALL, cx);
        let font = UiFont::current(cx);
        let (missing, open) = (state.is_missing(step), state.settings_open == Some(index));
        let runs = step.on && !missing;
        let name = state.name_of(step);
        let summary = crate::with_app_i18n(cx, |i18n| state.summary(step, i18n));
        let ink = |strong: bool| colour_to_rgba(if strong { roles.text() } else { roles.muted() });
        let view = cx.entity().downgrade();
        let on = CheckBox::new("on", "")
            .aria_label(text_1("export-run", name.clone(), cx))
            .checked(runs)
            .disabled(missing || self.reported)
            .on_toggle(move |on, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.before_export.set_on(index, on);
                    cx.notify();
                });
            });
        let on_width = CheckBox::natural_width(&SharedString::default(), window);
        let on = div()
            .w(px(on_width))
            .flex_none()
            .child(on)
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let to = match event.keystroke.key.as_str() {
                    "up" => index.checked_sub(1),
                    "down" => Some(index + 1),
                    _ => return,
                };
                if event.keystroke.modifiers.alt {
                    if let Some(to) = to {
                        this.move_step(index, to, cx);
                    }
                    cx.stop_propagation();
                }
            }));
        let grip = div()
            .id("grip")
            .flex_none()
            .size(px(ICON))
            .child(icon("vector-drag", ICON, roles.muted()))
            .when(!self.reported, |grip| {
                grip.on_drag(DraggedStep(index), |_, _, _, cx| cx.new(|_| Empty))
            });
        let names = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .text_align_for(dir)
            .child(
                div()
                    .truncate()
                    .line_height(font.role_line_height(TypeRole::BODY))
                    .when(runs, |name| name.font_weight(FontWeight::SEMIBOLD))
                    .text_color(ink(runs))
                    .child(name.clone()),
            )
            .when(!summary.is_empty(), |names| {
                let ink = if missing {
                    roles.warning()
                } else {
                    roles.muted()
                };
                names.child(
                    div()
                        .truncate()
                        .text_size(small)
                        .line_height(font.role_line_height(TypeRole::SMALL))
                        .text_color(colour_to_rgba(ink))
                        .child(summary),
                )
            });
        let script = state.script_of(&step.id);
        let kind = match lua_step_parts(&step.id) {
            Some(_) => (!script.is_empty()).then(|| text_1("export-lua", script, cx)),
            None => Some(text("export-built-in", cx)),
        };
        let chip = kind.map(|kind| {
            div()
                .flex_none()
                .h(px(CHIP_HEIGHT))
                .px(px(8.0))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .text_size(role_px(TypeRole::CAPTION, cx))
                .text_color(ink(false))
                .child(kind)
        });
        let settings = state.has_settings(&step.id).then(|| {
            let label = text_1("export-settings-for", name.clone(), cx);
            ToolButton::new("settings", "settings", label)
                .checked(open)
                .disabled(self.reported)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.toggle_settings(index, window, cx);
                }))
        });
        let bounds = Rc::<Cell<Bounds<Pixels>>>::default();
        let more = ToolButton::new("more", "menu-more", text_1("export-more-for", name, cx))
            .disabled(self.reported)
            .on_click({
                let bounds = bounds.clone();
                cx.listener(move |this, _, window, cx| {
                    this.open_step_menu(index, bounds.get(), window, cx);
                })
            });
        let line = div()
            .id("line")
            .border_t_1()
            .border_color(colour_to_rgba(roles.line()))
            .pt(px(3.0))
            .pb(px(4.0))
            .ps_for(dir, px(8.0))
            .pe_for(dir, px(4.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .when(open, |line| line.bg(colour_to_rgba(roles.select())))
            .drag_over::<DraggedStep>(move |line, _, _, _| line.bg(colour_to_rgba(roles.hover())))
            .on_drop(cx.listener(move |this, dragged: &DraggedStep, _, cx| {
                this.move_step(dragged.0, index, cx);
            }))
            .child(grip)
            .child(on)
            .child(names)
            .children(chip)
            .children(settings)
            .child(measured(&bounds, more.into_any_element()));
        let settings = open
            .then(|| self.step_settings(index, window, cx))
            .flatten();
        div()
            .id(SharedString::from(step.id.clone()))
            .child(line)
            .children(settings.map(|settings| {
                div()
                    .ps_for(dir, px(28.0))
                    .pe_for(dir, px(8.0))
                    .pb(px(8.0))
                    .child(settings)
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_step_keeps_its_settings_open_and_a_missing_script_stays_as_saved() {
        let mut state = BeforeExportState::new(&[]);
        let step = |id: &str| ExportStep {
            id: id.to_owned(),
            on: true,
            settings: ExportStepSettings::new(),
        };
        let steps = vec![
            step(REMOVE_TAGS_STEP),
            step("lua:gone.lua/Blur"),
            step(FIX_STYLES_STEP),
        ];
        state.choose(steps, Some(("TV".to_owned(), Tier::Mine)));
        assert_eq!(
            state.steps.iter().map(|s| s.on).collect::<Vec<_>>(),
            [true, true, true]
        );
        assert!(!state.set_on(1, true));
        assert_eq!((state.missing_count(), state.is_changed()), (1, false));

        state.settings_open = Some(0);
        assert!(state.move_step(2, 0));
        assert_eq!((state.settings_open, state.is_changed()), (Some(1), true));
        assert!(state.move_step(1, 2));
        assert_eq!(state.settings_open, Some(2));
        assert_eq!(state.steps[2].id, REMOVE_TAGS_STEP);
    }
}
