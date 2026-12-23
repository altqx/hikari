use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _, Global, Window};
use hikari_settings::ids;
use hikari_shell::{
    CommandError, MessageBoxSpec, MessageChoice, MessageChoiceRole, ask_hidable, withdraw_question,
};
use hikari_video::sources::{NextFileStep, NextFileWalker, is_dummy_video};
use serde_json::{Value, json};

use super::{current_video_path, settings_list, translate};
use crate::video_open::open_video;
use crate::window_media::{for_window, media_window, window_video_panel};

const QUESTION: &str = "videoFileWalk";

#[derive(Default)]
struct NextVideoFile(NextFileWalker);

impl Global for NextVideoFile {}

/// Asks whether to open the next (or previous) video in the folder, as `VIDEO_NEXT_FILE` does.
pub(super) fn ask_to_walk(
    next: bool,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let over = window_video_panel(cx)
        .and_then(|panel| panel.read(cx).fullscreen_window())
        .or_else(|| window.map(|window| window.window_handle()));
    let (title, text) = if next {
        ("video-next-file", "video-open-the-next-video-in")
    } else {
        ("video-previous-file", "video-open-the-previous-video-in")
    };
    let file = file_to_open(next, cx);
    let name = file.as_deref().and_then(Path::file_name);
    let choice = |id: &str, text: &str, role, is_default| {
        MessageChoice::new(id, translate(text, cx), role, is_default)
    };
    let spec = MessageBoxSpec {
        title: translate(title, cx).into(),
        text: translate(text, cx).into(),
        detail: name.map(|name| name.to_string_lossy().into_owned()),
        choices: vec![
            choice("open", "video-open", MessageChoiceRole::Accept, true),
            choice("cancel", "video-cancel", MessageChoiceRole::Reject, false),
        ],
        ..Default::default()
    };
    let shell = media_window(cx);
    let asked = ask_hidable(QUESTION, over, spec, cx, move |choice, cx| {
        for_window(shell, cx, |cx| {
            if choice == "open" && file_to_open(next, cx) == file {
                walk(next, cx);
            }
        });
    });
    if asked {
        Ok(json!({ "asked": true }))
    } else {
        Err(CommandError::Execution("no window can ask".into()))
    }
}

/// Closes the question when another video opens while it is shown.
pub(crate) fn withdraw_walk_question(cx: &mut App) {
    withdraw_question(QUESTION, cx);
}

fn walk(next: bool, cx: &mut App) {
    let Some((listing, current)) = folder_of_current(cx) else {
        return;
    };
    let step = cx.update_default_global(|walker: &mut NextVideoFile, _| {
        walker.0.step(listing, &current, next)
    });
    match step {
        NextFileStep::Open(path) => open_video(PathBuf::from(path), cx),
        NextFileStep::Restart => {
            if let Some(panel) = window_video_panel(cx) {
                let dummy = is_dummy_video(&current);
                panel.update(cx, |panel, cx| {
                    if dummy {
                        panel.seek_to_frame(0, cx);
                    } else {
                        panel.restart_toggled(cx);
                    }
                });
            }
        }
    }
}

fn file_to_open(next: bool, cx: &mut App) -> Option<PathBuf> {
    let (listing, current) = folder_of_current(cx)?;
    let mut walker = cx.default_global::<NextVideoFile>().0.clone();
    match walker.step(listing, &current, next) {
        NextFileStep::Open(path) => Some(PathBuf::from(path)),
        NextFileStep::Restart => None,
    }
}

/// The files beside the open video, or beside the last of the recent ones, and that video.
fn folder_of_current(cx: &App) -> Option<(Option<Vec<String>>, String)> {
    let current = match current_video_path(cx) {
        Some(path) => path.to_string_lossy().into_owned(),
        None => settings_list(ids::RECENT_VIDEO, cx)?.pop()?,
    };
    if is_dummy_video(&current) {
        return Some((None, current));
    }
    let listing = Path::new(&current)
        .parent()
        .and_then(|folder| std::fs::read_dir(folder).ok())
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                .map(|entry| entry.path().to_string_lossy().into_owned())
                .collect()
        });
    Some((listing, current))
}
