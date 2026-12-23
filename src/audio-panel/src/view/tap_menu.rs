use gpui::{App, ClickEvent, Context, Div, Window, prelude::*};
use hikari_settings::{SettingValue, ids};
use hikari_shell::{
    CommandError, CommandRegistry, HotkeyWindow, MenuItem, SettingsHandle,
    open_button_shortcut_gesture,
};
use serde_json::{Value, json};

use super::{AudioMenu, AudioPanelView};
use crate::buttons;

const CMD_TAP: &str = "AUDIO_TAP";
const CMD_TAP_HOLD: &str = "audio.tap_hold";
const CMD_TAP_PRESS: &str = "audio.tap_press";
const CMD_ONSET_SNAP: &str = "audio.onset_snap";
const CMD_TAP_SPEED: &str = "audio.tap_speed";
const CMD_TAP_CALIBRATE: &str = "audio.tap_calibrate";
pub(super) const SPEEDS: [i32; 5] = [25, 33, 50, 75, 100];

impl AudioPanelView {
    pub(crate) fn render_tap_button(
        &self,
        ink: &buttons::Ink,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let plain = self.tr("audio-tap-to-time", cx);
        let tip = self.audio_tip(&plain, CMD_TAP, None, cx);
        let face = buttons::button(
            "audio-tap",
            "karaoke-tap",
            plain,
            tip,
            self.tap_on(),
            ink,
            window,
            cx,
        )
        .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
            if ev.modifiers().shift
                && open_button_shortcut_gesture(CMD_TAP, HotkeyWindow::Audio, false, window, cx)
            {
                return;
            }
            this.dispatch_audio_action(CMD_TAP, cx);
        }));
        self.split_button(
            face,
            AudioMenu::Tap,
            "audio-tap-arrow",
            self.tr("audio-tap-options", cx),
            ink,
            window,
            cx,
        )
    }

    pub(super) fn tap_row(&self, cx: &App) -> MenuItem {
        let row = MenuItem::literal(CMD_TAP, self.tr("audio-tap-to-time", cx))
            .icon("karaoke-tap")
            .enabled(true)
            .checked(self.tap_on())
            .closes_menu()
            .gesture(HotkeyWindow::Audio, false);
        MenuItem::from(match self.audio_key_text(CMD_TAP, None, cx) {
            Some(key) => row.shortcut(key),
            None => row,
        })
    }

    pub(crate) fn tap_menu_rows(&self, cx: &App) -> Vec<MenuItem> {
        let mut rows = vec![self.tap_row(cx), MenuItem::Separator];
        rows.extend(self.tap_options_rows(cx));
        rows
    }

    pub(crate) fn tap_options_rows(&self, cx: &App) -> Vec<MenuItem> {
        let hold = self.audio_settings.tap_hold;
        let speed = self.audio_settings.speed_percent;
        let percent = |value: i32| self.tr1("audio-text-e8b83648", &value.to_string(), cx);
        let speeds = SPEEDS
            .into_iter()
            .map(|value| {
                MenuItem::from(
                    MenuItem::literal(CMD_TAP_SPEED, percent(value))
                        .args(json!({ "percent": value }))
                        .enabled(true)
                        .radio(speed == value),
                )
            })
            .collect();
        vec![
            MenuItem::heading("audio-each-syllable"),
            MenuItem::from(
                MenuItem::literal(CMD_TAP_HOLD, self.tr("audio-hold-the-key-releasing-it", cx))
                    .enabled(true)
                    .radio(hold),
            ),
            MenuItem::from(
                MenuItem::literal(CMD_TAP_PRESS, self.tr("audio-press-the-key-no-gaps", cx))
                    .enabled(true)
                    .radio(!hold),
            ),
            MenuItem::Separator,
            MenuItem::from(MenuItem::literal(
                CMD_ONSET_SNAP,
                self.tr("audio-snap-to-vocal-onsets", cx),
            )),
            MenuItem::submenu("audio-tap-speed", "audio-speed-0580d67f", speeds)
                .submenu_icon("playback-speed")
                .submenu_detail(percent(speed)),
            MenuItem::from(
                MenuItem::literal(CMD_TAP_CALIBRATE, self.tr("audio-calibrate-latency", cx))
                    .icon("tap-calibrate")
                    .enabled(true)
                    .detail(self.tr1("audio-ms", &self.tap_latency_ms().to_string(), cx)),
            ),
        ]
    }

    /// Runs a row from [`Self::tap_menu_rows`] or [`Self::tap_options_rows`]; `false` when the
    /// row is not a tap row.
    pub(crate) fn run_tap_menu_row(
        &mut self,
        command: &str,
        args: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match command {
            CMD_TAP => {
                self.dispatch_audio_action(CMD_TAP, cx);
            }
            CMD_TAP_HOLD => self.set_tap_hold(true, cx),
            CMD_TAP_PRESS => self.set_tap_hold(false, cx),
            CMD_TAP_SPEED => {
                let Some(percent) = args.get("percent").and_then(Value::as_i64) else {
                    return false;
                };
                self.set_speed_percent(percent, cx);
            }
            CMD_TAP_CALIBRATE => self.open_tap_calibration(window, cx),
            _ => return false,
        }
        true
    }

    pub(crate) fn register_tap_commands(&self, cx: &mut Context<Self>) {
        if !cx.has_global::<CommandRegistry>() {
            return;
        }
        let run = cx.entity().downgrade();
        let check = cx.entity().downgrade();
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler(CMD_ONSET_SNAP, move |_args, _window, cx| {
                let Some(panel) = run.upgrade() else {
                    return Err(CommandError::Execution("audio panel closed".to_owned()));
                };
                panel.update(cx, |this, cx| {
                    let next = !this.audio_settings.onset_snap;
                    this.set_bool_setting(ids::AUDIO_ONSET_SNAP, next, cx);
                });
                Ok(Default::default())
            });
            reg.set_checked(CMD_ONSET_SNAP, move |cx| {
                check
                    .upgrade()
                    .is_some_and(|panel| panel.read(cx).audio_settings.onset_snap)
            });
        });
    }

    pub(super) fn step_speed(&mut self, delta: isize, cx: &mut Context<Self>) {
        let current = self.audio_settings.speed_percent;
        let mut nearest = 0;
        for (index, speed) in SPEEDS.iter().enumerate() {
            if (speed - current).abs() < (SPEEDS[nearest] - current).abs() {
                nearest = index;
            }
        }
        let next = nearest.saturating_add_signed(delta).min(SPEEDS.len() - 1);
        self.set_speed_percent(i64::from(SPEEDS[next]), cx);
    }

    pub(super) fn set_speed_percent(&mut self, percent: i64, cx: &mut Context<Self>) {
        let percent = percent.clamp(25, 100);
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(ids::AUDIO_SPEED_PERCENT, SettingValue::Int(percent), cx);
            });
        }
    }
}
