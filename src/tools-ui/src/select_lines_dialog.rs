use std::collections::{BTreeSet, HashSet};

use gpui::{
    App, AppContext as _, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle,
    Focusable, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    Window, anchored, deferred, div, point, prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::{DocumentId, LineId, Selection};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, EditableComboBox, Segment, SegmentedButtons,
};
use hikari_shell::{
    CommandError, I18nHandle, LocaleChanged, LocaleDirectionExt as _, LogNoticeRequest,
    LogSeverity, MediaSessionEntity, ServiceRegistryGlobal, SettingsEntity, SettingsHandle,
    ToastHandle, ToastLevel, WorkspaceEntity, WorkspaceHandle, active_theme, colour_to_rgba,
    document_settings_window, post_notice, program_direction, shown_lines,
};
use hikari_subtitle::{LineVisibility, decode_styles};
use hikari_tools::case_fold::unicode_fold;
use hikari_tools::select_lines::{
    SelectAction, SelectField, SelectLinesResult, SelectLinesSettings, SelectMatch, SelectMode,
    add_recent_selection, select_lines, select_lines_from_options, select_lines_options,
    styles_pattern,
};

use crate::dialog_window::{DialogLayout, DialogWindowSpec, open_dialog_window};
use crate::qt_controls::{POPUP_RADIUS, icon};
use crate::with_app_i18n;

pub const SELECT_LINES_COMMAND_ID: &str = "GLOBAL_OPEN_SELECT_LINES";
const DIALOG_ID: &str = "selectLines";
const WIDTH: f32 = 786.0;
const HEIGHT: f32 = 290.0;
const FIELDS: [SelectField; 7] = [
    SelectField::Text,
    SelectField::Style,
    SelectField::Actor,
    SelectField::Effect,
    SelectField::Start,
    SelectField::End,
    SelectField::Overlaps,
];
const ACTIONS: [SelectAction; 7] = [
    SelectAction::None,
    SelectAction::Copy,
    SelectAction::Cut,
    SelectAction::MoveToBeginning,
    SelectAction::MoveToEnd,
    SelectAction::SetAsComment,
    SelectAction::Delete,
];
const MODES: [SelectMode; 4] = [
    SelectMode::Select,
    SelectMode::AddToSelection,
    SelectMode::Deselect,
    SelectMode::Intersect,
];
const MATCHES: [SelectMatch; 3] = [
    SelectMatch::Contains,
    SelectMatch::Exact,
    SelectMatch::Regex,
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StyleChooserState {
    pub opened: bool,
    pub names: Vec<String>,
    pub checked: BTreeSet<String>,
    saved_find: String,
    saved_match: SelectMatch,
    saved_field: SelectField,
}

#[derive(Clone, Debug)]
pub enum SelectLinesDialogEvent {
    Ran(SelectLinesResult),
    Closed,
}

/// Non-modal L3 GPUI Select Lines dialog wrapping `hikari_tools::select_lines`.
pub struct SelectLinesDialogView {
    focus_handle: FocusHandle,
    find_focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,

    visible: bool,
    non_modal: bool,
    title: String,
    find_text: String,
    find_focused: bool,
    opts: SelectLinesSettings,
    recent: Vec<String>,
    style_chooser: StyleChooserState,
    last_message: String,
    last_clipboard: Option<String>,
    all_tabs: bool,
    find_input: Entity<InputState>,
    _i18n_sub: Option<Subscription>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<SelectLinesDialogEvent> for SelectLinesDialogView {}

impl Focusable for SelectLinesDialogView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.visible {
            self.find_input.focus_handle(cx)
        } else {
            self.focus_handle.clone()
        }
    }
}

impl SelectLinesDialogView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let s = settings.read(cx);
        let opts = select_lines_from_options(s.integer("selectLines.options", WindowId(0)) as i32);
        let recent = s.list("selectLines.recentSelections", WindowId(0));
        let title = crate::with_app_i18n(cx, |rt| rt.get("select-lines-select-lines").into_owned());
        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| {
                cx.subscribe_in(
                    &i18n,
                    window,
                    |this, entity, _: &LocaleChanged, window, cx| {
                        this.title = entity
                            .read(cx)
                            .get("select-lines-select-lines")
                            .into_owned();
                        window.set_window_title(&this.title);
                        cx.notify();
                    },
                )
            });
        let find_input = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![cx.subscribe_in(
            &find_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.find_text = input.read(cx).value().to_string();
                    this.opts.find = this.find_text.as_bytes().to_vec();
                    cx.notify();
                }
            },
        )];
        Self {
            focus_handle: cx.focus_handle(),
            find_focus_handle: cx.focus_handle(),
            workspace,
            settings,
            visible: false,
            non_modal: true,
            title,
            find_text: String::new(),
            find_focused: false,
            opts,
            recent,
            style_chooser: StyleChooserState::default(),
            last_message: String::new(),
            last_clipboard: None,
            all_tabs: false,
            find_input,
            _i18n_sub,
            _subs: subs,
        }
    }

    fn choice_boxes(&self, cx: &mut Context<Self>) -> (ComboBox, ComboBox) {
        let (fields, actions) = with_app_i18n(cx, |i| {
            let fields = [
                "select-lines-text",
                "select-lines-style",
                "select-lines-actor",
                "select-lines-effect",
                "select-lines-start-time",
                "select-lines-end-time",
                "select-lines-overlapping-lines",
            ]
            .map(|k| SharedString::from(i.get(k).into_owned()));
            let actions = [
                "select-lines-do-nothing",
                "select-lines-copy",
                "select-lines-cut",
                "select-lines-move-to-beginning",
                "select-lines-move-to-end",
                "select-lines-set-as-comment",
                "select-lines-delete",
            ]
            .map(|k| SharedString::from(i.get(k).into_owned()));
            (fields.to_vec(), actions.to_vec())
        });
        let field = FIELDS
            .iter()
            .position(|f| *f == self.opts.field)
            .unwrap_or(0);
        let action = ACTIONS
            .iter()
            .position(|a| *a == self.opts.action)
            .unwrap_or(0);
        let weak = cx.entity().downgrade();
        let name = |id: &str| with_app_i18n(cx, |i| i.get(id).into_owned());
        let (field_name, action_name) =
            (name("select-lines-in-field"), name("select-lines-action"));
        let fields_box = ComboBox::new("selectField", fields, Some(field))
            .aria_label(field_name)
            .on_select({
                let weak = weak.clone();
                move |i, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.set_field(FIELDS[i.min(FIELDS.len() - 1)], cx)
                    });
                }
            });
        let actions_box = ComboBox::new("selectAction", actions, Some(action))
            .aria_label(action_name)
            .on_select(move |i, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.set_action(ACTIONS[i.min(ACTIONS.len() - 1)], cx)
                });
            });
        (fields_box, actions_box)
    }

    fn sync_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let overlaps = self.opts.field == SelectField::Overlaps;
        let text = self.find_text.clone();
        self.find_input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.select_all(window, cx);
            input.set_disabled(overlaps, cx);
        });
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn is_non_modal(&self) -> bool {
        self.non_modal
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn find_focus_handle(&self) -> &FocusHandle {
        &self.find_focus_handle
    }

    pub fn find_text(&self) -> &str {
        &self.find_text
    }

    pub fn find_focused(&self) -> bool {
        self.find_focused
    }

    pub fn options(&self) -> &SelectLinesSettings {
        &self.opts
    }

    pub fn recent(&self) -> &[String] {
        &self.recent
    }

    pub fn style_chooser(&self) -> &StyleChooserState {
        &self.style_chooser
    }

    pub fn last_message(&self) -> &str {
        &self.last_message
    }

    pub fn last_clipboard(&self) -> Option<&str> {
        self.last_clipboard.as_deref()
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.settings.read(cx);
        self.opts = select_lines_from_options(s.integer("selectLines.options", WindowId(0)) as i32);
        self.recent = s.list("selectLines.recentSelections", WindowId(0));
        self.find_text = self.recent.first().cloned().unwrap_or_default();
        self.opts.find = self.find_text.as_bytes().to_vec();
        self.visible = true;
        self.find_focused = true;
        self.sync_widgets(window, cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.style_chooser.opened = false;
        self.save_settings(cx);
        cx.emit(SelectLinesDialogEvent::Closed);
        cx.notify();
    }

    pub fn click_find_box_arrow_and_type(&mut self, typed: &str, cx: &mut Context<Self>) {
        self.find_focused = true;
        self.find_text.push_str(typed);
        cx.notify();
    }

    pub fn set_find_text(
        &mut self,
        text: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_text = text.into();
        self.opts.find = self.find_text.as_bytes().to_vec();
        let text = self.find_text.clone();
        self.find_input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    pub fn set_field(&mut self, field: SelectField, cx: &mut Context<Self>) {
        self.opts.field = field;
        let overlaps = field == SelectField::Overlaps;
        self.find_input
            .update(cx, |input, cx| input.set_disabled(overlaps, cx));
        cx.notify();
    }

    pub fn set_match_kind(&mut self, match_kind: SelectMatch, cx: &mut Context<Self>) {
        self.opts.match_kind = match_kind;
        cx.notify();
    }

    pub fn set_mode(&mut self, mode: SelectMode, cx: &mut Context<Self>) {
        self.opts.mode = mode;
        cx.notify();
    }

    pub fn set_action(&mut self, action: SelectAction, cx: &mut Context<Self>) {
        self.opts.action = action;
        cx.notify();
    }

    pub fn open_style_chooser(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.workspace.read(cx).active_session_entity() else {
            return false;
        };
        let names: Vec<String> = decode_styles(session_entity.read(cx).document())
            .into_iter()
            .map(|s| String::from_utf8_lossy(&s.name).into_owned())
            .collect();
        self.style_chooser = StyleChooserState {
            opened: true,
            names,
            checked: BTreeSet::new(),
            saved_find: self.find_text.clone(),
            saved_match: self.opts.match_kind,
            saved_field: self.opts.field,
        };
        cx.notify();
        true
    }

    pub fn toggle_style_in_chooser(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.style_chooser.opened {
            return;
        }
        if !self.style_chooser.checked.remove(name) {
            self.style_chooser.checked.insert(name.to_owned());
        }
        let chosen: Vec<Vec<u8>> = self
            .style_chooser
            .checked
            .iter()
            .map(|s| s.as_bytes().to_vec())
            .collect();
        let pattern = if chosen.is_empty() {
            "^$".to_owned()
        } else {
            String::from_utf8_lossy(&styles_pattern(&chosen)).into_owned()
        };
        self.set_find_text(pattern, window, cx);
        self.opts.match_kind = SelectMatch::Regex;
        self.set_field(SelectField::Style, cx);
    }

    pub fn revert_style_chooser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.style_chooser.opened {
            return;
        }
        let saved = self.style_chooser.saved_find.clone();
        self.set_find_text(saved, window, cx);
        self.opts.match_kind = self.style_chooser.saved_match;
        let field = self.style_chooser.saved_field;
        self.set_field(field, cx);
        self.style_chooser.opened = false;
        cx.notify();
    }

    fn save_settings(&self, cx: &mut Context<Self>) {
        let bits = i64::from(select_lines_options(&self.opts));
        let recent = self.recent.clone();
        self.settings.update(cx, |s, cx| {
            let _ = s.set("selectLines.options", bits, cx);
            let _ = s.set("selectLines.recentSelections", recent, cx);
        });
    }

    pub fn run_in_all_tabs(&mut self, cx: &mut Context<Self>) -> Option<SelectLinesResult> {
        self.all_tabs = true;
        let result = self.run(cx);
        self.all_tabs = false;
        result
    }

    pub fn run(&mut self, cx: &mut Context<Self>) -> Option<SelectLinesResult> {
        self.opts.find = self.find_text.as_bytes().to_vec();
        let res = self.run_with_settings(self.opts.clone(), cx)?;
        self.save_settings(cx);
        Some(res)
    }

    /// The lines the grid doesn't hide; `None`, every line, with "Ignore filtering in some actions".
    fn reachable_lines(&self, document: DocumentId, cx: &App) -> Option<HashSet<LineId>> {
        let window = document_settings_window(document, cx);
        let settings = self.settings.read(cx);
        if settings.boolean(ids::GRID_IGNORE_FILTERING, window) {
            return None;
        }
        let workspace = self.workspace.read(cx);
        let session = workspace.session_entity(document)?;
        let shown = (workspace.active_document() == Some(document))
            .then(|| shown_lines(cx))
            .flatten();
        let lines = session.read(cx).document().lines();
        Some(
            lines
                .filter(|line| line.visibility != LineVisibility::Hidden)
                .map(|line| line.id)
                .filter(|id| shown.as_ref().is_none_or(|shown| shown.contains(id)))
                .collect(),
        )
    }

    pub fn run_with_settings(
        &mut self,
        opts: SelectLinesSettings,
        cx: &mut Context<Self>,
    ) -> Option<SelectLinesResult> {
        let sessions: Vec<_> = {
            let ws = self.workspace.read(cx);
            let documents = if self.all_tabs {
                ws.open_documents().to_vec()
            } else {
                ws.active_document().into_iter().collect()
            };
            documents
                .into_iter()
                .filter_map(|id| Some((ws.session_entity(id)?, self.reachable_lines(id, cx))))
                .collect()
        };
        if sessions.is_empty() {
            return None;
        }
        let regex_engine = cx
            .try_global::<ServiceRegistryGlobal>()
            .map(|s| s.regex_engine().clone())
            .unwrap_or_else(|| std::sync::Arc::new(hikari_seams::NoopRegexEngine));

        let mut result = SelectLinesResult::default();
        for (session_entity, reachable) in sessions {
            let reaches = reachable.map(|lines| move |id: LineId| lines.contains(&id));
            let one = session_entity.update(cx, |ent, cx| {
                ent.update_session(cx, |session| {
                    select_lines(
                        session,
                        &opts,
                        regex_engine.as_ref(),
                        reaches.as_ref().map(|f| f as &dyn Fn(LineId) -> bool),
                        Some(&unicode_fold),
                    )
                })
            });
            let Ok(one) = one else {
                continue;
            };
            result.count += one.count;
            if one.clipboard.is_some() {
                result.clipboard = one.clipboard;
            }
            if result.invalid_expression.is_none() {
                result.invalid_expression = one.invalid_expression;
            }
            result.match_errors.extend(one.match_errors);
        }

        if !opts.find.is_empty() {
            let cur: Vec<Vec<u8>> = self.recent.iter().map(|s| s.as_bytes().to_vec()).collect();
            let next = add_recent_selection(cur, &opts.find);
            self.recent = next
                .into_iter()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .collect();
            let recent = self.recent.clone();
            let _ = self.settings.update(cx, |s, cx| {
                s.set("selectLines.recentSelections", recent, cx)
            });
        }

        if let Some(clip) = &result.clipboard {
            let text = String::from_utf8_lossy(clip).into_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            self.last_clipboard = Some(text);
        }
        for notice in crate::with_app_i18n(cx, |rt| expression_notices(&result, rt)) {
            post_notice(cx, notice);
        }
        let message = crate::with_app_i18n(cx, |rt| format_select_result(&opts, &result, rt));
        self.last_message = message.clone();
        if let Some(toast) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
            toast.update(cx, |host, cx| {
                host.push(ToastLevel::Info, message, None, cx);
            });
        }
        cx.emit(SelectLinesDialogEvent::Ran(result.clone()));
        cx.notify();
        Some(result)
    }
}

fn current_video_frame_ms(media: &MediaSessionEntity) -> Option<i64> {
    let frame = media.current_frame()?;
    media.timeline().ms_at_frame(frame)
}

fn visible_dialogue_lines_at_ms(
    session_entity: &Entity<hikari_shell::DocumentSessionEntity>,
    ms: i64,
    hidden_lines: &BTreeSet<LineId>,
    cx: &App,
) -> (Vec<LineId>, Option<LineId>) {
    let doc = session_entity.read(cx).document();
    let mut visible = Vec::new();
    let mut nearest: Option<(i64, LineId)> = None;
    for line in doc.lines() {
        if line.comment || hidden_lines.contains(&line.id) {
            continue;
        }
        let start_ms = line.start.value.microseconds() / 1000;
        let end_ms = line.end.value.microseconds() / 1000;
        if ms >= start_ms && ms < end_ms {
            visible.push(line.id);
        }
        let dist = if ms < start_ms {
            start_ms - ms
        } else if ms >= end_ms {
            ms - end_ms
        } else {
            0
        };
        if nearest.is_none_or(|(best, _)| dist < best) {
            nearest = Some((dist, line.id));
        }
    }
    (visible, nearest.map(|(_, id)| id))
}

/// Selects the single non-comment, non-hidden line visible on the current video frame (or nearest).
pub fn select_line_from_video(
    workspace: &Entity<WorkspaceEntity>,
    media: &Entity<MediaSessionEntity>,
    hidden_lines: &BTreeSet<LineId>,
    cx: &mut App,
) -> bool {
    let Some(ms) = current_video_frame_ms(media.read(cx)) else {
        return false;
    };
    let Some(session_entity) = workspace.read(cx).active_session_entity() else {
        return false;
    };
    let (visible, nearest) = visible_dialogue_lines_at_ms(&session_entity, ms, hidden_lines, cx);
    let Some(chosen) = visible.first().copied().or(nearest) else {
        return false;
    };
    session_entity.update(cx, |doc, cx| {
        doc.set_selection(Selection::single(chosen), cx);
    });
    true
}

/// Selects all non-comment, non-hidden lines visible on the current video frame; clears selection
/// while keeping the active line when no lines overlap the frame.
pub fn select_lines_visible_on_video(
    workspace: &Entity<WorkspaceEntity>,
    media: &Entity<MediaSessionEntity>,
    hidden_lines: &BTreeSet<LineId>,
    cx: &mut App,
) -> bool {
    let Some(ms) = current_video_frame_ms(media.read(cx)) else {
        return false;
    };
    let Some(session_entity) = workspace.read(cx).active_session_entity() else {
        return false;
    };
    let (visible, _) = visible_dialogue_lines_at_ms(&session_entity, ms, hidden_lines, cx);
    session_entity.update(cx, |doc, cx| {
        let prev_active = doc.selection().active;
        if visible.is_empty() {
            doc.set_selection(
                Selection {
                    active: prev_active,
                    selected: BTreeSet::new(),
                    anchor: prev_active,
                    extent: None,
                },
                cx,
            );
        } else {
            let first = visible[0];
            let selected: BTreeSet<LineId> = visible.into_iter().collect();
            doc.set_selection(
                Selection {
                    active: Some(first),
                    selected,
                    anchor: Some(first),
                    extent: None,
                },
                cx,
            );
        }
    });
    true
}

/// What the regular expression engine refused, each problem once.
fn expression_notices(result: &SelectLinesResult, i18n: &I18n) -> Vec<LogNoticeRequest> {
    let title = i18n.get("select-lines-select-lines");
    let mut notices = Vec::new();
    if let Some((expression, reason)) = &result.invalid_expression {
        let mut args = FluentArgs::new();
        args.set("arg1", expression.as_str());
        args.set("arg2", reason.as_str());
        let text = i18n.format("select-lines-invalid-regular-expression", &args);
        notices.push(LogNoticeRequest::new(LogSeverity::Error, &*title, text));
    }
    for reason in result.match_errors.iter().collect::<BTreeSet<_>>() {
        let mut args = FluentArgs::new();
        args.set("arg1", reason.as_str());
        let text = i18n.format("select-lines-failed-to-find-match-for", &args);
        notices.push(LogNoticeRequest::new(LogSeverity::Warning, &*title, text));
    }
    notices
}

fn format_select_result(
    opts: &SelectLinesSettings,
    result: &SelectLinesResult,
    i18n: &I18n,
) -> String {
    let key = match opts.mode {
        SelectMode::Select => "select-lines-lines-selected",
        SelectMode::AddToSelection => "select-lines-lines-added-to-selection",
        SelectMode::Deselect => "select-lines-lines-deselected",
        SelectMode::Intersect => "select-lines-lines-removed-from-selection",
    };
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(result.count as i64));
    i18n.format(key, &args)
}

fn grid_row(label_text: Option<SharedString>, content: impl IntoElement, cx: &App) -> Div {
    let dir = program_direction(cx);
    div()
        .flex()
        .flex_row_for(dir)
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .w(px(72.0))
                .flex_none()
                .whitespace_nowrap()
                .children(label_text),
        )
        .child(content)
}

impl SelectLinesDialogView {
    fn styles_popup(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roles = active_theme(cx).roles;
        let rows = self
            .style_chooser
            .names
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, name)| {
                let checked = self.style_chooser.checked.contains(&name);
                let weak = cx.entity().downgrade();
                let toggled = name.clone();
                div().px(px(8.0)).child(
                    CheckBox::new(("selectStyle", i), name)
                        .checked(checked)
                        .on_toggle(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.toggle_style_in_chooser(&toggled, window, cx)
                            });
                        }),
                )
            });
        div()
            .id("selectStylesChooser")
            .occlude()
            .min_w(px(200.0))
            .max_h(px(320.0))
            .overflow_y_scroll()
            .py(px(4.0))
            .rounded(px(POPUP_RADIUS))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .bg(colour_to_rgba(roles.raised()))
            .text_color(colour_to_rgba(roles.text()))
            .shadow_md()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.style_chooser.opened = false;
                cx.notify();
            }))
            .children(rows)
    }
}

impl Render for SelectLinesDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            window.defer(cx, |window, _| window.remove_window());
        }
        let t = |key: &str, cx: &App| {
            SharedString::from(with_app_i18n(cx, |i| i.get(key).into_owned()))
        };
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let overlaps = self.opts.field == SelectField::Overlaps;
        let weak = cx.entity().downgrade();

        let with_choice = SegmentedButtons::new(
            "selectWithChoice",
            vec![
                Segment::new(t("select-lines-with", cx)),
                Segment::new(t("select-lines-without", cx)),
            ],
            if self.opts.with { 0 } else { 1 },
        )
        .aria_label(t("select-lines-lines-with-or-without-the", cx))
        .on_activate({
            let weak = weak.clone();
            move |i, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.opts.with = i == 0;
                    cx.notify();
                });
            }
        });
        let styles_button = div()
            .id("selectChooseStyles")
            .size(px(24.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .cursor_pointer()
            .hover({
                let hover = colour_to_rgba(roles.hover());
                move |s| s.bg(hover)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                if this.style_chooser.opened {
                    this.style_chooser.opened = false;
                    cx.notify();
                } else {
                    this.open_style_chooser(cx);
                }
            }))
            .child(icon("styles", 16.0, roles.text()))
            .when(self.style_chooser.opened, |d| {
                d.child(deferred(
                    anchored()
                        .snap_to_window_with_margin(px(4.0))
                        .offset(point(px(0.0), px(26.0)))
                        .child(self.styles_popup(cx)),
                ))
            });
        let recent_items: Vec<SharedString> = self.recent.iter().cloned().map(Into::into).collect();
        let find_box = EditableComboBox::new("selectFind", &self.find_input, recent_items)
            .aria_label(t("select-lines-search-text", cx))
            .disabled(overlaps)
            .on_select({
                let weak = weak.clone();
                move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.find_text = this.find_input.read(cx).value().to_string();
                        this.opts.find = this.find_text.as_bytes().to_vec();
                        cx.notify();
                    });
                }
            });
        let find_row = div()
            .flex_1()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .child(with_choice)
            .child(div().flex_1().min_w(px(214.0)).child(find_box))
            .child(styles_button);

        let match_index = MATCHES
            .iter()
            .position(|m| *m == self.opts.match_kind)
            .unwrap_or(0);
        let match_row = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(18.0))
            .child(
                SegmentedButtons::new(
                    "selectMatch",
                    vec![
                        Segment::new(t("select-lines-contains", cx)),
                        Segment::new(t("select-lines-exact-match", cx)),
                        Segment::new(t("select-lines-regular-expressions", cx)),
                    ],
                    match_index,
                )
                .aria_label(t("select-lines-match", cx))
                .disabled(overlaps)
                .on_activate({
                    let weak = weak.clone();
                    move |i, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.set_match_kind(MATCHES[i], cx));
                    }
                }),
            )
            .child(
                CheckBox::new("selectMatchCase", t("select-lines-match-case", cx))
                    .checked(self.opts.match_case)
                    .disabled(overlaps)
                    .on_toggle({
                        let weak = weak.clone();
                        move |on, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.opts.match_case = on;
                                cx.notify();
                            });
                        }
                    }),
            );
        let lines_row = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(18.0))
            .child(
                CheckBox::new("selectDialogues", t("select-lines-dialogue", cx))
                    .checked(self.opts.dialogues)
                    .on_toggle({
                        let weak = weak.clone();
                        move |on, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.opts.dialogues = on;
                                cx.notify();
                            });
                        }
                    }),
            )
            .child(
                CheckBox::new("selectComments", t("select-lines-comments", cx))
                    .checked(self.opts.comments)
                    .on_toggle({
                        let weak = weak.clone();
                        move |on, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.opts.comments = on;
                                cx.notify();
                            });
                        }
                    }),
            );
        let mode_index = MODES.iter().position(|m| *m == self.opts.mode).unwrap_or(0);
        let modes = SegmentedButtons::new(
            "selectMode",
            vec![
                Segment::new(t("select-lines-select", cx)),
                Segment::new(t("select-lines-add-to-selection", cx)),
                Segment::new(t("select-lines-deselect", cx)),
                Segment::new(t("select-lines-intersect-with-selection", cx)),
            ],
            mode_index,
        )
        .on_activate({
            let weak = weak.clone();
            move |i, _, cx| {
                let _ = weak.update(cx, |this, cx| this.set_mode(MODES[i], cx));
            }
        });

        let (fields_box, actions_box) = self.choice_boxes(cx);
        let grid = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(grid_row(Some(t("select-lines-find", cx)), find_row, cx))
            .child(grid_row(None, match_row, cx))
            .child(grid_row(
                Some(t("select-lines-in", cx)),
                div().w(px(214.0)).child(fields_box),
                cx,
            ))
            .child(grid_row(Some(t("select-lines-lines", cx)), lines_row, cx))
            .child(grid_row(
                Some(t("select-lines-selection", cx)),
                div().flex_1().child(modes),
                cx,
            ))
            .child(grid_row(
                Some(t("select-lines-then", cx)),
                div().w(px(214.0)).child(actions_box),
                cx,
            ));

        let all_tabs = Button::new("selectRunAllTabs", t("select-lines-select-in-all-tabs", cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.run_in_all_tabs(cx);
            }));
        let run = Button::new("selectRun", t("select-lines-select", cx))
            .primary()
            .on_click(cx.listener(|this, _, _, cx| {
                this.run(cx);
            }));
        let close = Button::new("selectClose", t("select-lines-close", cx)).on_click(cx.listener(
            |this, _, window, cx| {
                this.close(cx);
                window.remove_window();
            },
        ));
        DialogLayout::new(WIDTH)
            .fit_width()
            .child(grid)
            .leading(all_tabs)
            .button(run)
            .button(close)
            .render(
                self.title.clone().into(),
                window,
                cx,
                |this, window, cx| {
                    this.close(cx);
                    window.remove_window();
                },
                |this, _, cx| {
                    this.run(cx);
                },
            )
    }
}

pub fn open_select_lines_window(
    opener: Option<&mut Window>,
    cx: &mut App,
) -> Result<(), CommandError> {
    let workspace = cx
        .try_global::<WorkspaceHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("workspace unavailable".into()))?;
    let settings = cx
        .try_global::<SettingsHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("settings unavailable".into()))?;
    let title = with_app_i18n(cx, |i| i.get("select-lines-select-lines").into_owned());
    let spec = DialogWindowSpec {
        id: DIALOG_ID,
        title: title.into(),
        size: size(px(WIDTH), px(HEIGHT)),
        modal: false,
        resizable: false,
        plain_initial_focus: true,
    };
    open_dialog_window(spec, opener, cx, move |window, cx| {
        let mut view = SelectLinesDialogView::new(workspace, settings, window, cx);
        view.open(window, cx);
        view
    });
    Ok(())
}
