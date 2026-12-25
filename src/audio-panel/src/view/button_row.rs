use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ClickEvent, Context, Div, Entity, IntoElement, Pixels,
    Render, ScrollEvent, SharedString, Stateful, StyleRefinement, WeakEntity, Window, canvas, div,
    prelude::*, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::with_tooltip;
use hikari_shell::{HotkeyWindow, I18nEntity, open_button_shortcut_gesture, window_or_app_value};

use super::level_menus::{magnification_text_for, measured, tabular_figures};
use super::tap::TapPalette;
use super::tap_menu::CMD_TAP;
use super::{
    AudioMenu, AudioMinBodySink, AudioPanelView, MIN_WAVEFORM_HEIGHT, SCROLLBAR_GAP,
    SCROLLBAR_HEIGHT, audio_tip_from, tr_i18n, tr1_i18n, tr2_i18n,
};
use crate::buttons;

pub(super) struct PlayAround {
    pub(super) id: &'static str,
    pub(super) symbol: &'static str,
    pub(super) icon: &'static str,
    pub(super) label: &'static str,
}

const fn play(
    id: &'static str,
    symbol: &'static str,
    icon: &'static str,
    label: &'static str,
) -> PlayAround {
    PlayAround {
        id,
        symbol,
        icon,
        label,
    }
}

pub(super) const PLAY_AROUNDS: [PlayAround; 7] = [
    play(
        "before",
        "AUDIO_PLAY_500MS_BEFORE",
        "play-before-start",
        "audio-play-500-ms-before-the",
    ),
    play(
        "first",
        "AUDIO_PLAY_500MS_FIRST",
        "play-after-start",
        "audio-play-the-first-500-ms",
    ),
    play(
        "last",
        "AUDIO_PLAY_500MS_LAST",
        "play-before-end",
        "audio-play-the-last-500-ms",
    ),
    play(
        "after",
        "AUDIO_PLAY_500MS_AFTER",
        "play-after-end",
        "audio-play-500-ms-after-the",
    ),
    play(
        "toEnd",
        "AUDIO_PLAY_TO_END",
        "play-to-end",
        "audio-play-to-the-end",
    ),
    play(
        "beforeMark",
        "AUDIO_PLAY_BEFORE_MARK",
        "play-before-mark",
        "audio-play-before-the-mark",
    ),
    play(
        "afterMark",
        "AUDIO_PLAY_AFTER_MARK",
        "play-after-mark",
        "audio-play-after-the-mark",
    ),
];

pub(super) const PLAY_AROUND: &str = "playAround";
pub(super) const SLIDERS: &str = "sliders";
pub(super) const AUTO_COMMIT: &str = "autoCommit";
pub(super) const NEXT_COMMIT: &str = "nextCommit";
pub(super) const GOTO: &str = "goto";
const MARK_PLAYS: [&str; 2] = ["beforeMark", "afterMark"];
/// The buttons a user can add to the row, in the order they stand in.
pub(super) const EXTRAS: [&str; 10] = [
    "beforeMark",
    "afterMark",
    "before",
    "first",
    "last",
    "after",
    "toEnd",
    AUTO_COMMIT,
    NEXT_COMMIT,
    GOTO,
];

pub(super) fn play_of(id: &str) -> Option<&'static PlayAround> {
    PLAY_AROUNDS.iter().find(|play| play.id == id)
}

const BUTTON: f32 = buttons::BUTTON_SIZE;
const SPLIT: f32 = BUTTON + buttons::CHEVRON_WIDTH;
const GAP: f32 = buttons::GROUP_GAP;
const SPACING: f32 = buttons::ROW_SPACING;
const SWITCH: f32 = 2.0 * BUTTON + 2.0;

fn spaced(widths: &[f32]) -> f32 {
    widths.iter().sum::<f32>() + widths.len().saturating_sub(1) as f32 * SPACING
}

/// What the row holds before anything folds away.
#[derive(Clone, Copy)]
struct RowContent<'a> {
    play_around: bool,
    extras: &'a [&'static str],
    karaoke: bool,
    zoom_width: f32,
}

impl RowContent<'_> {
    fn transport_width(&self, extras: &[&str]) -> f32 {
        let marks = extras.iter().any(|id| MARK_PLAYS.contains(id));
        let plays = extras.iter().any(|id| play_of(id).is_some());
        let times = extras
            .iter()
            .any(|id| play_of(id).is_some() && !MARK_PLAYS.contains(id));
        let mut widths = vec![BUTTON, BUTTON, BUTTON, BUTTON, BUTTON, GAP];
        if self.play_around {
            widths.push(SPLIT);
        }
        if marks && self.play_around {
            widths.push(GAP);
        }
        if times && (marks || self.play_around) {
            widths.push(GAP);
        }
        widths.extend(extras.iter().map(|_| BUTTON));
        if plays || self.play_around {
            widths.push(GAP);
        }
        widths.extend([BUTTON, BUTTON, SPLIT]);
        spaced(&widths)
    }

    fn switches_width(&self, split_arrow: bool, toggles: bool) -> f32 {
        let mut widths = vec![SWITCH];
        if self.karaoke {
            widths.extend([if split_arrow { SPLIT } else { BUTTON }, SPLIT]);
        }
        widths.push(SWITCH);
        if toggles {
            widths.extend([GAP, BUTTON, BUTTON, BUTTON]);
        }
        spaced(&widths)
    }

    fn tail_width(&self) -> f32 {
        spaced(&[GAP, BUTTON, self.zoom_width, BUTTON, BUTTON])
    }

    fn folded_width(&self, extras: &[&str]) -> f32 {
        self.transport_width(extras) + self.tail_width() + 2.0 * SPACING
    }

    fn unfolded_width(&self, split_arrow: bool, toggles: bool) -> f32 {
        self.transport_width(self.extras)
            + self.switches_width(split_arrow, toggles)
            + self.tail_width()
            + 4.0 * SPACING
    }

    fn fit(&self, width: f32) -> RowFold {
        let fits = |split_arrow, toggles| width >= self.unfolded_width(split_arrow, toggles);
        let toggles_folded = !fits(true, true);
        let split_arrow_folded = !fits(true, false);
        let folded = if self.karaoke {
            !fits(false, false)
        } else {
            toggles_folded
        };
        let mut kept = self.extras;
        while folded && !kept.is_empty() && self.folded_width(kept) > width {
            kept = &kept[..kept.len() - 1];
        }
        RowFold {
            kept: kept.to_vec(),
            folded,
            toggles_folded: folded || toggles_folded,
            split_arrow_folded: folded || (self.karaoke && split_arrow_folded),
        }
    }
}

/// Which parts of the row moved into the "More options" menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RowFold {
    pub(super) kept: Vec<&'static str>,
    pub(super) folded: bool,
    pub(super) toggles_folded: bool,
    pub(super) split_arrow_folded: bool,
}

impl RowFold {
    pub(super) fn keeps(&self, id: &str) -> bool {
        self.kept.contains(&id)
    }
}

#[derive(Clone, Default)]
pub(super) struct SplitFaceBounds {
    pub(super) play_around: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) commit: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) karaoke: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) tap: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) zoom: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) output: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) more: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) customise: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl SplitFaceBounds {
    pub(super) fn get(&self, menu: AudioMenu) -> Rc<Cell<Option<Bounds<Pixels>>>> {
        match menu {
            AudioMenu::PlayAround => Rc::clone(&self.play_around),
            AudioMenu::Commit => Rc::clone(&self.commit),
            AudioMenu::Karaoke => Rc::clone(&self.karaoke),
            AudioMenu::Tap => Rc::clone(&self.tap),
            AudioMenu::Zoom => Rc::clone(&self.zoom),
            AudioMenu::Output => Rc::clone(&self.output),
            AudioMenu::More => Rc::clone(&self.more),
            AudioMenu::Customise => Rc::clone(&self.customise),
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) enum OutputDeviceLabel {
    #[default]
    None,
    SystemDefault,
    Named(SharedString),
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct ButtonRowSnapshot {
    pub(super) panel_controls: Vec<String>,
    pub(super) play_around: String,
    pub(super) auto_commit: bool,
    pub(super) next_line_on_commit: bool,
    pub(super) karaoke_mode: bool,
    pub(super) karaoke_split_mode: bool,
    pub(super) tap_on: bool,
    pub(super) spectrum_mode: bool,
    pub(super) auto_scroll: bool,
    pub(super) sync_video: bool,
    pub(super) speech_spectrum: bool,
    pub(super) samples_percent: i32,
    pub(super) effective_volume: i32,
    pub(super) speed_percent: i32,
    pub(super) output_device: OutputDeviceLabel,
    pub(super) open_menu: Option<AudioMenu>,
    pub(super) locale_gen: u64,
    pub(super) keymap_gen: u64,
}

impl ButtonRowSnapshot {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn matches(
        &self,
        panel_controls: &[String],
        play_around: &str,
        auto_commit: bool,
        next_line_on_commit: bool,
        karaoke_mode: bool,
        karaoke_split_mode: bool,
        tap_on: bool,
        spectrum_mode: bool,
        auto_scroll: bool,
        sync_video: bool,
        speech_spectrum: bool,
        samples_percent: i32,
        effective_volume: i32,
        speed_percent: i32,
        output_device: &OutputDeviceLabel,
        open_menu: Option<AudioMenu>,
        locale_gen: u64,
        keymap_gen: u64,
    ) -> bool {
        self.auto_commit == auto_commit
            && self.next_line_on_commit == next_line_on_commit
            && self.karaoke_mode == karaoke_mode
            && self.karaoke_split_mode == karaoke_split_mode
            && self.tap_on == tap_on
            && self.spectrum_mode == spectrum_mode
            && self.auto_scroll == auto_scroll
            && self.sync_video == sync_video
            && self.speech_spectrum == speech_spectrum
            && self.samples_percent == samples_percent
            && self.effective_volume == effective_volume
            && self.speed_percent == speed_percent
            && self.open_menu == open_menu
            && self.locale_gen == locale_gen
            && self.keymap_gen == keymap_gen
            && self.play_around == play_around
            && self.output_device == *output_device
            && self.panel_controls == panel_controls
    }

    fn shows_panel_control(&self, id: &str) -> bool {
        self.panel_controls.iter().any(|c| c == id)
    }

    fn play_around_choice(&self) -> &'static PlayAround {
        PLAY_AROUNDS
            .iter()
            .find(|play| play.symbol == self.play_around)
            .unwrap_or(&PLAY_AROUNDS[0])
    }

    fn shown_extras(&self) -> Vec<&'static str> {
        EXTRAS
            .into_iter()
            .filter(|id| self.shows_panel_control(id))
            .collect()
    }
}

pub(super) struct AudioButtonRowView {
    shell: WindowId,
    panel: WeakEntity<AudioPanelView>,
    i18n: Entity<I18nEntity>,
    snapshot: ButtonRowSnapshot,
    row_fold: Rc<RefCell<RowFold>>,
    reported_min_body_width: Rc<Cell<f32>>,
    face_bounds: SplitFaceBounds,
    render_count: u64,
}

impl AudioButtonRowView {
    pub(super) fn new(
        shell: WindowId,
        panel: WeakEntity<AudioPanelView>,
        i18n: Entity<I18nEntity>,
        row_fold: Rc<RefCell<RowFold>>,
        reported_min_body_width: Rc<Cell<f32>>,
        face_bounds: SplitFaceBounds,
    ) -> Self {
        Self {
            shell,
            panel,
            i18n,
            snapshot: ButtonRowSnapshot::default(),
            row_fold,
            reported_min_body_width,
            face_bounds,
            render_count: 0,
        }
    }

    pub(super) fn cached_style() -> StyleRefinement {
        let mut style = StyleRefinement::default();
        style.size.width = Some(gpui::relative(1.0).into());
        style.size.height = Some(gpui::relative(1.0).into());
        style
    }

    pub(super) fn snapshot(&self) -> &ButtonRowSnapshot {
        &self.snapshot
    }

    pub(super) fn replace_snapshot(&mut self, next: ButtonRowSnapshot) -> bool {
        if self.snapshot == next {
            return false;
        }
        self.snapshot = next;
        true
    }

    pub(super) fn sync(&mut self, next: ButtonRowSnapshot, cx: &mut Context<Self>) -> bool {
        if !self.replace_snapshot(next) {
            return false;
        }
        cx.notify();
        true
    }

    #[cfg(test)]
    pub(super) fn render_count(&self) -> u64 {
        self.render_count
    }

    fn tr(&self, id: &str, cx: &App) -> SharedString {
        tr_i18n(&self.i18n, id, cx)
    }

    fn tr1(&self, id: &str, arg1: &str, cx: &App) -> SharedString {
        tr1_i18n(&self.i18n, id, arg1, cx)
    }

    fn tr2(&self, id: &str, arg1: &str, arg2: &str, cx: &App) -> SharedString {
        tr2_i18n(&self.i18n, id, arg1, arg2, cx)
    }

    fn audio_tip(&self, text: &str, symbol: &str, alt: Option<&str>, cx: &App) -> SharedString {
        audio_tip_from(&self.i18n, text, symbol, alt, cx)
    }

    fn menu_is_open(&self, menu: AudioMenu) -> bool {
        self.snapshot.open_menu == Some(menu)
    }

    fn fitted_button_row(
        &mut self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = buttons::Ink::from_app(cx);
        let zoom_width = self
            .render_zoom_button(&ink, window, cx)
            .into_any_element()
            .layout_as_root(
                gpui::size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            )
            .width;
        let extras = self.snapshot.shown_extras();
        let content = RowContent {
            play_around: self.snapshot.shows_panel_control(PLAY_AROUND),
            extras: &extras,
            karaoke: self.snapshot.karaoke_mode,
            zoom_width: f32::from(zoom_width),
        };
        self.report_min_body(content.folded_width(&[]), window, cx);
        let fold = content.fit(width);
        *self.row_fold.borrow_mut() = fold.clone();

        div()
            .w(px(width))
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(SPACING))
            .child(self.render_transport(&fold, &ink, window, cx))
            .child(div().flex_1())
            .when(!fold.folded, |row| {
                row.child(self.render_switches(&fold, &ink, window, cx))
            })
            .child(self.render_tail(&ink, window, cx))
            .into_any_element()
    }

    fn report_min_body(&self, width: f32, window: &Window, cx: &mut App) {
        let Some(sink) = window_or_app_value::<AudioMinBodySink>(self.shell, cx).cloned() else {
            return;
        };
        if (width - self.reported_min_body_width.get()).abs() < 0.5 {
            return;
        }
        self.reported_min_body_width.set(width);
        let height = MIN_WAVEFORM_HEIGHT + SCROLLBAR_HEIGHT + SCROLLBAR_GAP + buttons::ROW_HEIGHT;
        let body = gpui::size(px(width), px(height));
        window.defer(cx, move |window, cx| (sink.0)(body, window, cx));
    }

    #[allow(clippy::too_many_arguments)]
    fn split_button(
        &self,
        face: Stateful<Div>,
        menu: AudioMenu,
        chevron_id: &'static str,
        tip: SharedString,
        ink: &buttons::Ink,
    ) -> Div {
        let open = self.menu_is_open(menu);
        let panel = self.panel.clone();
        let chevron = buttons::chevron(chevron_id, tip, open, true, ink).on_click(
            move |ev: &ClickEvent, window, cx| {
                let _ = panel.update(cx, |this, cx| {
                    this.open_split_menu(menu, ev.position(), window, cx);
                });
            },
        );
        let face_bounds = self.face_bounds.get(menu);
        div()
            .flex()
            .flex_row()
            .items_center()
            .on_children_prepainted(move |children, _, _| {
                if let Some(&bounds) = children.first() {
                    face_bounds.set(Some(bounds));
                }
            })
            .child(face)
            .child(chevron)
    }

    #[allow(clippy::too_many_arguments)]
    fn action_button(
        &self,
        id: &'static str,
        role: &str,
        tip_ftl: &str,
        symbol: &'static str,
        alt_symbol: Option<&'static str>,
        ink: &buttons::Ink,
        window: &Window,
        cx: &App,
    ) -> Stateful<Div> {
        let plain = self.tr(tip_ftl, cx);
        let tip = self.audio_tip(&plain, symbol, alt_symbol, cx);
        let has_alt = alt_symbol.is_some();
        let panel = self.panel.clone();
        buttons::button(id, role, plain, tip, false, ink, window, cx).on_click(
            move |ev: &ClickEvent, window, cx| {
                if ev.modifiers().shift
                    && open_button_shortcut_gesture(symbol, HotkeyWindow::Audio, false, window, cx)
                {
                    return;
                }
                if ev.modifiers().control
                    && has_alt
                    && open_button_shortcut_gesture(symbol, HotkeyWindow::Audio, true, window, cx)
                {
                    return;
                }
                let _ = panel.update(cx, |this, cx| {
                    this.dispatch_audio_action(symbol, cx);
                });
            },
        )
    }

    fn render_extra_plays(
        &self,
        fold: &RowFold,
        marks: bool,
        ink: &buttons::Ink,
        window: &Window,
        cx: &App,
    ) -> Vec<AnyElement> {
        fold.kept
            .iter()
            .filter(|id| MARK_PLAYS.contains(id) == marks)
            .filter_map(|id| play_of(id))
            .map(|play| {
                self.action_button(
                    play.symbol,
                    play.icon,
                    play.label,
                    play.symbol,
                    None,
                    ink,
                    window,
                    cx,
                )
                .into_any_element()
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_toggle(
        &self,
        id: &'static str,
        role: &str,
        label: &str,
        setting: &'static str,
        on: bool,
        ink: &buttons::Ink,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let label = self.tr(label, cx);
        let panel = self.panel.clone();
        buttons::button(id, role, label.clone(), label, on, ink, window, cx).on_click(
            move |_: &ClickEvent, window, cx| {
                let _ = panel.update(cx, |this, cx| {
                    this.set_commit_option(setting, !on, Some(window), cx);
                });
            },
        )
    }

    fn render_transport(
        &self,
        fold: &RowFold,
        ink: &buttons::Ink,
        window: &Window,
        cx: &App,
    ) -> Div {
        let shows_play_around = self.snapshot.shows_panel_control(PLAY_AROUND);
        let auto_commit = self.snapshot.auto_commit;
        let next_commit = self.snapshot.next_line_on_commit;
        let (keeps_auto, keeps_next) = (fold.keeps(AUTO_COMMIT), fold.keeps(NEXT_COMMIT));
        let marks = self.render_extra_plays(fold, true, ink, window, cx);
        let times = self.render_extra_plays(fold, false, ink, window, cx);
        let (has_marks, has_times) = (!marks.is_empty(), !times.is_empty());

        let mut row = div()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(SPACING))
            .child(self.action_button(
                "audio-previous",
                "audio-previous-line",
                "audio-play-the-previous-line",
                "AUDIO_PREVIOUS",
                Some("AUDIO_PREVIOUS_ALT"),
                ink,
                window,
                cx,
            ))
            .child(self.action_button(
                "audio-play",
                "audio-play",
                "audio-play-the-current-syllable-line",
                "AUDIO_PLAY",
                Some("AUDIO_PLAY_ALT"),
                ink,
                window,
                cx,
            ))
            .child(self.action_button(
                "audio-play-line",
                "play-line",
                "audio-play-the-current-line",
                "AUDIO_PLAY_LINE",
                Some("AUDIO_PLAY_LINE_ALT"),
                ink,
                window,
                cx,
            ))
            .child(self.action_button(
                "audio-stop",
                "media-stop",
                "audio-stop-playback",
                "AUDIO_STOP",
                None,
                ink,
                window,
                cx,
            ))
            .child(self.action_button(
                "audio-next",
                "audio-next-line",
                "audio-play-the-next-line",
                "AUDIO_NEXT",
                Some("AUDIO_NEXT_ALT"),
                ink,
                window,
                cx,
            ))
            .child(buttons::gap());
        if shows_play_around {
            let choice = self.snapshot.play_around_choice();
            row = row.child(self.split_button(
                self.action_button(
                    "audio-play-around",
                    choice.icon,
                    choice.label,
                    choice.symbol,
                    None,
                    ink,
                    window,
                    cx,
                ),
                AudioMenu::PlayAround,
                "audio-play-around-arrow",
                self.tr("audio-play-around", cx),
                ink,
            ));
        }
        row = row
            .when(shows_play_around && has_marks, |row| {
                row.child(buttons::gap())
            })
            .children(marks)
            .when(has_times && (shows_play_around || has_marks), |row| {
                row.child(buttons::gap())
            })
            .children(times)
            .when(shows_play_around || has_marks || has_times, |row| {
                row.child(buttons::gap())
            })
            .child(self.action_button(
                "audio-lead-in",
                "lead-in",
                "audio-add-lead-in-to-the",
                "AUDIO_LEAD_IN",
                None,
                ink,
                window,
                cx,
            ))
            .child(self.action_button(
                "audio-lead-out",
                "lead-out",
                "audio-add-lead-out-to-the",
                "AUDIO_LEAD_OUT",
                None,
                ink,
                window,
                cx,
            ))
            .child(
                self.split_button(
                    self.action_button(
                        "audio-commit",
                        "commit",
                        "audio-apply-changes",
                        "AUDIO_COMMIT",
                        Some("AUDIO_COMMIT_ALT"),
                        ink,
                        window,
                        cx,
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(1.0))
                            .bottom(px(1.0))
                            .flex()
                            .flex_row()
                            .gap(px(1.0))
                            .when(auto_commit && !keeps_auto, |marks| {
                                marks.child(buttons::commit_mark("A", ink))
                            })
                            .when(next_commit && !keeps_next, |marks| {
                                marks.child(buttons::commit_mark("\u{2193}", ink))
                            }),
                    ),
                    AudioMenu::Commit,
                    "audio-commit-arrow",
                    self.tr("audio-options-for-applying-changes", cx),
                    ink,
                ),
            );
        if keeps_auto {
            row = row.child(self.commit_toggle(
                "audio-extra-auto-commit",
                "auto-commit",
                "audio-apply-changes-automatically",
                ids::AUDIO_AUTO_COMMIT,
                auto_commit,
                ink,
                window,
                cx,
            ));
        }
        if keeps_next {
            row = row.child(self.commit_toggle(
                "audio-extra-next-commit",
                "next-after-commit",
                "audio-go-to-the-next-line",
                ids::AUDIO_NEXT_LINE_ON_COMMIT,
                next_commit,
                ink,
                window,
                cx,
            ));
        }
        if fold.keeps(GOTO) {
            row = row.child(self.action_button(
                "audio-extra-goto",
                "go-to-selection",
                "audio-go-to-selection",
                "AUDIO_GOTO",
                None,
                ink,
                window,
                cx,
            ));
        }
        row
    }

    fn render_tap_button(&self, ink: &buttons::Ink, window: &Window, cx: &App) -> Div {
        let plain = self.tr("audio-tap-to-time", cx);
        let tip = self.audio_tip(&plain, CMD_TAP, None, cx);
        let panel = self.panel.clone();
        let face = buttons::button(
            "audio-tap",
            "karaoke-tap",
            plain,
            tip,
            self.snapshot.tap_on,
            ink,
            window,
            cx,
        )
        .on_click(move |ev: &ClickEvent, window, cx| {
            if ev.modifiers().shift
                && open_button_shortcut_gesture(CMD_TAP, HotkeyWindow::Audio, false, window, cx)
            {
                return;
            }
            let _ = panel.update(cx, |this, cx| {
                this.dispatch_audio_action(CMD_TAP, cx);
            });
        });
        self.split_button(
            face,
            AudioMenu::Tap,
            "audio-tap-arrow",
            self.tr("audio-tap-options", cx),
            ink,
        )
    }

    fn render_switches(
        &self,
        fold: &RowFold,
        ink: &buttons::Ink,
        window: &Window,
        cx: &App,
    ) -> Div {
        let karaoke = self.snapshot.karaoke_mode;
        let spectrum = self.snapshot.spectrum_mode;
        let auto_scroll = self.snapshot.auto_scroll;
        let sync_video = self.snapshot.sync_video;
        let speech = self.snapshot.speech_spectrum;
        let panel_line = self.panel.clone();
        let line_seg = buttons::segment(
            "audio-line-mode",
            "audio-line-mode",
            self.tr("audio-line-timing", cx),
            !karaoke,
            false,
            ink,
            window,
            cx,
        )
        .on_click(move |_: &ClickEvent, _w, cx| {
            let _ = panel_line.update(cx, |this, cx| this.set_karaoke_mode(false, cx));
        });
        let panel_kar = self.panel.clone();
        let karaoke_seg = buttons::segment(
            "audio-karaoke",
            "karaoke",
            self.tr("audio-karaoke", cx),
            karaoke,
            true,
            ink,
            window,
            cx,
        )
        .on_click(move |_: &ClickEvent, _w, cx| {
            let _ = panel_kar.update(cx, |this, cx| this.set_karaoke_mode(true, cx));
        });
        let panel_wave = self.panel.clone();
        let wave_seg = buttons::segment(
            "audio-waveform-mode",
            "audio-waveform",
            self.tr("audio-waveform", cx),
            !spectrum,
            false,
            ink,
            window,
            cx,
        )
        .on_click(move |_: &ClickEvent, window, cx| {
            let _ = panel_wave.update(cx, |this, cx| {
                this.show_spectrum(false, cx);
                window.focus(&this.focus_handle, cx);
            });
        });
        let panel_spec = self.panel.clone();
        let spectrum_seg = buttons::segment(
            "audio-spectrum-mode",
            "spectrum",
            self.tr("audio-spectrum", cx),
            spectrum,
            true,
            ink,
            window,
            cx,
        )
        .on_click(move |_: &ClickEvent, window, cx| {
            let _ = panel_spec.update(cx, |this, cx| {
                this.show_spectrum(true, cx);
                window.focus(&this.focus_handle, cx);
            });
        });

        let mut switches = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .gap(px(SPACING))
            .child(
                buttons::switch_frame(ink)
                    .child(line_seg)
                    .child(karaoke_seg),
            );
        if karaoke {
            let split_mode = self.snapshot.karaoke_split_mode;
            let auto_split_tip = self.tr("audio-auto-split", cx);
            let panel_split = self.panel.clone();
            let face = buttons::button(
                "audio-karaoke-split",
                "karaoke-split",
                auto_split_tip.clone(),
                auto_split_tip,
                split_mode,
                ink,
                window,
                cx,
            )
            .on_click(move |_: &ClickEvent, _w, cx| {
                let _ = panel_split.update(cx, |this, cx| {
                    this.set_bool_setting(ids::AUDIO_KARAOKE_SPLIT_MODE, !split_mode, cx);
                });
            });
            switches = if fold.split_arrow_folded {
                switches.child(face)
            } else {
                switches.child(self.split_button(
                    face,
                    AudioMenu::Karaoke,
                    "audio-karaoke-split-arrow",
                    self.tr("audio-syllable-commands", cx),
                    ink,
                ))
            };
            switches = switches.child(self.render_tap_button(ink, window, cx));
        }
        switches = switches.child(
            buttons::switch_frame(ink)
                .child(wave_seg)
                .child(spectrum_seg),
        );
        if fold.toggles_folded {
            return switches;
        }
        let auto_scroll_tip = self.tr("audio-auto-scroll", cx);
        let sync_video_tip = self.tr("audio-sync-with-video", cx);
        let speech_tip = self.tr("audio-speech-spectrum", cx);
        let panel_scroll = self.panel.clone();
        let panel_sync = self.panel.clone();
        let panel_curve = self.panel.clone();
        switches
            .child(buttons::gap())
            .child(
                buttons::button(
                    "audio-auto-scroll",
                    "auto-scroll",
                    auto_scroll_tip.clone(),
                    auto_scroll_tip,
                    auto_scroll,
                    ink,
                    window,
                    cx,
                )
                .on_click(move |_: &ClickEvent, window, cx| {
                    let _ = panel_scroll.update(cx, |this, cx| {
                        this.set_bool_setting(ids::AUDIO_AUTO_SCROLL, !auto_scroll, cx);
                        window.focus(&this.focus_handle, cx);
                    });
                }),
            )
            .child(
                buttons::button(
                    "audio-sync-video",
                    "audio-video-sync",
                    sync_video_tip.clone(),
                    sync_video_tip,
                    sync_video,
                    ink,
                    window,
                    cx,
                )
                .on_click(move |_: &ClickEvent, _w, cx| {
                    let _ = panel_sync.update(cx, |this, cx| {
                        this.set_bool_setting(ids::AUDIO_SYNC_VIDEO, !sync_video, cx);
                    });
                }),
            )
            .child(
                buttons::button(
                    "audio-spectrum-nonlinear",
                    "spectrum-nonlinear",
                    speech_tip.clone(),
                    speech_tip,
                    speech,
                    ink,
                    window,
                    cx,
                )
                .on_click(move |_: &ClickEvent, window, cx| {
                    let _ = panel_curve.update(cx, |this, cx| {
                        this.set_spectrum_curve(i64::from(!speech), cx);
                        window.focus(&this.focus_handle, cx);
                    });
                }),
            )
    }

    fn render_zoom_button(&self, ink: &buttons::Ink, window: &Window, cx: &App) -> Div {
        const ID: &str = "audio-zoom";
        let open = self.menu_is_open(AudioMenu::Zoom);
        let readout = magnification_text_for(&self.i18n, self.snapshot.samples_percent, cx);
        let name = format!("{} {readout}", self.tr("audio-zoom", cx));
        let group = SharedString::from(ID);
        let panel = self.panel.clone();
        let button = div()
            .id(ID)
            .group(group.clone())
            .relative()
            .h(px(buttons::BUTTON_SIZE))
            .pl(px(4.0))
            .pr(px(6.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .rounded(px(4.0))
            .child(buttons::state_overlay(ID, group, open, ink))
            .children(buttons::icon("zoom", ink.text, ink.accent, window, cx))
            .child(
                div()
                    .text_color(TapPalette::from_app(cx).muted)
                    .font_features(tabular_figures())
                    .child(readout),
            )
            .a11y_button(SharedString::from(name))
            .on_click(move |event: &ClickEvent, window, cx| {
                let _ = panel.update(cx, |this, cx| {
                    this.open_split_menu(AudioMenu::Zoom, event.position(), window, cx);
                });
            });
        let tip = self.tr("audio-zoom-horizontal-and-vertical-stretching", cx);
        measured(
            with_tooltip(button, Some(tip)),
            self.face_bounds.get(AudioMenu::Zoom),
        )
    }

    fn render_output_button(&self, ink: &buttons::Ink, window: &Window, cx: &App) -> Div {
        let volume = self.snapshot.effective_volume;
        let speed = self.snapshot.speed_percent;
        let role = if volume > 66 {
            "volume"
        } else if volume > 20 {
            "volume-low"
        } else {
            "volume-quiet"
        };
        let device = match &self.snapshot.output_device {
            OutputDeviceLabel::None => SharedString::default(),
            OutputDeviceLabel::SystemDefault => self.tr("options-system-default", cx),
            OutputDeviceLabel::Named(name) => name.clone(),
        };
        let mut tip = if device.is_empty() {
            self.tr1("audio-volume-34f01cdf", &volume.to_string(), cx)
        } else {
            self.tr2(
                "audio-volume-output-device",
                &volume.to_string(),
                &device,
                cx,
            )
        }
        .to_string();
        if speed != 100 {
            tip.push('\n');
            tip.push_str(&self.tr1("audio-speed-21c1cb17", &speed.to_string(), cx));
        }
        let panel_click = self.panel.clone();
        let panel_scroll = self.panel.clone();
        let mut button = buttons::button(
            "audio-output",
            role,
            self.tr("audio-volume-and-output-device", cx),
            SharedString::from(tip),
            false,
            ink,
            window,
            cx,
        )
        .on_click(move |event: &ClickEvent, window, cx| {
            let _ = panel_click.update(cx, |this, cx| {
                this.open_split_menu(AudioMenu::Output, event.position(), window, cx);
            });
        })
        .on_scroll(move |event: &ScrollEvent, _, cx| {
            cx.stop_propagation();
            let _ = panel_scroll.update(cx, |this, cx| {
                this.on_output_button_scroll(event, cx);
            });
        });
        if self.menu_is_open(AudioMenu::Output) {
            button = button.bg(ink.pressed);
        }
        if speed != 100 {
            button = button.child(
                div()
                    .absolute()
                    .right(px(1.0))
                    .bottom(px(1.0))
                    .child(buttons::commit_mark(speed.to_string(), ink)),
            );
        }
        measured(button, self.face_bounds.get(AudioMenu::Output))
    }

    fn render_tail(&self, ink: &buttons::Ink, window: &Window, cx: &App) -> Div {
        div()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(SPACING))
            .child(buttons::gap())
            .child(self.menu_button(
                "audio-more",
                "menu-more",
                "audio-more-options",
                AudioMenu::More,
                ink,
                window,
                cx,
            ))
            .child(self.render_zoom_button(ink, window, cx))
            .child(self.render_output_button(ink, window, cx))
            .child(self.menu_button(
                "audio-customise",
                "settings",
                "audio-customise-the-audio-panel",
                AudioMenu::Customise,
                ink,
                window,
                cx,
            ))
    }

    #[allow(clippy::too_many_arguments)]
    fn menu_button(
        &self,
        id: &'static str,
        role: &str,
        label: &str,
        menu: AudioMenu,
        ink: &buttons::Ink,
        window: &Window,
        cx: &App,
    ) -> Div {
        let label = self.tr(label, cx);
        let open = self.menu_is_open(menu);
        let panel = self.panel.clone();
        let button = buttons::button(id, role, label.clone(), label, false, ink, window, cx)
            .when(open, |button| button.bg(ink.pressed))
            .on_click(move |event: &ClickEvent, window, cx| {
                let _ = panel.update(cx, |this, cx| {
                    this.open_split_menu(menu, event.position(), window, cx);
                });
            });
        measured(button, self.face_bounds.get(menu))
    }
}

impl Render for AudioButtonRowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count += 1;
        let row_entity = cx.entity();
        div()
            .id("audio-buttons")
            .size_full()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let mut row = row_entity.update(cx, |row, cx| {
                            row.fitted_button_row(f32::from(bounds.size.width), window, cx)
                        });
                        let space = bounds.size.map(AvailableSpace::Definite);
                        row.prepaint_as_root(bounds.origin, space, window, cx);
                        row
                    },
                    |_, mut row, window, cx| row.paint(window, cx),
                )
                .size_full(),
            )
    }
}

impl AudioPanelView {
    pub(super) fn play_around_choice(&self) -> &'static PlayAround {
        PLAY_AROUNDS
            .iter()
            .find(|play| play.symbol == self.audio_settings.play_around)
            .unwrap_or(&PLAY_AROUNDS[0])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use hikari_audio_core::{DisplayAudio, ram_audio_store};
    use hikari_shell::install_shell_globals;
    use hikari_test_support::{run_headless, viewport};

    use super::*;
    use crate::AudioPanelShared;

    const ZOOM: f32 = 56.0;

    #[test]
    fn the_row_never_needs_more_than_its_width() {
        let some = ["beforeMark", "last", AUTO_COMMIT];
        for extras in [&[][..], &some[..], &EXTRAS[..]] {
            for (play_around, karaoke) in
                [(true, false), (true, true), (false, false), (false, true)]
            {
                let row = RowContent {
                    play_around,
                    extras,
                    karaoke,
                    zoom_width: ZOOM,
                };
                let narrowest = row.folded_width(&[]).ceil() as i32;
                for width in narrowest..1400 {
                    let width = width as f32;
                    let fold = row.fit(width);
                    let needed = if fold.folded {
                        row.folded_width(&fold.kept)
                    } else {
                        row.unfolded_width(!fold.split_arrow_folded, !fold.toggles_folded)
                    };
                    assert!(needed <= width, "{needed} in {width}: {fold:?}");
                    assert!(extras.starts_with(&fold.kept));
                }
                let wide = row.fit(1400.0);
                assert_eq!(wide.kept, extras);
                assert!(!wide.folded && !wide.toggles_folded && !wide.split_arrow_folded);
            }
        }
    }

    #[test]
    fn karaoke_folds_the_toggles_then_the_split_arrow_then_the_rest() {
        let row = RowContent {
            play_around: true,
            extras: &EXTRAS,
            karaoke: true,
            zoom_width: ZOOM,
        };
        let mut steps = Vec::new();
        for width in (300..1400).rev() {
            let fold = row.fit(width as f32);
            let step = (
                fold.toggles_folded,
                fold.split_arrow_folded,
                fold.folded,
                fold.kept.len(),
            );
            if steps.last() != Some(&step) {
                steps.push(step);
            }
        }
        assert_eq!(
            steps[..4],
            [
                (false, false, false, 10),
                (true, false, false, 10),
                (true, true, false, 10),
                (true, true, true, 10),
            ]
        );
        assert_eq!(steps.last(), Some(&(true, true, true, 0)));
    }

    #[test]
    fn the_drawn_row_ends_at_the_panel_edge_at_every_fold() {
        run_headless(|session| async move {
            session.update(install_shell_globals);
            for (width, karaoke) in [440, 600, 760, 860, 1000, 1200]
                .into_iter()
                .flat_map(|width| [(width, false), (width, true)])
            {
                let audio = Arc::new(DisplayAudio::new(48_000, 48_000, Some(ram_audio_store(1))));
                audio.finish();
                let shared = AudioPanelShared {
                    audio: Arc::new(Mutex::new(Some(audio))),
                    ..AudioPanelShared::default()
                };
                let window = session
                    .open_window(viewport(width, 200), move |_, cx| {
                        cx.new(|cx| {
                            let mut panel = AudioPanelView::new(shared, cx);
                            panel.karaoke_mode = karaoke;
                            panel.audio_settings.panel_controls = [PLAY_AROUND]
                                .into_iter()
                                .chain(EXTRAS)
                                .map(str::to_owned)
                                .collect();
                            panel
                        })
                    })
                    .await?;
                session.capture_frame(window)?;
                session.update_window(window, |view, _, cx| {
                    let panel = view.downcast::<AudioPanelView>().expect("audio panel");
                    let panel = panel.read(cx);
                    let gear = panel.face_bounds.customise.get().expect("gear drawn");
                    let right = f32::from(gear.right());
                    assert!(
                        (right - width as f32).abs() < 1.0,
                        "gear ends at {right} of {width}, karaoke {karaoke}: {:?}",
                        panel.row_fold.borrow()
                    );
                })?;
            }
            Ok(())
        })
        .expect("headless button row");
    }
}
