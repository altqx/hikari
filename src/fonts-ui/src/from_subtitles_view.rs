use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, canvas, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::{
    AppDialog, DialogContent, DialogWindowSpec, I18nHandle, LocaleChanged, Modality, ToastHandle,
    ToastLevel, WorkspaceHandle,
    controls::{
        Button, CONTROL_HEIGHT, CheckBox, ComboPopupList, ControlColours, FieldLook, field_frame,
        paint_chevron, rgba,
    },
    dialog_body, dialog_window_handle, show_dialog_window, with_text_menu,
};

use crate::catalog_window::FontsFromSubtitlesState;
use crate::collector_view::{BODY_TEXT_PX, tr};
use crate::widgets::{NOTE_TEXT_PX, body_input, segmented};

pub const FONTS_FROM_SUBTITLES_DIALOG_ID: &str = "fontsFromSubtitles";

const FIELD_WIDTH: f32 = 260.0;
const NATURAL_WIDTH: f32 = 330.0;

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
                |this, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = input.read(cx).value().to_string();
                        this.state
                            .update(cx, |st, cx| st.set_catalog_text(text, cx));
                    }
                },
            ),
        ];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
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

    fn add(&mut self, cx: &mut Context<Self>) {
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
        if let Some(handle) = dialog_window_handle(FONTS_FROM_SUBTITLES_DIALOG_ID, cx) {
            handle.accept(cx);
        }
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
            let face = with_text_menu(field_frame(look, &c), &self.catalogue, window, cx)
                .w(px(FIELD_WIDTH))
                .pl(px(4.0))
                .child(div().flex_1().child(body_input(&self.catalogue, cx)))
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
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pt(px(8.0))
            .child(grid_row(Some(tr(cx, "fonts-catalogue")), combo))
            .child(grid_row(
                None,
                note(tr(cx, "fonts-choose-a-catalogue-or-type")),
            ))
            .child(grid_row(Some(tr(cx, "fonts-from-8900f0e2")), from))
            .child(grid_row(None, replace_box))
            .child(grid_row(None, note(hint)));
        let content = div()
            .id("fonts-from-subtitles-dialog")
            .flex()
            .flex_col()
            .text_color(rgba(c.text))
            .text_size(px(BODY_TEXT_PX))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    if this.popup_open {
                        this.popup_open = false;
                        cx.notify();
                    } else if let Some(handle) =
                        dialog_window_handle(FONTS_FROM_SUBTITLES_DIALOG_ID, cx)
                    {
                        handle.reject(cx);
                    }
                }
            }))
            .child(body);
        dialog_body(NATURAL_WIDTH, content)
    }
}

impl Focusable for FontsFromSubtitlesView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.catalogue.focus_handle(cx)
    }
}

impl AppDialog for FontsFromSubtitlesView {
    fn enter(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if !self.popup_open {
            self.add(cx);
        }
    }
}

impl DialogContent for FontsFromSubtitlesView {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let nothing_chosen = self.state.read(cx).catalog_text().trim().is_empty();
        vec![
            Button::new("fonts-from-subtitles-add", tr(cx, "fonts-add-fonts"))
                .primary()
                .disabled(nothing_chosen)
                .on_click(cx.listener(|this, _, _, cx| this.add(cx)))
                .into_any_element(),
            Button::new("fonts-from-subtitles-cancel", tr(cx, "fonts-cancel"))
                .on_click(|_, _, cx| {
                    if let Some(handle) = dialog_window_handle(FONTS_FROM_SUBTITLES_DIALOG_ID, cx) {
                        handle.reject(cx);
                    }
                })
                .into_any_element(),
        ]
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
    let mut spec = DialogWindowSpec::new(
        FONTS_FROM_SUBTITLES_DIALOG_ID,
        tr(cx, "fonts-add-fonts-from-subtitles-970d76e0"),
    );
    spec.modality = Modality::Window;
    show_dialog_window(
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
