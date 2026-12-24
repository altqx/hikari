use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Point, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TextRun, Window, accesskit, canvas,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::{
    ClashAction as TierClash, ClashChoice, SettingValue, Tier, WindowId, ids as setting_ids,
    other_tier, remember_save_tier, remembered_save_tier,
};
use hikari_shell::controls::{
    Button, ComboBox, ControlColours, SpinBox, TextField as ShellTextField, TierChip, TierSaveMenu,
    TierTransfer, ToolButton, body_text, rgba, tier_transfer_menu,
};
use hikari_shell::{
    ClashAction, ClashReviewSpec, ClashRow, DialogButton, DialogButtonLook, DialogButtonRole,
    DialogSpec, I18nEntity, SettingsHandle, ShowFocusedContextMenu, dialog_host_for,
    dialog_text_size, open_clash_review, show_context_menu, show_dialog,
};
use hikari_theme::{HikariTheme, IconBridge};

use super::saved::{LayoutSource, SavedLayoutRow, same_name};
use super::{
    current_saved_layout, delete_saved_layout, dock, i18n, ids, in_shell_window, is_locked,
    move_panel_to_placement, panel_entries, panel_size, rename_saved_layout, resize_panel_to,
    save_layout_as, saved_layout_clash, saved_layout_in, saved_layout_problem, saved_layout_rows,
    shell_of, transfer_saved_layout,
};

const LABEL_WIDTH: f32 = 56.0;
const FIELD_WIDTH: f32 = 260.0;
const ROW_SPACING: f32 = 8.0;
const NOTE_SPACING: f32 = 6.0;
const NOTE_ICON: f32 = 14.0;
const MANAGE_LIST_WIDTH: f32 = 332.0;
const MANAGE_LIST_HEIGHT: f32 = 200.0;
const PLACEMENT_ROW_WIDTH: f32 = 356.0;
const PLACEMENT_KIND_WIDTH: f32 = 130.0;
const SPIN_WIDTH: f32 = 110.0;
const BUTTON_DEFAULT_MIN_WIDTH: f32 = 80.0;
const BUTTON_HORIZONTAL_CHROME: f32 = 26.0;
const LAYOUTS_LIST: &str = "layouts";
const SAVE_DIALOG_ID: &str = "saveLayout";
const MANAGE_DIALOG_ID: &str = "manageLayouts";
const CLASHES_DIALOG_ID: &str = "layoutClashes";
const DELETE_DIALOG_ID: &str = "deleteLayout";
const MOVE_DIALOG_ID: &str = "movePanel";

const PLACEMENT_KIND_KEYS: [&str; 8] = [
    "workspace-tab-with",
    "workspace-left-of",
    "workspace-above",
    "workspace-right-of",
    "workspace-below",
    "workspace-float",
    "workspace-left-side-bar",
    "workspace-right-side-bar",
];

struct TextField(Entity<InputState>);

impl TextField {
    fn new(text: &str, window: &mut Window, cx: &mut App) -> Self {
        let text = SharedString::from(text.to_owned());
        Self(cx.new(|cx| InputState::new(window, cx).default_value(text)))
    }

    fn text(&self, cx: &App) -> String {
        self.0.read(cx).value().to_string()
    }

    fn select_all(&self, window: &mut Window, cx: &mut App) {
        self.0.update(cx, |state, cx| {
            state.select_all(window, cx);
        });
    }

    fn focus_all(&self, window: &mut Window, cx: &mut App) {
        self.0.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus_handle(cx)
    }

    fn state(&self) -> &Entity<InputState> {
        &self.0
    }

    fn element(&self, id: &'static str, label: SharedString, error: bool) -> impl IntoElement {
        ShellTextField::new(id, &self.0)
            .aria_label(label)
            .error(error)
    }
}

fn save_tier_rows(cx: &App) -> Vec<String> {
    cx.try_global::<SettingsHandle>()
        .map(|handle| {
            handle
                .0
                .read(cx)
                .list(setting_ids::WORKSPACE_SAVE_TIERS, WindowId(0))
        })
        .unwrap_or_default()
}

fn remembered_tier(cx: &App) -> Tier {
    remembered_save_tier(&save_tier_rows(cx), LAYOUTS_LIST).unwrap_or(Tier::Project)
}

fn remember_tier(tier: Tier, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let rows = remember_save_tier(save_tier_rows(cx), LAYOUTS_LIST, tier);
    let _ = settings.update(cx, |s, cx| {
        s.set(
            setting_ids::WORKSPACE_SAVE_TIERS,
            SettingValue::List(rows),
            cx,
        )
    });
}

fn format_arg1(i18n: &I18nEntity, key: &str, arg1: impl Into<String>) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(arg1.into()));
    i18n.runtime().format(key, &args)
}

fn label_width(text: &str, weight: FontWeight, window: &Window, cx: &App) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut font = window.text_style().font();
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        ..Default::default()
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        body_text(cx),
        &[run],
        None,
    );
    f32::from(line.width).ceil()
}

pub(crate) fn open_save_layout(window: &mut Window, cx: &mut App) {
    let Some((shell, i18n)) = shell_of(window, cx).zip(i18n(cx)) else {
        return;
    };
    let current = current_saved_layout(shell, cx).unwrap_or_default();
    let accept_min_width = {
        let i18n_read = i18n.read(cx);
        let save_w = label_width(
            &i18n_read.get("workspace-save"),
            FontWeight::SEMIBOLD,
            window,
            cx,
        );
        let replace_w = label_width(
            &i18n_read.get("workspace-replace"),
            FontWeight::SEMIBOLD,
            window,
            cx,
        );
        (save_w.max(replace_w) + BUTTON_HORIZONTAL_CHROME).max(BUTTON_DEFAULT_MIN_WIDTH)
    };
    let body = cx.new(|cx| SaveLayoutBody::new(shell, i18n.clone(), &current, window, cx));
    let focus = body.read(cx).focus_handle(cx);
    let win_id = window.window_handle().window_id();
    cx.subscribe(&body, move |_, _: &SaveLayoutEvent, cx| {
        if let Some(host) = dialog_host_for(win_id, cx)
            && host.read(cx).top_id() == Some(SAVE_DIALOG_ID)
        {
            host.update(cx, |host, cx| {
                host.choose(Some("save"), cx);
            });
        }
    })
    .detach();

    let body_for_state = body.clone();
    let i18n_for_state = i18n.clone();
    let body_for_close = body.clone();
    let spec = DialogSpec::new(SAVE_DIALOG_ID, "workspace-save-layout-as-24052662")
        .body(body)
        .buttons(vec![
            DialogButton {
                id: Cow::Borrowed("save"),
                label_ftl: Cow::Borrowed("workspace-save"),
                role: DialogButtonRole::Primary,
            },
            DialogButton {
                id: Cow::Borrowed("cancel"),
                label_ftl: Cow::Borrowed("workspace-cancel"),
                role: DialogButtonRole::Cancel,
            },
        ])
        .button_min_width("save", accept_min_width)
        .button_state(move |id, cx| {
            if id != "save" {
                return None;
            }
            let body = body_for_state.read(cx);
            let label = SharedString::from(
                i18n_for_state
                    .read(cx)
                    .get(body.accept_label_ftl(cx))
                    .into_owned(),
            );
            Some(DialogButtonLook {
                label: Some(label),
                enabled: body.problem(cx).is_none(),
            })
        })
        .default_button("save")
        .initial_focus(focus)
        .on_close(move |button, cx| {
            if button == Some("save") {
                body_for_close.update(cx, |body, cx| body.accept(cx));
            }
        });
    show_dialog(window, cx, spec);
}

enum SaveLayoutEvent {
    Accept,
}

struct SaveLayoutBody {
    shell: WindowId,
    i18n: Entity<I18nEntity>,
    name: TextField,
    tier: Tier,
    tier_menu_open: bool,
    tier_bounds: Option<Bounds<Pixels>>,
}

impl EventEmitter<SaveLayoutEvent> for SaveLayoutBody {}

impl SaveLayoutBody {
    fn new(
        shell: WindowId,
        i18n: Entity<I18nEntity>,
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = TextField::new(current, window, cx);
        cx.subscribe(
            name.state(),
            |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    cx.notify();
                    cx.refresh_windows();
                }
                InputEvent::PressEnter { .. } if this.problem(cx).is_none() => {
                    cx.emit(SaveLayoutEvent::Accept);
                }
                _ => {}
            },
        )
        .detach();
        name.select_all(window, cx);
        Self {
            shell,
            i18n,
            name,
            tier: remembered_tier(cx),
            tier_menu_open: false,
            tier_bounds: None,
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }

    fn problem(&self, cx: &App) -> Option<String> {
        saved_layout_problem(self.shell, &self.name.text(cx), "", cx)
    }

    fn existing(&self, cx: &App) -> Option<String> {
        saved_layout_in(self.shell, self.tier, &self.name.text(cx), cx)
    }

    fn accept_label_ftl(&self, cx: &App) -> &'static str {
        if self.existing(cx).is_some() {
            "workspace-replace"
        } else {
            "workspace-save"
        }
    }

    fn set_tier(&mut self, tier: Tier, cx: &mut Context<Self>) {
        self.tier = tier;
        self.tier_menu_open = false;
        remember_tier(tier, cx);
        cx.notify();
        cx.refresh_windows();
    }

    fn accept(&self, cx: &mut App) -> bool {
        let name = self.name.text(cx);
        save_layout_as(self.shell, &name, self.tier, cx)
    }

    fn note(&self, cx: &App) -> Option<(String, bool)> {
        if self.name.text(cx).trim().is_empty() {
            return None;
        }
        if let Some(problem) = self.problem(cx) {
            return Some((problem, true));
        }
        let existing = self.existing(cx)?;
        let text = format_arg1(
            self.i18n.read(cx),
            "workspace-saving-replaces-the-layout",
            existing,
        );
        Some((text, false))
    }
}

impl Render for SaveLayoutBody {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let i18n = self.i18n.read(cx);
        let label = |id: &str| SharedString::from(i18n.get(id).into_owned());
        let name_label = label("workspace-name");
        let save_to = label("workspace-save-to");
        let tier_text = match self.tier {
            Tier::Project => label("workspace-this-project"),
            Tier::Mine => label("workspace-yours"),
        };
        let where_to_save = label("workspace-where-to-save");
        let has_project = saved_layout_rows(self.shell, cx).1;
        let roles = HikariTheme::try_global(cx).map(|t| &t.resolved.roles);
        let text = roles.map(|r| r.text());
        let danger = roles.map(|r| r.danger());
        let accent = roles.map(|r| r.accent());
        let note = self.note(cx);
        let has_problem = note.as_ref().is_some_and(|(_, is_problem)| *is_problem);
        let note_icon = note.as_ref().and_then(|(_, is_problem)| {
            let (role, colour, accent) = if *is_problem {
                ("notice-error", danger?, danger?)
            } else {
                ("notice-info", text?, accent?)
            };
            IconBridge::try_global(cx)?.icon_element(
                role,
                px(NOTE_ICON),
                colour,
                accent,
                false,
                window,
            )
        });
        let tier_icon = match self.tier {
            Tier::Project => "project",
            Tier::Mine => "mine",
        };
        let entity = cx.entity();
        let recorder = entity.clone();

        let row = |label_text: SharedString| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(ROW_SPACING))
                .child(div().w(px(LABEL_WIDTH)).child(label_text))
        };
        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(ROW_SPACING))
            .child(
                row(name_label.clone()).child(div().w(px(FIELD_WIDTH)).child(self.name.element(
                    "save-layout-name",
                    name_label,
                    has_problem,
                ))),
            )
            .when(has_project, |d| {
                let toggle = entity.clone();
                d.child(
                    row(save_to).child(
                        div()
                            .relative()
                            .child(
                                Button::new("save-layout-tier", tier_text)
                                    .icon(tier_icon)
                                    .tooltip(where_to_save)
                                    .on_click(move |_, _, cx| {
                                        toggle.update(cx, |this, cx| {
                                            this.tier_menu_open = !this.tier_menu_open;
                                            cx.notify();
                                        });
                                    }),
                            )
                            .child(
                                canvas(
                                    move |bounds, _, cx| {
                                        recorder.update(cx, |this, _| {
                                            this.tier_bounds = Some(bounds);
                                        });
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    ),
                )
            })
            .when_some(note, |d, (message, is_problem)| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(NOTE_SPACING))
                        .ml(px(LABEL_WIDTH + ROW_SPACING))
                        .max_w(px(FIELD_WIDTH))
                        .children(note_icon.map(|icon| div().mt(px(2.0)).child(icon)))
                        .child(
                            div()
                                .id("save-layout-note")
                                .flex_1()
                                .role(accesskit::Role::Alert)
                                .when_some(if is_problem { danger } else { text }, |d, colour| {
                                    d.text_color(colour.to_hsla())
                                })
                                .child(message),
                        ),
                )
            });

        if has_project
            && self.tier_menu_open
            && let Some(anchor) = self.tier_bounds
        {
            let on_pick = entity.clone();
            root = root.child(
                TierSaveMenu::new(
                    "save-layout-tier-menu",
                    anchor,
                    &self.i18n,
                    self.tier,
                    move |_, cx| {
                        entity.update(cx, |this, cx| {
                            this.tier_menu_open = false;
                            cx.notify();
                        });
                    },
                )
                .on_tier_change(move |tier, _, cx| {
                    on_pick.update(cx, |this, cx| this.set_tier(tier, cx));
                }),
            );
        }
        root
    }
}

pub(crate) fn open_manage_layouts(window: &mut Window, cx: &mut App) {
    let Some((shell, i18n)) = shell_of(window, cx).zip(i18n(cx)) else {
        return;
    };
    if saved_layout_rows(shell, cx).0.is_empty() {
        return;
    }
    let body = cx.new(|cx| ManageLayoutsBody::new(shell, i18n, cx));
    let focus = body.read(cx).list_focus.clone();
    let spec = DialogSpec::new(MANAGE_DIALOG_ID, "workspace-manage-layouts")
        .body(body)
        .buttons(vec![DialogButton {
            id: Cow::Borrowed("close"),
            label_ftl: Cow::Borrowed("workspace-close"),
            role: DialogButtonRole::Primary,
        }])
        .default_button("close")
        .initial_focus(focus);
    show_dialog(window, cx, spec);
}

struct ManageLayoutsBody {
    shell: WindowId,
    i18n: Entity<I18nEntity>,
    list_focus: FocusHandle,
    scroll: ScrollHandle,
    current_index: Option<usize>,
    renaming: bool,
    rename_field: Option<TextField>,
    rename_sub: Option<Subscription>,
    row_bounds: DrawnBounds,
    more_bounds: DrawnBounds,
}

type DrawnBounds = Rc<Cell<Bounds<Pixels>>>;

fn record_bounds(drawn: &DrawnBounds) -> impl IntoElement {
    let drawn = drawn.clone();
    canvas(move |bounds, _, _| drawn.set(bounds), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

impl ManageLayoutsBody {
    fn new(shell: WindowId, i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        let rows = saved_layout_rows(shell, cx).0;
        let current = current_saved_layout(shell, cx);
        let current_index = if rows.is_empty() {
            None
        } else {
            let found = current.as_deref().and_then(|name| {
                rows.iter()
                    .position(|row| !row.hidden && same_name(&row.name, name))
            });
            Some(found.unwrap_or(0))
        };
        Self {
            shell,
            i18n,
            list_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            current_index,
            renaming: false,
            rename_field: None,
            rename_sub: None,
            row_bounds: DrawnBounds::default(),
            more_bounds: DrawnBounds::default(),
        }
    }

    fn selected_row(&self, cx: &App) -> Option<SavedLayoutRow> {
        let rows = saved_layout_rows(self.shell, cx).0;
        let index = self.current_index?;
        rows.get(index).cloned()
    }

    fn problem(&self, cx: &App) -> Option<String> {
        if !self.renaming {
            return None;
        }
        let current = self.selected_row(cx)?;
        let field = self.rename_field.as_ref()?;
        saved_layout_problem(self.shell, &field.text(cx), &current.name, cx)
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let len = saved_layout_rows(self.shell, cx).0.len();
        if len == 0 {
            self.current_index = None;
        } else {
            let next = index.min(len - 1);
            if self.current_index != Some(next) {
                self.renaming = false;
                self.rename_field = None;
                self.rename_sub = None;
            }
            self.current_index = Some(next);
            self.scroll.scroll_to_item(next);
        }
        cx.notify();
        cx.refresh_windows();
    }

    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.selected_row(cx) else {
            return;
        };
        if !current.can_change() {
            return;
        }
        let field = TextField::new(&current.name, window, cx);
        let sub = cx.subscribe_in(
            field.state(),
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    cx.notify();
                    cx.refresh_windows();
                }
                InputEvent::PressEnter { .. } => this.commit_rename(window, cx),
                _ => {}
            },
        );
        field.focus_all(window, cx);
        self.renaming = true;
        self.rename_field = Some(field);
        self.rename_sub = Some(sub);
        cx.notify();
        cx.refresh_windows();
    }

    fn end_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = false;
        self.rename_field = None;
        self.rename_sub = None;
        window.focus(&self.list_focus, cx);
        cx.notify();
        cx.refresh_windows();
    }

    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.selected_row(cx) else {
            return;
        };
        if self.problem(cx).is_some() {
            return;
        }
        let Some(new_name) = self
            .rename_field
            .as_ref()
            .map(|field| field.text(cx).trim().to_owned())
        else {
            return;
        };
        let Some(tier) = current.tier() else {
            return;
        };
        let from = current.name;
        self.end_rename(window, cx);
        if new_name != from && rename_saved_layout(self.shell, tier, &from, &new_name, cx) {
            let rows = saved_layout_rows(self.shell, cx).0;
            self.current_index = rows
                .iter()
                .position(|row| row.tier() == Some(tier) && row.name == new_name)
                .or(self.current_index);
            cx.notify();
            cx.refresh_windows();
        }
    }

    fn open_tier_menu(
        &self,
        at: Point<Pixels>,
        below: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.selected_row(cx).filter(|_| !self.renaming) else {
            return;
        };
        if !saved_layout_rows(self.shell, cx).1 {
            return;
        }
        let Some(tier) = row.tier() else {
            return;
        };
        let entity = cx.entity().downgrade();
        let menu = tier_transfer_menu(tier, true, at, &self.i18n, cx, move |choice, window, cx| {
            let _ = entity.update(cx, |this, cx| this.transfer(&row, choice, window, cx));
        });
        let menu = match below {
            Some(bounds) => menu.below(bounds),
            None => menu,
        };
        cx.defer_in(window, move |_, window, cx| {
            show_context_menu(window, cx, menu);
        });
    }

    fn transfer(
        &mut self,
        row: &SavedLayoutRow,
        choice: TierTransfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moves = choice == TierTransfer::Move;
        let Some(tier) = row.tier() else {
            return;
        };
        let name = row.name.clone();
        let Some(suggestion) = saved_layout_clash(self.shell, tier, &name, cx) else {
            self.send(tier, &name, moves, &ClashChoice::default(), cx);
            return;
        };
        let i18n = self.i18n.read(cx);
        let word = |id: &str| SharedString::from(i18n.get(id).into_owned());
        let (title, accept) = if moves {
            (word("workspace-move-layout"), word("workspace-move"))
        } else {
            (word("workspace-copy-layout"), word("workspace-copy"))
        };
        let question = match tier {
            Tier::Mine => "workspace-the-project-already-has-a",
            Tier::Project => "workspace-you-already-have-a-layout",
        };
        let text = format_arg1(i18n, question, name.clone());
        let clash = ClashRow {
            name: name.clone().into(),
            suggestion: suggestion.into(),
            ..ClashRow::default()
        };
        let mut spec = ClashReviewSpec::new(CLASHES_DIALOG_ID, title, text, vec![clash]);
        spec.allow_commas = true;
        spec.accept_text = Some(Rc::new(move |_| accept.clone()));
        let shell = self.shell;
        spec.name_taken = Some(Rc::new(move |wanted, _, cx| {
            let rows = saved_layout_rows(shell, cx).0;
            rows.iter()
                .any(|row| row.tier() == Some(other_tier(tier)) && same_name(&row.name, wanted))
        }));
        let entity = cx.entity().downgrade();
        open_clash_review(
            spec,
            self.i18n.clone(),
            window,
            cx,
            move |answers, _, cx| {
                let Some(answer) = answers.and_then(|answers| answers.into_iter().next()) else {
                    return;
                };
                let choice = ClashChoice {
                    action: match answer.action {
                        ClashAction::Replace => TierClash::Replace,
                        ClashAction::Rename => TierClash::Rename,
                        ClashAction::Merge | ClashAction::Skip => TierClash::Skip,
                    },
                    new_name: answer.new_name,
                };
                let _ = entity.update(cx, |this, cx| this.send(tier, &name, moves, &choice, cx));
            },
        );
    }

    fn send(
        &mut self,
        tier: Tier,
        name: &str,
        moves: bool,
        choice: &ClashChoice,
        cx: &mut Context<Self>,
    ) {
        if let Some(landed) = transfer_saved_layout(self.shell, tier, name, moves, choice, cx) {
            let rows = saved_layout_rows(self.shell, cx).0;
            if let Some(index) = rows
                .iter()
                .position(|row| row.tier() == Some(other_tier(tier)) && row.name == landed)
            {
                self.select(index, cx);
            }
        }
        cx.notify();
        cx.refresh_windows();
    }

    fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.selected_row(cx) else {
            return;
        };
        let Some(tier) = current.tier().filter(|_| current.can_change()) else {
            return;
        };
        let name = current.name;
        let message = {
            let i18n = self.i18n.read(cx);
            let question = format_arg1(i18n, "workspace-delete-the-layout", name.clone());
            let detail = i18n.get("workspace-tabs-that-use-it-keep");
            SharedString::from(format!("{question}\n{detail}"))
        };
        let entity = cx.entity().downgrade();
        let dialog_win = window.window_handle().window_id();
        let spec = DialogSpec::new(DELETE_DIALOG_ID, "workspace-delete-layout")
            .message(message)
            .buttons(vec![
                DialogButton {
                    id: Cow::Borrowed("delete"),
                    label_ftl: Cow::Borrowed("workspace-delete"),
                    role: DialogButtonRole::Danger,
                },
                DialogButton {
                    id: Cow::Borrowed("cancel"),
                    label_ftl: Cow::Borrowed("workspace-cancel"),
                    role: DialogButtonRole::Cancel,
                },
            ])
            .default_button("cancel")
            .on_close(move |button, cx| {
                if button == Some("delete") {
                    let _ = entity.update(cx, |this, cx| {
                        this.remove_row(tier, &name, dialog_win, cx);
                    });
                }
            });
        show_dialog(window, cx, spec);
    }

    fn remove_row(
        &mut self,
        tier: Tier,
        name: &str,
        dialog_win: gpui::WindowId,
        cx: &mut Context<Self>,
    ) {
        let rows = saved_layout_rows(self.shell, cx).0;
        let Some(at) = rows
            .iter()
            .position(|row| row.tier() == Some(tier) && row.name == name)
        else {
            return;
        };
        if !delete_saved_layout(self.shell, tier, name, cx) {
            return;
        }
        let remaining = saved_layout_rows(self.shell, cx).0;
        if remaining.is_empty() {
            self.current_index = None;
            if let Some(host) = dialog_host_for(dialog_win, cx)
                && host.read(cx).top_id() == Some(MANAGE_DIALOG_ID)
            {
                host.update(cx, |host, cx| {
                    host.choose(Some("close"), cx);
                });
            }
        } else {
            self.current_index = Some(at.min(remaining.len() - 1));
        }
        cx.notify();
        cx.refresh_windows();
    }
}

impl Render for ManageLayoutsBody {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (rows, has_project) = saved_layout_rows(self.shell, cx);
        let grouped = has_project || rows.iter().any(|row| row.tier().is_none());
        let c = ControlColours::active(cx);
        let i18n = self.i18n.read(cx);
        let list_label = SharedString::from(i18n.get("workspace-saved-layouts").into_owned());
        let project_header = SharedString::from(i18n.get("workspace-this-project").into_owned());
        let yours_header = SharedString::from(i18n.get("workspace-yours").into_owned());
        let hidden_note = SharedString::from(
            i18n.get("workspace-hidden-by-the-project-s-7919a9ee")
                .into_owned(),
        );
        let more_label = SharedString::from(i18n.get("workspace-more-options").into_owned());
        let rename_label = SharedString::from(i18n.get("workspace-rename").into_owned());
        let rename_tip = SharedString::from(format!("{rename_label} (F2)"));
        let delete_label = SharedString::from(i18n.get("workspace-delete").into_owned());
        let name_label = SharedString::from(i18n.get("workspace-name").into_owned());
        let problem = self.problem(cx);

        let mut list = div()
            .id("manage-layouts-list")
            .track_focus(&self.list_focus)
            .track_scroll(&self.scroll)
            .role(accesskit::Role::ListBox)
            .aria_label(list_label)
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &ShowFocusedContextMenu, window, cx| {
                let row = this.row_bounds.get();
                this.open_tier_menu(row.origin, Some(row), window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.renaming || event.keystroke.modifiers.modified() {
                    return;
                }
                let len = saved_layout_rows(this.shell, cx).0.len();
                if len == 0 {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "up" => {
                        let next = this.current_index.unwrap_or(0).saturating_sub(1);
                        this.select(next, cx);
                    }
                    "down" => {
                        let next = this.current_index.map_or(0, |ix| (ix + 1).min(len - 1));
                        this.select(next, cx);
                    }
                    "home" => this.select(0, cx),
                    "end" => this.select(len - 1, cx),
                    "f2" => this.start_rename(window, cx),
                    "delete" => this.ask_delete(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }));

        for (index, row) in rows.iter().enumerate() {
            if grouped && (index == 0 || rows[index - 1].source != row.source) {
                let header = match &row.source {
                    LayoutSource::Tier(Tier::Project) => project_header.clone(),
                    LayoutSource::Tier(Tier::Mine) => yours_header.clone(),
                    LayoutSource::Plugin(plugin) => SharedString::from(plugin.clone()),
                };
                list = list.child(
                    div()
                        .pl(px(8.0))
                        .pt(px(6.0))
                        .pb(px(2.0))
                        .text_size(dialog_text_size(11.0, cx))
                        .text_color(rgba(c.muted))
                        .child(header),
                );
            }
            let selected = self.current_index == Some(index);
            let editing = selected && self.renaming;
            let i18n = self.i18n.read(cx);
            let problem_text = row.problem.map(|id| i18n.get(id).into_owned());
            let row_aria = SharedString::from(if row.hidden {
                format_arg1(
                    i18n,
                    "workspace-hidden-by-the-project-s-8f556a28",
                    row.name.clone(),
                )
            } else if problem_text.is_some() {
                format_arg1(i18n, "workspace-cannot-be-used-a9ca0735", row.name.clone())
            } else {
                row.name.clone()
            });
            let note = if row.hidden {
                Some(hidden_note.clone())
            } else if let Some(problem) = &problem_text {
                let text = format_arg1(i18n, "workspace-cannot-be-used-a802490b", problem.clone());
                Some(SharedString::from(text))
            } else if selected && row.tier().is_none() {
                let text = i18n.get("workspace-comes-with-a-plugin-so").into_owned();
                Some(SharedString::from(text))
            } else {
                None
            };
            let mut item = div()
                .id(("manage-layout-row", index))
                .role(accesskit::Role::ListBoxOption)
                .aria_label(row_aria)
                .when_some(problem_text, |item, text| item.aria_description(text))
                .aria_selected(selected)
                .relative()
                .flex_shrink_0()
                .w_full()
                .h(px(if note.is_some() { 44.0 } else { 32.0 }))
                .px(px(8.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .when(selected && self.list_focus.is_focused(window), |d| {
                    d.aria_active_descendant()
                })
                .when(selected, |d| d.bg(rgba(c.select)))
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        this.select(index, cx);
                        if event.click_count() >= 2 {
                            this.start_rename(window, cx);
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.select(index, cx);
                        this.open_tier_menu(event.position, None, window, cx);
                    }),
                );
            if selected {
                item = item.child(record_bounds(&self.row_bounds)).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.0))
                        .bg(rgba(c.accent)),
                );
            }
            if editing && let Some(field) = &self.rename_field {
                let has_problem = problem.is_some();
                item = item.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape"
                                && !event.keystroke.modifiers.modified()
                            {
                                this.end_rename(window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(field.element(
                            "manage-layouts-name",
                            name_label.clone(),
                            has_problem,
                        )),
                );
            } else {
                let mut text_col = div().flex_1().min_w_0().flex().flex_col().child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(rgba(if row.can_apply() { c.text } else { c.muted }))
                        .child(row.name.clone()),
                );
                if let Some(note) = note {
                    text_col = text_col.child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(dialog_text_size(12.0, cx))
                            .text_color(rgba(c.muted))
                            .child(note),
                    );
                }
                item = item.child(text_col);
                if let Some(tier) = row.tier().filter(|_| has_project) {
                    item = item.child(
                        TierChip::new(("manage-layout-tier", index), &self.i18n, tier)
                            .disabled(row.hidden),
                    );
                }
                if selected && has_project && row.tier().is_some() {
                    let more =
                        ToolButton::new("manage-layouts-more", "panel-menu", more_label.clone())
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                let button = this.more_bounds.get();
                                this.open_tier_menu(button.origin, Some(button), window, cx);
                            }));
                    item = item.child(
                        div()
                            .relative()
                            .flex_shrink_0()
                            .child(more)
                            .child(record_bounds(&self.more_bounds)),
                    );
                }
                if selected && row.can_change() {
                    item = item
                        .child(
                            ToolButton::new("manage-layouts-rename", "edit", rename_tip.clone())
                                .no_focus()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.start_rename(window, cx);
                                })),
                        )
                        .child(
                            ToolButton::new(
                                "manage-layouts-delete",
                                "delete",
                                delete_label.clone(),
                            )
                            .no_focus()
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.ask_delete(window, cx);
                                },
                            )),
                        );
                }
            }
            list = list.child(item);
        }

        div()
            .flex()
            .flex_col()
            .gap(px(ROW_SPACING))
            .child(
                div()
                    .w(px(MANAGE_LIST_WIDTH))
                    .h(px(MANAGE_LIST_HEIGHT))
                    .p(px(1.0))
                    .bg(rgba(c.field))
                    .border_1()
                    .border_color(rgba(c.line))
                    .child(list),
            )
            .when_some(problem, |d, message| {
                d.child(
                    div()
                        .id("manage-layouts-problem")
                        .role(accesskit::Role::Alert)
                        .max_w(px(MANAGE_LIST_WIDTH))
                        .text_color(rgba(c.danger))
                        .child(message),
                )
            })
    }
}

pub(crate) fn open_move_panel(initial_panel: Option<String>, window: &mut Window, cx: &mut App) {
    let Some((shell, i18n)) = shell_of(window, cx).zip(i18n(cx)) else {
        return;
    };
    if is_locked(shell, cx) {
        return;
    }
    let body = cx.new(|cx| MovePanelBody::new(shell, i18n, initial_panel.as_deref(), window, cx));
    let focus = body.read(cx).panel_focus.clone();
    let spec = DialogSpec::new(MOVE_DIALOG_ID, "workspace-move-panel-84554fd4")
        .body(body)
        .buttons(vec![DialogButton {
            id: Cow::Borrowed("close"),
            label_ftl: Cow::Borrowed("workspace-close"),
            role: DialogButtonRole::Primary,
        }])
        .default_button("close")
        .initial_focus(focus);
    show_dialog(window, cx, spec);
}

struct MovePanelBody {
    shell: WindowId,
    i18n: Entity<I18nEntity>,
    panels: Vec<(String, SharedString)>,
    panel_index: usize,
    kind_index: usize,
    target_index: usize,
    panel_focus: FocusHandle,
    width: Entity<SpinBox>,
    height: Entity<SpinBox>,
}

impl MovePanelBody {
    fn new(
        shell: WindowId,
        i18n: Entity<I18nEntity>,
        initial_panel: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let panels = panel_entries(shell, cx);
        let panel_index = initial_panel
            .and_then(|name| panels.iter().position(|(id, _)| id == name))
            .unwrap_or(0);
        let target_index = panels
            .iter()
            .position(|(id, _)| id == ids::GRID)
            .unwrap_or(0);
        let (w, h) = panels
            .get(panel_index)
            .and_then(|(name, _)| dock(shell, cx).map(|d| panel_size(&d, name, cx)))
            .unwrap_or((0, 0));
        let name = |key| i18n.read(cx).get(key).into_owned();
        let (width_name, height_name) = (name("workspace-width"), name("workspace-height"));
        let width = cx.new(|cx| {
            let mut spin = SpinBox::new(w, 0, 10_000, window, cx);
            spin.set_step(10);
            spin.set_aria_label(width_name, cx);
            spin
        });
        let height = cx.new(|cx| {
            let mut spin = SpinBox::new(h, 0, 10_000, window, cx);
            spin.set_step(10);
            spin.set_aria_label(height_name, cx);
            spin
        });
        Self {
            shell,
            i18n,
            panels,
            panel_index,
            kind_index: 0,
            target_index,
            panel_focus: cx.focus_handle().tab_stop(true),
            width,
            height,
        }
    }

    fn selected_panel(&self) -> Option<&str> {
        self.panels.get(self.panel_index).map(|(id, _)| id.as_str())
    }

    fn selected_target(&self) -> Option<&str> {
        self.panels
            .get(self.target_index)
            .map(|(id, _)| id.as_str())
    }

    fn refresh_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h) = self
            .selected_panel()
            .and_then(|name| dock(self.shell, cx).map(|d| panel_size(&d, name, cx)))
            .unwrap_or((0, 0));
        self.width
            .update(cx, |spin, cx| spin.set_value(w, window, cx));
        self.height
            .update(cx, |spin, cx| spin.set_value(h, window, cx));
        cx.notify();
    }

    fn apply_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.selected_panel().map(str::to_owned) else {
            return;
        };
        let kind = self.kind_index;
        let target = self.selected_target().map(str::to_owned);
        let dialog_win = window.window_handle();
        let body = cx.entity().downgrade();
        in_shell_window(self.shell, cx, move |dock, main_win, cx| {
            move_panel_to_placement(dock, &panel, kind, target.as_deref(), main_win, cx);
            cx.defer(move |cx| {
                let _ = dialog_win.update(cx, |_, win, cx| {
                    let _ = body.update(cx, |this, cx| this.refresh_size(win, cx));
                });
            });
        });
    }

    fn apply_resize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.selected_panel().map(str::to_owned) else {
            return;
        };
        self.width.update(cx, |spin, cx| spin.commit(window, cx));
        self.height.update(cx, |spin, cx| spin.commit(window, cx));
        let width = self.width.read(cx).value();
        let height = self.height.read(cx).value();
        let dialog_win = window.window_handle();
        let body = cx.entity().downgrade();
        in_shell_window(self.shell, cx, move |dock, main_win, cx| {
            resize_panel_to(dock, &panel, width, height, main_win, cx);
            cx.defer(move |cx| {
                let _ = dialog_win.update(cx, |_, win, cx| {
                    let _ = body.update(cx, |this, cx| this.refresh_size(win, cx));
                });
            });
        });
    }
}

impl Render for MovePanelBody {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let i18n = self.i18n.read(cx);
        let label = |id: &str| SharedString::from(i18n.get(id).into_owned());
        let panel_titles: Vec<SharedString> =
            self.panels.iter().map(|(_, title)| title.clone()).collect();
        let kinds: Vec<SharedString> = PLACEMENT_KIND_KEYS.iter().map(|k| label(k)).collect();
        let needs_target = self.kind_index < 5;
        let locked = is_locked(self.shell, cx);
        let entity = cx.entity();

        let panel_select = entity.clone();
        let kind_select = entity.clone();
        let target_select = entity.clone();
        let move_click = entity.clone();
        let resize_click = entity;

        let divider = || div().mt(px(4.0)).w_full().h(px(1.0)).bg(rgba(c.line));
        let heading = |id: &'static str, text: SharedString| {
            div()
                .id(id)
                .role(accesskit::Role::Heading)
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };

        div()
            .flex()
            .flex_col()
            .gap(px(ROW_SPACING))
            .min_w(px(PLACEMENT_ROW_WIDTH))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(ROW_SPACING))
                    .child(div().w(px(LABEL_WIDTH)).child(label("workspace-panel")))
                    .child(
                        div().flex_1().min_w_0().child(
                            ComboBox::new(
                                "placement-panel",
                                panel_titles.clone(),
                                (!panel_titles.is_empty()).then_some(self.panel_index),
                            )
                            .aria_label(label("workspace-panel"))
                            .track_focus(&self.panel_focus)
                            .on_select(move |index, window, cx| {
                                panel_select.update(cx, |this, cx| {
                                    this.panel_index = index;
                                    this.refresh_size(window, cx);
                                });
                            }),
                        ),
                    ),
            )
            .child(divider())
            .child(heading("placement-move-heading", label("workspace-move")))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(ROW_SPACING))
                    .child(div().w(px(LABEL_WIDTH)).child(label("workspace-place")))
                    .child(
                        div().w(px(PLACEMENT_KIND_WIDTH)).child(
                            ComboBox::new("placement-kind", kinds, Some(self.kind_index))
                                .aria_label(label("workspace-placement"))
                                .on_select(move |index, _, cx| {
                                    kind_select.update(cx, |this, cx| {
                                        this.kind_index = index;
                                        cx.notify();
                                    });
                                }),
                        ),
                    )
                    .child(
                        div()
                            .ml(px(4.0))
                            .text_color(rgba(if needs_target { c.text } else { c.disabled }))
                            .child(label("workspace-next-to")),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            ComboBox::new(
                                "placement-target",
                                panel_titles,
                                (!self.panels.is_empty()).then_some(self.target_index),
                            )
                            .disabled(!needs_target)
                            .aria_label(label("workspace-next-to-panel"))
                            .on_select(move |index, _, cx| {
                                target_select.update(cx, |this, cx| {
                                    this.target_index = index;
                                    cx.notify();
                                });
                            }),
                        ),
                    ),
            )
            .child(
                div().flex().flex_row().justify_end().child(
                    Button::new("placement-move", label("workspace-move"))
                        .disabled(locked || self.panels.is_empty())
                        .on_click(move |_, window, cx| {
                            move_click.update(cx, |this, cx| this.apply_move(window, cx));
                        }),
                ),
            )
            .child(divider())
            .child(heading(
                "placement-resize-heading",
                label("workspace-resize"),
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(ROW_SPACING))
                    .child(div().w(px(LABEL_WIDTH)).child(label("workspace-width")))
                    .child(div().w(px(SPIN_WIDTH)).child(self.width.clone()))
                    .child(div().ml(px(10.0)).child(label("workspace-height")))
                    .child(div().w(px(SPIN_WIDTH)).child(self.height.clone()))
                    .child(div().text_color(rgba(c.muted)).child(label("workspace-px"))),
            )
            .child(
                div().flex().flex_row().justify_end().child(
                    Button::new("placement-resize", label("workspace-resize"))
                        .disabled(self.panels.is_empty())
                        .on_click(move |_, window, cx| {
                            resize_click.update(cx, |this, cx| this.apply_resize(window, cx));
                        }),
                ),
            )
    }
}
