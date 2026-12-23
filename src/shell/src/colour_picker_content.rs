use gpui::{
    Context, Div, Entity, FocusHandle, IntoElement, KeyDownEvent, MouseButton, Render,
    SharedString, Subscription, Window, accesskit, canvas, div, prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState};

use crate::colour_picker_parts::{
    HUE_WIDTH, SPECTRUM, SWATCH_GRID_WIDTH, SwatchGrid, arrow_step, channel_at, hue_strip, opaque,
    screen_pixels, spectrum, step_channel,
};
use crate::colour_popover::{ColourMode, ColourPopover};
use crate::controls::{
    Button, CheckBox, ControlColours, Popover, SpinBox, SpinBoxEvent, Tab, TabBar, TextField,
    icon_element, rgba, with_tooltip,
};
use crate::{LayoutDirection, LocaleDirectionExt as _};

const MODES: [ColourMode; 3] = [ColourMode::Rgb, ColourMode::Hsl, ColourMode::Hsv];
pub(crate) const POPOVER_PADDING: f32 = 12.0;

#[derive(Clone, Copy)]
enum ColourText {
    Hex,
    Ass,
    Html,
}

impl ColourText {
    const ALL: [Self; 3] = [Self::Hex, Self::Ass, Self::Html];

    fn of(self, picker: &ColourPopover) -> &str {
        match self {
            Self::Hex => picker.hex_text(),
            Self::Ass => picker.ass_text(),
            Self::Html => picker.html_text(),
        }
    }
}

struct TextEntry {
    input: Entity<InputState>,
    shown: String,
}

fn text_input(text: &str, window: &mut Window, cx: &mut Context<InputState>) -> InputState {
    let mut input = InputState::new(window, cx);
    input.set_value(text.to_owned(), window, cx);
    input
}

/// Takes the number being typed into `spin`; whether that changed its value.
fn commit_typed(spin: &Entity<SpinBox>, window: &mut Window, cx: &mut gpui::App) -> bool {
    spin.update(cx, |spin, cx| {
        let before = spin.value();
        spin.commit(window, cx);
        spin.value() != before
    })
}

fn channels(picker: &ColourPopover, mode: ColourMode) -> [u8; 3] {
    let of = |c: hikari_editor_core::Channels| [c.a, c.b, c.c];
    match mode {
        ColourMode::Rgb => {
            let c = picker.colour();
            [c.r, c.g, c.b]
        }
        ColourMode::Hsl => of(picker.hsl()),
        ColourMode::Hsv => of(picker.hsv()),
    }
}

/// The visible labels and, where Qt gave the field a longer one, the accessible names.
fn channel_names(mode: ColourMode) -> [(&'static str, &'static str); 3] {
    match mode {
        ColourMode::Rgb => [
            ("colours-red", "colours-red"),
            ("colours-green", "colours-green"),
            ("colours-blue", "colours-blue"),
        ],
        ColourMode::Hsl => [
            ("colours-hue", "colours-hsl-hue"),
            ("colours-saturation", "colours-hsl-saturation"),
            ("colours-lightness", "colours-lightness"),
        ],
        ColourMode::Hsv => [
            ("colours-hue", "colours-hsv-hue"),
            ("colours-saturation", "colours-hsv-saturation"),
            ("colours-value", "colours-value"),
        ],
    }
}

/// The inside of [`ColourPopover`], without a frame or padding. It owns the text fields, so create
/// it in the window that shows it; the colour itself stays in `picker`.
pub struct ColourPickerContent {
    picker: Entity<ColourPopover>,
    return_focus: Option<FocusHandle>,
    texts: [TextEntry; 3],
    alpha: Entity<SpinBox>,
    channels: [[Entity<SpinBox>; 3]; 3],
    eyedropper: FocusHandle,
    palette: FocusHandle,
    recent: FocusHandle,
    spectrum: FocusHandle,
    hue: FocusHandle,
    palette_current: usize,
    recent_current: usize,
    _subscriptions: Vec<Subscription>,
}

impl ColourPickerContent {
    pub fn new(picker: Entity<ColourPopover>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let content = cx.weak_entity();
        picker.update(cx, |picker, _| picker.set_content(content));
        let mut subscriptions = vec![
            cx.observe_in(&picker, window, |this, _, window, cx| {
                this.show_model(window, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.picker.update(cx, |picker, cx| picker.stop_dropper(cx));
                }
            }),
        ];

        let texts = ColourText::ALL.map(|text| {
            let shown = text.of(picker.read(cx)).to_owned();
            let input = cx.new(|cx| text_input(&shown, window, cx));
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Blur) {
                        this.commit_text(text, window, cx);
                    }
                },
            ));
            TextEntry { input, shown }
        });

        let mut spin_box = |value: u8, name: &str, cx: &mut Context<Self>| {
            let name = picker.read(cx).i18n().read(cx).get(name).into_owned();
            cx.new(|cx| {
                let mut spin = SpinBox::new(i64::from(value), 0, 255, window, cx);
                spin.set_aria_label(name, cx);
                spin
            })
        };
        let alpha = spin_box(picker.read(cx).colour().a, "colours-alpha", cx);
        let channel_boxes = MODES.map(|mode| {
            let values = channels(picker.read(cx), mode);
            let names = channel_names(mode);
            [0, 1, 2].map(|i| spin_box(values[i], names[i].1, cx))
        });
        subscriptions.push(cx.subscribe(&alpha, |this, _, _: &SpinBoxEvent, cx| {
            this.apply_alpha(cx);
        }));
        for (mode, boxes) in MODES.into_iter().zip(&channel_boxes) {
            for (index, spin) in boxes.iter().enumerate() {
                subscriptions.push(cx.subscribe(spin, move |this, _, _: &SpinBoxEvent, cx| {
                    this.apply_channel(mode, index, cx);
                }));
            }
        }

        let tab_stop = |cx: &mut Context<Self>| cx.focus_handle().tab_stop(true);
        Self {
            return_focus: window.focused(cx),
            texts,
            alpha,
            channels: channel_boxes,
            eyedropper: tab_stop(cx),
            palette: tab_stop(cx),
            recent: tab_stop(cx),
            spectrum: tab_stop(cx),
            hue: tab_stop(cx),
            palette_current: 0,
            recent_current: 0,
            _subscriptions: subscriptions,
            picker,
        }
    }

    /// Takes any half-typed field, then keeps the colour, as Enter and a click outside do.
    pub fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_fields(window, cx);
        self.picker.update(cx, |picker, cx| picker.accept(cx));
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_fields(window, cx);
        self.picker.update(cx, |picker, cx| picker.clear(cx));
        if let Some(focus) = &self.return_focus {
            window.focus(focus, cx);
        }
    }

    fn show_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for text in ColourText::ALL {
            if text.of(self.picker.read(cx)) != self.texts[text as usize].shown {
                self.show_text(text, window, cx);
            }
        }
        let alpha = self.picker.read(cx).colour().a;
        let mut stale = vec![(self.alpha.clone(), alpha)];
        for (mode, boxes) in MODES.into_iter().zip(&self.channels) {
            stale.extend(
                boxes
                    .iter()
                    .cloned()
                    .zip(channels(self.picker.read(cx), mode)),
            );
        }
        stale.retain(|(spin, value)| spin.read(cx).value() != i64::from(*value));
        for (spin, value) in stale {
            spin.update(cx, |spin, cx| spin.set_value(i64::from(value), window, cx));
        }
    }

    fn show_text(&mut self, text: ColourText, window: &mut Window, cx: &mut Context<Self>) {
        let shown = text.of(self.picker.read(cx)).to_owned();
        let entry = &mut self.texts[text as usize];
        entry.shown.clone_from(&shown);
        entry
            .input
            .update(cx, |input, cx| input.set_value(shown, window, cx));
    }

    fn commit_text(&mut self, text: ColourText, window: &mut Window, cx: &mut Context<Self>) {
        let entry = &self.texts[text as usize];
        let typed = entry.input.read(cx).value();
        if !self.picker.read(cx).is_open() || entry.shown.as_str() == &*typed {
            return;
        }
        self.picker.update(cx, |picker, cx| match text {
            ColourText::Hex => {
                picker.set_hex_text(&typed, cx);
            }
            ColourText::Ass => picker.set_ass_text(&typed, cx),
            ColourText::Html => picker.set_html_text(&typed, cx),
        });
        self.show_text(text, window, cx);
    }

    fn commit_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if commit_typed(&self.alpha, window, cx) {
            self.apply_alpha(cx);
        }
        let mode = self.picker.read(cx).mode();
        for index in 0..3 {
            if commit_typed(&self.channels[mode as usize][index], window, cx) {
                self.apply_channel(mode, index, cx);
            }
        }
        for text in ColourText::ALL {
            self.commit_text(text, window, cx);
        }
    }

    fn apply_alpha(&mut self, cx: &mut Context<Self>) {
        let alpha = self.alpha.read(cx).value() as u8;
        if alpha != self.picker.read(cx).colour().a {
            self.picker
                .update(cx, |picker, cx| picker.set_alpha(alpha, cx));
        }
    }

    fn apply_channel(&mut self, mode: ColourMode, index: usize, cx: &mut Context<Self>) {
        let value = self.channels[mode as usize][index].read(cx).value() as u8;
        let mut values = channels(self.picker.read(cx), mode);
        if values[index] == value {
            return;
        }
        values[index] = value;
        let [a, b, c] = values;
        self.picker.update(cx, |picker, cx| match mode {
            ColourMode::Rgb => picker.set_rgb(a, b, c, cx),
            ColourMode::Hsl => picker.set_hsl(a, b, c, cx),
            ColourMode::Hsv => picker.set_hsv(a, b, c, cx),
        });
    }

    fn text(&self, key: &str, cx: &Context<Self>) -> SharedString {
        let i18n = self.picker.read(cx).i18n();
        i18n.read(cx).get(key).into_owned().into()
    }

    fn labelled(&self, key: &str, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(self.muted(self.text(key, cx), cx))
    }

    fn muted(&self, text: SharedString, cx: &Context<Self>) -> Div {
        div()
            .text_color(rgba(ControlColours::active(cx).muted))
            .child(text)
    }

    fn text_field(
        &self,
        text: ColourText,
        id: &'static str,
        name: &str,
        cx: &Context<Self>,
    ) -> TextField {
        TextField::new(id, &self.texts[text as usize].input).aria_label(self.text(name, cx))
    }

    fn render_comparison(&self, dir: LayoutDirection, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let picker = self.picker.read(cx);
        let half = |id: &'static str, colour, name: String| {
            div()
                .id(id)
                .role(accesskit::Role::Image)
                .aria_label(name)
                .flex_1()
                .h_full()
                .bg(opaque(colour))
        };
        div()
            .flex()
            .flex_row_for(dir)
            .flex_1()
            .h(px(28.0))
            .rounded(px(2.0))
            .border_1()
            .border_color(rgba(c.control))
            .child(half(
                "colour-before",
                picker.original_colour(),
                picker.before_accessible_name(cx),
            ))
            .child(half(
                "colour-after",
                picker.colour(),
                picker.after_accessible_name(cx),
            ))
    }

    fn render_eyedropper(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let (enabled, dropping, unavailable) = self.picker.update(cx, |picker, cx| {
            (
                picker.eyedropper_enabled(),
                picker.dropping(),
                picker.unavailable_reason_text(cx),
            )
        });
        let name = self.text("colours-pick-a-colour-from-the", cx);
        let tip = if unavailable.is_empty() {
            name.clone()
        } else {
            unavailable.clone().into()
        };
        let border = if self.eyedropper.is_focused(window) {
            rgba(c.focus)
        } else if dropping {
            rgba(c.accent)
        } else {
            gpui::rgba(0)
        };
        let picker = self.picker.clone();
        let button = div()
            .id("colour-eyedropper")
            .role(accesskit::Role::Button)
            .aria_label(name)
            .when(!unavailable.is_empty(), |button| {
                button.aria_description(unavailable)
            })
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(2.0))
            .border_1()
            .border_color(border)
            .when(dropping, |button| button.bg(rgba(c.select)))
            .when(enabled, |button| {
                button
                    .track_focus(&self.eyedropper)
                    .when(!dropping, |button| {
                        button.hover(move |style| style.bg(rgba(c.raised)))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.prevent_default();
                            this.start_dropper(cx);
                        }),
                    )
                    .on_a11y_action(accesskit::Action::Click, move |_, _, cx| {
                        picker.update(cx, |picker, cx| picker.start_dropper(cx));
                    })
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key == "space" {
                            this.start_dropper(cx);
                            cx.stop_propagation();
                        }
                    }))
            })
            .children(icon_element(
                "eyedropper",
                16.0,
                c.text,
                !enabled,
                window,
                cx,
            ));
        with_tooltip(button, Some(tip))
    }

    fn start_dropper(&mut self, cx: &mut Context<Self>) {
        self.picker
            .update(cx, |picker, cx| picker.start_dropper(cx));
    }

    fn render_palette(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let picker = self.picker.read(cx);
        let swatches = picker
            .palette_colours()
            .iter()
            .enumerate()
            .map(|(i, &colour)| (colour, picker.palette_accessible_name(i, cx).into()))
            .collect();
        SwatchGrid {
            id: "colour-palette",
            label: self.text("colours-palette", cx),
            swatches,
            current: self.palette_current,
            focus: self.palette.clone(),
        }
        .render(
            |this: &mut Self, index, cx| {
                this.palette_current = index;
                this.picker
                    .update(cx, |picker, cx| picker.pick_palette(index, cx));
                cx.notify();
            },
            |this, index, cx| {
                this.palette_current = index;
                cx.notify();
            },
            window,
            cx,
        )
    }

    fn render_recent(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let picker = self.picker.read(cx);
        let swatches: Vec<_> = picker
            .visible_recent_colours()
            .iter()
            .enumerate()
            .map(|(i, &colour)| {
                let name = picker.recent_accessible_name(i).unwrap_or_default();
                (colour, name.into())
            })
            .collect();
        let label = self.text("colours-recent-colours", cx);
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(self.muted(label.clone(), cx))
            .child(
                SwatchGrid {
                    id: "colour-recent",
                    label,
                    current: self.recent_current.min(swatches.len().saturating_sub(1)),
                    swatches,
                    focus: self.recent.clone(),
                }
                .render(
                    |this: &mut Self, index, cx| {
                        this.recent_current = index;
                        this.picker
                            .update(cx, |picker, cx| picker.pick_recent(index, cx));
                        cx.notify();
                    },
                    |this, index, cx| {
                        this.recent_current = index;
                        cx.notify();
                    },
                    window,
                    cx,
                ),
            )
    }

    fn render_values(&self, dir: LayoutDirection, cx: &mut Context<Self>) -> impl IntoElement {
        let picker = self.picker.read(cx);
        let alpha_tip = self.text("colours-0-is-opaque-255-fully", cx);
        div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .child(
                self.labelled("colours-hex", cx)
                    .flex_grow(1.0)
                    .min_w(px(96.0))
                    .child(self.text_field(ColourText::Hex, "colour-hex", "colours-hex", cx)),
            )
            .when(picker.has_alpha(), |row| {
                row.child(
                    self.labelled("colours-alpha", cx)
                        .flex_none()
                        .w(px(92.0))
                        .child(with_tooltip(
                            div()
                                .id("colour-alpha")
                                .flex()
                                .flex_col()
                                .child(self.alpha.clone()),
                            Some(alpha_tip),
                        )),
                )
            })
            .when(picker.can_clear(), |row| {
                row.child(
                    div().flex_none().self_end().child(
                        Button::new("colour-none", self.text("colours-no-colour", cx))
                            .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx))),
                    ),
                )
            })
    }

    fn render_more(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, name) = if self.picker.read(cx).expanded() {
            ("colours-less", "colours-fewer-colour-options")
        } else {
            ("colours-more", "colours-more-colour-options")
        };
        div().flex().child(
            Button::new("colour-more", self.text(label, cx))
                .flat()
                .aria_label(self.text(name, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.picker
                        .update(cx, |picker, cx| picker.toggle_expanded(cx));
                })),
        )
    }

    fn render_compact(
        &self,
        dir: LayoutDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (note, cells) = self.picker.update(cx, |picker, cx| {
            let note = picker
                .dropper_note_visible(cx)
                .then(|| picker.dropper_note_text(cx));
            let cells = picker
                .screen_dropper_visible()
                .then(|| picker.dropper_cells().to_vec());
            (note, cells)
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(8.0))
                    .child(self.render_comparison(dir, cx))
                    .child(self.render_eyedropper(window, cx)),
            )
            .when_some(cells, |column, cells| {
                let name = self.text("colours-screen-pixels-around-the-pointer", cx);
                column.child(div().self_center().child(screen_pixels(
                    &cells,
                    name,
                    |this: &mut Self, index, cx| {
                        this.picker
                            .update(cx, |picker, cx| picker.pick_dropper_cell(index, cx));
                    },
                    cx,
                )))
            })
            .when_some(note, |column, note| {
                column.child(self.muted(note.into(), cx).max_w(px(SWATCH_GRID_WIDTH)))
            })
            .child(self.render_palette(window, cx))
            .child(self.render_recent(window, cx))
            .child(self.render_values(dir, cx))
            .child(self.render_more(cx))
    }

    fn set_hsv(
        picker: &Entity<ColourPopover>,
        change: impl FnOnce([u8; 3]) -> [u8; 3],
        cx: &mut gpui::App,
    ) {
        picker.update(cx, |picker, cx| {
            let [h, s, v] = change(channels(picker, ColourMode::Hsv));
            picker.set_hsv(h, s, v, cx);
        });
    }

    fn render_full(
        &self,
        dir: LayoutDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let [hue, saturation, value] = channels(self.picker.read(cx), ColourMode::Hsv);
        let mode = self.picker.read(cx).mode();
        let switch_clicks = self.picker.read(cx).switch_clicks();

        let picker = self.picker.clone();
        let spectrum = spectrum(
            (hue, saturation, value),
            self.text("colours-saturation-and-value", cx),
            &self.spectrum,
            move |at, _, cx| {
                Self::set_hsv(
                    &picker,
                    |[h, _, _]| [h, channel_at(at.x), channel_at(at.y)],
                    cx,
                );
            },
            window,
            cx,
        )
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            let Some((across, down)) = arrow_step(event) else {
                return;
            };
            Self::set_hsv(
                &this.picker,
                |[h, s, v]| [h, step_channel(s, across), step_channel(v, down)],
                cx,
            );
            cx.stop_propagation();
        }));

        let picker = self.picker.clone();
        let hue_strip = hue_strip(
            hue,
            self.text("colours-hue", cx),
            &self.hue,
            move |at, _, cx| Self::set_hsv(&picker, |[_, s, v]| [channel_at(at.y), s, v], cx),
            window,
            cx,
        )
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            let Some((0, down)) = arrow_step(event) else {
                return;
            };
            Self::set_hsv(&this.picker, |[h, s, v]| [step_channel(h, down), s, v], cx);
            cx.stop_propagation();
        }));

        let names = channel_names(mode);
        let value_row = div()
            .flex()
            .flex_row_for(dir)
            .gap(px(8.0))
            .children([0, 1, 2].map(|i| {
                self.labelled(names[i].0, cx)
                    .flex_1()
                    .min_w(px(80.0))
                    .child(self.channels[mode as usize][i].clone())
            }));
        let text_fields = [
            (
                ColourText::Ass,
                "colour-ass",
                "colours-ass",
                "colours-ass-colour",
            ),
            (
                ColourText::Html,
                "colour-html",
                "colours-html",
                "colours-html-colour",
            ),
        ]
        .map(|(text, id, label, name)| {
            self.labelled(label, cx)
                .flex_1()
                .min_w(px(100.0))
                .child(self.text_field(text, id, name, cx))
        });
        let texts = div()
            .flex()
            .flex_row_for(dir)
            .gap(px(8.0))
            .children(text_fields);

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(SPECTRUM + 8.0 + HUE_WIDTH))
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(8.0))
                    .child(spectrum)
                    .child(hue_strip),
            )
            .child(
                TabBar::new(
                    "colour-mode",
                    ["colours-rgb", "colours-hsl", "colours-hsv"]
                        .map(|key| Tab::new(self.text(key, cx)))
                        .into(),
                    mode as usize,
                )
                .aria_label(self.text("colours-colour-values", cx))
                .on_select({
                    let picker = self.picker.clone();
                    move |index, _, cx| {
                        picker.update(cx, |picker, cx| picker.set_mode(MODES[index], cx));
                    }
                }),
            )
            .child(value_row)
            .child(texts)
            .child(
                CheckBox::new(
                    "colour-switch-clicks",
                    self.text("colours-click-opens-the-picker-right", cx),
                )
                .wrap()
                .tooltip(self.text("colours-off-click-opens-the-colour", cx))
                .checked(switch_clicks)
                .on_toggle({
                    let picker = self.picker.clone();
                    move |on, _, cx| {
                        picker.update(cx, |picker, cx| picker.set_switch_clicks(on, cx));
                    }
                }),
            )
    }
}

impl Render for ColourPickerContent {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = self.picker.read(cx).i18n().read(cx).direction();
        let expanded = self.picker.read(cx).expanded();
        let full = expanded.then(|| self.render_full(dir, window, cx).into_any_element());
        let compact = self.render_compact(dir, window, cx);
        let measured = self.picker.clone();
        div()
            .relative()
            .flex()
            .flex_row_for(dir)
            .items_start()
            .gap(px(16.0))
            .child(compact)
            .children(full)
            .when(expanded, |row| {
                row.child(
                    canvas(
                        move |bounds, _, cx| {
                            let around = px(2.0 * (POPOVER_PADDING + Popover::MARGIN));
                            let full =
                                size(bounds.size.width + around, bounds.size.height + around);
                            measured.update(cx, |picker, _| picker.set_full_size(full));
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
            })
    }
}
