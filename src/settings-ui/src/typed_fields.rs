use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Context, Focusable as _, MouseDownEvent, WeakEntity, Window};

use crate::panel::SettingsPanelView;

const TYPING_SETTLES: Duration = Duration::from_millis(500);

/// A click on an empty part of a row saves what was typed and leaves the focus where it is.
pub(crate) fn save_on_empty_click(
    panel: WeakEntity<SettingsPanelView>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    move |_, window, cx| {
        if window.default_prevented() {
            return;
        }
        window.prevent_default();
        let _ = panel.update(cx, |this, cx| this.save_typed_fields(cx));
    }
}

impl SettingsPanelView {
    pub(crate) fn remember_text(&mut self, key: &str, cx: &App) {
        if let Some(input) = self.inputs.get_mut(key) {
            input.before = Some(input.typed(cx));
        }
    }

    pub(crate) fn save_text_soon(&mut self, key: &str, cx: &mut Context<Self>) {
        let key = key.to_owned();
        self.text_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_SETTLES).await;
            let _ = this.update(cx, |this, cx| {
                let unsaved = this.inputs.get(&key).and_then(|input| input.unsaved(cx));
                if let Some((save, text)) = unsaved {
                    save(this, &text, cx);
                }
            });
        }));
    }

    /// Puts back the text the focused field had when it got the focus; false when it is unchanged.
    pub(crate) fn undo_typing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let focused = self
            .inputs
            .values()
            .find(|input| input.field.read(cx).focus_handle(cx).is_focused(window));
        let Some(input) = focused else {
            return false;
        };
        let Some(before) = input.before.clone().filter(|text| *text != input.typed(cx)) else {
            return false;
        };
        let (field, save) = (input.field.clone(), Rc::clone(&input.save));
        self.text_save = None;
        field.update(cx, |field, cx| field.set_value(before.clone(), window, cx));
        save(self, &before, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_settings::{WindowId, catalogue_section_of, ids};

    use super::*;
    use crate::column::tests::{draw_all_frames, new_settings, open};

    #[gpui::test]
    fn typed_text_is_saved_when_typing_stops_and_escape_puts_the_old_text_back(
        cx: &mut TestAppContext,
    ) {
        let settings = new_settings(cx);
        let (panel, cx) = open(settings.clone(), cx);
        let language = ids::TRANSLATION_SOURCE_LANGUAGE;
        let stored = |cx: &App| settings.read(cx).text(language, WindowId::YOURS);

        let section = catalogue_section_of(language);
        panel.update(cx, |panel, cx| panel.select_section(section, cx));
        draw_all_frames(cx);
        cx.update(|window, cx| {
            window.activate_window();
            let field = panel.read(cx).inputs[language].field.clone();
            field.update(cx, |field, cx| field.focus(window, cx));
        });
        cx.run_until_parked();
        cx.simulate_input("fr");
        cx.executor().advance_clock(TYPING_SETTLES);
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(stored(cx), "fr"));

        cx.update(|window, cx| {
            assert!(panel.update(cx, |panel, cx| panel.undo_typing(window, cx)));
            assert_eq!(stored(cx), "");
            assert!(!panel.update(cx, |panel, cx| panel.undo_typing(window, cx)));
        });
    }
}
