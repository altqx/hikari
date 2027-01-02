use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _, Global, SharedString};
use hikari_settings::ids;
use hikari_shell::{CommandError, ToastLevel};
use hikari_video::sources::{NextFileStep, NextFileWalker, is_dummy_video};
use hikari_workspace::explorer::natural_cmp;
use serde_json::{Value, json};

use super::{current_video_path, first_recent, post_notice, translate};
use crate::video_open::{VideoAudio, open_video_then};
use crate::window_media::window_video_panel;

#[derive(Default)]
struct NextVideoFile(NextFileWalker);

impl Global for NextVideoFile {}

pub(super) fn walk(next: bool, cx: &mut App) -> Result<Value, CommandError> {
    let Some((listing, current)) = folder_of_current(cx) else {
        return Ok(Value::Null);
    };
    let step = cx.update_default_global(|walker: &mut NextVideoFile, _| {
        walker.0.step(listing, &current, next)
    });
    let (title, no_more) = if next {
        ("video-next-file", "video-no-next-video")
    } else {
        ("video-previous-file", "video-no-previous-video")
    };
    match step {
        NextFileStep::Open(path) => {
            let path = PathBuf::from(path);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let name = SharedString::from(name.into_owned());
            let opened = move |_, cx: &mut App| tell(title, name, cx);
            open_video_then(path, VideoAudio::Own, opened, cx);
            Ok(json!({ "opening": true }))
        }
        NextFileStep::Restart => {
            tell(title, translate(no_more, cx), cx);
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
            Ok(json!({ "opening": false }))
        }
    }
}

fn tell(title: &str, text: SharedString, cx: &mut App) {
    post_notice(ToastLevel::Info, translate(title, cx), text, cx);
}

fn folder_of_current(cx: &App) -> Option<(Option<Vec<String>>, String)> {
    let current = current_video_path(cx).or_else(|| first_recent(ids::RECENT_VIDEO, cx))?;
    let current = current.to_string_lossy().into_owned();
    if is_dummy_video(&current) {
        return Some((None, current));
    }
    let listing = Path::new(&current)
        .parent()
        .and_then(|folder| std::fs::read_dir(folder).ok())
        .map(|entries| {
            let mut files: Vec<String> = entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                .map(|entry| entry.path().to_string_lossy().into_owned())
                .collect();
            files.sort_by(|a, b| natural_cmp(a, b));
            files
        });
    Some((listing, current))
}
