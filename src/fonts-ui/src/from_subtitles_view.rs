use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, canvas, div,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::{
    DialogWindowSpec, I18nHandle, LocaleChanged, ToastHandle, ToastLevel, WorkspaceHandle,
    active_theme, close_dialog_window, colour_to_rgba,
    controls::{
        Button, CONTROL_HEIGHT, CheckBox, ComboPopupList, ControlColours, FieldLook, field_frame,
        paint_chevron, rgba,
    },
    open_dialog_window,
};

use crate::catalog_window::FontsFromSubtitlesState;
use crate::collector_view::{BODY_TEXT_PX, tr};
use crate::widgets::{NOTE_TEXT_PX, body_input, segmented};

pub const FONTS_FROM_SUBTITLES_DIALOG_ID: &str = "fontsFromSubtitles";

const FIELD_WIDTH: f32 = 260.0;

/// Gets the catalogue that Add fonts from subtitles added fonts to.
pub type AddedHandler = Rc<dyn Fn(String, &mut App)>;

/// The Add fonts from subtitles window over [`FontsFromSubtitlesState`].
pub struct FontsFromSubtitlesView {
    state: Entity<FontsFromSubtitlesState>,
    catalogue: Entity<InputState>,
    names: Vec<String>,
    popup_open: bool,
    combo_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    on_added: Option<AddedHandler>,
    _subs: Vec<Subscription>,
}

impl FontsFromSubtitlesView {
    pub fn new(
        state: Entity<FontsFromSubtitlesState>,
        on_added: Option<AddedHandler>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = state.read(cx).catalog_text().to_owned();
        let catalogue = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let names = state.read(cx).catalog_names(cx);
        let mut subs = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &catalogue,
                window,
                |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        this.state
                            .update(cx, |st, cx| st.set_catalog_text(text, cx));
                    }
                    InputEvent::PressEnter { .. } => this.add(window, cx),
                    _ => {}
                },
            ),
        ];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        catalogue.update(cx, |s, cx| s.focus(window, cx));
        Self {
            state,
            catalogue,
            names,
            popup_open: false,
            combo_bounds: Rc::new(Cell::new(None)),
            on_added,
            _subs: subs,
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.read(cx).catalog_text().trim().is_empty() {
            return;
        }
        let Some(outcome) = self.state.update(cx, |st, cx| st.accept(cx)) else {
            return;
        };
        let mut parts = outcome.notice.splitn(3, '|');
        let _title = parts.next();
        let body = parts.next().unwrap_or_default().to_owned();
        if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
            let level = if outcome.saved {
                ToastLevel::Info
            } else {
                ToastLevel::Warning
            };
            toasts.update(cx, |host, cx| {
                host.push(level, body, Some(Duration::from_secs(5)), cx);
            });
        }
        if let Some(on_added) = self.on_added.take() {
            on_added(outcome.catalog_name, cx);
        }
        close_dialog_window(FONTS_FROM_SUBTITLES_DIALOG_ID, window, cx);
    }

    fn pick_name(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.popup_open = false;
        let Some(name) = self.names.get(index).cloned() else {
            return;
        };
        self.catalogue
            .update(cx, |s, cx| s.set_value(name.clone(), window, cx));
        self.state
            .update(cx, |st, cx| st.set_catalog_text(name, cx));
    }
}

fn grid_row(label: Option<String>, content: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.0))
        .child(
            div()
                .w(px(64.0))
                .flex_shrink_0()
                .min_h(px(CONTROL_HEIGHT))
                .flex()
                .items_center()
                .when_some(label, |el, label| el.child(label)),
        )
        .child(content)
}

impl Render for FontsFromSubtitlesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let (chosen, all_files, replace, hint, open_files) = {
            let st = self.state.read(cx);
            (
                st.catalog_text().trim().to_owned(),
                st.all_open_files(),
                st.replace(),
                st.hint_text(cx),
                st.open_file_count(),
            )
        };
        let focused = self.catalogue.read(cx).focus_handle(cx).is_focused(window);
        let entity = cx.entity();
        let combo = {
            let look = FieldLook {
                editing: focused || self.popup_open,
                ..FieldLook::default()
            };
            let muted = rgba(c.muted);
            let hover = rgba(c.hover);
            let face = field_frame(look, &c)
                .w(px(FIELD_WIDTH))
                .pl(px(4.0))
                .child(div().flex_1().child(body_input(&self.catalogue)))
                .child(
                    div()
                        .id("fonts-from-subtitles-open")
                        .w(px(24.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_l_1()
                        .border_color(rgba(c.control))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.popup_open = !this.popup_open && !this.names.is_empty();
                            cx.notify();
                        }))
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, _, window, _| {
                                    paint_chevron(window, bounds, false, muted)
                                },
                            )
                            .w(px(10.0))
                            .h(px(5.0)),
                        ),
                );
            let recorder = self.combo_bounds.clone();
            let mut wrapper = div().relative().child(face).child(
                canvas(
                    move |bounds, _, _| recorder.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
            if self.popup_open
                && let Some(anchor) = self.combo_bounds.get()
            {
                let current = self
                    .names
                    .iter()
                    .position(|n| n.eq_ignore_ascii_case(&chosen));
                let pick = entity.clone();
                let dismiss = entity.clone();
                let names: Vec<SharedString> =
                    self.names.iter().cloned().map(SharedString::from).collect();
                wrapper = wrapper.child(
                    ComboPopupList::new("fonts-from-subtitles-names", anchor, names, current)
                        .on_select(move |index: usize, window: &mut Window, cx: &mut App| {
                            pick.update(cx, |this, cx| this.pick_name(index, window, cx));
                        })
                        .on_dismiss(move |window: &mut Window, cx: &mut App| {
                            dismiss.update(cx, |this, cx| {
                                this.popup_open = false;
                                this.catalogue.update(cx, |s, cx| s.focus(window, cx));
                                cx.notify();
                            });
                        }),
                );
            }
            wrapper
        };
        let from = {
            let state = self.state.clone();
            segmented(
                "fonts-from-subtitles-from",
                &[
                    (tr(cx, "fonts-this-file"), true),
                    (tr(cx, "fonts-all-open-files"), open_files > 1),
                ],
                usize::from(all_files),
                None,
                Rc::new(move |index: usize, _: &mut Window, cx: &mut App| {
                    state.update(cx, |st, cx| st.set_all_open_files(index == 1, cx));
                }),
                cx,
            )
        };
        let replace_state = self.state.clone();
        let replace_box = CheckBox::new(
            "fonts-from-subtitles-replace",
            tr(cx, "fonts-replace-the-catalogue-s-fonts"),
        )
        .checked(replace)
        .on_toggle(move |checked, _, cx| {
            replace_state.update(cx, |st, cx| st.set_replace(checked, cx));
        });
        let note = |text: String| {
            div()
                .w(px(FIELD_WIDTH))
                .text_size(px(NOTE_TEXT_PX))
                .text_color(rgba(c.muted))
                .child(text)
        };
        let body = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pt(px(32.0))
            .px(px(24.0))
            .child(grid_row(Some(tr(cx, "fonts-catalogue")), combo))
            .child(grid_row(
                None,
                note(tr(cx, "fonts-choose-a-catalogue-or-type")),
            ))
            .child(grid_row(Some(tr(cx, "fonts-from-8900f0e2")), from))
            .child(grid_row(None, replace_box))
            .child(grid_row(None, note(hint)));
        let add = Button::new("fonts-from-subtitles-add", tr(cx, "fonts-add-fonts"))
            .primary()
            .disabled(chosen.is_empty())
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        let cancel = Button::new("fonts-from-subtitles-cancel", tr(cx, "fonts-cancel")).on_click(
            |_, window, cx| close_dialog_window(FONTS_FROM_SUBTITLES_DIALOG_ID, window, cx),
        );
        div()
            .id("fonts-from-subtitles-dialog")
            .size_full()
            .flex()
            .flex_col()
            .bg(colour_to_rgba(active_theme(cx).roles.panel()))
            .text_color(rgba(c.text))
            .text_size(px(BODY_TEXT_PX))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    if this.popup_open {
                        this.popup_open = false;
                        cx.notify();
                    } else {
                        close_dialog_window(FONTS_FROM_SUBTITLES_DIALOG_ID, window, cx);
                    }
                }
            }))
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .p(px(24.0))
                    .child(add)
                    .child(cancel),
            )
    }
}

/// Opens Add fonts from subtitles with `catalogue` chosen; `on_added` gets the catalogue the fonts went to.
pub fn open_fonts_from_subtitles_then(
    catalogue: String,
    on_added: Option<AddedHandler>,
    cx: &mut App,
) {
    let Some(state) = cx
        .try_global::<crate::FontsFromSubtitlesHandle>()
        .map(|h| h.0.clone())
    else {
        return;
    };
    let (file_name, open_files) = cx
        .try_global::<WorkspaceHandle>()
        .map(|h| {
            let ws = h.0.read(cx);
            let name = ws
                .active_document()
                .and_then(|id| ws.tab_label(id, cx))
                .unwrap_or_default();
            (name, ws.open_documents().len())
        })
        .unwrap_or_default();
    let names = state.read(cx).catalog_names(cx);
    let chosen = names
        .iter()
        .find(|n| n.eq_ignore_ascii_case(&catalogue))
        .or(names.first())
        .cloned()
        .unwrap_or_default();
    state.update(cx, |st, cx| st.open(chosen, file_name, open_files, cx));
    let spec = DialogWindowSpec {
        id: FONTS_FROM_SUBTITLES_DIALOG_ID,
        title: tr(cx, "fonts-add-fonts-from-subtitles-970d76e0").into(),
        size: size(px(378.0), px(250.0)),
        minimum: size(px(378.0), px(250.0)),
        modal: true,
        resizable: false,
    };
    open_dialog_window(
        spec,
        move |window, cx| {
            cx.new(|cx| FontsFromSubtitlesView::new(state.clone(), on_added.clone(), window, cx))
        },
        cx,
    );
}

/// Opens Add fonts from subtitles with `catalogue` chosen.
pub fn open_fonts_from_subtitles(catalogue: String, cx: &mut App) {
    open_fonts_from_subtitles_then(catalogue, None, cx);
}
