use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Entity, Focusable as _, FontWeight, IntoElement, KeyDownEvent, Pixels,
    Render, ScrollHandle, SharedString, Subscription, WeakEntity, Window, accesskit, canvas, div,
    prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::{
    ClashAction as SavedClashAction, ClashChoice, Tier, WindowId, ids, remember_save_tier,
    remembered_save_tier,
};
use hikari_shell::controls::{
    Button, ComboBox, ComboTier, ControlColours, LinkButton, Popover, ScrollBar, TextField,
    TierChip, TierSaveButton, ToolButton, rgba, with_tooltip,
};
use hikari_shell::{
    ChooseStylesEvent, ChooseStylesPopover, ClashAction, ClashReviewSpec, ClashRow,
    ContextMenuSpec, DialogButton, DialogButtonRole, DialogSpec, I18nEntity, LayoutDirection,
    LiteralMenuItem, LocaleChanged, LocaleDirectionExt as _, MenuItem, NoticeSeverity,
    SettingsHandle, WorkspaceHandle, open_clash_review, program_direction, show_context_menu,
    show_dialog, update_context_menu,
};
use hikari_subtitle::decode_styles;
use hikari_theme::UiFontStyled as _;
use hikari_tools::shift_times::shift_rule;
use hikari_tools::{ShiftPreview, ShiftPreviewRow, ShiftTool};

use crate::shift_times_state::ShiftTimesStateEntity;
use crate::timing_assistant::{text_width, time_text};

const NAME_WIDTH: f32 = 260.0;
const IN_CHOSEN_STYLES: i32 = 5;
const GAP: f32 = 8.0;

type BoundsCell = Rc<Cell<Option<Bounds<Pixels>>>>;

/// The tier the list `bucket` was last saved to.
pub(crate) fn remembered_tier(bucket: &str, cx: &App) -> Tier {
    cx.try_global::<SettingsHandle>()
        .and_then(|settings| {
            let rows = (settings.0.read(cx)).list(ids::WORKSPACE_SAVE_TIERS, WindowId(0));
            remembered_save_tier(&rows, bucket)
        })
        .unwrap_or(Tier::Project)
}

pub(crate) fn remember_tier(bucket: &str, tier: Tier, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    settings.update(cx, |settings, cx| {
        let rows = settings.list(ids::WORKSPACE_SAVE_TIERS, WindowId(0));
        let rows = remember_save_tier(rows, bucket, tier);
        let _ = settings.set(ids::WORKSPACE_SAVE_TIERS, rows, cx);
    });
}

pub(crate) fn text(key: &str, cx: &App) -> SharedString {
    crate::with_app_i18n(cx, |rt| rt.get(key).into_owned().into())
}

pub(crate) fn text_with(key: &str, arg: impl Into<FluentValue<'static>>, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("arg1", arg);
    crate::with_app_i18n(cx, |rt| rt.format(key, &args).into())
}

pub(crate) fn count_text(key: &str, count: usize, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("count", count as i64);
    crate::with_app_i18n(cx, |rt| rt.format(key, &args).into())
}

fn record_bounds(cell: &BoundsCell) -> impl IntoElement + use<> {
    let cell = cell.clone();
    canvas(move |bounds, _, _| cell.set(Some(bounds)), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

struct Naming {
    renaming: Option<String>,
}

/// qt-final's `ShiftPresetBar`: the tool's preset list, its tier and the menu that saves, renames,
/// moves and deletes presets.
pub struct ShiftPresetBar {
    tool: ShiftTool,
    i18n: Entity<I18nEntity>,
    state: Entity<ShiftTimesStateEntity>,
    name: Entity<InputState>,
    naming: Option<Naming>,
    menu_button: BoundsCell,
    _subs: Vec<Subscription>,
}

impl ShiftPresetBar {
    pub fn new(
        tool: ShiftTool,
        i18n: Entity<I18nEntity>,
        state: Entity<ShiftTimesStateEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()),
            cx.subscribe_in(&name, window, |this, _, event, _, cx| match event {
                InputEvent::PressEnter { .. } => this.save_named(None, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
        ];
        Self {
            tool,
            i18n,
            state,
            name,
            naming: None,
            menu_button: Rc::default(),
            _subs: subs,
        }
    }

    const fn id(&self, postprocessor: &'static str, shift: &'static str) -> &'static str {
        match self.tool {
            ShiftTool::Postprocessor => postprocessor,
            ShiftTool::Shift => shift,
        }
    }

    fn save_tiers_bucket(&self) -> &'static str {
        self.id("postprocessorPresets", "shiftPresets")
    }

    fn current(&self, cx: &App) -> (String, Tier) {
        let state = self.state.read(cx).state();
        (
            state.preset(self.tool).to_owned(),
            state.preset_tier(self.tool),
        )
    }

    fn read_only(&self, cx: &App) -> bool {
        let (name, tier) = self.current(cx);
        let rows = self.state.read(cx).state().preset_rows(self.tool);
        rows.iter()
            .any(|r| r.name == name && r.tier == tier && r.hidden)
    }

    fn is_timing_default(&self, name: &str, cx: &App) -> bool {
        self.tool == ShiftTool::Postprocessor
            && !name.is_empty()
            && self.state.read(cx).state().timing_preset() == name
    }

    fn shown_name(&self, name: &str, cx: &App) -> SharedString {
        if self.is_timing_default(name, cx) {
            text_with("time-shift-timing-default", name.to_owned(), cx)
        } else {
            name.to_owned().into()
        }
    }

    fn save_tier(&self, cx: &App) -> Tier {
        remembered_tier(self.save_tiers_bucket(), cx)
    }

    fn remember_tier(&self, tier: Tier, cx: &mut App) {
        remember_tier(self.save_tiers_bucket(), tier, cx);
    }

    fn typed_name(&self, cx: &App) -> String {
        self.name.read(cx).value().trim().to_owned()
    }

    fn name_taken(&self, cx: &App) -> bool {
        let Some(naming) = &self.naming else {
            return false;
        };
        let name = self.typed_name(cx);
        let state = self.state.read(cx).state();
        let tier = match &naming.renaming {
            Some(_) => state.preset_tier(self.tool),
            None if state.has_project() => self.save_tier(cx),
            None => Tier::Mine,
        };
        naming.renaming.as_deref() != Some(&name)
            && state
                .preset_rows(self.tool)
                .iter()
                .any(|r| r.name == name && r.tier == tier)
    }

    fn ask_name(&mut self, renaming: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let name = renaming.clone().unwrap_or_default();
        let placeholder = text("time-shift-preset-name", cx);
        self.name.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
            input.set_value(name, window, cx);
            input.select_all(window, cx);
        });
        self.naming = Some(Naming { renaming });
        cx.notify();
    }

    fn save_named(&mut self, tier: Option<Tier>, cx: &mut Context<Self>) {
        let name = self.typed_name(cx);
        if name.is_empty() {
            return;
        }
        let Some(naming) = self.naming.take() else {
            return;
        };
        let tool = self.tool;
        let tier = tier.unwrap_or_else(|| self.save_tier(cx));
        self.state.update(cx, |state, cx| {
            state.change(cx, |state| match naming.renaming {
                Some(from) if from == name => false,
                Some(from) => {
                    let at = state.preset_tier(tool);
                    state.rename_preset(tool, &from, &name, Some(at))
                }
                None => state.save_preset(tool, &name, tier),
            })
        });
        cx.notify();
    }

    fn menu_items(&self, cx: &App) -> Vec<MenuItem> {
        let (name, tier) = self.current(cx);
        let has_preset = !name.is_empty();
        let editable = has_preset && !self.read_only(cx);
        let row = |id: &'static str, key: &str, icon: &'static str, enabled: bool| {
            MenuItem::from(
                LiteralMenuItem::new(id, text(key, cx))
                    .icon(icon)
                    .enabled(enabled),
            )
        };
        let mut items = vec![
            row(
                "save",
                "time-shift-save-as-preset-d1ad494a",
                "save-as",
                true,
            ),
            row(
                "rename",
                "time-shift-rename-preset-7b656bc6",
                "edit",
                editable,
            ),
        ];
        if self.state.read(cx).state().has_project() {
            let (copy, move_it) = match tier {
                Tier::Mine => ("time-shift-copy-to-project", "time-shift-move-to-project"),
                Tier::Project => ("time-shift-copy-to-yours", "time-shift-move-to-yours"),
            };
            items.extend([
                MenuItem::Separator,
                row("copy", copy, "copy-to-tier", has_preset),
                row("move", move_it, "move-to-tier", has_preset),
            ]);
        }
        if self.tool == ShiftTool::Postprocessor {
            items.extend([
                MenuItem::Separator,
                LiteralMenuItem::new("timing", text("time-shift-use-in-the-timing-layout", cx))
                    .checked(self.is_timing_default(&name, cx))
                    .enabled(has_preset)
                    .into(),
            ]);
        }
        items.extend([
            MenuItem::Separator,
            row(
                "delete",
                "time-shift-delete-preset-224b8dc3",
                "delete",
                editable,
            ),
        ]);
        items
    }

    fn open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.menu_button.get() else {
            return;
        };
        let weak = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(bounds.bottom_left(), self.menu_items(cx))
            .below(bounds)
            .on_activate(move |id, _, window, cx| {
                let (bar, id) = (weak.clone(), id.to_owned());
                window.defer(cx, move |window, cx| {
                    let _ = bar.update(cx, |bar, cx| bar.run_menu(&id, window, cx));
                });
                true
            });
        show_context_menu(window, cx, spec);
    }

    fn run_menu(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, _) = self.current(cx);
        match id {
            "save" => self.ask_name(None, window, cx),
            "rename" => self.ask_name(Some(name), window, cx),
            "copy" => self.transfer(false, window, cx),
            "move" => self.transfer(true, window, cx),
            "timing" => {
                let next = if self.is_timing_default(&name, cx) {
                    String::new()
                } else {
                    name
                };
                self.state.update(cx, |state, cx| {
                    state.change(cx, |state| state.set_timing_preset(&next));
                });
                let items = self.menu_items(cx);
                update_context_menu(window, cx, items);
            }
            "delete" => self.ask_delete(name, window, cx),
            _ => {}
        }
    }

    fn send(&self, name: &str, from: Tier, choice: &ClashChoice, move_it: bool, cx: &mut App) {
        let tool = self.tool;
        self.state.update(cx, |state, cx| {
            state.change(cx, |state| {
                state.send_preset(tool, name, from, choice, move_it)
            })
        });
    }

    fn transfer(&mut self, move_it: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (name, from) = self.current(cx);
        let Some(suggestion) = self
            .state
            .read(cx)
            .state()
            .preset_clash(self.tool, &name, from)
        else {
            self.send(&name, from, &ClashChoice::default(), move_it, cx);
            return;
        };
        let (title, accept) = if move_it {
            ("time-shift-move-preset", "time-shift-move")
        } else {
            ("time-shift-copy-preset", "time-shift-copy")
        };
        let question = match from {
            Tier::Mine => "time-shift-the-project-already-has-a",
            Tier::Project => "time-shift-you-already-have-a-preset",
        };
        let mut spec = ClashReviewSpec::new(
            "presetClashes",
            text(title, cx),
            text_with(question, name.clone(), cx),
            vec![ClashRow {
                name: name.clone().into(),
                suggestion: suggestion.into(),
                ..ClashRow::default()
            }],
        );
        let accept = text(accept, cx);
        spec.accept_text = Some(Rc::new(move |_| accept.clone()));
        spec.allow_commas = true;
        let (state, tool) = (self.state.clone(), self.tool);
        spec.name_taken = Some(Rc::new(move |name, _, cx| {
            let rows = state.read(cx).state().preset_rows(tool);
            rows.iter().any(|r| r.name == name && r.tier != from)
        }));
        let bar = cx.entity().downgrade();
        open_clash_review(
            spec,
            self.i18n.clone(),
            window,
            cx,
            move |results, _, cx| {
                let Some(result) = results.and_then(|results| results.into_iter().next()) else {
                    return;
                };
                let choice = ClashChoice {
                    action: match result.action {
                        ClashAction::Replace | ClashAction::Merge => SavedClashAction::Replace,
                        ClashAction::Rename => SavedClashAction::Rename,
                        ClashAction::Skip => SavedClashAction::Skip,
                    },
                    new_name: result.new_name,
                };
                let _ = bar.update(cx, |bar, cx| bar.send(&name, from, &choice, move_it, cx));
            },
        );
    }

    fn ask_delete(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let (_, tier) = self.current(cx);
        let question = text_with("time-shift-delete-the-preset", name.clone(), cx);
        let (state, tool) = (self.state.clone(), self.tool);
        let spec = DialogSpec::new("deleteShiftPreset", "time-shift-delete-preset-949189bf")
            .message(question)
            .severity(NoticeSeverity::Warning)
            .buttons(vec![
                DialogButton {
                    id: "delete".into(),
                    label_ftl: "time-shift-delete".into(),
                    role: DialogButtonRole::Danger,
                },
                DialogButton {
                    id: "cancel".into(),
                    label_ftl: "time-shift-cancel".into(),
                    role: DialogButtonRole::Cancel,
                },
            ])
            .default_button("cancel")
            .on_close(move |button, cx| {
                if button == Some("delete") {
                    state.update(cx, |state, cx| {
                        state.change(cx, |state| state.delete_preset(tool, &name, Some(tier)))
                    });
                }
            });
        show_dialog(window, cx, spec);
    }

    fn on_name_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "enter" {
            self.save_named(None, cx);
            cx.stop_propagation();
        }
    }

    fn name_popover(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let naming = self.naming.as_ref()?;
        let c = ControlColours::active(cx);
        let name = self.typed_name(cx);
        let taken = self.name_taken(cx);
        let title = match naming.renaming {
            Some(_) => "time-shift-rename-preset-605ff22e",
            None => "time-shift-save-as-preset-07add15d",
        };
        let note = taken.then(|| {
            div()
                .max_w(px(NAME_WIDTH))
                .text_color(rgba(c.muted))
                .child(text_with(
                    "time-shift-a-preset-named-exists-saving",
                    name.clone(),
                    cx,
                ))
        });
        let accept = match (taken, naming.renaming.is_some()) {
            (true, _) => "time-shift-replace",
            (false, true) => "time-shift-rename",
            (false, false) => "time-shift-save",
        };
        let accept = text(accept, cx);
        let weak = cx.entity().downgrade();
        let on = |act: fn(&mut Self, Option<Tier>, &mut Context<Self>)| {
            let weak = weak.clone();
            move |tier: Option<Tier>, cx: &mut App| {
                let _ = weak.update(cx, |bar, cx| act(bar, tier, cx));
            }
        };
        let save = on(Self::save_named);
        let remember = on(|bar, tier, cx| {
            if let Some(tier) = tier {
                bar.remember_tier(tier, cx);
                cx.notify();
            }
        });
        let close = on(|bar, _, cx| {
            bar.naming = None;
            cx.notify();
        });
        let accept = if naming.renaming.is_some() {
            Button::new("shift-preset-rename", accept)
                .primary()
                .disabled(name.is_empty())
                .on_click(move |_, _, cx| save(None, cx))
                .into_any_element()
        } else {
            let has_project = self.state.read(cx).state().has_project();
            TierSaveButton::new(
                "shift-preset-save",
                &self.i18n,
                accept,
                self.save_tier(cx),
                has_project,
            )
            .disabled(name.is_empty())
            .on_save(move |tier, _, cx| save(Some(tier), cx))
            .on_tier_change(move |tier, _, cx| remember(Some(tier), cx))
            .into_any_element()
        };
        let (keep, cancel) = (close.clone(), close.clone());
        Some(
            Popover::new(
                "shift-preset-name-popover",
                self.menu_button.get(),
                text(title, cx),
            )
            .show_title(true)
            .initial_focus(&self.name.read(cx).focus_handle(cx))
            .on_keep(move |_, cx| keep(None, cx))
            .on_revert(move |_, cx| close(None, cx))
            .child(
                div()
                    .w(px(NAME_WIDTH))
                    .capture_key_down(cx.listener(Self::on_name_key))
                    .child(
                        TextField::new("shift-preset-name", &self.name)
                            .aria_label(text("time-shift-preset-name", cx)),
                    ),
            )
            .children(note)
            .child(
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .justify_end()
                    .gap(px(8.0))
                    .child(accept)
                    .child(
                        Button::new("shift-preset-cancel", text("time-shift-cancel", cx))
                            .on_click(move |_, _, cx| cancel(None, cx)),
                    ),
            ),
        )
    }
}

impl Render for ShiftPresetBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (name, tier) = self.current(cx);
        let state = self.state.read(cx).state();
        let has_project = state.has_project();
        let rows = state.preset_rows(self.tool);
        let names = rows.iter().map(|r| self.shown_name(&r.name, cx)).collect();
        let tiers = rows
            .iter()
            .map(|r| ComboTier {
                tier: r.tier,
                hidden: r.hidden,
            })
            .collect();
        let current = rows
            .iter()
            .position(|row| row.name == name && row.tier == tier);
        let shown = if name.is_empty() {
            text("time-shift-last-used", cx)
        } else {
            self.shown_name(&name, cx)
        };
        let (state, tool) = (self.state.clone(), self.tool);
        let combo = ComboBox::new(
            self.id("postprocessor-preset", "shift-preset"),
            names,
            current,
        )
        .aria_label(text("time-shift-preset-ab12586e", cx))
        .display_text(text_with(
            "time-shift-preset-a24d0f5e",
            shown.to_string(),
            cx,
        ))
        .presets(&self.i18n, tiers, has_project)
        .on_select(move |index, _, cx| {
            if let Some(row) = rows.get(index) {
                state.update(cx, |state, cx| {
                    state.change(cx, |state| {
                        state.apply_preset(tool, &row.name, Some(row.tier))
                    })
                });
            }
        });
        let read_only = self.read_only(cx);
        let chip = (has_project && !name.is_empty()).then(|| {
            let tip = read_only.then(|| text("time-shift-hidden-by-the-project-s-e3b6cf8d", cx));
            let chip = TierChip::new("shift-preset-tier", &self.i18n, tier).disabled(read_only);
            with_tooltip(div().id("shift-preset-tier-tip").child(chip), tip)
        });
        let menu = div().relative().child(
            ToolButton::new(
                "shift-preset-menu",
                "panel-menu",
                text("workspace-more-options", cx),
            )
            .on_click(cx.listener(|bar, _, window, cx| bar.open_menu(window, cx))),
        );
        div()
            .w_full()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(4.0))
            .child(div().flex_1().min_w_0().child(combo))
            .children(chip)
            .child(menu.child(record_bounds(&self.menu_button)))
            .children(self.name_popover(cx))
    }
}

type LinesOf = Rc<dyn Fn(&App) -> (i32, String)>;
type ChooseLines = Rc<dyn Fn(i32, String, &mut App)>;

/// qt-final's `ShiftLines`: which lines a tool works on, and the styles of "Lines in chosen
/// styles". The values stay with the caller: `chosen` reads them and `choose` writes them.
pub struct ShiftLines {
    chosen: LinesOf,
    choose: ChooseLines,
    before: Option<(i32, String)>,
    styles: Entity<ChooseStylesPopover>,
    styles_button: BoundsCell,
    _subs: Vec<Subscription>,
}

impl ShiftLines {
    pub fn new(
        i18n: Entity<I18nEntity>,
        chosen: impl Fn(&App) -> (i32, String) + 'static,
        choose: impl Fn(i32, String, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let styles = cx.new(|cx| ChooseStylesPopover::new(i18n.clone(), window, cx));
        let subs = vec![
            cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()),
            cx.subscribe(&styles, |this, _, event, cx| this.on_styles(event, cx)),
        ];
        Self {
            chosen: Rc::new(chosen),
            choose: Rc::new(choose),
            before: None,
            styles,
            styles_button: Rc::default(),
            _subs: subs,
        }
    }

    fn on_styles(&mut self, event: &ChooseStylesEvent, cx: &mut Context<Self>) {
        match event {
            ChooseStylesEvent::Reverted(_) => {
                if let Some((which, styles)) = self.before.take() {
                    (self.choose)(which, styles, cx);
                }
            }
            ChooseStylesEvent::Changed(names) | ChooseStylesEvent::Acted(names) => {
                let (which, _) = (self.chosen)(cx);
                let which = if names.is_empty() {
                    which
                } else {
                    IN_CHOSEN_STYLES
                };
                (self.choose)(which, names.join(","), cx);
            }
        }
        cx.notify();
    }

    fn choose_styles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (which, chosen) = (self.chosen)(cx);
        let anchor = (which == IN_CHOSEN_STYLES)
            .then(|| self.styles_button.get())
            .flatten();
        let checked = style_names(&chosen);
        self.before = Some((which, chosen));
        let (names, counts) = document_styles(cx);
        self.styles.update(cx, |styles, cx| {
            styles.open_for(anchor, names, checked, counts, None, window, cx);
        });
    }
}

fn style_names(styles: &str) -> Vec<String> {
    let names = styles.split(',').map(str::trim);
    names.filter(|n| !n.is_empty()).map(str::to_owned).collect()
}

fn document_styles(cx: &App) -> (Vec<String>, BTreeMap<String, usize>) {
    let Some(session) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_session_entity())
    else {
        return Default::default();
    };
    let document = session.read(cx).document();
    let utf8 = |name: &[u8]| String::from_utf8_lossy(name).into_owned();
    let names: Vec<String> = decode_styles(document)
        .iter()
        .map(|style| utf8(&style.name))
        .collect();
    let mut counts: BTreeMap<String, usize> = names.iter().cloned().map(|n| (n, 0)).collect();
    for line in document.lines() {
        *counts.entry(utf8(&line.style)).or_default() += 1;
    }
    (names, counts)
}

impl Render for ShiftLines {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (which, styles) = (self.chosen)(cx);
        let items = [
            "time-shift-all-lines",
            "time-shift-selected-lines",
            "time-shift-selected-line-and-below",
            "time-shift-starting-at-or-after-the",
            "time-shift-starting-at-or-before-the",
            "time-shift-lines-in-chosen-styles",
        ]
        .map(|key| text(key, cx))
        .to_vec();
        let weak: WeakEntity<Self> = cx.entity().downgrade();
        let combo = ComboBox::new("shift-which-lines", items, usize::try_from(which).ok())
            .aria_label(text("time-shift-lines", cx))
            .on_select(move |index, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let (_, styles) = (this.chosen)(cx);
                    let which = index as i32;
                    if which == IN_CHOSEN_STYLES && styles.is_empty() {
                        this.choose_styles(window, cx);
                    } else {
                        (this.choose)(which, styles, cx);
                        cx.notify();
                    }
                });
            });
        let chosen = (which == IN_CHOSEN_STYLES).then(|| {
            div()
                .flex()
                .flex_row_for(program_direction(cx))
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_left()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(style_names(&styles).join(", ")),
                )
                .child(
                    div()
                        .relative()
                        .child(
                            Button::new(
                                "shift-choose-styles",
                                text("time-shift-choose-styles", cx),
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.choose_styles(window, cx);
                                },
                            )),
                        )
                        .child(record_bounds(&self.styles_button)),
                )
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(combo)
            .children(chosen)
            .child(div().absolute().child(self.styles.clone()))
    }
}

/// qt-final's `ShiftNeed`: why a control can't work, with a link that runs `command`.
pub fn shift_need(
    id: &'static str,
    reason: &str,
    link: &str,
    icon: &'static str,
    command: &'static str,
    cx: &App,
) -> impl IntoElement + use<> {
    let c = ControlColours::active(cx);
    div()
        .w_full()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(rgba(c.warning))
                .child(text(reason, cx)),
        )
        .child(
            LinkButton::new(id, text(link, cx))
                .icon(icon)
                .on_click(move |_, window, cx| {
                    let _ = hikari_shell::CommandRegistry::dispatch_global(
                        command,
                        &serde_json::Value::Null,
                        Some(window),
                        cx,
                    );
                }),
        )
}

pub fn rule_line(cx: &App) -> impl IntoElement + use<> {
    let c = ControlColours::active(cx);
    div().w_full().flex_shrink_0().h(px(1.0)).bg(rgba(c.line))
}

/// The postprocessor's counts, such as "Changes 3 of 9 lines · 2 lead-in".
fn postprocessor_status(preview: &ShiftPreview, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("arg1", preview.changed as i64);
    args.set("count", preview.total as i64);
    let changes = crate::with_app_i18n(cx, |rt| rt.format("time-shift-changes-of-line-s", &args));
    let counts = &preview.counts;
    let rules = [
        ("time-shift-lead-in-994970a5", counts.lead_in),
        ("time-shift-lead-out-fc941e93", counts.lead_out),
        ("time-shift-gap-s-closed", counts.gap_closed),
        ("time-shift-overlap-s-closed", counts.overlap_closed),
        ("time-shift-snapped", counts.snapped),
    ];
    let rules = rules
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(key, count)| count_text(key, count, cx).to_string());
    std::iter::once(changes)
        .chain(rules)
        .collect::<Vec<_>>()
        .join(" · ")
        .into()
}

fn reason_text(row: &ShiftPreviewRow, cx: &App) -> SharedString {
    if !row.line.changed() {
        return text("time-shift-no-change", cx);
    }
    [
        (shift_rule::LEAD_IN, "time-shift-lead-in-fc718cc5"),
        (shift_rule::GAP_CLOSED, "time-shift-gap-closed"),
        (shift_rule::OVERLAP_CLOSED, "time-shift-overlap-closed"),
        (shift_rule::SNAPPED_START, "time-shift-snapped-start"),
        (shift_rule::LEAD_OUT, "time-shift-lead-out-ae42f2ed"),
        (shift_rule::SNAPPED_END, "time-shift-snapped-end"),
    ]
    .into_iter()
    .filter(|(rule, _)| row.line.rules & rule != 0)
    .map(|(_, key)| text(key, cx).to_string())
    .collect::<Vec<_>>()
    .join(" · ")
    .into()
}

fn change_text(before: i32, after: i32) -> String {
    if before == after {
        time_text(after)
    } else {
        format!("{} → {}", time_text(before), time_text(after))
    }
}

/// How wide the words beside a preview row's times may get, for a list `width` wide: the space
/// after the times, or a line of their own when that is too narrow.
fn words_width(times: f32, width: f32) -> f32 {
    const LEAST_BESIDE: f32 = 80.0;
    let beside = width - times - 2.0 * GAP - 1.0;
    if beside >= LEAST_BESIDE {
        beside
    } else {
        width
    }
}

fn preview_row(
    tool: ShiftTool,
    row: &ShiftPreviewRow,
    width: f32,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    const NUMBER_WIDTH: f32 = 36.0;
    let c = ControlColours::active(cx);
    let dir = program_direction(cx);
    let line = &row.line;
    let texts = [
        change_text(line.start_before, line.start),
        change_text(line.end_before, line.end),
    ];
    let times: f32 = texts
        .iter()
        .map(|text| f32::from(text_width(window, text, true, cx)))
        .sum();
    let (words, ink) = match tool {
        ShiftTool::Postprocessor => (reason_text(row, cx), c.muted),
        ShiftTool::Shift => (
            String::from_utf8_lossy(&row.text).into_owned().into(),
            c.text,
        ),
    };
    let mut spoken = FluentArgs::new();
    spoken.set("arg1", (line.row + 1) as i64);
    spoken.set("arg2", time_text(line.start_before));
    spoken.set("arg3", time_text(line.start));
    spoken.set("arg4", time_text(line.end_before));
    spoken.set("arg5", time_text(line.end));
    spoken.set("arg6", words.to_string());
    let spoken: SharedString = crate::with_app_i18n(cx, |i18n| {
        i18n.format("time-shift-line-start-to-end-to", &spoken)
            .into()
    });
    div()
        .id(("shift-preview-row", line.row))
        .role(accesskit::Role::ListItem)
        .aria_label(spoken)
        .w_full()
        .flex()
        .flex_row_for(dir)
        .items_start()
        .gap(px(GAP))
        .child(
            div()
                .w(px(NUMBER_WIDTH))
                .flex_shrink_0()
                .text_align_for(dir.flipped())
                .text_color(rgba(c.muted))
                .child((line.row + 1).to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row_for(dir)
                .flex_wrap()
                .gap(px(GAP))
                .children(texts.map(|text| div().mono_font(cx).whitespace_nowrap().child(text)))
                .child(
                    div()
                        .max_w(px(words_width(times, width - NUMBER_WIDTH - GAP)))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(rgba(ink))
                        .child(words),
                ),
        )
}

/// How far the lines move, such as "−0:00:02.00" or "+3 frames".
fn amount_text(amount: i32, by_frames: bool, cx: &App) -> String {
    let sign = if amount < 0 { "−" } else { "+" };
    let size = amount.saturating_abs();
    if by_frames {
        format!(
            "{sign}{}",
            count_text("time-shift-frame-s", size as usize, cx)
        )
    } else {
        format!("{sign}{}", time_text(size))
    }
}

/// qt-final's `ShiftPreview` without its footer, for a pane `width` wide: what a run of `tool`
/// would change, or why it can't run.
pub fn shift_preview(
    tool: ShiftTool,
    preview: &Result<ShiftPreview, SharedString>,
    by_frames: bool,
    width: f32,
    scroll: &ScrollHandle,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let c = ControlColours::active(cx);
    let dir = program_direction(cx);
    let (status, ink) = match preview {
        Err(problem) => (problem.clone(), c.danger),
        Ok(preview) if preview.changed == 0 => (text("time-shift-no-line-changes", cx), c.text),
        Ok(preview) => {
            let status = match tool {
                ShiftTool::Postprocessor => postprocessor_status(preview, cx),
                ShiftTool::Shift => count_text("time-shift-changes-line-s", preview.changed, cx),
            };
            (status, c.text)
        }
    };
    let preview = preview.as_ref().ok();
    let amount = preview
        .filter(|p| tool == ShiftTool::Shift && p.changed > 0 && p.amount != 0)
        .map(|p| {
            div()
                .flex_shrink_0()
                .text_color(rgba(c.muted))
                .child(amount_text(p.amount, by_frames, cx))
        });
    let rows: Vec<_> = preview
        .into_iter()
        .flat_map(|p| &p.rows)
        .map(|row| preview_row(tool, row, width - 2.0 * GAP, window, cx))
        .collect();
    let fills_pane = tool == ShiftTool::Postprocessor || !rows.is_empty();
    let more = preview.filter(|p| p.more > 0).map(|p| {
        div().m(px(GAP)).text_color(rgba(c.muted)).child(count_text(
            "time-shift-more-line-s-change",
            p.more,
            cx,
        ))
    });
    div()
        .when(fills_pane, |pane| pane.flex_1().min_h_0())
        .flex()
        .flex_col()
        .child(rule_line(cx))
        .child(
            div()
                .m(px(GAP))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(GAP))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgba(ink))
                        .child(status),
                )
                .children(amount),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .mx(px(GAP))
                .flex()
                .child(
                    div()
                        .id("shift-preview-rows")
                        .role(accesskit::Role::List)
                        .aria_label(text("time-shift-preview", cx))
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .children(rows),
                )
                .child(beside_scrolled(
                    ScrollBar::vertical("shift-preview-bar", scroll),
                    dir,
                )),
        )
        .children(more)
}

/// `bar` over the far edge of the scrolled element it shares a relative parent with.
pub fn beside_scrolled(bar: ScrollBar, dir: LayoutDirection) -> impl IntoElement {
    let edge = div().absolute().top_0().bottom_0();
    let edge = if dir.is_rtl() {
        edge.left_0()
    } else {
        edge.right_0()
    };
    edge.child(bar)
}

/// Keeps `width` at the width of the element this is put in, and draws again when it changes.
pub fn measure_width<V: 'static>(
    width: &Rc<Cell<f32>>,
    cx: &mut Context<V>,
) -> impl IntoElement + use<V> {
    let (width, view) = (width.clone(), cx.entity().downgrade());
    canvas(
        move |bounds, window, _| {
            let now = f32::from(bounds.size.width);
            if width.replace(now) != now {
                window.on_next_frame(move |_, cx| {
                    let _ = view.update(cx, |_, cx| cx.notify());
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::words_width;

    #[test]
    fn words_go_beside_the_times_only_with_room_for_them() {
        assert_eq!(words_width(340.0, 260.0), 260.0);
        assert_eq!(words_width(340.0, 436.0), 436.0);
        assert_eq!(words_width(340.0, 437.0), 80.0);
        assert_eq!(words_width(340.0, 700.0), 343.0);
    }
}
