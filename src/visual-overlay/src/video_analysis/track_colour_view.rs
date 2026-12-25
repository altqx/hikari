use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FocusHandle, Focusable,
    IntoElement, Pixels, Render, SharedString, Subscription, Window, div, prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_settings::WindowId;
use hikari_shell::controls::{BODY_TEXT, Button, CheckBox, FieldInput, Tab, TabBar, TextField};
use hikari_shell::{
    AppDialog, DialogContent, LocaleDirectionExt as _, dialog_body, program_direction,
    show_dialog_window,
};
use hikari_video::analysis::{ColourTrackOptions, KeyColour};

use super::point_picker::{NATURAL_WIDTH, SharedParts, bold, swatch};
use super::{Mode, VideoAnalysis, hex, key_rgba, open, problem_text, raise_open};
use crate::host::commit_typed_text;
use crate::motion_window::tr;
use crate::views::translate;
use crate::widgets::{Palette, row};

const COLOUR_TAGS: [&str; 4] = ["\\c", "\\2c", "\\3c", "\\4c"];
const ALPHA_TAGS: [&str; 5] = ["\\alpha", "\\1a", "\\2a", "\\3a", "\\4a"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ends {
    Sign,
    Background,
}

impl Ends {
    const ALL: [Self; 2] = [Self::Sign, Self::Background];

    const fn label(self) -> &'static str {
        match self {
            Self::Sign => "video-sign-colour",
            Self::Background => "video-background-colour",
        }
    }

    const fn of(self, options: &ColourTrackOptions) -> KeyColour {
        match self {
            Self::Sign => options.sign,
            Self::Background => options.background,
        }
    }

    fn set(self, colour: KeyColour, options: &mut ColourTrackOptions) {
        match self {
            Self::Sign => options.sign = colour,
            Self::Background => options.background = colour,
        }
    }
}

/// qt-final `TrackColourDialog`: writes the point's colour on every frame as `\t` steps.
struct TrackColourView {
    parts: SharedParts,
    hex: [Entity<InputState>; 2],
    ends_width: Rc<Cell<Pixels>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for TrackColourView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.parts.picker.focus_handle(cx)
    }
}

impl TrackColourView {
    fn new(analysis: Entity<VideoAnalysis>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![cx.observe_in(&analysis, window, |this, _, window, cx| {
            this.sync(window, cx);
            cx.notify();
        })];
        let hex = Ends::ALL.map(|end| {
            let input = cx.new(|cx| InputState::new(window, cx));
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        this.take_hex(end, window, cx);
                    }
                },
            ));
            input
        });
        let this = cx.weak_entity();
        let accept = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.apply(window, cx));
        });
        let view = Self {
            parts: SharedParts::new(analysis, accept, window, cx),
            hex,
            ends_width: Rc::default(),
            _subscriptions: subscriptions,
        };
        view.sync(window, cx);
        view
    }

    fn sync(&self, window: &mut Window, cx: &mut App) {
        self.parts.sync(window, cx);
        for end in Ends::ALL {
            let input = &self.hex[end as usize];
            if !input.read(cx).focus_handle(cx).is_focused(window) {
                self.show_hex(end, window, cx);
            }
        }
    }

    fn show_hex(&self, end: Ends, window: &mut Window, cx: &mut App) {
        let KeyColour { r, g, b } = end.of(&self.parts.analysis.read(cx).colour_options);
        let text = hex([r, g, b]);
        let input = &self.hex[end as usize];
        if *input.read(cx).value() != *text {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    fn take_hex(&self, end: Ends, window: &mut Window, cx: &mut App) {
        if let Some(colour) = parse_hex(&self.hex[end as usize].read(cx).value()) {
            self.change(cx, |options| end.set(colour, options));
        }
        self.show_hex(end, window, cx);
    }

    fn change(&self, cx: &mut App, change: impl FnOnce(&mut ColourTrackOptions)) {
        self.parts
            .analysis
            .update(cx, |analysis, cx| analysis.set_colour_options(cx, change));
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for end in Ends::ALL {
            self.take_hex(end, window, cx);
        }
        self.parts.apply(window, cx);
    }

    fn targets(&self, ready: bool, cx: &mut Context<Self>) -> Div {
        let options = self.parts.analysis.read(cx).colour_options;
        let tabs = vec![
            Tab {
                enabled: ready,
                ..Tab::new(translate(cx, "video-colour-afb30090"))
            },
            Tab {
                enabled: ready,
                ..Tab::new(translate(cx, "video-alpha"))
            },
        ];
        let weak = cx.weak_entity();
        let tab_bar = TabBar::new("track-colour-mode", tabs, usize::from(options.alpha)).on_select(
            move |index, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.change(cx, |options| options.alpha = index == 1);
                });
            },
        );
        let mut targets = row(8.0, program_direction(cx)).child(tab_bar);
        let names: &[&'static str] = if options.alpha {
            &ALPHA_TAGS
        } else {
            &COLOUR_TAGS
        };
        for (index, name) in names.iter().enumerate() {
            let target = target_of(options, index);
            let weak = cx.weak_entity();
            targets = targets.child(
                div()
                    .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                    .child(
                        CheckBox::new(("track-colour-target", index), *name)
                            .checked(target.0)
                            .disabled(!ready || !target.1)
                            .on_toggle(move |on, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.change(cx, |options| set_target(options, index, on));
                                });
                            }),
                    ),
            );
        }
        let weak = cx.weak_entity();
        targets.child(
            CheckBox::new(
                "track-colour-skip-repeats",
                translate(cx, "video-skip-repeated-colours"),
            )
            .checked(options.skip_repeats)
            .disabled(!ready)
            .tooltip(tr(
                cx,
                "video-a-frame-whose-value-is",
                None,
                &[("arg1", "\\t".to_owned())],
            ))
            .on_toggle(move |on, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.change(cx, |options| options.skip_repeats = on);
                });
            }),
        )
    }

    fn ends_row(&self, ready: bool, p: &Palette, cx: &mut Context<Self>) -> Div {
        let analysis = self.parts.analysis.read(cx);
        let (options, point) = (analysis.colour_options, analysis.colour());
        let (width, view) = (self.ends_width.clone(), cx.entity_id());
        let mut ends = row(8.0, program_direction(cx))
            .h(px(30.0))
            .whitespace_nowrap()
            .on_children_prepainted(move |ends, window, _| {
                let left = ends.iter().map(Bounds::left).fold(Pixels::MAX, Pixels::min);
                let right = ends.iter().map(Bounds::right).fold(left, Pixels::max);
                if (width.replace(right - left) - (right - left)).abs() > px(0.5) {
                    window.on_next_frame(move |_, cx| cx.notify(view));
                }
            });
        for end in Ends::ALL {
            let label = translate(cx, end.label());
            let weak = cx.weak_entity();
            ends = ends.child(
                row(6.0, program_direction(cx))
                    .flex_none()
                    .child(label.clone())
                    .child(swatch(Some(end.of(&options)), p))
                    .child(
                        div().w(px(86.0)).child(
                            TextField::new(
                                ("track-colour-hex", end as usize),
                                &self.hex[end as usize],
                            )
                            .font(hikari_theme::DEFAULT_MONO_FONT_FAMILY, BODY_TEXT)
                            .filter(hex_input)
                            .disabled(!ready)
                            .aria_label(label),
                        ),
                    )
                    .child(
                        Button::new(
                            ("track-colour-from-point", end as usize),
                            translate(cx, "video-use-the-point-s-colour"),
                        )
                        .flat()
                        .side_padding(7.0)
                        .disabled(!ready)
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                if let Some(colour) = point {
                                    this.change(cx, |options| end.set(colour, options));
                                }
                            });
                        }),
                    ),
            );
        }
        ends
    }

    fn strip(&self, p: &Palette, cx: &App) -> Div {
        let analysis = self.parts.analysis.read(cx);
        let mut strip = div()
            .h(px(22.0))
            .w_full()
            .flex()
            .flex_row_for(p.dir)
            .rounded(px(3.0))
            .bg(p.field)
            .border_1()
            .border_color(p.line)
            .overflow_hidden();
        if let Some(line) = analysis.lines.first().filter(|_| !analysis.reading) {
            for frame in line.frames.first..line.frames.first + line.frames.count {
                let colour = analysis.colours.get(&frame).copied().flatten();
                strip = strip.child(
                    div()
                        .flex_1()
                        .h_full()
                        .when_some(colour, |cell, colour| cell.bg(key_rgba(colour))),
                );
            }
        }
        strip
    }
}

fn target_of(options: ColourTrackOptions, index: usize) -> (bool, bool) {
    match (options.alpha, index) {
        (false, _) => (options.colours[index], true),
        (true, 0) => (options.all_alpha, true),
        (true, _) => (options.alphas[index - 1], !options.all_alpha),
    }
}

fn set_target(options: &mut ColourTrackOptions, index: usize, on: bool) {
    match (options.alpha, index) {
        (false, _) => options.colours[index] = on,
        (true, 0) => options.all_alpha = on,
        (true, _) => options.alphas[index - 1] = on,
    }
}

impl Render for TrackColourView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let analysis = self.parts.analysis.read(cx);
        let ready = analysis.ready();
        let alpha = analysis.colour_options.alpha;
        let tracked = analysis
            .track
            .as_ref()
            .map(|track| i64::from(track.frames()));
        let tracked = tracked.map(|frames| {
            let text = tr(
                cx,
                "video-after-effects-data-frames-from",
                Some(frames),
                &[],
            );
            div().text_color(p.muted).child(SharedString::from(text))
        });
        let point = self
            .parts
            .point_row(cx)
            .child(
                self.parts
                    .follow_box("video-moves-the-point-with-after-7ff38584", cx),
            )
            .children(tracked);
        let titled = |title: &'static str, content: AnyElement, cx: &App| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(bold(translate(cx, title)))
                .child(content)
        };
        let body = self
            .parts
            .body(cx)
            .child(point)
            .child(self.targets(ready, cx))
            .when(alpha, |body| body.child(self.ends_row(ready, &p, cx)))
            .child(titled(
                "video-colour-on-each-frame",
                self.strip(&p, cx).into_any_element(),
                cx,
            ))
            .child(titled(
                "video-result",
                self.parts.result_field(cx).into_any_element(),
                cx,
            ))
            .children(self.parts.problem(cx));
        let ends_width = if alpha {
            self.ends_width.get()
        } else {
            px(0.0)
        };
        dialog_body(NATURAL_WIDTH.max(f32::from(ends_width)), body)
    }
}

impl AppDialog for TrackColourView {
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply(window, cx);
    }
}

impl DialogContent for TrackColourView {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![self.parts.progress(cx)]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let this = cx.weak_entity();
        let apply = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.apply(window, cx));
        });
        self.parts.buttons(apply, cx)
    }
}

fn parse_hex(text: &str) -> Option<KeyColour> {
    if hex_input(text) != FieldInput::Acceptable {
        return None;
    }
    let digits = text.strip_prefix('#').unwrap_or(text);
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some(KeyColour { r, g, b })
}

fn hex_input(text: &str) -> FieldInput {
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() > 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        FieldInput::Invalid
    } else if digits.len() < 6 {
        FieldInput::Intermediate
    } else {
        FieldInput::Acceptable
    }
}

/// Opens Track colour for the selected lines, or returns the reason it can't.
pub fn open_track_colour(shell: WindowId, cx: &mut App) -> Result<(), SharedString> {
    let mode = Mode::TrackColour;
    if raise_open(mode, cx) {
        return Ok(());
    }
    commit_typed_text(shell, cx);
    let analysis = open(shell, mode, cx).map_err(|problem| problem_text(problem, mode, cx))?;
    let mut spec = super::dialog_spec(&analysis, cx);
    spec.shrink = size(px(0.0), px(115.0));
    show_dialog_window(
        spec,
        move |window, cx| cx.new(|cx| TrackColourView::new(analysis.clone(), window, cx)),
        cx,
    );
    Ok(())
}
