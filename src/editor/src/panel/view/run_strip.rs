use hikari_editor_core::{RunKind, TagRunInfo};
use hikari_i18n::FluentArgs;

use super::*;

const SPACING: f32 = 4.0;
const CHIP_PADDING: f32 = 3.0;
const CHIP_LEFT: f32 = 4.0;
const CHIP_RIGHT: f32 = 6.0;
const CHIP_RADIUS: f32 = 3.0;
const SWATCH: f32 = 10.0;
const TEXT_MAXIMUM: f32 = 180.0;
const SHORTCUTS: i32 = 9;

fn kind_key(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Italic => "translation-italic",
        RunKind::Bold => "translation-bold",
        RunKind::Underline => "translation-underline",
        RunKind::Strikeout => "translation-strikeout",
        RunKind::Colour => "translation-colour",
        RunKind::Transparency => "translation-transparency",
        RunKind::Font => "translation-font",
        RunKind::Size => "translation-size",
        RunKind::Scale => "translation-scale",
        RunKind::Spacing => "translation-spacing",
        RunKind::Rotation => "translation-rotation",
        RunKind::Shear => "translation-shear",
        RunKind::Border => "translation-border",
        RunKind::Shadow => "translation-shadow",
        RunKind::Blur => "translation-blur",
        RunKind::Animation => "translation-animation",
        RunKind::Style => "translation-style",
    }
}

impl EditorPanel {
    pub(in crate::panel) fn render_karaoke_note(
        &self,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        let session = self.active_session.as_ref()?.read(cx).session();
        if !self.state.translation_mode() || !self.state.karaoke_left_out(session) {
            return None;
        }
        let note = self.tr("translation-karaoke-line-the-tags-before", cx);
        Some(
            div()
                .id("karaokeCarryNotice")
                .a11y_static_text(note.clone())
                .flex_none()
                .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
                .child(note),
        )
    }

    pub(in crate::panel) fn render_run_strip(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !self.state.translation_mode() {
            return None;
        }
        let runs = self.tag_runs(cx);
        if runs.is_empty() {
            return None;
        }
        let chips: Vec<_> = runs
            .iter()
            .map(|run| self.render_run_chip(run, cx))
            .collect();
        Some(
            div()
                .id("runStrip")
                .flex_none()
                .flex()
                .flex_row_for(self.layout_dir)
                .flex_wrap()
                .gap(px(SPACING))
                .children(chips),
        )
    }

    fn run_kinds_text(&self, run: &TagRunInfo, cx: &App) -> String {
        if run.kinds.is_empty() {
            return self.tr("translation-formatting", cx).to_string();
        }
        run.kinds
            .iter()
            .map(|kind| self.tr(kind_key(*kind), cx).to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn run_tip(&self, run: &TagRunInfo, kinds: &str, cx: &App) -> SharedString {
        let i18n = self.i18n.read(cx).runtime();
        let keys = run_action(run)
            .and_then(|action| shortcut_text(&action, cx))
            .filter(|keys| !keys.is_empty());
        let how = match keys {
            Some(keys) => i18n.format(
                "translation-select-text-in-the-translation-fede8f9c",
                &FluentArgs::from_iter([("arg1", keys.to_string())]),
            ),
            None => i18n
                .get("translation-select-text-in-the-translation-bd09a35e")
                .into_owned(),
        };
        let what = i18n.format("translation-run-f9be9553", &run_args(run, kinds));
        format!("{what}\n{how}").into()
    }

    fn render_run_chip(
        &self,
        run: &TagRunInfo,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let kinds = self.run_kinds_text(run, cx);
        let i18n = self.i18n.read(cx).runtime();
        let name = i18n.format("translation-run-24e38ab7", &run_args(run, &kinds));
        let state = self.tr(
            if run.placed {
                "translation-placed"
            } else {
                "translation-not-placed"
            },
            cx,
        );
        let tip = self.run_tip(run, &kinds, cx);
        let editable = self.state.editable();
        let tint = |opacity: f32| theme.tint_fill(roles.accent(), opacity).to_hsla();
        let (rest, hovered, line) = if run.placed {
            (tint(0.2), tint(0.3), roles.accent())
        } else {
            (
                gpui::transparent_black(),
                roles.raised().to_hsla(),
                roles.line(),
            )
        };
        let number = usize::try_from(run.number).unwrap_or_default();
        let action = run_action(run);
        let badge = div()
            .flex()
            .items_center()
            .justify_center()
            .min_w(px(SWATCH + 2.0 * CHIP_PADDING))
            .px(px(CHIP_PADDING))
            .rounded_full()
            .border_1()
            .border_color(colour_to_rgba(roles.accent()))
            .type_role(TypeRole::SMALL, cx)
            .when(run.placed, |badge| {
                badge
                    .bg(colour_to_rgba(roles.accent()))
                    .text_color(colour_to_rgba(roles.on_accent()))
            })
            .child(SharedString::from(run.number.to_string()));
        let text = div()
            .max_w(px(TEXT_MAXIMUM))
            .truncate()
            .when(run.italic, |text| text.italic())
            .when(run.bold, |text| text.font_weight(FontWeight::BOLD))
            .when(run.underline, |text| text.underline())
            .when(run.strikeout, |text| text.line_through())
            .child(SharedString::from(run.text.clone()));
        let chip = div()
            .id(("runChip", number))
            .a11y_button(name)
            .aria_description(state)
            .flex_none()
            .flex()
            .flex_row_for(self.layout_dir)
            .items_center()
            .gap(px(SPACING))
            .py(px(CHIP_PADDING))
            .ps_for(self.layout_dir, px(CHIP_LEFT))
            .pe_for(self.layout_dir, px(CHIP_RIGHT))
            .rounded(px(CHIP_RADIUS))
            .border_1()
            .border_color(colour_to_rgba(line))
            .bg(rest)
            .when(editable, |chip| {
                chip.hover(move |style| style.bg(hovered))
                    .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                        let sets_shortcut = action
                            .as_ref()
                            .is_some_and(|action| this.sets_shortcut(action, click, window, cx));
                        if !sets_shortcut {
                            this.place_run_in_translation(number, Some(window), cx);
                        }
                    }))
            })
            .child(badge)
            .children(run.colour.map(|[red, green, blue]| {
                div()
                    .flex_none()
                    .size(px(SWATCH))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .bg(colour_to_rgba(Colour(u32::from_be_bytes([
                        0xFF, red, green, blue,
                    ]))))
            }))
            .child(text)
            .child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(kinds)),
            );
        with_tip(chip, tip)
    }
}

fn run_action(run: &TagRunInfo) -> Option<String> {
    (run.number <= SHORTCUTS).then(|| format!("EDITBOX_PLACE_RUN_{}", run.number))
}

fn run_args(run: &TagRunInfo, kinds: &str) -> FluentArgs<'static> {
    FluentArgs::from_iter([
        ("arg1", run.number.to_string()),
        ("arg2", run.text.clone()),
        ("arg3", kinds.to_owned()),
    ])
}
