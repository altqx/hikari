use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, EntityId, FocusHandle,
    Focusable as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Styled as _,
    Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_settings::tiered_presets::{
    NamedPreset, PresetsFile, TieredPresets, presets_of_rows, rows_of,
};
use hikari_settings::{Tier, WindowId, ids, tiers::TieredName};
use hikari_shell::controls::{Button, Popover, TextField, TierChip, TierSaveButton, ToolButton};
use hikari_shell::{
    I18nHandle, LocaleDirectionExt as _, active_theme, colour_to_rgba, program_direction,
    remember_tier, remembered_tier,
};
use hikari_tools::export_steps::{ExportStep, ExportStepSettings, ExportStepValue};
use serde_json::{Map, Value, json};

use super::ExportForm;
use super::before_export::{text, text_1};

const SAVE_TIER_LIST: &str = "exportRecipes";
const SAVE_WIDTH: f32 = 240.0;
const NAME_WIDTH: f32 = 200.0;

const PROJECT_FILE: &str = ".hikari/presets.toml";
const USER_FILE: &str = "settings.toml";

pub(super) enum RecipeEdit {
    Save(NamedPreset),
    Rename { from: String, to: String },
    Remove(String),
}

impl RecipeEdit {
    fn apply(self, tier: Tier, presets: &mut TieredPresets) -> bool {
        match self {
            Self::Save(preset) => {
                presets.save(tier, preset);
                true
            }
            Self::Rename { from, to } => presets.rename(tier, &from, &to),
            Self::Remove(name) => presets.remove(tier, &name),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EditResult {
    Written,
    /// The list as it is saved now doesn't allow it.
    Refused,
    Failed,
}

type EditDone = Box<dyn FnOnce(&mut ExportForm, EditResult, &mut Context<ExportForm>)>;

struct ProjectList {
    presets: Vec<NamedPreset>,
    readable: bool,
}

impl ProjectList {
    fn of(file: &PresetsFile) -> Self {
        Self {
            presets: presets_of_rows(&file.list(ids::EXPORT_RECIPES)),
            readable: file.is_readable(),
        }
    }
}

struct ProjectWork {
    root: PathBuf,
    edit: Option<(RecipeEdit, EditDone)>,
}

fn read_or_edit(root: &Path, edit: Option<RecipeEdit>) -> (ProjectList, EditResult) {
    let mut file = PresetsFile::open(root);
    let list = ProjectList::of(&file);
    let Some(edit) = edit else {
        return (list, EditResult::Written);
    };
    let mut presets = TieredPresets::default();
    *presets.of_mut(Tier::Project) = list.presets;
    let result = if !file.is_readable() {
        EditResult::Failed
    } else if !edit.apply(Tier::Project, &mut presets) {
        EditResult::Refused
    } else if file.set(ids::EXPORT_RECIPES, &rows_of(presets.of(Tier::Project))) {
        EditResult::Written
    } else {
        EditResult::Failed
    };
    (ProjectList::of(&file), result)
}

/// The saved step lists of the project and of the user. The project's are read and written in the
/// background, one edit after the other.
#[derive(Default)]
pub(super) struct RecipeStore {
    presets: TieredPresets,
    project: PathBuf,
    unreadable: bool,
    working: bool,
    queue: VecDeque<ProjectWork>,
    failure: String,
    delete_after_work: Option<EntityId>,
}

impl RecipeStore {
    pub(super) fn has_project(&self) -> bool {
        !self.project.as_os_str().is_empty()
    }

    pub(super) fn unreadable_file(&self) -> Option<&'static str> {
        self.unreadable.then_some(PROJECT_FILE)
    }

    pub(super) fn rows(&self) -> Vec<TieredName> {
        self.presets.rows()
    }

    fn has(&self, name: &str, tier: Tier) -> bool {
        self.presets.of(tier).iter().any(|p| p.name == name)
    }

    pub(super) fn steps(&self, name: &str, tier: Tier) -> Option<Vec<ExportStep>> {
        Some(steps_of(&self.presets.preset(name, Some(tier))?.values))
    }
}

impl ExportForm {
    pub(super) fn load_recipes(&mut self, project: PathBuf, cx: &mut Context<Self>) {
        if self.recipes.project != project {
            self.recipes = RecipeStore {
                project,
                working: self.recipes.working,
                queue: std::mem::take(&mut self.recipes.queue),
                ..RecipeStore::default()
            };
        } else if self.recipes.working {
            return;
        }
        self.read_own_recipes(cx);
        if self.recipes.has_project() {
            self.queue_project_work(None, cx);
        }
    }

    fn read_own_recipes(&mut self, cx: &App) {
        let rows = (self.settings.read(cx)).list(ids::EXPORT_RECIPES, WindowId(0));
        *self.recipes.presets.of_mut(Tier::Mine) = presets_of_rows(&rows);
    }

    fn edit_recipes(
        &mut self,
        tier: Tier,
        edit: RecipeEdit,
        done: impl FnOnce(&mut Self, EditResult, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if tier == Tier::Project {
            self.queue_project_work(Some((edit, Box::new(done))), cx);
            return;
        }
        self.read_own_recipes(cx);
        let result = if edit.apply(tier, &mut self.recipes.presets) {
            let rows = rows_of(self.recipes.presets.of(tier));
            let written = (self.settings).update(cx, |settings, cx| {
                let before = settings.list(ids::EXPORT_RECIPES, WindowId(0));
                let set = settings.set(ids::EXPORT_RECIPES, rows, cx).is_ok();
                settings.flush();
                let written = set && !settings.is_dirty();
                if !written {
                    let _ = settings.set(ids::EXPORT_RECIPES, before, cx);
                }
                written
            });
            if written {
                EditResult::Written
            } else {
                EditResult::Failed
            }
        } else {
            EditResult::Refused
        };
        self.read_own_recipes(cx);
        self.tell_edit(USER_FILE, result, cx);
        done(self, result, cx);
        cx.notify();
    }

    fn queue_project_work(&mut self, edit: Option<(RecipeEdit, EditDone)>, cx: &mut Context<Self>) {
        let root = self.recipes.project.clone();
        self.recipes.queue.push_back(ProjectWork { root, edit });
        self.next_project_work(cx);
    }

    fn next_project_work(&mut self, cx: &mut Context<Self>) {
        if self.recipes.working {
            return;
        }
        let Some(ProjectWork { root, edit }) = self.recipes.queue.pop_front() else {
            if let Some(field) = self.recipes.delete_after_work.take() {
                self.delete_recipe(field, cx);
            }
            return;
        };
        self.recipes.working = true;
        let (edit, done) = edit.unzip();
        let worked = cx.background_executor().spawn(async move {
            let (list, result) = read_or_edit(&root, edit);
            (root, list, result)
        });
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let (root, list, result) = worked.await;
            this.update(cx, |this, cx| {
                this.recipes.working = false;
                this.tell_edit(PROJECT_FILE, result, cx);
                if root == this.recipes.project {
                    *this.recipes.presets.of_mut(Tier::Project) = list.presets;
                    this.recipes.unreadable = !list.readable;
                    if let Some(done) = done {
                        done(this, result, cx);
                    }
                }
                this.next_project_work(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn tell_edit(&mut self, file: &str, result: EditResult, cx: &App) {
        let shown = std::mem::take(&mut self.recipes.failure);
        if !shown.is_empty() && self.problem == shown {
            self.problem.clear();
            self.show_problems = false;
        }
        if result == EditResult::Failed {
            self.problem = text_1("documents-could-not-be-saved-d32f0e79", file, cx).to_string();
            self.show_problems = false;
            self.recipes.failure = self.problem.clone();
        }
    }
}

fn value_of(json: &Value) -> Option<ExportStepValue> {
    match json {
        Value::Bool(on) => Some(ExportStepValue::Bool(*on)),
        Value::String(text) => Some(ExportStepValue::Text(text.clone())),
        Value::Number(number) => (number.as_i64().map(ExportStepValue::Int))
            .or_else(|| number.as_f64().map(ExportStepValue::Float)),
        _ => None,
    }
}

fn json_of(value: &ExportStepValue) -> Value {
    match value {
        ExportStepValue::Bool(on) => json!(on),
        ExportStepValue::Int(number) => json!(number),
        ExportStepValue::Float(number) => json!(number),
        ExportStepValue::Text(text) => json!(text),
    }
}

fn steps_of(values: &Map<String, Value>) -> Vec<ExportStep> {
    let step = |json: &Value| {
        let id = json.get("id")?.as_str().filter(|id| !id.is_empty())?;
        let settings = json.get("settings").and_then(Value::as_object);
        Some(ExportStep {
            id: id.to_owned(),
            on: json.get("on").and_then(Value::as_bool).unwrap_or(true),
            settings: (settings.into_iter().flatten())
                .filter_map(|(name, value)| Some((name.clone(), value_of(value)?)))
                .collect::<ExportStepSettings>(),
        })
    };
    let steps = values.get("steps").and_then(Value::as_array);
    let mut seen = BTreeSet::new();
    (steps.into_iter().flatten().filter_map(step))
        .filter(|step| seen.insert(step.id.clone()))
        .collect()
}

fn values_of(steps: &[ExportStep]) -> Map<String, Value> {
    let steps: Vec<Value> = (steps.iter())
        .map(|step| {
            let settings: Map<String, Value> = (step.settings.iter())
                .map(|(name, value)| (name.clone(), json_of(value)))
                .collect();
            json!({ "id": step.id, "on": step.on, "settings": settings })
        })
        .collect();
    Map::from_iter([("steps".to_owned(), Value::Array(steps))])
}

pub(super) struct RecipeName {
    name: String,
    tier: Tier,
    field: Entity<InputState>,
    /// The typed name wasn't taken over, so the field shows the old one again.
    refused: bool,
    _changes: Subscription,
}

pub(super) enum RecipePopover {
    Save {
        button: Bounds<Pixels>,
        name: Entity<InputState>,
        _changes: Subscription,
    },
    Manage {
        button: Bounds<Pixels>,
        names: Vec<RecipeName>,
        focus: FocusHandle,
        take_focus: bool,
    },
}

type WindowAction = fn(&mut ExportForm, &mut Context<ExportForm>);

impl ExportForm {
    pub(super) fn open_save_recipe(
        &mut self,
        button: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = (self.before_export.recipe.as_ref())
            .map(|(name, _)| name.clone())
            .unwrap_or_default();
        let placeholder = text("export-recipe-name", cx);
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(shown)
        });
        let changes = cx.subscribe(&name, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.steps_ui.popover = Some(RecipePopover::Save {
            button,
            name,
            _changes: changes,
        });
        cx.notify();
    }

    fn save_tier(&self, cx: &App) -> Tier {
        if self.recipes.has_project() {
            remembered_tier(SAVE_TIER_LIST, cx)
        } else {
            Tier::Mine
        }
    }

    fn typed_recipe(&self, cx: &App) -> String {
        match &self.steps_ui.popover {
            Some(RecipePopover::Save { name, .. }) => name.read(cx).value().trim().to_owned(),
            _ => String::new(),
        }
    }

    fn is_typed_recipe_taken(&self, cx: &App) -> bool {
        (self.recipes).has(&self.typed_recipe(cx), self.save_tier(cx))
    }

    /// Leaving the popover saves a new recipe, but replacing one takes a press on Replace.
    fn keep_typed_recipe(&mut self, cx: &mut Context<Self>) {
        if self.is_typed_recipe_taken(cx) {
            self.close_recipe_popover(cx);
        } else {
            self.save_typed_recipe(cx);
        }
    }

    fn save_typed_recipe(&mut self, cx: &mut Context<Self>) {
        let name = self.typed_recipe(cx);
        self.close_recipe_popover(cx);
        if name.is_empty() {
            return;
        }
        let tier = self.save_tier(cx);
        let steps = self.before_export.steps.clone();
        let preset = NamedPreset {
            name: name.clone(),
            values: values_of(&steps),
        };
        let from = self.before_export.source();
        let saved = move |this: &mut Self, result, _: &mut Context<Self>| {
            if result == EditResult::Written && this.before_export.source() == from {
                this.before_export.mark_saved(name, tier, steps);
            }
        };
        self.edit_recipes(tier, RecipeEdit::Save(preset), saved, cx);
    }

    fn close_recipe_popover(&mut self, cx: &mut Context<Self>) {
        self.steps_ui.popover = None;
        cx.notify();
    }

    pub(super) fn open_manage_recipes(
        &mut self,
        button: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let names = (self.recipes.rows().into_iter())
            .map(|row| {
                let shown = row.name.clone();
                let field = cx.new(|cx| InputState::new(window, cx).default_value(shown));
                let changes = cx.subscribe(&field, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Blur) {
                        this.rename_typed_recipes(cx);
                    }
                });
                RecipeName {
                    name: row.name,
                    tier: row.tier,
                    field,
                    refused: false,
                    _changes: changes,
                }
            })
            .collect();
        self.steps_ui.popover = Some(RecipePopover::Manage {
            button,
            names,
            focus: cx.focus_handle(),
            take_focus: false,
        });
        cx.notify();
    }

    fn managed_recipe(&mut self, field: EntityId) -> Option<&mut RecipeName> {
        match &mut self.steps_ui.popover {
            Some(RecipePopover::Manage { names, .. }) => {
                names.iter_mut().find(|row| row.field.entity_id() == field)
            }
            _ => None,
        }
    }

    fn rename_typed_recipes(&mut self, cx: &mut Context<Self>) {
        let Some(RecipePopover::Manage { names, .. }) = &mut self.steps_ui.popover else {
            return;
        };
        let mut renamed = Vec::new();
        for row in names {
            let to = row.field.read(cx).value().trim().to_owned();
            if to.is_empty() {
                row.refused = true;
            } else if to != row.name {
                let from = std::mem::replace(&mut row.name, to.clone());
                renamed.push((row.field.entity_id(), row.tier, from, to));
            }
        }
        for (field, tier, from, to) in renamed {
            let edit = RecipeEdit::Rename {
                from: from.clone(),
                to: to.clone(),
            };
            let done = move |this: &mut Self, result, _: &mut Context<Self>| {
                if result == EditResult::Written {
                    this.before_export.rename_recipe(tier, &from, to);
                } else if let Some(row) = this.managed_recipe(field) {
                    row.name = from;
                    row.refused = true;
                }
            };
            self.edit_recipes(tier, edit, done, cx);
        }
        cx.notify();
    }

    pub(super) fn update_managed_recipes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(RecipePopover::Manage {
            names,
            focus,
            take_focus,
            ..
        }) = &mut self.steps_ui.popover
        else {
            return;
        };
        if std::mem::take(take_focus) {
            let focus = focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        for row in names.iter_mut().filter(|row| row.refused) {
            row.refused = false;
            let name = row.name.clone();
            (row.field).update(cx, |field, cx| field.set_value(name, window, cx));
        }
    }

    fn delete_recipe(&mut self, field: EntityId, cx: &mut Context<Self>) {
        if self.recipes.working {
            self.recipes.delete_after_work = Some(field);
            return;
        }
        let Some(row) = self.managed_recipe(field) else {
            return;
        };
        let (name, tier) = (row.name.clone(), row.tier);
        let edit = RecipeEdit::Remove(name.clone());
        let done = move |this: &mut Self, result, _: &mut Context<Self>| {
            if result == EditResult::Failed {
                return;
            }
            if let Some(RecipePopover::Manage {
                names, take_focus, ..
            }) = &mut this.steps_ui.popover
            {
                names.retain(|row| row.field.entity_id() != field);
                *take_focus = true;
            }
            this.before_export.forget_recipe(&name, tier);
        };
        self.edit_recipes(tier, edit, done, cx);
    }

    pub(super) fn recipe_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        match self.steps_ui.popover.as_ref()? {
            RecipePopover::Save { button, name, .. } => self.save_popover(*button, name, cx),
            RecipePopover::Manage {
                button,
                names,
                focus,
                ..
            } => Some(self.manage_popover(*button, names, focus, cx)),
        }
    }

    fn save_popover(
        &self,
        button: Bounds<Pixels>,
        name: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let i18n = cx.try_global::<I18nHandle>()?.0.clone();
        let typed = self.typed_recipe(cx);
        let tier = self.save_tier(cx);
        let taken = self.is_typed_recipe_taken(cx);
        let ready = !typed.is_empty() && !self.recipes.working;
        let act = |act: WindowAction, cx: &mut Context<Self>| {
            let view = cx.entity().downgrade();
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, act);
            }
        };
        let save = act(Self::save_typed_recipe, cx);
        let changed = act(|_, cx| cx.notify(), cx);
        let plain = if taken {
            "export-replace-6b87991e"
        } else {
            "export-save"
        };
        let warning = taken.then(|| {
            let warning = div()
                .w(px(SAVE_WIDTH))
                .text_align_for(program_direction(cx))
                .text_color(colour_to_rgba(active_theme(cx).roles.warning()))
                .child(text("export-a-recipe-with-this-name", cx));
            div()
                .flex()
                .flex_row_for(program_direction(cx))
                .child(warning)
        });
        let field = TextField::new("recipeName", name).aria_label(text("export-recipe-name", cx));
        let field = div()
            .flex()
            .flex_row_for(program_direction(cx))
            .child(div().w(px(SAVE_WIDTH)).child(field))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" {
                    if !this.typed_recipe(cx).is_empty() && !this.recipes.working {
                        this.save_typed_recipe(cx);
                    }
                    cx.stop_propagation();
                }
            }));
        let has_project = self.recipes.has_project();
        let save_button =
            TierSaveButton::new("recipeSave", &i18n, text(plain, cx), tier, has_project)
                .disabled(!ready)
                .on_save(move |_, window, cx| save(window, cx))
                .on_tier_change(move |tier, window, cx| {
                    remember_tier(SAVE_TIER_LIST, tier, cx);
                    changed(window, cx);
                });
        let cancel = Button::new("recipeCancel", text("export-cancel", cx))
            .on_click(cx.listener(|this, _, _, cx| this.close_recipe_popover(cx)));
        let dir = program_direction(cx);
        let popover = Popover::new(
            "saveRecipe",
            Some(button),
            text("export-save-recipe-344ada8e", cx),
        )
        .show_title(true)
        .initial_focus(&name.read(cx).focus_handle(cx))
        .on_keep(act(Self::keep_typed_recipe, cx))
        .on_revert(act(Self::close_recipe_popover, cx))
        .child(field)
        .children(warning)
        .child(
            div()
                .flex()
                .flex_row_for(dir)
                .justify_end_for(dir)
                .gap(px(5.0))
                .child(save_button)
                .child(cancel),
        );
        Some(popover.into_any_element())
    }

    fn manage_popover(
        &self,
        button: Bounds<Pixels>,
        names: &[RecipeName],
        focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let i18n = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone());
        let chip_of = i18n.filter(|_| self.recipes.has_project());
        let rows: Vec<_> = (names.iter().enumerate())
            .map(|(index, row)| {
                let field_id = row.field.entity_id();
                let label = text_1("export-name-of", row.name.clone(), cx);
                let field = TextField::new("name", &row.field).aria_label(label);
                let delete = text_1("export-delete", row.name.clone(), cx);
                div()
                    .id(index)
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(6.0))
                    .child(div().w(px(NAME_WIDTH)).child(field))
                    .children((chip_of.as_ref()).map(|i18n| TierChip::new("tier", i18n, row.tier)))
                    .child(
                        ToolButton::new("delete", "delete", delete).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.delete_recipe(field_id, cx);
                            },
                        )),
                    )
                    .into_any_element()
            })
            .collect();
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.rename_typed_recipes(cx);
            this.close_recipe_popover(cx);
        };
        let (keep, revert) = (cx.entity().downgrade(), cx.entity().downgrade());
        let list = div()
            .track_focus(focus)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" {
                    this.rename_typed_recipes(cx);
                }
            }))
            .children(rows);
        Popover::new(
            "manageRecipes",
            Some(button),
            text("export-manage-recipes-dbd9757f", cx),
        )
        .show_title(true)
        .on_keep(move |_, cx| {
            let _ = keep.update(cx, close);
        })
        .on_revert(move |_, cx| {
            let _ = revert.update(cx, |this, cx| this.close_recipe_popover(cx));
        })
        .child(list)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipe_of_earlier_versions_keeps_everything_when_saved_again() {
        let row = json!({
            "name": "TV",
            "values": { "steps": [
                { "id": "lua:signs.lua/Blur", "on": false, "settings": { "size": 3, "text": "a" } },
                { "id": "transform-frame-rate", "on": true,
                  "settings": { "input": 23.976, "output": "constant", "reverse": true } },
            ] },
        })
        .to_string();
        let presets = presets_of_rows(std::slice::from_ref(&row));
        let steps = steps_of(&presets[0].values);
        let on: Vec<_> = steps.iter().map(|s| (s.id.as_str(), s.on)).collect();
        assert_eq!(
            on,
            [
                ("lua:signs.lua/Blur", false),
                ("transform-frame-rate", true)
            ]
        );
        let saved = NamedPreset {
            name: "TV".to_owned(),
            values: values_of(&steps),
        };
        let again: Value = serde_json::from_str(&rows_of(&[saved])[0]).unwrap();
        assert_eq!(again, serde_json::from_str::<Value>(&row).unwrap());
    }
}
