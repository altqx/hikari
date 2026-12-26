use std::ops::Range;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _,
    Subscription, UniformListScrollHandle, Window, div, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    Button, CheckBox, ControlColours, ScrollBar, TextField, rgba, scroll_area,
};
use hikari_shell::{
    AppDialog, DialogContent, DialogWindowSpec, I18nHandle, LocaleChanged, LocaleDirectionExt as _,
    Modality, dialog_body, dialog_window_handle, show_dialog_window,
};

use crate::controller::SpellingServiceEntity;
use crate::panel::program_text;

const DIALOG_ID: &str = "spellAddedWords";
const LIST_WIDTH: f32 = 300.0;
const LIST_HEIGHT: f32 = 200.0;

fn tr(id: &str, cx: &App) -> String {
    cx.global::<I18nHandle>()
        .0
        .read(cx)
        .runtime()
        .get(id)
        .into_owned()
}

/// The "Words added to dictionary" window: finds and removes words of the user's own dictionary.
struct AddedWordsView {
    spelling: Entity<SpellingServiceEntity>,
    words: Vec<String>,
    checked: Vec<String>,
    filter: Entity<InputState>,
    scroll: UniformListScrollHandle,
    _subs: Vec<Subscription>,
}

impl AddedWordsView {
    fn new(
        spelling: Entity<SpellingServiceEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = tr("spelling-filter", cx);
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let i18n = cx.global::<I18nHandle>().0.clone();
        let subs = vec![
            cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()),
        ];
        Self {
            words: spelling.read(cx).added_words(),
            spelling,
            checked: Vec::new(),
            filter,
            scroll: UniformListScrollHandle::new(),
            _subs: subs,
        }
    }

    fn shown(&self, cx: &App) -> Vec<String> {
        let filter = self.filter.read(cx).value().to_lowercase();
        self.words
            .iter()
            .filter(|word| word.to_lowercase().contains(&filter))
            .cloned()
            .collect()
    }

    fn toggle(&mut self, word: &str, on: bool, cx: &mut Context<Self>) {
        self.checked.retain(|checked| checked != word);
        if on {
            self.checked.push(word.to_owned());
        }
        cx.notify();
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let words = std::mem::take(&mut self.checked);
        self.spelling
            .update(cx, |spelling, cx| spelling.remove_words(&words, cx));
        if let Some(handle) = dialog_window_handle(DIALOG_ID, cx) {
            handle.accept(cx);
        }
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.read(cx).value().is_empty() {
            close(cx);
        } else {
            self.filter
                .update(cx, |filter, cx| filter.set_value("", window, cx));
            cx.notify();
        }
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.shown(cx);
        if shown.is_empty() {
            let text = if self.words.is_empty() {
                "spelling-no-words-added"
            } else {
                "spelling-no-matching-words"
            };
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgba(ControlColours::active(cx).muted))
                .child(tr(text, cx))
                .into_any_element();
        }
        let this = cx.entity().downgrade();
        let list = uniform_list(
            "spell-added-words",
            shown.len(),
            cx.processor(move |view, range: Range<usize>, _, _| {
                range
                    .map(|index| {
                        let word = shown[index].clone();
                        let this = this.clone();
                        let checked = view.checked.contains(&word);
                        CheckBox::new(("spell-added-word", index), word.clone())
                            .checked(checked)
                            .on_toggle(move |on, _, cx| {
                                let _ = this.update(cx, |view, cx| view.toggle(&word, on, cx));
                            })
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full()
        .track_scroll(&self.scroll);
        scroll_area(
            div().size_full(),
            list,
            ScrollBar::vertical(
                "spell-added-words-scroll-bar",
                &self.scroll.0.borrow().base_handle,
            ),
        )
        .into_any_element()
    }
}

fn close(cx: &mut App) {
    if let Some(handle) = dialog_window_handle(DIALOG_ID, cx) {
        handle.reject(cx);
    }
}

impl Render for AddedWordsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let list = self.render_list(cx);
        let dir = hikari_shell::program_direction(cx);
        let content = program_text(div(), cx)
            .id("spell-added-words-dialog")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .text_align_for(dir)
            .text_color(rgba(c.text))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.escape(window, cx);
                }
            }))
            .child(
                TextField::new("spell-added-filter", &self.filter)
                    .aria_label(tr("spelling-filter", cx)),
            )
            .child(
                div()
                    .w_full()
                    .h(px(LIST_HEIGHT))
                    .flex_grow_1()
                    .p(px(1.0))
                    .bg(rgba(c.field))
                    .border_1()
                    .border_color(rgba(c.line))
                    .child(list),
            );
        dialog_body(LIST_WIDTH, content)
    }
}

impl Focusable for AddedWordsView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

impl AppDialog for AddedWordsView {
    fn enter(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        close(cx);
    }
}

impl DialogContent for AddedWordsView {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = self.checked.len();
        let remove = if count == 0 {
            tr("spelling-remove", cx)
        } else {
            let mut args = FluentArgs::new();
            args.set("count", count as i64);
            let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
            i18n.format("spelling-remove-word-s", &args)
        };
        vec![
            Button::new("spell-added-remove", remove)
                .danger()
                .disabled(count == 0)
                .on_click(cx.listener(|this, _, _, cx| this.remove(cx)))
                .into_any_element(),
            Button::new("spell-added-close", tr("spelling-close", cx))
                .primary()
                .on_click(|_, _, cx| close(cx))
                .into_any_element(),
        ]
    }
}

/// Opens the list of words added to the user's own dictionary.
pub fn open_added_words(spelling: Entity<SpellingServiceEntity>, cx: &mut App) {
    let title = tr("spelling-words-added-to-dictionary-92c328ff", cx);
    let mut spec = DialogWindowSpec::new(DIALOG_ID, title);
    spec.modality = Modality::Window;
    show_dialog_window(
        spec,
        move |window, cx| cx.new(|cx| AddedWordsView::new(spelling.clone(), window, cx)),
        cx,
    );
}
