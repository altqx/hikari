use std::collections::BTreeSet;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Window, div, px,
};
use hikari_document::{LineId, Selection};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::WindowId;
use hikari_shell::{
    I18nHandle, LayoutDirection, LocaleChanged, LocaleDirectionExt as _, MediaSessionEntity,
    ServiceRegistryGlobal, SettingsEntity, ToastHandle, ToastLevel, WorkspaceEntity, active_theme,
    colour_to_rgba, panel_padding_px,
};
use hikari_subtitle::decode_styles;
use hikari_tools::select_lines::{
    SelectAction, SelectField, SelectLinesResult, SelectLinesSettings, SelectMatch, SelectMode,
    add_recent_selection, select_lines, select_lines_from_options, select_lines_options,
    styles_pattern,
};

pub const SELECT_LINES_COMMAND_ID: &str = "GLOBAL_OPEN_SELECT_LINES";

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
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<SelectLinesDialogEvent> for SelectLinesDialogView {}

impl Focusable for SelectLinesDialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SelectLinesDialogView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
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
                cx.subscribe(&i18n, |this, entity, _: &LocaleChanged, cx| {
                    this.title = entity
                        .read(cx)
                        .get("select-lines-select-lines")
                        .into_owned();
                    cx.notify();
                })
            });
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
            _i18n_sub,
        }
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

    pub fn open(&mut self, cx: &mut Context<Self>) {
        let s = self.settings.read(cx);
        self.opts = select_lines_from_options(s.integer("selectLines.options", WindowId(0)) as i32);
        self.recent = s.list("selectLines.recentSelections", WindowId(0));
        self.visible = true;
        self.find_focused = true;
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

    pub fn set_find_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.find_text = text.into();
        self.opts.find = self.find_text.as_bytes().to_vec();
        cx.notify();
    }

    pub fn set_field(&mut self, field: SelectField, cx: &mut Context<Self>) {
        self.opts.field = field;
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

    pub fn toggle_style_in_chooser(&mut self, name: &str, cx: &mut Context<Self>) {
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
        self.find_text = pattern;
        self.opts.find = self.find_text.as_bytes().to_vec();
        self.opts.match_kind = SelectMatch::Regex;
        self.opts.field = SelectField::Style;
        cx.notify();
    }

    pub fn revert_style_chooser(&mut self, cx: &mut Context<Self>) {
        if !self.style_chooser.opened {
            return;
        }
        self.find_text = self.style_chooser.saved_find.clone();
        self.opts.find = self.find_text.as_bytes().to_vec();
        self.opts.match_kind = self.style_chooser.saved_match;
        self.opts.field = self.style_chooser.saved_field;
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

    pub fn run(&mut self, cx: &mut Context<Self>) -> Option<SelectLinesResult> {
        self.opts.find = self.find_text.as_bytes().to_vec();
        let res = self.run_with_settings(self.opts.clone(), cx)?;
        self.save_settings(cx);
        Some(res)
    }

    pub fn run_with_settings(
        &mut self,
        opts: SelectLinesSettings,
        cx: &mut Context<Self>,
    ) -> Option<SelectLinesResult> {
        let session_entity = self.workspace.read(cx).active_session_entity()?;
        let regex_engine = cx
            .try_global::<ServiceRegistryGlobal>()
            .map(|s| s.regex_engine().clone())
            .unwrap_or_else(|| std::sync::Arc::new(hikari_seams::NoopRegexEngine));

        let result = session_entity
            .update(cx, |ent, cx| {
                ent.update_session(cx, |session| {
                    select_lines(session, &opts, regex_engine.as_ref(), None, None)
                })
            })
            .ok()?;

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
            self.last_clipboard = Some(String::from_utf8_lossy(clip).into_owned());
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

impl Render for SelectLinesDialogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let roles = active_theme(cx).roles;
        div()
            .flex()
            .flex_col()
            .w_full()
            .p(panel_padding_px())
            .gap(px(8.0))
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir)
            .child(div().child(format!("{}: {}", self.title, self.find_text)))
    }
}
