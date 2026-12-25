use gpui::{App, Context, SharedString, Window};
use hikari_audio_core::SpectrumCurve;
use hikari_settings::{SettingValue, ids};
use hikari_shell::{HotkeyWindow, LiteralMenuItem, MenuItem, SettingsHandle, update_context_menu};
use serde_json::{Value, json};

use super::button_row::{
    AUTO_COMMIT, EXTRAS, GOTO, NEXT_COMMIT, PLAY_AROUND, PlayAround, SLIDERS, play_of,
};
use super::{AudioPanelView, CMD_AUTO_COMMIT, CMD_NEXT_LINE_ON_COMMIT};

const CMD_KARAOKE: &str = "audio.karaoke_mode";
const CMD_AUTO_SPLIT: &str = "audio.karaoke_split_mode";
const CMD_SPECTRUM: &str = "audio.spectrum_mode";
const CMD_CURVE: &str = "audio.spectrum_curve";
const CMD_AUTO_SCROLL: &str = "audio.auto_scroll";
const CMD_SYNC_VIDEO: &str = "audio.sync_video";
const CMD_SHOWN: &str = "audio.panel_control";
const CMD_CLASSIC: &str = "audio.classic_arrangement";
const CMD_DEFAULT: &str = "audio.default_arrangement";

const CURVES: [(&str, SpectrumCurve); 3] = [
    ("audio-linear", SpectrumCurve::Linear),
    ("audio-speech", SpectrumCurve::Speech),
    ("audio-logarithmic", SpectrumCurve::Logarithmic),
];

fn with_separators(groups: impl IntoIterator<Item = Vec<MenuItem>>) -> Vec<MenuItem> {
    let mut rows = Vec::new();
    for group in groups {
        if !rows.is_empty() && !group.is_empty() {
            rows.push(MenuItem::Separator);
        }
        rows.extend(group);
    }
    rows
}

impl AudioPanelView {
    fn action_row(
        &self,
        symbol: &'static str,
        icon: &'static str,
        label: SharedString,
        cx: &App,
    ) -> LiteralMenuItem {
        let row = MenuItem::literal(symbol, label)
            .icon(icon)
            .enabled(true)
            .gesture(HotkeyWindow::Audio, false);
        match self.audio_key_text(symbol, None, cx) {
            Some(key) => row.shortcut(key),
            None => row,
        }
    }

    pub(super) fn play_row(&self, play: &PlayAround, cx: &App) -> LiteralMenuItem {
        self.action_row(play.symbol, play.icon, self.tr(play.label, cx), cx)
    }

    pub(super) fn auto_commit_row(&self, cx: &App) -> MenuItem {
        let label = self.tr("audio-apply-changes-automatically", cx);
        MenuItem::from(MenuItem::literal(CMD_AUTO_COMMIT, label).icon("auto-commit"))
    }

    pub(super) fn next_line_row(&self, cx: &App) -> MenuItem {
        let label = self.tr("audio-go-to-the-next-line", cx);
        MenuItem::from(MenuItem::literal(CMD_NEXT_LINE_ON_COMMIT, label).icon("next-after-commit"))
    }

    pub(super) fn syllable_rows(&self, cx: &App) -> Vec<MenuItem> {
        let split = self.action_row(
            "AUDIO_KARAOKE_SPLIT",
            "karaoke-split",
            self.tr("audio-split-syllable-at-the-cursor", cx),
            cx,
        );
        let kf = self.action_row(
            "AUDIO_KARAOKE_KF",
            "karaoke",
            self.tr2("audio-switch-long-syllables-between-and", "\\k", "\\kf", cx),
            cx,
        );
        with_separators([
            vec![MenuItem::from(split), MenuItem::from(kf)],
            self.block_rows(cx),
        ])
    }

    pub(super) fn more_menu_rows(&self, cx: &App) -> Vec<MenuItem> {
        let fold = self.row_fold.borrow();
        let karaoke = self.karaoke_mode;
        let moved: Vec<&str> = EXTRAS
            .into_iter()
            .filter(|id| self.shows_panel_control(id) && !fold.keeps(id))
            .collect();
        let radio = |command: &'static str, label: &str, on: bool, checked: bool| {
            MenuItem::from(
                MenuItem::literal(command, self.tr(label, cx))
                    .args(json!({ "on": on }))
                    .enabled(true)
                    .radio(checked),
            )
        };
        let check = |command: &'static str, icon: &'static str, label: &str, checked: bool| {
            MenuItem::from(
                MenuItem::literal(command, self.tr(label, cx))
                    .icon(icon)
                    .enabled(true)
                    .checked(checked),
            )
        };

        let plays = moved
            .iter()
            .filter_map(|id| play_of(id))
            .map(|play| MenuItem::from(self.play_row(play, cx)))
            .collect();
        let commit = moved
            .iter()
            .filter_map(|id| match *id {
                AUTO_COMMIT => Some(self.auto_commit_row(cx)),
                NEXT_COMMIT => Some(self.next_line_row(cx)),
                GOTO => Some(MenuItem::from(self.action_row(
                    "AUDIO_GOTO",
                    "go-to-selection",
                    self.tr("audio-go-to-selection", cx),
                    cx,
                ))),
                _ => None,
            })
            .collect();

        let mut timing = Vec::new();
        if fold.folded {
            timing.push(radio(CMD_KARAOKE, "audio-line-timing", false, !karaoke));
            timing.push(radio(CMD_KARAOKE, "audio-karaoke", true, karaoke));
        }
        if fold.folded && karaoke {
            timing.push(check(
                CMD_AUTO_SPLIT,
                "karaoke-split",
                "audio-auto-split",
                self.audio_settings.karaoke_split_mode,
            ));
        }
        if fold.split_arrow_folded && karaoke {
            timing.extend(self.syllable_rows(cx));
        }
        if fold.folded && karaoke {
            timing.push(self.tap_row(cx));
            timing.push(
                MenuItem::submenu(
                    "audio-more-tap-options",
                    "audio-tap-options",
                    self.tap_options_rows(cx),
                )
                .submenu_icon("karaoke-tap"),
            );
        }

        let mut picture = Vec::new();
        if fold.folded {
            let spectrum = self.spectrum_mode;
            picture.push(radio(CMD_SPECTRUM, "audio-waveform", false, !spectrum));
            picture.push(radio(CMD_SPECTRUM, "audio-spectrum", true, spectrum));
        }
        let curves = CURVES
            .into_iter()
            .enumerate()
            .map(|(index, (label, curve))| {
                MenuItem::from(
                    MenuItem::literal(CMD_CURVE, self.tr(label, cx))
                        .args(json!({ "curve": index }))
                        .enabled(true)
                        .radio(self.audio_settings.spectrum_curve == curve),
                )
            })
            .collect();
        picture.push(
            MenuItem::submenu("audio-more-curve", "audio-frequency-curve", curves)
                .submenu_icon("spectrum-nonlinear"),
        );
        let (timing, picture) = if fold.folded {
            (timing, picture)
        } else {
            timing.extend(picture);
            (Vec::new(), timing)
        };

        let goto = vec![
            MenuItem::from(self.action_row(
                "AUDIO_GOTO_START",
                "audio-to-selection-start",
                self.tr("audio-go-to-selection-start", cx),
                cx,
            )),
            MenuItem::from(self.action_row(
                "AUDIO_GOTO_END",
                "audio-to-selection-end",
                self.tr("audio-go-to-selection-end", cx),
                cx,
            )),
        ];
        let toggles = if fold.toggles_folded {
            vec![
                check(
                    CMD_AUTO_SCROLL,
                    "auto-scroll",
                    "audio-auto-scroll",
                    self.display_options.auto_scroll,
                ),
                check(
                    CMD_SYNC_VIDEO,
                    "audio-video-sync",
                    "audio-sync-with-video",
                    self.audio_settings.sync_video,
                ),
            ]
        } else {
            Vec::new()
        };
        with_separators([plays, commit, timing, picture, goto, toggles])
    }

    /// Runs a row of [`Self::more_menu_rows`]; `false` when its registered command should run.
    pub(super) fn run_more_menu_row(
        &mut self,
        command: &str,
        args: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let on = args.get("on").and_then(Value::as_bool).unwrap_or_default();
        match command {
            CMD_KARAOKE => self.set_karaoke_mode(on, cx),
            CMD_SPECTRUM => self.show_spectrum(on, cx),
            CMD_CURVE => {
                let curve = args.get("curve").and_then(Value::as_i64);
                self.set_spectrum_curve(curve.unwrap_or_default(), cx);
            }
            CMD_AUTO_SPLIT => {
                let on = !self.audio_settings.karaoke_split_mode;
                self.set_bool_setting(ids::AUDIO_KARAOKE_SPLIT_MODE, on, cx);
                self.refresh_open_menu(window, cx);
            }
            CMD_AUTO_SCROLL => {
                let on = !self.display_options.auto_scroll;
                self.set_bool_setting(ids::AUDIO_AUTO_SCROLL, on, cx);
                self.refresh_open_menu(window, cx);
            }
            CMD_SYNC_VIDEO => {
                let on = !self.audio_settings.sync_video;
                self.set_bool_setting(ids::AUDIO_SYNC_VIDEO, on, cx);
                self.refresh_open_menu(window, cx);
            }
            symbol if symbol.starts_with("AUDIO_") => {
                self.dispatch_audio_action(symbol, cx);
            }
            _ => {
                return self.run_block_row(command, window, cx)
                    || self.run_tap_menu_row(command, args, window, cx);
            }
        }
        true
    }

    pub(super) fn customise_menu_rows(&self, cx: &App) -> Vec<MenuItem> {
        let shown = |id: &'static str, icon: &'static str, label: &str| {
            MenuItem::from(
                MenuItem::literal(CMD_SHOWN, self.tr(label, cx))
                    .args(json!({ "control": id }))
                    .icon(icon)
                    .enabled(true)
                    .checked(self.shows_panel_control(id)),
            )
        };
        let arrangement = |command: &'static str, icon: &'static str, label: &str| {
            MenuItem::from(
                MenuItem::literal(command, self.tr(label, cx))
                    .icon(icon)
                    .enabled(true),
            )
        };
        let plays = EXTRAS
            .into_iter()
            .filter_map(play_of)
            .map(|play| shown(play.id, play.icon, play.label))
            .collect();
        with_separators([
            vec![
                MenuItem::heading("audio-show-on-the-panel"),
                shown(
                    PLAY_AROUND,
                    self.play_around_choice().icon,
                    "audio-play-around-button",
                ),
            ],
            plays,
            vec![
                shown(
                    AUTO_COMMIT,
                    "auto-commit",
                    "audio-apply-changes-automatically",
                ),
                shown(
                    NEXT_COMMIT,
                    "next-after-commit",
                    "audio-go-to-the-next-line",
                ),
                shown(GOTO, "go-to-selection", "audio-go-to-selection"),
            ],
            vec![shown(
                SLIDERS,
                "audio-sliders",
                "audio-zoom-and-volume-sliders",
            )],
            vec![
                arrangement(CMD_CLASSIC, "layout-restore", "audio-classic-arrangement"),
                arrangement(CMD_DEFAULT, "layout-reset", "audio-default-arrangement"),
            ],
        ])
    }

    pub(super) fn run_customise_menu_row(
        &mut self,
        command: &str,
        args: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match command {
            CMD_SHOWN => {
                let Some(id) = args.get("control").and_then(Value::as_str) else {
                    return false;
                };
                let mut controls = self.audio_settings.panel_controls.clone();
                controls.retain(|control| control != id);
                if !self.shows_panel_control(id) {
                    controls.push(id.to_owned());
                }
                self.arrange_panel(controls, cx);
                self.refresh_open_menu(window, cx);
            }
            CMD_CLASSIC => {
                let classic = EXTRAS.into_iter().chain([SLIDERS]);
                self.arrange_panel(classic.map(str::to_owned).collect(), cx);
            }
            CMD_DEFAULT => self.arrange_panel(vec![PLAY_AROUND.to_owned()], cx),
            _ => return false,
        }
        true
    }

    fn arrange_panel(&mut self, controls: Vec<String>, cx: &mut Context<Self>) {
        self.audio_settings.panel_controls.clone_from(&controls);
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(ids::AUDIO_PANEL_CONTROLS, SettingValue::List(controls), cx);
            });
        }
        cx.notify();
    }

    pub(super) fn show_spectrum(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set_bool_setting(ids::AUDIO_SPECTRUM_ON, on, cx);
        self.set_spectrum_mode(on, cx);
    }

    pub(super) fn set_spectrum_curve(&mut self, index: i64, cx: &mut Context<Self>) {
        let Some((_, curve)) = usize::try_from(index).ok().and_then(|i| CURVES.get(i)) else {
            return;
        };
        self.audio_settings.spectrum_curve = *curve;
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(ids::AUDIO_SPECTRUM_CURVE, SettingValue::Int(index), cx);
            });
        }
        cx.notify();
    }

    fn refresh_open_menu(&self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = cx.entity();
        window.defer(cx, move |window, cx| {
            let rows = panel.update(cx, |panel, cx| {
                panel.open_menu.map(|menu| panel.build_menu_items(menu, cx))
            });
            if let Some(rows) = rows {
                update_context_menu(window, cx, rows);
            }
        });
    }
}
