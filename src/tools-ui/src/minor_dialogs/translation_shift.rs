use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use hikari_grid_core::{TranslationMove, move_translation};
use hikari_shell::{CommandAvailability, DialogContent};

use super::kit::{self, DialogBody, Palette, body_column, button, tr};
use super::{active_session, with_active_session};

const DIALOG_ID: &str = "translationShift";

pub(super) fn open(cx: &mut App) {
    kit::open_dialog(DIALOG_ID, false, cx, |_, cx| TranslationShiftWindow {
        focus: cx.focus_handle(),
        default_button: cx.focus_handle().tab_stop(true),
    });
}

pub(super) fn availability(cx: &App) -> CommandAvailability {
    let shows_original = with_active_session(cx, |s| {
        s.document().script_info(b"TLMode Showtl") == Some(b"Yes".as_slice())
    });
    match shows_original {
        Some(true) => CommandAvailability::Enabled,
        _ => CommandAvailability::Disabled(None),
    }
}

const MOVES: [(TranslationMove, &str, &str); 6] = [
    (
        TranslationMove::AddOriginalLine,
        "translation-add-line",
        "translation-a-blank-line-before-the-11cb1d2d",
    ),
    (
        TranslationMove::AddTranslationLine,
        "translation-add-line",
        "translation-a-blank-line-before-the-0cd0ed9a",
    ),
    (
        TranslationMove::JoinOriginal,
        "translation-join-lines",
        "translation-joins-the-selected-line-with-eb842ff7",
    ),
    (
        TranslationMove::JoinTranslation,
        "translation-join-lines",
        "translation-joins-the-selected-line-with-15047200",
    ),
    (
        TranslationMove::DeleteOriginalLine,
        "translation-delete-line",
        "translation-deletes-the-selected-line-the-44dab858",
    ),
    (
        TranslationMove::DeleteTranslationLine,
        "translation-delete-line",
        "translation-deletes-the-selected-line-the-9eb70e2e",
    ),
];

struct TranslationShiftWindow {
    focus: FocusHandle,
    default_button: FocusHandle,
}

fn shift(mv: TranslationMove, cx: &mut App) {
    let Some((_, entity)) = active_session(cx) else {
        return;
    };
    entity
        .update(cx, |s, cx| {
            s.update_session(cx, |session| move_translation(session, mv, None))
        })
        .ok();
}

fn bold_lead(text: SharedString) -> AnyElement {
    match text.split_once(':') {
        Some((lead, rest)) => div()
            .child(
                gpui::StyledText::new(format!("{lead}:{rest}")).with_highlights([(
                    0..lead.len(),
                    gpui::HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    },
                )]),
            )
            .into_any_element(),
        None => div().child(text).into_any_element(),
    }
}

impl Focusable for TranslationShiftWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for TranslationShiftWindow {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "translation-translation-matching-options")
    }

    fn natural_width(&self) -> f32 {
        966.0
    }

    fn default_button(&self, _cx: &App) -> Option<FocusHandle> {
        Some(self.default_button.clone())
    }

    fn press_enter(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        kit::finish(DIALOG_ID, false, cx);
    }
}

impl DialogContent for TranslationShiftWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            button(
                "translationShiftClose",
                tr(cx, "translation-close"),
                true,
                true,
                |_, _, cx| kit::finish(DIALOG_ID, false, cx),
            )
            .track_focus(&self.default_button)
            .into_any_element(),
        ]
    }
}

impl Render for TranslationShiftWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let help = div()
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(bold_lead(tr(cx, "translation-original-the-text")))
            .child(bold_lead(tr(cx, "translation-translation-the-text")));
        let heading = |text: SharedString| {
            div()
                .text_color(p.muted)
                .font_weight(super::kit::DEMI_BOLD)
                .child(text)
                .into_any_element()
        };
        let mut cells = vec![
            heading(tr(cx, "translation-original")),
            heading(tr(cx, "translation-translation")),
        ];
        for (i, (mv, name, hint)) in MOVES.into_iter().enumerate() {
            cells.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div().flex().flex_row().child(
                            button(
                                ("translationMove", i),
                                tr(cx, name),
                                false,
                                true,
                                move |_, _, cx| shift(mv, cx),
                            )
                            .min_width(96.0),
                        ),
                    )
                    .child(div().text_color(p.muted).child(tr(cx, hint)))
                    .into_any_element(),
            );
        }
        div()
            .track_focus(&self.focus)
            .w(px(self.body_width()))
            .flex()
            .flex_col()
            .child(
                body_column().child(help).child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap_x(px(20.0))
                        .gap_y(px(12.0))
                        .children(cells),
                ),
            )
    }
}
