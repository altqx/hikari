//! Tells the user once that there is no sound, until sound plays again.

use std::sync::{Arc, Weak};

use gpui::{App, Global};
use hikari_audio_core::{AudioPlayerFailure, DisplayAudio};
use hikari_audio_output::OutputError;
use hikari_i18n::FluentArgs;
use hikari_shell::{CommandRegistry, I18nHandle, ToastButton, ToastHandle, ToastLevel};
use serde_json::json;

use crate::audio_player::{self, FailedPlay};

const OUTPUT_DEVICE_LINK: &str = "hikarisub://settings/audio.outputDevice";

enum Told {
    About(Weak<DisplayAudio>),
    AboutOwnSound,
    DeviceGone,
}

struct Notice {
    told: Told,
    toast: u64,
}

#[derive(Default)]
struct NoSound(Option<Notice>);

impl Global for NoSound {}

pub(crate) fn tell(failed: FailedPlay, cx: &mut App) {
    let FailedPlay { failure, play } = failed;
    let has_no_device = failure == AudioPlayerFailure::OpenFailed(OutputError::NoDevice);
    if has_no_device && !play.was_asked {
        return;
    }
    let is_told = match (&cx.default_global::<NoSound>().0, &play.audio) {
        (Some(notice), Some(audio)) => match &notice.told {
            Told::About(told) => Weak::ptr_eq(told, audio),
            Told::AboutOwnSound => false,
            Told::DeviceGone => true,
        },
        _ => false,
    };
    if is_told {
        return;
    }
    let (what, error) = match failure {
        AudioPlayerFailure::OpenFailed(error) => ("audio-cannot-open-output", error),
        AudioPlayerFailure::PlaybackFailed(error) => ("audio-player-failed", error),
    };
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.read(cx)) else {
        return;
    };
    let mut text = i18n.get(what).into_owned();
    if let Some(reason) = reason(error) {
        text = format!("{text} {}", i18n.get(reason));
    }
    let told = play.audio.map_or(Told::AboutOwnSound, Told::About);
    show(told, ToastLevel::Error, text, cx);
}

/// The chosen device `name` was disconnected and no other is left.
pub(crate) fn tell_device_gone(name: &str, cx: &mut App) {
    if cx.default_global::<NoSound>().0.is_some() {
        return;
    }
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.read(cx)) else {
        return;
    };
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    let text = i18n.format("audio-is-not-connected-no-output", &args);
    show(Told::DeviceGone, ToastLevel::Warning, text, cx);
}

/// Takes the notice back, as sound plays or another device was chosen.
pub(crate) fn withdraw(cx: &mut App) {
    let Some(notice) = cx.default_global::<NoSound>().0.take() else {
        return;
    };
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |host, cx| host.dismiss(notice.toast, cx));
    }
}

fn reason(error: OutputError) -> Option<&'static str> {
    Some(match error {
        OutputError::NoDevice => "audio-no-output-device",
        OutputError::InvalidFormat => "audio-output-refuses-format",
        OutputError::DeviceUnavailable => "audio-output-not-available",
        OutputError::DeviceBusy => "audio-output-in-use",
        OutputError::DeviceLost | OutputError::NotOpen => "audio-output-stopped",
        OutputError::BackendFailure => return None,
    })
}

fn show(told: Told, level: ToastLevel, text: String, cx: &mut App) {
    withdraw(cx);
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    let title = i18n.get("options-audio").into_owned();
    let mut actions = Vec::new();
    if let Told::About(audio) = &told {
        let audio = Weak::clone(audio);
        let try_again = move |cx: &mut App| {
            cx.default_global::<NoSound>().0 = None;
            audio_player::play_again(&audio, cx);
        };
        actions.push(ToastButton::new(
            "audio-try-again",
            Some(Arc::new(try_again)),
        ));
    }
    let open_settings = |cx: &mut App| {
        let link = json!({ "link": OUTPUT_DEVICE_LINK });
        let _ = CommandRegistry::dispatch_global("GLOBAL_SETTINGS", &link, None, cx);
    };
    actions.push(ToastButton::new(
        "audio-audio-settings",
        Some(Arc::new(open_settings)),
    ));
    let toast = toasts.update(cx, |host, cx| {
        host.push_notice_with_actions(level, title, text, actions, cx)
    });
    cx.default_global::<NoSound>().0 = Some(Notice { told, toast });
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use futures::StreamExt;
    use futures::channel::mpsc::unbounded;
    use futures::executor::block_on;
    use gpui::AppContext as _;
    use hikari_audio_core::AudioBoxPlayer;
    use hikari_audio_output::{
        AudioOutputPort, ClockEstimate, OutputDevice, OutputFormat, OutputStatus, SimulatedOutput,
    };
    use hikari_shell::{I18nEntity, ToastHost};

    use super::*;
    use crate::audio_player::{AudioControl, on_sound_event};

    type Slot = Arc<Mutex<Option<Arc<DisplayAudio>>>>;

    /// An output that is lost, and can't be opened, while `refuses` says why.
    struct Output {
        plays: SimulatedOutput,
        refuses: Arc<Mutex<Option<OutputError>>>,
    }

    impl AudioOutputPort for Output {
        fn devices(&mut self) -> Vec<OutputDevice> {
            self.plays.devices()
        }

        fn open(&mut self, id: &str, format: OutputFormat) -> Result<OutputFormat, OutputError> {
            match *self.refuses.lock().unwrap() {
                Some(error) => Err(error),
                None => self.plays.open(id, format),
            }
        }

        fn start(&mut self) -> Result<(), OutputError> {
            self.plays.start()
        }

        fn stop(&mut self) {
            self.plays.stop();
        }

        fn close(&mut self) {
            self.plays.close();
        }

        fn format(&self) -> OutputFormat {
            self.plays.format()
        }

        fn write(&mut self, interleaved: &[f32]) -> usize {
            self.plays.write(interleaved)
        }

        fn status(&self) -> OutputStatus {
            OutputStatus {
                device_lost: self.refuses.lock().unwrap().is_some(),
                ..self.plays.status()
            }
        }

        fn clock(&self) -> ClockEstimate {
            self.plays.clock()
        }
    }

    #[gpui::test]
    fn a_file_without_sound_is_told_once_with_the_reason_until_sound_plays(
        cx: &mut gpui::TestAppContext,
    ) {
        let toasts = cx.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n.clone()));
            let toasts = cx.new(|_| ToastHost::new(i18n));
            cx.set_global(ToastHandle(toasts.clone()));
            toasts
        });
        let refuses = Arc::new(Mutex::new(None));
        let heard_audio = Arc::<Mutex<Slot>>::default();
        let (port, playing) = (Arc::clone(&refuses), Arc::clone(&heard_audio));
        let player = AudioBoxPlayer::from_factory(
            move || {
                Box::new(Output {
                    plays: SimulatedOutput::new(),
                    refuses: Arc::clone(&port),
                })
            },
            move || playing.lock().unwrap().lock().unwrap().clone(),
        );
        player.set_recovery(2, 0);
        let (sender, mut events) = unbounded();
        let control = AudioControl::spawn(player, heard_audio, sender);
        let file = || -> Slot {
            let audio = DisplayAudio::new(48_000, 48_000 * 60, None);
            Arc::new(Mutex::new(Some(Arc::new(audio))))
        };
        let (first, second) = (file(), file());
        let mut told_after = |refused: Option<OutputError>, play: Option<(&Slot, bool)>| {
            *refuses.lock().unwrap() = refused;
            if let Some((file, was_asked)) = play {
                control.play(file, (0, 48_000 * 60), 1.0, 1.0, was_asked);
            }
            let event = block_on(events.next()).expect("the output thread runs");
            cx.update(|cx| {
                on_sound_event(event, cx);
                let host = toasts.read(cx);
                assert!(host.len() <= 1);
                let shown = host.toasts_in(hikari_settings::WindowId(0)).next();
                shown.map(|toast| (toast.id, toast.text.to_string(), toast.actions.len()))
            })
        };

        let no_device = Some(OutputError::NoDevice);
        assert_eq!(told_after(no_device, Some((&first, false))), None);
        let told = told_after(no_device, Some((&first, true)));
        let (_, text, buttons) = told.clone().expect("a notice");
        assert_eq!(
            text,
            "Failed creating audio playback device. No output device is available."
        );
        assert_eq!(buttons, 2);
        assert_eq!(told_after(no_device, Some((&first, true))), told);

        let refused = told_after(Some(OutputError::InvalidFormat), Some((&second, true)));
        assert!(refused.is_some_and(|(_, text, _)| text.ends_with("the format of this audio.")));
        assert_eq!(told_after(None, Some((&second, true))), None);

        let lost = told_after(Some(OutputError::DeviceUnavailable), None);
        let (_, text, _) = lost.expect("the sound broke off");
        assert!(text.starts_with("Audio player failed. "), "{text}");
    }
}
