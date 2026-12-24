use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyboardButton, ObjectFit, ParentElement as _, Render,
    RenderImage, SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _,
    TextRun, Window, accesskit, div, img, prelude::FluentBuilder as _, px,
};
use hikari_panel_video::{SnapshotPicture, SnapshotPixels, VideoSnapshot};
use hikari_shell::controls::{ControlColours, FooterRole, focus_outline, tab_focused};
use hikari_shell::{DialogContent, DialogWindowSpec, Modality, active_theme, dialog_text_size};
use hikari_theme::UiFont;
use hikari_tools::resample::{ResolutionChoice, resolution_preview_script, same_shape};
use hikari_tools::script_resolution::Resolution;
use hikari_video::overlay::{RenderSnapshot, composite_overlay_plain};
use image::{DynamicImage, Frame, RgbImage, RgbaImage, imageops};
use smallvec::smallvec;

use super::dialog_window::{
    accept, body_text, check_box, default_button, footer, icon, open_hosted, palette, spoken_text,
    tr, tr_args,
};

const ID: &str = "resolutionQuestion";
const CARD_PICTURE: u32 = 280;
const MADE_PICTURE: u32 = 160;
const MADE_FRAME: f32 = MADE_PICTURE as f32 + 12.0;
const CARD_GAP: f32 = 12.0;
const NO_PICTURE_BGRA: [u8; 4] = [0x58, 0x50, 0x4A, 0xFF];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sizes {
    pub(crate) subtitles: Resolution,
    pub(crate) video: Resolution,
    pub(crate) missing_layout: bool,
}

pub(crate) struct Answer {
    pub(crate) choice: ResolutionChoice,
    pub(crate) set_layout: bool,
    pub(crate) dont_ask: bool,
}

type Answered = Box<dyn FnOnce(Answer, &mut App)>;

struct Card {
    choice: ResolutionChoice,
    id: &'static str,
    name_ftl: &'static str,
    text_ftl: &'static str,
}

struct ResolutionQuestion {
    sizes: Sizes,
    chosen: ResolutionChoice,
    set_layout: bool,
    dont_ask: bool,
    pictures: Vec<(ResolutionChoice, Arc<RenderImage>)>,
    default: FocusHandle,
    cards: Vec<FocusHandle>,
    answered: Option<Answered>,
}

/// qt-final's `ResolutionQuestion.qml`; closing it keeps the subtitles as they are.
pub(crate) fn ask_resolution(
    sizes: Sizes,
    picture: Option<VideoSnapshot>,
    answered: impl FnOnce(Answer, &mut App) + 'static,
    cx: &mut App,
) {
    let title = tr(cx, "conversion-open-video");
    open_hosted(ID, cx, move |_, cx| {
        let default = cx.focus_handle().tab_stop(true);
        let mut spec = DialogWindowSpec::new(ID, title);
        spec.modality = Modality::Window;
        spec.default_button = Some(default.clone());
        let view = cx.new(|cx| {
            draw_pictures(sizes, picture, cx);
            ResolutionQuestion {
                sizes,
                chosen: ResolutionChoice::Resample,
                set_layout: true,
                dont_ask: false,
                pictures: Vec::new(),
                default,
                cards: (0..4).map(|_| cx.focus_handle().tab_stop(true)).collect(),
                answered: Some(Box::new(answered)),
            }
        });
        let on_enter = view.clone();
        spec.on_enter = Some(Rc::new(move |_, cx| {
            on_enter.update(cx, |view, cx| view.answer(cx));
        }));
        let on_reject = view.clone();
        spec.on_reject = Some(Rc::new(move |_, cx| {
            let kept = Answer {
                choice: ResolutionChoice::Keep,
                set_layout: false,
                dont_ask: false,
            };
            on_reject.update(cx, |view, cx| view.finish(kept, cx));
        }));
        (view, spec)
    });
}

fn draw_pictures(
    sizes: Sizes,
    picture: Option<VideoSnapshot>,
    cx: &mut Context<ResolutionQuestion>,
) {
    let line = tr(cx, "conversion-a-line-of-dialogue");
    let sign = tr(cx, "conversion-sign");
    let mut choices = vec![ResolutionChoice::AsMade];
    choices.extend(cards(sizes).iter().map(|card| card.choice));
    cx.spawn(async move |view, cx| {
        let drawn = cx
            .background_executor()
            .spawn(async move { pictures_of(sizes, picture, &choices, &line, &sign) })
            .await;
        let _ = view.update(cx, |view, cx| {
            view.pictures = drawn;
            cx.notify();
        });
    })
    .detach();
}

fn pictures_of(
    sizes: Sizes,
    picture: Option<VideoSnapshot>,
    choices: &[ResolutionChoice],
    line: &str,
    sign: &str,
) -> Vec<(ResolutionChoice, Arc<RenderImage>)> {
    let picture = picture.and_then(|shot| {
        let size = picture_size(CARD_PICTURE, sizes.video);
        let SnapshotPicture {
            width,
            height,
            pixels,
        } = shot.draw().ok()?;
        let mut image = match pixels {
            SnapshotPixels::Rgb(rgb) => {
                DynamicImage::from(RgbImage::from_raw(width, height, rgb)?).into_rgba8()
            }
            SnapshotPixels::Rgba(rgba) => RgbaImage::from_raw(width, height, rgba)?,
        };
        for pixel in image.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let filter = imageops::FilterType::Triangle;
        Some(imageops::resize(&image, size.0, size.1, filter))
    });
    let mut renderer = hikari_libass::try_new_renderer();
    let mut drawn = Vec::with_capacity(choices.len());
    for &choice in choices {
        let as_made = choice == ResolutionChoice::AsMade;
        let (wide, canvas) = if as_made {
            (MADE_PICTURE, sizes.subtitles)
        } else {
            (CARD_PICTURE, sizes.video)
        };
        let (width, height) = picture_size(wide, canvas);
        let mut image = picture
            .clone()
            .filter(|_| !as_made)
            .unwrap_or_else(|| RgbaImage::from_pixel(width, height, image::Rgba(NO_PICTURE_BGRA)));
        if let Some(renderer) = &mut renderer {
            let snapshot = RenderSnapshot {
                script: resolution_preview_script(
                    sizes.subtitles,
                    sizes.video,
                    choice,
                    line.as_bytes(),
                    sign.as_bytes(),
                ),
                fonts: Vec::new(),
                default_family: String::new(),
                system_fonts: true,
            };
            if renderer.prepare(snapshot).is_ok()
                && let Ok(overlay) = renderer.render(1_000_000, width as i32, height as i32)
            {
                let (w, h) = (width as usize, height as usize);
                composite_overlay_plain(&overlay, &mut image, w, h, w * 4);
            }
        }
        drawn.push((
            choice,
            Arc::new(RenderImage::new(smallvec![Frame::new(image)])),
        ));
    }
    drawn
}

fn picture_size(width: u32, canvas: Resolution) -> (u32, u32) {
    let height = f64::from(width) * f64::from(canvas.height) / f64::from(canvas.width);
    (width, (height.round() as u32).max(1))
}

fn growth(sizes: Sizes) -> f64 {
    let wide = f64::from(sizes.video.width) / f64::from(sizes.subtitles.width);
    let high = f64::from(sizes.video.height) / f64::from(sizes.subtitles.height);
    (wide + high) / 2.0
}

fn is_wider(sizes: Sizes) -> bool {
    let aspect = |r: Resolution| f64::from(r.width) / f64::from(r.height);
    aspect(sizes.video) > aspect(sizes.subtitles)
}

fn cards(sizes: Sizes) -> Vec<Card> {
    let same = same_shape(sizes.subtitles, sizes.video);
    let grows = growth(sizes) > 1.0;
    let mut cards = vec![
        Card {
            choice: ResolutionChoice::Resample,
            id: "resolution-resample",
            name_ftl: "conversion-resample",
            text_ftl: if same {
                "conversion-fit-the-subtitles-to-the-6aea1849"
            } else {
                "conversion-fit-the-subtitles-to-the-f86012ec"
            },
        },
        Card {
            choice: ResolutionChoice::Keep,
            id: "resolution-keep",
            name_ftl: "conversion-keep-as-is",
            text_ftl: if same {
                "conversion-change-nothing-they-still-fit"
            } else if is_wider(sizes) {
                "conversion-change-nothing-the-picture-is-b44ef57d"
            } else {
                "conversion-change-nothing-the-picture-is-c7b09f81"
            },
        },
    ];
    if !same {
        cards.push(Card {
            choice: ResolutionChoice::Stretch,
            id: "resolution-stretch",
            name_ftl: "conversion-resample-and-stretch",
            text_ftl: "conversion-fit-them-and-stretch-the",
        });
    }
    cards.push(Card {
        choice: ResolutionChoice::SizeOnly,
        id: "resolution-size-only",
        name_ftl: "conversion-change-the-size-only",
        text_ftl: match (same, grows) {
            (true, true) => "conversion-only-the-file-s-size-0f67b6a5",
            (true, false) => "conversion-only-the-file-s-size-2327adbd",
            (false, true) => "conversion-only-the-file-s-size-7d1ee497",
            (false, false) => "conversion-only-the-file-s-size-87988f90",
        },
    });
    cards
}

fn case_text(sizes: Sizes, cx: &App) -> SharedString {
    if !same_shape(sizes.subtitles, sizes.video) {
        return tr(
            cx,
            if is_wider(sizes) {
                "conversion-the-video-is-wider-than"
            } else {
                "conversion-the-video-is-taller-than"
            },
        );
    }
    let grown = growth(sizes);
    let percent = (((grown - 1.0).abs() * 100.0).round() as i64)
        .max(1)
        .to_string();
    if grown <= 1.0 {
        return tr_args(
            cx,
            "conversion-the-video-is-the-same-a626c361",
            &[("arg1", percent)],
        );
    }
    let tenths = (grown * 10.0).round();
    if tenths == 20.0 {
        tr(cx, "conversion-the-video-is-the-same-beb78f4e")
    } else if tenths > 20.0 {
        tr_args(
            cx,
            "conversion-the-video-is-the-same-071d829d",
            &[("arg1", (tenths / 10.0).to_string())],
        )
    } else {
        tr_args(
            cx,
            "conversion-the-video-is-the-same-5af2ceaf",
            &[("arg1", percent)],
        )
    }
}

/// As wide as the heading beside its icon and the small picture, as qt-final's `RowLayout`.
fn body_width(sizes: Sizes, window: &Window, cx: &App) -> f32 {
    let ui = UiFont::current(cx);
    let wide = |text: SharedString, weight| {
        let mut font = gpui::font(ui.family.clone());
        font.weight = weight;
        let run = TextRun {
            len: text.len(),
            font,
            ..Default::default()
        };
        let line = window.text_system().shape_line(text, ui.size, &[run], None);
        f32::from(line.width).ceil()
    };
    let heading = wide(case_text(sizes, cx), FontWeight::SEMIBOLD);
    let numbers = numbers(
        cx,
        "conversion-video-the-subtitles-were-laid",
        &[sizes.video, sizes.subtitles],
    );
    let text = heading.max(wide(numbers, FontWeight::NORMAL));
    32.0 + 16.0 + text + 16.0 + MADE_FRAME
}

fn numbers(cx: &App, id: &str, sizes: &[Resolution]) -> SharedString {
    const NAMES: [&str; 4] = ["arg1", "arg2", "arg3", "arg4"];
    let values = sizes.iter().flat_map(|r| [r.width, r.height]);
    let args: Vec<_> = NAMES
        .into_iter()
        .zip(values)
        .map(|(name, value)| (name, value.to_string()))
        .collect();
    tr_args(cx, id, &args)
}

impl ResolutionQuestion {
    fn answer(&mut self, cx: &mut Context<Self>) {
        let answer = Answer {
            choice: self.chosen,
            set_layout: self.sizes.missing_layout && self.set_layout,
            dont_ask: self.dont_ask,
        };
        cx.defer(|cx| accept(ID, cx));
        self.finish(answer, cx);
    }

    fn finish(&mut self, answer: Answer, cx: &mut Context<Self>) {
        if let Some(answered) = self.answered.take() {
            cx.defer(move |cx| answered(answer, cx));
        }
    }

    fn picture(&self, choice: ResolutionChoice) -> Option<Arc<RenderImage>> {
        let drawn = self.pictures.iter().find(|(of, _)| *of == choice);
        drawn.map(|(_, picture)| Arc::clone(picture))
    }

    fn render_as_made(&self, cx: &App) -> AnyElement {
        let p = palette(cx);
        let made = self.sizes.subtitles;
        let (width, height) = picture_size(MADE_PICTURE, made);
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(5.0))
            .rounded(px(4.0))
            .bg(p.field)
            .border_1()
            .border_color(p.line)
            .child(
                div()
                    .text_size(dialog_text_size(11.0, cx))
                    .text_color(p.muted)
                    .child(numbers(cx, "conversion-as-made-on-a-video", &[made])),
            )
            .child(
                div().w(px(width as f32)).h(px(height as f32)).children(
                    self.picture(ResolutionChoice::AsMade)
                        .map(|picture| img(picture).size_full().object_fit(ObjectFit::Fill)),
                ),
            )
            .into_any_element()
    }

    fn render_card(
        &self,
        index: usize,
        card: &Card,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let select = active_theme(cx).roles.select().to_hsla();
        let chosen = self.chosen == card.choice;
        let choice = card.choice;
        let focus = &self.cards[index];
        let name = tr(cx, card.name_ftl);
        let inner = width - 20.0;
        let video = self.sizes.video;
        let height = (inner * video.height as f32 / video.width as f32).round();
        let ring = tab_focused(focus, window, cx)
            .then(|| focus_outline(6.0, 1.0, &ControlColours::active(cx)));
        let dot = div()
            .size(px(14.0))
            .flex_none()
            .rounded(px(7.0))
            .border_1()
            .border_color(if chosen { p.accent } else { p.control })
            .bg(p.field)
            .flex()
            .items_center()
            .justify_center()
            .when(chosen, |dot| {
                dot.child(div().size(px(6.0)).rounded(px(3.0)).bg(p.accent))
            });
        let title = div()
            .flex()
            .items_center()
            .min_h(px(24.0))
            .gap(px(6.0))
            .px(px(6.0))
            .child(dot)
            .child(
                div()
                    .pr(px(6.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.clone()),
            )
            .when(choice == ResolutionChoice::Resample, |title| {
                title.child(
                    div()
                        .px(px(6.0))
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(p.accent)
                        .text_size(dialog_text_size(11.0, cx))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.accent)
                        .child(tr(cx, "conversion-recommended")),
                )
            })
            .when(choice == ResolutionChoice::SizeOnly, |title| {
                title.children(icon(
                    "notice-warning",
                    16.0,
                    p.raw_warning,
                    p.raw_warning,
                    window,
                    cx,
                ))
            });
        div()
            .id(card.id)
            .relative()
            .w(px(width))
            .p(px(if chosen { 8.0 } else { 9.0 }))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .rounded(px(6.0))
            .bg(if chosen { select } else { p.field })
            .map(|frame| {
                if chosen {
                    frame.border_2().border_color(p.accent)
                } else {
                    frame
                        .border_1()
                        .border_color(p.line)
                        .hover(|style| style.bg(p.raised))
                }
            })
            .role(accesskit::Role::RadioButton)
            .aria_label(name)
            .aria_toggled(if chosen {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            })
            .track_focus(focus)
            .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
                if let ClickEvent::Keyboard(key) = event
                    && key.button == KeyboardButton::Enter
                {
                    return;
                }
                view.chosen = choice;
                cx.notify();
                if event.click_count() == 2 {
                    view.answer(cx);
                }
            }))
            .child(
                div().w_full().h(px(height)).children(
                    self.picture(choice)
                        .map(|picture| img(picture).size_full().object_fit(ObjectFit::Contain)),
                ),
            )
            .child(title)
            .child(
                div()
                    .text_size(dialog_text_size(12.0, cx))
                    .text_color(if chosen { p.text } else { p.muted })
                    .child(tr(cx, card.text_ftl)),
            )
            .children(ring)
            .into_any_element()
    }
}

impl Render for ResolutionQuestion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let sizes = self.sizes;
        let width = body_width(sizes, window, cx);
        let card_width = ((width - CARD_GAP) / 2.0).floor();
        let cards: Vec<AnyElement> = cards(sizes)
            .iter()
            .enumerate()
            .map(|(index, card)| self.render_card(index, card, card_width, window, cx))
            .collect();
        let head = div()
            .flex()
            .gap(px(16.0))
            .children(
                icon("notice-info", 32.0, p.raw_text, p.raw_accent, window, cx)
                    .map(|glyph| div().flex_none().child(glyph)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        spoken_text("resolution-case", case_text(sizes, cx))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        spoken_text(
                            "resolution-sizes",
                            numbers(
                                cx,
                                "conversion-video-the-subtitles-were-laid",
                                &[sizes.video, sizes.subtitles],
                            ),
                        )
                        .text_color(p.muted),
                    )
                    .child(
                        spoken_text(
                            "resolution-choose",
                            tr(cx, "conversion-choose-how-the-subtitles-fit"),
                        )
                        .mt(px(8.0)),
                    ),
            )
            .child(self.render_as_made(cx));
        let layout = sizes.missing_layout.then(|| {
            let view = cx.entity();
            div().mt(px(8.0)).ml(px(-6.0)).child(check_box(
                "resolution-set-layout",
                self.set_layout,
                numbers(
                    cx,
                    "conversion-also-set-the-layout-resolution",
                    &[sizes.video],
                ),
                move |_, cx| {
                    view.update(cx, |view, cx| {
                        view.set_layout = !view.set_layout;
                        cx.notify();
                    });
                },
            ))
        });
        body_text(
            div()
                .w(px(width))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(head)
                .child(
                    div()
                        .mt(px(16.0))
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(px(CARD_GAP))
                        .children(cards),
                )
                .children(layout),
        )
    }
}

impl DialogContent for ResolutionQuestion {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let view = cx.entity();
        let label = tr(cx, "conversion-don-t-ask-again");
        let ask = check_box("resolution-dont-ask", self.dont_ask, label, move |_, cx| {
            view.update(cx, |view, cx| {
                view.dont_ask = !view.dont_ask;
                cx.notify();
            });
        });
        vec![ask.into_any_element()]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let name = cards(self.sizes)
            .iter()
            .find(|card| card.choice == self.chosen)
            .map(|card| tr(cx, card.name_ftl))
            .unwrap_or_default();
        let view = cx.entity();
        let answer = default_button("resolution-answer", name, &self.default, move |_, _, cx| {
            view.update(cx, |view, cx| view.answer(cx));
        });
        footer(vec![(FooterRole::Accept, answer.into_any_element())])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_draws_its_own_picture_in_the_right_shape() {
        if hikari_libass::try_new_renderer().is_none() {
            return;
        }
        let size = |width, height| Resolution { width, height };
        let sizes = Sizes {
            subtitles: size(640, 480),
            video: size(320, 180),
            missing_layout: true,
        };
        let mut choices = vec![ResolutionChoice::AsMade];
        choices.extend(cards(sizes).iter().map(|card| card.choice));
        let drawn = pictures_of(sizes, None, &choices, "A line of dialogue", "Sign");
        let bytes: Vec<&[u8]> = drawn
            .iter()
            .map(|(_, picture)| picture.as_bytes(0).expect("one frame"))
            .collect();
        assert_eq!(bytes[0].len(), 160 * 120 * 4);
        assert!(bytes[1..].iter().all(|b| b.len() == 280 * 158 * 4));
        for (i, picture) in bytes.iter().enumerate() {
            assert!(!bytes[..i].contains(picture), "picture {i} repeats another");
        }
    }
}
