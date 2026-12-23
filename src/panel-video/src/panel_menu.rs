use gpui::{App, BorrowAppContext as _};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandError, CommandRegistry, I18nHandle, MenuItem, SettingsHandle, register_panel_menu,
};
use serde_json::json;

use crate::context_menu::radio_row;
use crate::view::{PANEL_VIDEO, set_integer};

struct FollowChoice {
    command: &'static str,
    setting: &'static str,
    name: &'static str,
    icon: &'static str,
    choices: &'static [&'static str],
}

static FOLLOW_CHOICES: [FollowChoice; 2] = [
    FollowChoice {
        command: "video.menu.moveToActiveLine",
        setting: ids::VIDEO_MOVE_TO_ACTIVE_LINE,
        name: "video-move-video-to-the-selected",
        icon: "video-to-start-time",
        choices: &[
            "video-double-clicking-a-line-always",
            "video-every-line-change",
            "video-clicking-a-line-or-editing-ff0577c0",
            "video-clicking-a-line-or-editing-e7496163",
            "video-editing-line-when-paused",
            "video-editing",
        ],
    },
    FollowChoice {
        command: "video.menu.playAfterSelection",
        setting: ids::VIDEO_PLAY_AFTER_SELECTION,
        name: "video-after-moving-play",
        icon: "play-line",
        choices: &[
            "video-nothing",
            "video-audio-to-the-line-end",
            "video-video-and-audio-to-the-a2e07c81",
            "video-video-and-audio-to-the-b85d6599",
        ],
    },
];

/// Puts the choices for following lines in the Video panel's ⋯ menu.
pub(crate) fn register(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        for choice in &FOLLOW_CHOICES {
            registry.register_handler(choice.command, move |args, _, cx| {
                let value = args
                    .get("value")
                    .and_then(serde_json::Value::as_i64)
                    .filter(|&value| usize::try_from(value).is_ok_and(|v| v < choice.choices.len()))
                    .ok_or_else(|| CommandError::Execution("no such choice".into()))?;
                set_integer(choice.setting, value, cx);
                Ok(json!({ "value": value }))
            });
        }
    });
    register_panel_menu(cx, PANEL_VIDEO, |cx| {
        FOLLOW_CHOICES
            .iter()
            .map(|choice| follow_menu(choice, cx))
            .collect()
    });
}

fn follow_menu(choice: &FollowChoice, cx: &App) -> MenuItem {
    let chosen = cx
        .try_global::<SettingsHandle>()
        .map(|settings| settings.0.read(cx).integer(choice.setting, WindowId(0)));
    let i18n = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.read(cx));
    let rows = choice
        .choices
        .iter()
        .enumerate()
        .map(|(value, text)| {
            let label = i18n.map_or_else(|| (*text).to_owned(), |i18n| i18n.get(text).into_owned());
            let checked = chosen == i64::try_from(value).ok();
            radio_row(choice.command, label, value, checked).into()
        })
        .collect();
    MenuItem::submenu(choice.name, choice.name, rows).submenu_icon(choice.icon)
}
