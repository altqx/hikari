use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{App, BorrowAppContext, Global, Subscription, Task};
use hikari_audio_core::{AudioBoxPlayer, AudioPlayerFailure, DisplayAudio};
use hikari_audio_output::{
    AudioOutputPort, CpalOutput, OutputDeviceChoice, OutputDeviceChoiceKind, OutputRoute,
    RouteChange, SystemOutputDevice, connected_outputs, is_same_device, output_device_choices,
    resolve_output_route, route_change,
};
use hikari_audio_panel::{AudioOutputControl, AudioPanelPlayer};
use hikari_i18n::FluentArgs;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandError, CommandRegistry, I18nHandle, LogSeverity, SettingsChanged, SettingsHandle,
    active_shell_window, log_notice, window_value, windows_with_value,
};
use serde_json::{Value, json};

use crate::audio_wiring::AppAudioHandle;
use crate::no_sound;
use crate::video_wiring::LiveVideoHandle;
use crate::window_media::{for_window, set_window_state, window_audio_panel, window_state};

/// Plays a short tone on one output device, then returns to the configured one.
/// Args: `{"device": <row of AUDIO_OUTPUT_CHOICES> | "<device name>"}`; `""` and row 0 are the
/// system default.
pub const AUDIO_TEST_SOUND: &str = "AUDIO_TEST_SOUND";
/// Returns `{looking, labels, ids, names, index}` (rows aligned) for the output device list, listing devices off the UI
/// thread the first time. Args: `{"refresh": true}` lists them again.
pub const AUDIO_OUTPUT_CHOICES: &str = "AUDIO_OUTPUT_CHOICES";
/// Dispatched when the output device list changes; watch it with `CommandRegistry::add_observer`.
pub const AUDIO_OUTPUTS_CHANGED: &str = "AUDIO_OUTPUTS_CHANGED";

const TEST_SOUND_RATE: i32 = 48_000;
const TEST_SOUND_FRAMES: i64 = TEST_SOUND_RATE as i64 / 2;
const TEST_SOUND_FADE: f64 = TEST_SOUND_RATE as f64 / 50.0;
const TEST_SOUND_HZ: f64 = 660.0;
const TEST_SOUND_AMPLITUDE: f64 = 10_000.0;
const POSITION_POLL: Duration = Duration::from_millis(5);
const LOST_DEVICE_POLL: Duration = Duration::from_millis(250);
const SOUND_STARTS_WITHIN: Duration = Duration::from_secs(1);
const SILENT_DEVICE_LIMIT: Duration = Duration::from_secs(3);
const DEVICE_POLL: Duration = Duration::from_secs(1);

const IDLE: u8 = 0;
const STARTING: u8 = 1;
const PLAYING: u8 = 2;

type Job = Box<dyn FnOnce(&AudioBoxPlayer) + Send>;
type AudioSlot = Arc<Mutex<Option<Arc<DisplayAudio>>>>;

#[derive(Clone, Copy)]
struct Heard {
    us: i64,
    at: Instant,
    speed: f64,
    live: bool,
}

/// What the output thread tells the app.
#[derive(Debug)]
pub(crate) enum SoundEvent {
    ChosenDeviceLost,
    Heard,
    Failed(FailedPlay),
}

#[derive(Debug, Clone)]
pub(crate) struct FailedPlay {
    pub(crate) failure: AudioPlayerFailure,
    pub(crate) play: AskedPlay,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct AskedPlay {
    /// The audio of the open file; `None` for a short sound of the app's own.
    pub(crate) audio: Option<Weak<DisplayAudio>>,
    pub(crate) was_asked: bool,
}

struct Sound {
    generation: u64,
    started: bool,
    is_heard: bool,
    device_worked: Instant,
}

struct ControlShared {
    state: AtomicU8,
    generation: AtomicU64,
    heard: Mutex<Option<Heard>>,
}

/// Runs every call into the player on its own thread, so a device that is slow or impossible to
/// open never blocks the UI thread.
pub struct AudioControl {
    jobs: Mutex<Sender<Job>>,
    shared: Arc<ControlShared>,
    /// The audio of the window that played last.
    heard_audio: Arc<Mutex<AudioSlot>>,
    asked_play: Arc<Mutex<AskedPlay>>,
}

impl AudioControl {
    pub(crate) fn spawn(
        player: AudioBoxPlayer,
        heard_audio: Arc<Mutex<AudioSlot>>,
        events: UnboundedSender<SoundEvent>,
    ) -> Arc<Self> {
        let (jobs, rx) = mpsc::channel::<Job>();
        let shared = Arc::new(ControlShared {
            state: AtomicU8::new(IDLE),
            generation: AtomicU64::new(0),
            heard: Mutex::new(None),
        });
        let asked_play = Arc::<Mutex<AskedPlay>>::default();
        let (failed_play, failures) = (Arc::clone(&asked_play), events.clone());
        player.set_on_failed(move |failure| {
            let play = failed_play
                .lock()
                .map(|play| play.clone())
                .unwrap_or_default();
            let failed = SoundEvent::Failed(FailedPlay { failure, play });
            let _ = failures.unbounded_send(failed);
        });
        let worker_shared = Arc::clone(&shared);
        let spawned = thread::Builder::new()
            .name("hikari-audio-control".into())
            .spawn(move || {
                let mut was_lost = false;
                let mut sound = Sound {
                    generation: 0,
                    started: false,
                    is_heard: false,
                    device_worked: Instant::now(),
                };
                loop {
                    let is_playing = worker_shared.state.load(Ordering::Acquire) == PLAYING;
                    let wait = if is_playing {
                        POSITION_POLL
                    } else {
                        LOST_DEVICE_POLL
                    };
                    match rx.recv_timeout(wait) {
                        Ok(job) => job(&player),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    publish_position(&player, &worker_shared, &mut sound, &events);
                    let lost = player.chosen_device_lost();
                    if lost && !was_lost {
                        let _ = events.unbounded_send(SoundEvent::ChosenDeviceLost);
                    }
                    was_lost = lost;
                }
            });
        if let Err(err) = spawned {
            eprintln!("audio output thread not started: {err}");
        }
        Arc::new(Self {
            jobs: Mutex::new(jobs),
            shared,
            heard_audio,
            asked_play,
        })
    }

    fn send(&self, job: impl FnOnce(&AudioBoxPlayer) + Send + 'static) {
        if let Ok(jobs) = self.jobs.lock() {
            let _ = jobs.send(Box::new(job));
        }
    }

    fn begin(&self) -> u64 {
        let generation = self.shared.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared.state.store(STARTING, Ordering::Release);
        if let Ok(mut heard) = self.shared.heard.lock() {
            *heard = None;
        }
        generation
    }

    fn run_started(&self, generation: u64, start: impl FnOnce(&AudioBoxPlayer) + Send + 'static) {
        let shared = Arc::clone(&self.shared);
        self.send(move |player| {
            if shared.generation.load(Ordering::Acquire) != generation {
                return;
            }
            start(player);
            let next = if player.playing() { PLAYING } else { IDLE };
            if shared.generation.load(Ordering::Acquire) == generation {
                shared.state.store(next, Ordering::Release);
            }
        });
    }
}

fn publish_position(
    player: &AudioBoxPlayer,
    shared: &ControlShared,
    sound: &mut Sound,
    events: &UnboundedSender<SoundEvent>,
) {
    if shared.state.load(Ordering::Acquire) != PLAYING {
        return;
    }
    if !player.playing() {
        shared.state.store(IDLE, Ordering::Release);
        return;
    }
    let rate = i64::from(player.source_format().sample_rate);
    if rate <= 0 {
        return;
    }
    let now = Instant::now();
    let generation = shared.generation.load(Ordering::Acquire);
    if sound.generation != generation {
        *sound = Sound {
            generation,
            started: false,
            is_heard: false,
            device_worked: now,
        };
    }
    let heard = player.heard_position();
    if heard.is_some() {
        sound.started = true;
        sound.device_worked = now;
    }
    if heard.is_some() && !sound.is_heard {
        let _ = events.unbounded_send(SoundEvent::Heard);
    }
    sound.is_heard = heard.is_some();
    let silent = now.duration_since(sound.device_worked);
    if silent > SILENT_DEVICE_LIMIT {
        player.give_up();
        let _ = shared
            .state
            .compare_exchange(PLAYING, IDLE, Ordering::AcqRel, Ordering::Acquire);
        return;
    }
    let starting = !sound.started && silent < SOUND_STARTS_WITHIN;
    let (position, live) = match heard {
        Some(samples) => (Some(samples), true),
        None if starting => (Some(player.position()), false),
        None => (None, false),
    };
    if let Ok(mut slot) = shared.heard.lock() {
        *slot = position.map(|samples| Heard {
            us: ((i128::from(samples) * 1_000_000) / i128::from(rate)) as i64,
            at: now,
            speed: if live { player.speed() } else { 0.0 },
            live,
        });
    }
}

fn remember(asked_play: &Mutex<AskedPlay>, audio: Option<&Arc<DisplayAudio>>, was_asked: bool) {
    if let Ok(mut play) = asked_play.lock() {
        *play = AskedPlay {
            audio: audio.map(Arc::downgrade),
            was_asked,
        };
    }
}

impl AudioControl {
    pub(crate) fn play(
        &self,
        audio: &AudioSlot,
        (start, count): (i64, i64),
        volume: f64,
        speed: f64,
        was_asked: bool,
    ) -> u64 {
        let generation = self.begin();
        let (audio, heard_audio) = (Arc::clone(audio), Arc::clone(&self.heard_audio));
        let asked_play = Arc::clone(&self.asked_play);
        self.run_started(generation, move |player| {
            let file_audio = audio.lock().ok().and_then(|slot| slot.clone());
            remember(&asked_play, file_audio.as_ref(), was_asked);
            if let Ok(mut heard) = heard_audio.lock() {
                *heard = audio;
            }
            player.set_volume(volume);
            player.set_speed(speed);
            player.play(start, count);
        });
        generation
    }

    fn play_clip(&self, clip: Arc<DisplayAudio>, volume: f64) -> u64 {
        let generation = self.begin();
        let asked_play = Arc::clone(&self.asked_play);
        self.run_started(generation, move |player| {
            remember(&asked_play, None, true);
            player.set_volume(volume);
            player.play_clip(Some(clip));
        });
        generation
    }

    fn last_play(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }

    fn stop(&self) {
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        self.shared.state.store(IDLE, Ordering::Release);
        self.send(AudioBoxPlayer::stop);
    }

    fn set_end(&self, end_sample: i64) {
        self.send(move |player| player.set_end_position(end_sample));
    }

    fn set_volume(&self, volume: f64) {
        self.send(move |player| player.set_volume(volume));
    }

    fn set_speed(&self, speed: f64) {
        self.send(move |player| player.set_speed(speed));
    }

    fn current_play(&self) -> Option<u64> {
        (self.shared.state.load(Ordering::Acquire) != IDLE).then(|| self.last_play())
    }

    fn position_us(&self) -> Option<i64> {
        if self.shared.state.load(Ordering::Acquire) != PLAYING {
            return None;
        }
        let heard = (*self.shared.heard.lock().ok()?)?;
        let since = (heard.at.elapsed().as_secs_f64() * 1_000_000.0 * heard.speed).round() as i64;
        Some(heard.us.saturating_add(since))
    }

    fn heard_position_us(&self) -> Option<i64> {
        if self.shared.state.load(Ordering::Acquire) != PLAYING {
            return None;
        }
        let heard = (*self.shared.heard.lock().ok()?)?;
        if !heard.live {
            return None;
        }
        let since = (heard.at.elapsed().as_secs_f64() * 1_000_000.0 * heard.speed).round() as i64;
        Some(heard.us.saturating_add(since))
    }

    fn position_ms(&self) -> Option<i64> {
        self.position_us().map(|us| us / 1_000)
    }
}

/// A shell window's use of the one sound output: it plays its own audio, and what another window
/// plays is neither its to stop nor its position.
struct WindowSound {
    control: Arc<AudioControl>,
    audio: AudioSlot,
    own_play: AtomicU64,
}

impl WindowSound {
    fn started(&self, play: u64) -> u64 {
        self.own_play.store(play, Ordering::Release);
        play
    }

    fn play_as(&self, samples: (i64, i64), volume: f64, speed: f64, was_asked: bool) -> u64 {
        let play = self
            .control
            .play(&self.audio, samples, volume, speed, was_asked);
        self.started(play)
    }

    fn has_audio(&self, audio: &Weak<DisplayAudio>) -> bool {
        let own = self.audio.lock().ok().and_then(|slot| slot.clone());
        own.is_some_and(|own| std::ptr::eq(Arc::as_ptr(&own), audio.as_ptr()))
    }

    fn is_heard(&self) -> bool {
        self.control.last_play() == self.own_play.load(Ordering::Acquire)
    }
}

impl AudioOutputControl for WindowSound {
    fn play(&self, start_sample: i64, sample_count: i64, volume: f64, speed: f64) -> u64 {
        self.play_as((start_sample, sample_count), volume, speed, true)
    }

    fn play_unasked(&self, start_sample: i64, sample_count: i64, volume: f64, speed: f64) -> u64 {
        self.play_as((start_sample, sample_count), volume, speed, false)
    }

    fn play_clip(&self, clip: Arc<DisplayAudio>, volume: f64) -> u64 {
        self.started(self.control.play_clip(clip, volume))
    }

    fn stop(&self) {
        if self.is_heard() {
            self.control.stop();
        }
    }

    fn set_end(&self, end_sample: i64) {
        if self.is_heard() {
            self.control.set_end(end_sample);
        }
    }

    fn set_speed(&self, speed: f64) {
        if self.is_heard() {
            self.control.set_speed(speed);
        }
    }

    fn set_volume(&self, volume: f64) {
        if self.is_heard() {
            self.control.set_volume(volume);
        }
    }

    fn current_play(&self) -> Option<u64> {
        self.control.current_play().filter(|_| self.is_heard())
    }

    fn position_ms(&self) -> Option<i64> {
        self.control.position_ms().filter(|_| self.is_heard())
    }

    fn position_us(&self) -> Option<i64> {
        self.control.position_us().filter(|_| self.is_heard())
    }

    fn heard_position_us(&self) -> Option<i64> {
        self.control.heard_position_us().filter(|_| self.is_heard())
    }
}

struct AudioOutputState {
    control: Arc<AudioControl>,
    devices: Option<Vec<SystemOutputDevice>>,
    listing: bool,
    route: Option<OutputRoute>,
    watch: Option<Task<()>>,
    test_sounds: u64,
    _settings: Option<Subscription>,
}

impl Global for AudioOutputState {}

pub fn install_audio_player(cx: &mut App) {
    if cx.has_global::<AudioOutputState>() {
        return;
    }
    let heard_audio: Arc<Mutex<AudioSlot>> = Arc::default();
    let player_audio = Arc::clone(&heard_audio);
    let player = AudioBoxPlayer::from_factory(
        || -> Box<dyn AudioOutputPort + Send> { Box::new(CpalOutput::default()) },
        move || {
            let window_audio = Arc::clone(&*player_audio.lock().ok()?);
            window_audio.lock().ok()?.clone()
        },
    );
    player.set_output_device(configured_device_name(cx));
    player.set_mono(plays_mono(cx));
    let (events, sound_events) = unbounded();
    let control = AudioControl::spawn(player, heard_audio, events);
    let settings = cx
        .try_global::<SettingsHandle>()
        .map(|h| h.0.clone())
        .map(|settings| {
            cx.subscribe(&settings, |_, event: &SettingsChanged, cx| {
                let device_changed = event.changed_ids.iter().any(|id| {
                    *id == ids::AUDIO_OUTPUT_DEVICE || *id == ids::AUDIO_OUTPUT_DEVICE_NAME
                });
                if event.full_reload || event.changed_ids.contains(&ids::AUDIO_PLAY_MONO) {
                    let mono = plays_mono(cx);
                    control_of(cx).send(move |player| player.set_mono(mono));
                }
                if event.full_reload || device_changed {
                    no_sound::withdraw(cx);
                    let name = configured_device_name(cx);
                    control_of(cx).send(move |player| {
                        player.set_output_device(name);
                        player.switch_output();
                    });
                    watch_chosen_device(cx);
                }
            })
        });
    cx.set_global(AudioOutputState {
        control,
        devices: None,
        listing: false,
        route: None,
        watch: None,
        test_sounds: 0,
        _settings: settings,
    });
    add_window_sound(cx);
    watch_chosen_device(cx);
    follow_sound(sound_events, cx);
    register_output_commands(cx);
}

/// Lets the window's video and Audio panel play its audio, once there is an output.
pub(crate) fn add_window_sound(cx: &mut App) {
    let Some(state) = cx.try_global::<AudioOutputState>() else {
        return;
    };
    let audio = window_state::<AppAudioHandle>(cx)
        .map(|h| Arc::clone(&h.shared.audio))
        .unwrap_or_default();
    let sound = Arc::new(WindowSound {
        control: Arc::clone(&state.control),
        audio: Arc::clone(&audio),
        own_play: AtomicU64::new(0),
    });
    if let Some(live) = window_state::<LiveVideoHandle>(cx) {
        live.0
            .attach_audio_output(Arc::clone(&sound) as Arc<dyn AudioOutputControl>, audio);
    }
    set_window_state(
        AudioPanelPlayer(Arc::clone(&sound) as Arc<dyn AudioOutputControl>),
        cx,
    );
    set_window_state(sound, cx);
    publish_window_sound(cx);
}

/// Stops what a closed window was playing.
pub(crate) fn silence(window: WindowId, cx: &App) {
    if let Some(sound) = window_value::<Arc<WindowSound>>(window, cx) {
        sound.stop();
    }
}

/// Makes the active window's sound the one Audio panels built for no window play with.
pub(crate) fn publish_window_sound(cx: &mut App) {
    let sound = window_value::<Arc<WindowSound>>(active_shell_window(cx), cx).map(Arc::clone);
    if let Some(sound) = sound {
        cx.set_global(AudioPanelPlayer(sound));
    }
}

fn watch_chosen_device(cx: &mut App) {
    let chosen = configured_device_id(cx);
    let watch = (!chosen.is_empty()).then(|| {
        cx.spawn(async move |cx| {
            let mut seen = None;
            let mut list_again = false;
            loop {
                let connected = cx
                    .background_executor()
                    .spawn(async { connected_outputs() })
                    .await;
                let changed = seen.as_ref() != Some(&connected);
                if (changed || list_again) && cx.update(list_devices_in_background) {
                    seen = Some(connected);
                    list_again = changed;
                }
                cx.background_executor().timer(DEVICE_POLL).await;
            }
        })
    });
    let state = cx.global_mut::<AudioOutputState>();
    state.route = state
        .devices
        .as_deref()
        .map(|devices| resolve_output_route(devices, &chosen));
    state.watch = watch;
}

fn follow_chosen_device(cx: &mut App) {
    let chosen = configured_device_id(cx);
    let state = cx.global_mut::<AudioOutputState>();
    let route = resolve_output_route(state.devices.as_deref().unwrap_or_default(), &chosen);
    let Some(before) = state.route.replace(route.clone()) else {
        return;
    };
    let Some(change) = route_change(&before, &route) else {
        return;
    };
    let connected = change == RouteChange::ChosenBack;
    control_of(cx).send(move |player| {
        if player.uses_chosen_device() != connected {
            player.switch_output();
        }
    });
    if connected {
        no_sound::withdraw(cx);
    } else if route.device_id.is_empty() {
        no_sound::tell_device_gone(&configured_device_name(cx), cx);
    } else {
        notice_lost_device(route, cx);
    }
}

/// Plays the sound of `audio` again in the window that has it: with its video when that plays.
pub(crate) fn play_again(audio: &Weak<DisplayAudio>, cx: &mut App) {
    let has_it = |window: &WindowId| {
        window_value::<Arc<WindowSound>>(*window, cx).is_some_and(|sound| sound.has_audio(audio))
    };
    let windows = windows_with_value::<Arc<WindowSound>>(cx);
    let Some(window) = windows.into_iter().find(has_it) else {
        return;
    };
    for_window(window, cx, |cx| {
        let video = window_state::<LiveVideoHandle>(cx).map(|live| Arc::clone(&live.0));
        if let Some(video) = video.filter(|video| video.is_playing()) {
            video.play_audio_again();
        } else if let Some(panel) = window_audio_panel(cx) {
            panel.update(cx, |view, cx| view.play_again(cx));
        }
    });
}

pub(crate) fn on_sound_event(event: SoundEvent, cx: &mut App) {
    match event {
        SoundEvent::ChosenDeviceLost => {
            list_devices_in_background(cx);
        }
        SoundEvent::Heard => no_sound::withdraw(cx),
        SoundEvent::Failed(failed) => no_sound::tell(failed, cx),
    }
}

fn follow_sound(mut events: UnboundedReceiver<SoundEvent>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Some(event) = events.next().await {
            cx.update(|cx| on_sound_event(event, cx));
        }
    })
    .detach();
}

fn notice_lost_device(route: OutputRoute, cx: &mut App) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let mut args = FluentArgs::new();
    args.set("arg1", configured_device_name(cx));
    args.set("arg2", route.device_name);
    let i18n = i18n.read(cx);
    let title = i18n.get("options-audio").into_owned();
    let text = i18n.format("audio-is-not-connected-audio-plays", &args);
    log_notice(cx, LogSeverity::Warning, title, text);
}

fn register_output_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(AUDIO_TEST_SOUND, |args, _window, cx| {
            let name = match args.get("device") {
                Some(Value::String(name)) => name.clone(),
                Some(Value::Number(row)) => {
                    let row = row
                        .as_u64()
                        .and_then(|r| usize::try_from(r).ok())
                        .ok_or_else(|| CommandError::InvalidArgs("device".to_owned()))?;
                    let choice = output_choices(cx)
                        .and_then(|choices| choices.into_iter().nth(row))
                        .ok_or_else(|| CommandError::InvalidArgs("device".to_owned()))?;
                    device_name_of(&choice)
                }
                _ => return Err(CommandError::InvalidArgs("device".to_owned())),
            };
            play_test_sound(name, cx);
            Ok(json!({ "played": true }))
        });
        reg.register_handler(AUDIO_OUTPUT_CHOICES, |args, _window, cx| {
            let refresh = args.get("refresh").and_then(Value::as_bool) == Some(true);
            Ok(output_choices_value(refresh, cx))
        });
        reg.register_handler(AUDIO_OUTPUTS_CHANGED, |_args, _window, _cx| Ok(Value::Null));
    });
}

fn control_of(cx: &App) -> Arc<AudioControl> {
    Arc::clone(&cx.global::<AudioOutputState>().control)
}

fn plays_mono(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>()
        .is_some_and(|h| h.0.read(cx).boolean(ids::AUDIO_PLAY_MONO, WindowId(0)))
}

fn configured_device_name(cx: &App) -> String {
    cx.try_global::<SettingsHandle>()
        .map(|h| {
            h.0.read(cx)
                .text(ids::AUDIO_OUTPUT_DEVICE_NAME, WindowId(0))
        })
        .unwrap_or_default()
}

fn configured_device_id(cx: &App) -> String {
    cx.try_global::<SettingsHandle>()
        .map(|h| h.0.read(cx).text(ids::AUDIO_OUTPUT_DEVICE, WindowId(0)))
        .unwrap_or_default()
}

fn device_name_of(choice: &OutputDeviceChoice) -> String {
    match choice.kind {
        OutputDeviceChoiceKind::SystemDefault => String::new(),
        OutputDeviceChoiceKind::Device | OutputDeviceChoiceKind::Missing => choice.name.clone(),
    }
}

/// Returns whether a new listing started.
fn list_devices_in_background(cx: &mut App) -> bool {
    let Some(state) = cx.try_global::<AudioOutputState>() else {
        return false;
    };
    if state.listing {
        return false;
    }
    cx.global_mut::<AudioOutputState>().listing = true;
    let (sender, receiver) = futures::channel::oneshot::channel();
    let spawned = thread::Builder::new()
        .name("hikari-audio-devices".into())
        .spawn(move || {
            let devices = CpalOutput::default()
                .devices()
                .into_iter()
                .map(|d| SystemOutputDevice {
                    id: d.id,
                    name: d.name,
                    is_default: d.is_default,
                })
                .collect::<Vec<_>>();
            let _ = sender.send(devices);
        });
    if spawned.is_err() {
        cx.global_mut::<AudioOutputState>().listing = false;
        return false;
    }
    cx.spawn(async move |cx| {
        let devices = receiver.await.unwrap_or_default();
        cx.update(|cx| {
            let state = cx.global_mut::<AudioOutputState>();
            state.listing = false;
            let changed = state.devices.as_ref() != Some(&devices);
            state.devices = Some(devices);
            if changed {
                let _ =
                    CommandRegistry::dispatch_global(AUDIO_OUTPUTS_CHANGED, &Value::Null, None, cx);
                hikari_audio_panel::output_devices_changed(cx);
            }
            follow_chosen_device(cx);
        });
    })
    .detach();
    true
}

fn output_choices(cx: &App) -> Option<Vec<OutputDeviceChoice>> {
    let devices = cx.try_global::<AudioOutputState>()?.devices.as_ref()?;
    Some(output_device_choices(
        devices,
        &configured_device_id(cx),
        &configured_device_name(cx),
    ))
}

fn output_choices_value(refresh: bool, cx: &mut App) -> Value {
    let listed = cx
        .try_global::<AudioOutputState>()
        .is_some_and(|s| s.devices.is_some());
    if refresh || !listed {
        list_devices_in_background(cx);
    }
    let Some(choices) = output_choices(cx) else {
        return json!({ "looking": true });
    };
    let chosen = configured_device_id(cx);
    let index = choices
        .iter()
        .position(|c| is_same_device(&c.id, &chosen))
        .unwrap_or(0);
    let saved_name = configured_device_name(cx);
    let labels: Vec<String> = choices.iter().map(|c| device_label(c, cx)).collect();
    let ids: Vec<&str> = choices.iter().map(|c| c.id.as_str()).collect();
    let names: Vec<&str> = choices
        .iter()
        .map(|c| match c.kind {
            OutputDeviceChoiceKind::SystemDefault => "",
            OutputDeviceChoiceKind::Device => c.name.as_str(),
            OutputDeviceChoiceKind::Missing => saved_name.as_str(),
        })
        .collect();
    json!({ "looking": false, "labels": labels, "ids": ids, "names": names, "index": index })
}

fn device_label(choice: &OutputDeviceChoice, cx: &App) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.read(cx)) else {
        return choice.name.clone();
    };
    match choice.kind {
        OutputDeviceChoiceKind::SystemDefault => i18n.get("options-system-default").into_owned(),
        OutputDeviceChoiceKind::Device => choice.name.clone(),
        OutputDeviceChoiceKind::Missing => {
            let mut args = FluentArgs::new();
            args.set("arg1", choice.name.as_str());
            let mut out = String::new();
            if i18n.format_into("options-not-connected", &args, &mut out) {
                out
            } else {
                choice.name.clone()
            }
        }
    }
}

fn test_tone() -> Arc<DisplayAudio> {
    let samples: Vec<i16> = (0..TEST_SOUND_FRAMES)
        .map(|i| {
            let t = i as f64;
            let gain = (t / TEST_SOUND_FADE)
                .min((TEST_SOUND_FRAMES as f64 - t) / TEST_SOUND_FADE)
                .min(1.0);
            let phase = std::f64::consts::TAU * TEST_SOUND_HZ * t / f64::from(TEST_SOUND_RATE);
            (TEST_SOUND_AMPLITUDE * gain * phase.sin()) as i16
        })
        .collect();
    let tone = DisplayAudio::new(TEST_SOUND_RATE, TEST_SOUND_FRAMES, None);
    tone.append_frames(&samples, TEST_SOUND_FRAMES, 1);
    tone.finish();
    Arc::new(tone)
}

pub fn play_test_sound(device_name: String, cx: &mut App) {
    if !cx.has_global::<AudioOutputState>() {
        return;
    }
    for window in windows_with_value::<AppAudioHandle>(cx) {
        for_window(window, cx, |cx| {
            if let Some(panel) = window_audio_panel(cx) {
                panel.update(cx, |view, cx| view.stop_playback(cx));
            }
        });
    }
    let control = control_of(cx);
    let configured = configured_device_name(cx);
    let tone = test_tone();
    let played = Arc::clone(&tone);
    let generation = control.begin();
    let asked_play = Arc::clone(&control.asked_play);
    control.run_started(generation, move |player| {
        remember(&asked_play, None, true);
        player.stop();
        player.set_output_device(device_name);
        player.switch_output();
        player.play_clip(Some(played));
        player.set_output_device(configured);
    });
    let test = {
        let state = cx.global_mut::<AudioOutputState>();
        state.test_sounds += 1;
        state.test_sounds
    };
    let wait = Duration::from_millis(
        (TEST_SOUND_FRAMES * 1000 / i64::from(TEST_SOUND_RATE) + 200).unsigned_abs(),
    );
    cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        cx.update(|cx| {
            if cx.global::<AudioOutputState>().test_sounds != test {
                return;
            }
            control_of(cx).send(move |player| {
                if player.playing_clip(&tone) {
                    player.stop();
                }
                player.switch_output();
            });
        });
    })
    .detach();
}
