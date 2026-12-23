use std::collections::BTreeMap;

use gpui::{App, Global, Subscription};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{SettingsChanged, SettingsHandle, active_settings_window};

use crate::panels::{PRESET_KARAOKE, PRESET_TRANSLATION, windows};
use crate::translation_question::ask_translation_mode;

const KARAOKE_SETTINGS: [&str; 2] = [ids::AUDIO_KARAOKE, ids::GRID_FOLD_GENERATED];

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayoutMode {
    Translation,
    Karaoke,
}

impl LayoutMode {
    fn of_preset(preset: &str) -> Option<Self> {
        match preset {
            PRESET_TRANSLATION => Some(Self::Translation),
            PRESET_KARAOKE => Some(Self::Karaoke),
            _ => None,
        }
    }
}

struct LayoutModes {
    chosen: BTreeMap<WindowId, LayoutMode>,
    last_seen: [bool; 2],
    _settings: Subscription,
}

impl Global for LayoutModes {}

/// Picks up the settings an earlier run's Karaoke layout turned on, in `first`, the first window.
pub(crate) fn bind_layout_modes(first: WindowId, cx: &mut App) {
    if cx.has_global::<LayoutModes>() {
        return;
    }
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let subscription = cx.subscribe(&settings, |_, _: &SettingsChanged, cx| {
        forget_settings_changed_by_others(cx);
    });
    let resumed = (!turned_on_by_karaoke(cx).is_empty()).then_some((first, LayoutMode::Karaoke));
    let modes = LayoutModes {
        chosen: resumed.into_iter().collect(),
        last_seen: KARAOKE_SETTINGS.map(|id| is_on(id, cx)),
        _settings: subscription,
    };
    cx.set_global(modes);
}

/// Turns on what `preset` works in, now that `window` shows it, and undoes what Karaoke had turned
/// on once no window shows Karaoke any more.
pub(crate) fn choose_mode_of(preset: &str, window: WindowId, cx: &mut App) {
    if !cx.has_global::<LayoutModes>() {
        return;
    }
    let chosen = LayoutMode::of_preset(preset);
    set_mode(window, chosen, cx);
    match chosen {
        Some(LayoutMode::Translation) => ask_translation_mode(window, cx),
        Some(LayoutMode::Karaoke) => {
            let mut turned_on = turned_on_by_karaoke(cx);
            for id in KARAOKE_SETTINGS {
                if !is_on(id, cx) {
                    turn(id, true, cx);
                    turned_on.push(id.to_owned());
                }
            }
            set_turned_on_by_karaoke(turned_on, cx);
        }
        None => {}
    }
}

/// Forgets a window that closed. The last one leaves its Karaoke settings on for the next start.
pub(crate) fn forget_mode_of(window: WindowId, cx: &mut App) {
    if !cx.has_global::<LayoutModes>() {
        return;
    }
    if windows(cx).iter().any(|open| *open != window) {
        set_mode(window, None, cx);
    } else {
        cx.global_mut::<LayoutModes>().chosen.remove(&window);
    }
}

fn set_mode(window: WindowId, mode: Option<LayoutMode>, cx: &mut App) {
    let modes = &mut cx.global_mut::<LayoutModes>().chosen;
    let left = modes.remove(&window);
    modes.extend(mode.map(|mode| (window, mode)));
    let in_karaoke = modes.values().any(|mode| *mode == LayoutMode::Karaoke);
    if left == Some(LayoutMode::Karaoke) && !in_karaoke {
        for id in turned_on_by_karaoke(cx) {
            turn(&id, false, cx);
        }
        set_turned_on_by_karaoke(Vec::new(), cx);
    }
}

fn is_on(id: &str, cx: &App) -> bool {
    let window = active_settings_window(cx);
    cx.global::<SettingsHandle>().0.read(cx).boolean(id, window)
}

fn turn(id: &str, on: bool, cx: &mut App) {
    set(id, SettingValue::Bool(on), cx);
    cx.global_mut::<LayoutModes>().last_seen = KARAOKE_SETTINGS.map(|id| is_on(id, cx));
}

fn set(id: &str, value: SettingValue, cx: &mut App) {
    let settings = cx.global::<SettingsHandle>().0.clone();
    let _ = settings.update(cx, |settings, cx| settings.set(id, value, cx));
}

fn turned_on_by_karaoke(cx: &App) -> Vec<String> {
    let window = active_settings_window(cx);
    cx.global::<SettingsHandle>()
        .0
        .read(cx)
        .list(ids::WORKSPACE_KARAOKE_TURNED_ON, window)
}

fn set_turned_on_by_karaoke(turned_on: Vec<String>, cx: &mut App) {
    if turned_on != turned_on_by_karaoke(cx) {
        set(
            ids::WORKSPACE_KARAOKE_TURNED_ON,
            SettingValue::List(turned_on),
            cx,
        );
    }
}

fn forget_settings_changed_by_others(cx: &mut App) {
    let now = KARAOKE_SETTINGS.map(|id| is_on(id, cx));
    let before = std::mem::replace(&mut cx.global_mut::<LayoutModes>().last_seen, now);
    let mut turned_on = turned_on_by_karaoke(cx);
    turned_on.retain(|id| {
        KARAOKE_SETTINGS
            .iter()
            .position(|known| known == id)
            .is_none_or(|index| now[index] == before[index])
    });
    set_turned_on_by_karaoke(turned_on, cx);
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_settings::Defaults;
    use hikari_shell::{SettingsEntity, install_shell_globals};

    use super::*;
    use crate::panels::PRESET_EDITING;

    const FIRST: WindowId = WindowId(0);
    const SECOND: WindowId = WindowId(1);

    fn shown(cx: &mut TestAppContext) -> [bool; 2] {
        cx.run_until_parked();
        cx.update(|cx| KARAOKE_SETTINGS.map(|id| is_on(id, cx)))
    }

    #[gpui::test]
    fn leaving_karaoke_undoes_only_what_it_turned_on(cx: &mut TestAppContext) {
        cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            set(ids::GRID_FOLD_GENERATED, SettingValue::Bool(true), cx);
            set(ids::AUDIO_KARAOKE, SettingValue::Bool(false), cx);
            bind_layout_modes(FIRST, cx);
        });

        cx.update(|cx| choose_mode_of(PRESET_KARAOKE, FIRST, cx));
        assert_eq!(shown(cx), [true, true]);
        cx.update(|cx| choose_mode_of(PRESET_KARAOKE, FIRST, cx));
        cx.update(|cx| choose_mode_of(PRESET_EDITING, FIRST, cx));
        assert_eq!(shown(cx), [false, true]);

        cx.update(|cx| choose_mode_of(PRESET_KARAOKE, FIRST, cx));
        cx.update(|cx| {
            cx.remove_global::<LayoutModes>();
            bind_layout_modes(FIRST, cx);
        });
        cx.update(|cx| choose_mode_of(PRESET_EDITING, FIRST, cx));
        assert_eq!(shown(cx), [false, true], "undone after a restart too");

        cx.update(|cx| {
            choose_mode_of(PRESET_KARAOKE, FIRST, cx);
            choose_mode_of(PRESET_KARAOKE, SECOND, cx);
            choose_mode_of(PRESET_EDITING, FIRST, cx);
        });
        assert_eq!(shown(cx), [true, true], "the second window is in Karaoke");
        cx.update(|cx| choose_mode_of(PRESET_EDITING, SECOND, cx));
        assert_eq!(shown(cx), [false, true]);

        cx.update(|cx| choose_mode_of(PRESET_KARAOKE, FIRST, cx));
        for on in [false, true] {
            cx.update(|cx| set(ids::AUDIO_KARAOKE, SettingValue::Bool(on), cx));
            cx.run_until_parked();
        }
        cx.update(|cx| choose_mode_of(PRESET_EDITING, FIRST, cx));
        assert_eq!(shown(cx), [true, true], "the user turned karaoke on again");
    }
}
