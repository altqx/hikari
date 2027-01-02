use gpui::{App, Global};
use hikari_settings::{SettingValue, WindowId, ids};

use crate::seams_adapters::SettingsHandle;

pub const VOLUME_STEP: i32 = 5;

const WINDOW: WindowId = WindowId(0);
const LOWEST: i32 = 1;
const HIGHEST: i32 = 100;
const DEFAULT: i32 = 50;

/// Whether sound and video playback are silenced until the next volume change or restart.
#[derive(Default)]
pub struct Muted(bool);

impl Global for Muted {}

pub fn is_muted(cx: &App) -> bool {
    cx.try_global::<Muted>().is_some_and(|muted| muted.0)
}

pub fn set_muted(muted: bool, cx: &mut App) {
    if is_muted(cx) != muted {
        cx.set_global(Muted(muted));
    }
}

/// The volume, 1 to 100, that both the sound and the video play at.
pub fn shared_volume(cx: &App) -> i32 {
    let Some(settings) = cx.try_global::<SettingsHandle>() else {
        return DEFAULT;
    };
    let settings = settings.0.read(cx);
    let level = if settings.boolean(ids::AUDIO_LINK, WINDOW) {
        ids::AUDIO_VERTICAL_ZOOM
    } else {
        ids::AUDIO_VOLUME
    };
    let stored = settings.integer(level, WINDOW);
    i32::try_from(stored).map_or(DEFAULT, |stored| stored.clamp(LOWEST, HIGHEST))
}

/// Stores the volume, turns mute off, and moves the waveform's height along where the two are linked.
pub fn set_shared_volume(volume: i32, cx: &mut App) {
    set_muted(false, cx);
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let value = SettingValue::Int(i64::from(volume.clamp(LOWEST, HIGHEST)));
    settings.update(cx, |settings, cx| {
        let _ = settings.set(ids::AUDIO_VOLUME, value.clone(), cx);
        if settings.boolean(ids::AUDIO_LINK, WINDOW) {
            let _ = settings.set(ids::AUDIO_VERTICAL_ZOOM, value, cx);
        }
    });
}

pub fn changes_shared_volume(changed_ids: &[&str]) -> bool {
    [ids::AUDIO_VOLUME, ids::AUDIO_LINK, ids::AUDIO_VERTICAL_ZOOM]
        .iter()
        .any(|id| changed_ids.contains(id))
}
