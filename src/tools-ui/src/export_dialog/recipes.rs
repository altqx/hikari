use std::path::Path;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, Focusable as _, IntoElement,
    KeyDownEvent, ParentElement as _, Pixels, Styled as _, Subscription, Window, div, prelude::*,
    px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_settings::tiered_presets::{
    NamedPreset, PresetsFile, TieredPresets, presets_of_rows, rows_of,
};
use hikari_settings::{Tier, WindowId, ids, tiers::TieredName};
use hikari_shell::controls::{Button, Popover, TextField, TierChip, TierSaveButton, ToolButton};
use hikari_shell::{
    I18nHandle, LocaleDirectionExt as _, SettingsEntity, active_theme, colour_to_rgba,
    program_direction,
};
use hikari_tools::export_steps::{ExportStep, ExportStepSettings, ExportStepValue};
use serde_json::{Map, Value, json};

use super::ExportDialogView;
use super::before_export::{text, text_1};
use crate::shift_parts::{remember_tier, remembered_tier};

const SAVE_TIER_LIST: &str = "exportRecipes";
const SAVE_WIDTH: f32 = 240.0;
const NAME_WIDTH: f32 = 200.0;

/// The saved step lists of the project and of the user.
pub(super) struct RecipeStore {
    presets: TieredPresets,
    file: PresetsFile,
}

impl Default for RecipeStore {
    fn default() -> Self {
        Self {
            presets: TieredPresets::default(),
            file: PresetsFile::empty(),
        }
    }
}

impl RecipeStore {
    pub(super) fn open(project: &Path, settings: &Entity<SettingsEntity>, cx: &App) -> Self {
        let mut store = Self::default();
        if !project.as_os_str().is_empty() {
            store.file = PresetsFile::open(project);
            *store.presets.of_mut(Tier::Project) =
                presets_of_rows(&store.file.list(ids::EXPORT_RECIPES));
        }
        let mine = settings.read(cx).list(ids::EXPORT_RECIPES, WindowId(0));
        *store.presets.of_mut(Tier::Mine) = presets_of_rows(&mine);
        store
    }

    pub(super) fn has_project(&self) -> bool {
        !self.file.root().as_os_str().is_empty()
    }

    pub(super) fn rows(&self) -> Vec<TieredName> {
        self.presets.rows()
    }

    pub(super) fn has(&self, name: &str, tier: Tier) -> bool {
        self.presets.of(tier).iter().any(|p| p.name == name)
    }

    pub(super) fn steps(&self, name: &str, tier: Tier) -> Option<Vec<ExportStep>> {
        Some(steps_of(&self.presets.preset(name, Some(tier))?.values))
    }

    pub(super) fn save(
        &mut self,
        name: &str,
        tier: Tier,
        steps: &[ExportStep],
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) {
        let preset = NamedPreset {
            name: name.to_owned(),
            values: values_of(steps),
        };
        self.presets.save(tier, preset);
        self.store(tier, settings, cx);
    }

    pub(super) fn rename(
        &mut self,
        tier: Tier,
        from: &str,
        to: &str,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> bool {
        let renamed = self.presets.rename(tier, from, to);
        if renamed {
            self.store(tier, settings, cx);
        }
        renamed
    }

    pub(super) fn remove(
        &mut self,
        tier: Tier,
        name: &str,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> bool {
        let removed = self.presets.remove(tier, name);
        if removed {
            self.store(tier, settings, cx);
        }
        removed
    }

    fn store(&mut self, tier: Tier, settings: &Entity<SettingsEntity>, cx: &mut App) {
        let rows = rows_of(self.presets.of(tier));
        match tier {
            Tier::Project => {
                self.file.set(ids::EXPORT_RECIPES, &rows);
            }
            Tier::Mine => {
                let _ = settings.update(cx, |s, cx| s.set(ids::EXPORT_RECIPES, rows, cx));
            }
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
    steps.into_iter().flatten().filter_map(step).collect()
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
    },
}

type WindowAction = fn(&mut ExportDialogView, &mut Context<ExportDialogView>);

impl ExportDialogView {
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

    fn save_typed_recipe(&mut self, cx: &mut Context<Self>) {
        let name = self.typed_recipe(cx);
        self.close_recipe_popover(cx);
        if name.is_empty() {
            return;
        }
        let tier = self.save_tier(cx);
        let steps = &self.before_export.steps;
        self.recipes.save(&name, tier, steps, &self.settings, cx);
        self.before_export.mark_saved(name, tier);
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
                    _changes: changes,
                }
            })
            .collect();
        self.steps_ui.popover = Some(RecipePopover::Manage { button, names });
        cx.notify();
    }

    fn rename_typed_recipes(&mut self, cx: &mut Context<Self>) {
        let Some(RecipePopover::Manage { names, .. }) = &mut self.steps_ui.popover else {
            return;
        };
        for row in names {
            let to = row.field.read(cx).value().trim().to_owned();
            if to.is_empty() || to == row.name {
                continue;
            }
            let from = std::mem::replace(&mut row.name, to.clone());
            if !(self.recipes).rename(row.tier, &from, &to, &self.settings, cx) {
                row.name = from;
            } else if let Some((shown, tier)) = &mut self.before_export.recipe
                && (shown.as_str(), *tier) == (from.as_str(), row.tier)
            {
                *shown = to;
            }
        }
        cx.notify();
    }

    fn delete_recipe(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(RecipePopover::Manage { names, .. }) = &mut self.steps_ui.popover else {
            return;
        };
        let row = &names[index];
        if !(self.recipes).remove(row.tier, &row.name, &self.settings, cx) {
            return;
        }
        if self.before_export.recipe == Some((row.name.clone(), row.tier)) {
            self.before_export.forget_recipe();
        }
        names.remove(index);
        cx.notify();
    }

    pub(super) fn recipe_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        match self.steps_ui.popover.as_ref()? {
            RecipePopover::Save { button, name, .. } => self.save_popover(*button, name, cx),
            RecipePopover::Manage { button, names } => {
                Some(self.manage_popover(*button, names, cx))
            }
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
        let taken = self.recipes.has(&typed, tier);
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
            div()
                .w(px(SAVE_WIDTH))
                .text_align_for(program_direction(cx))
                .text_color(colour_to_rgba(active_theme(cx).roles.warning()))
                .child(text("export-a-recipe-with-this-name", cx))
        });
        let field = TextField::new("recipeName", name).aria_label(text("export-recipe-name", cx));
        let field = div()
            .w(px(SAVE_WIDTH))
            .child(field)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" {
                    if !this.typed_recipe(cx).is_empty() {
                        this.save_typed_recipe(cx);
                    }
                    cx.stop_propagation();
                }
            }));
        let has_project = self.recipes.has_project();
        let save_button =
            TierSaveButton::new("recipeSave", &i18n, text(plain, cx), tier, has_project)
                .disabled(typed.is_empty())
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
        .on_keep(act(Self::save_typed_recipe, cx))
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
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let i18n = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone());
        let chip_of = i18n.filter(|_| self.recipes.has_project());
        let rows: Vec<_> = (names.iter().enumerate())
            .map(|(index, row)| {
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
                                this.delete_recipe(index, cx);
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
