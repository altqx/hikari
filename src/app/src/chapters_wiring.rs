use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui::{App, BorrowAppContext as _, Subscription};
use hikari_panel_video::format_video_timecode;
use hikari_seams::ChapterMarker;
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, HotkeyWindow,
    LiteralMenuItem, MediaSessionChanged, MenuItem, register_submenu_provider,
};
use hikari_video::sources::{current_chapter, next_chapter, previous_chapter};
use serde_json::{Value, json};

use crate::window_media::{
    for_window, media_window, set_window_state, window_session, window_state, window_state_mut,
    window_video_panel,
};

pub const VIDEO_CHAPTERS_SUBMENU: &str = "video-chapters";
pub const VIDEO_SEEK_CHAPTER: &str = "VIDEO_SEEK_CHAPTER";

struct ChaptersWiring {
    loaded_for: Option<PathBuf>,
    prev_chapter: i32,
    _media: Subscription,
}

/// Loads each opened video's chapters into the media timeline and wires Video › Chapters and its commands.
pub fn install_chapters_wiring(cx: &mut App) {
    if window_state::<ChaptersWiring>(cx).is_some() || window_session(cx).is_none() {
        return;
    }
    register_chapter_commands(cx);
    register_submenu_provider(cx, VIDEO_CHAPTERS_SUBMENU, |cx: &mut App| {
        chapter_menu_items(cx)
    });
    add_window_chapters(cx);
}

pub(crate) fn add_window_chapters(cx: &mut App) {
    let Some(media) = window_session(cx) else {
        return;
    };
    let window = media_window(cx);
    let subscription = cx.subscribe(&media, move |_, event: &MediaSessionChanged, cx| {
        if event.timeline_changed {
            for_window(window, cx, reload_if_video_changed);
        }
    });
    set_window_state(
        ChaptersWiring {
            loaded_for: None,
            prev_chapter: -1,
            _media: subscription,
        },
        cx,
    );
    reload_if_video_changed(cx);
}

fn video_path(cx: &App) -> Option<PathBuf> {
    let media = window_session(cx)?.read(cx);
    media.timeline().video_path().map(Path::to_path_buf)
}

fn chapter_starts_ms(cx: &App) -> Vec<i32> {
    window_session(cx)
        .map(|media| {
            media
                .read(cx)
                .timeline()
                .chapters()
                .iter()
                .map(|c| i32::try_from(c.start_ms).unwrap_or(i32::MAX))
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn position_ms(cx: &App) -> i32 {
    let Some(media) = window_session(cx).map(|media| media.read(cx)) else {
        return 0;
    };
    window_video_panel(cx)
        .and_then(|view| media.timeline().ms_at_frame(view.read(cx).current_frame()))
        .unwrap_or_else(|| media.position_ms(Instant::now()))
        .clamp(0, i64::from(i32::MAX)) as i32
}

fn reload_if_video_changed(cx: &mut App) {
    let path = video_path(cx);
    let Some(wiring) = window_state_mut::<ChaptersWiring>(cx) else {
        return;
    };
    if wiring.loaded_for == path {
        return;
    }
    wiring.loaded_for.clone_from(&path);
    wiring.prev_chapter = -1;
    set_chapters(Vec::new(), cx);
    let Some(path) = path else {
        return;
    };
    let window = media_window(cx);
    let read = cx.background_executor().spawn(read_chapters(path.clone()));
    cx.spawn(async move |cx| {
        let chapters = read.await;
        cx.update(|cx| {
            for_window(window, cx, |cx| {
                let current =
                    window_state::<ChaptersWiring>(cx).and_then(|w| w.loaded_for.as_deref());
                if current == Some(path.as_path()) {
                    set_chapters(chapters, cx);
                }
            });
        });
    })
    .detach();
}

fn set_chapters(chapters: Vec<ChapterMarker>, cx: &mut App) {
    if let Some(media) = window_session(cx) {
        media.update(cx, |media, cx| {
            if media.timeline().chapters().as_ref() != chapters.as_slice() {
                media.set_chapters(chapters, cx);
            }
        });
    }
}

#[cfg(feature = "vcpkg")]
async fn read_chapters(path: PathBuf) -> Vec<ChapterMarker> {
    let mut out = Vec::new();
    let _ = hikari_ffms2::media::chapters(
        path.as_os_str().as_encoded_bytes(),
        |start_us, end_us, title| {
            out.push(ChapterMarker {
                start_ms: start_us / 1000,
                end_ms: end_us / 1000,
                title: String::from_utf8_lossy(title).into_owned(),
            });
            true
        },
    );
    out
}

#[cfg(not(feature = "vcpkg"))]
async fn read_chapters(_path: PathBuf) -> Vec<ChapterMarker> {
    Vec::new()
}

fn chapter_menu_items(cx: &App) -> Vec<MenuItem> {
    let Some(media) = window_session(cx).map(|media| media.read(cx)) else {
        return Vec::new();
    };
    if media.timeline().video_path().is_none() {
        return Vec::new();
    }
    let starts = chapter_starts_ms(cx);
    let current = usize::try_from(current_chapter(&starts, position_ms(cx))).ok();
    media
        .timeline()
        .chapters()
        .iter()
        .enumerate()
        .map(|(index, chapter)| {
            LiteralMenuItem::new(VIDEO_SEEK_CHAPTER, chapter.title.clone())
                .args(json!({ "index": index }))
                .radio(current == Some(index))
                .detail(format_video_timecode(chapter.start_ms))
                .into()
        })
        .collect()
}

fn seek_to_chapter(id: &str, index: i32, cx: &mut App) -> Result<Value, CommandError> {
    let starts = chapter_starts_ms(cx);
    let ms = usize::try_from(index)
        .ok()
        .and_then(|i| starts.get(i).copied())
        .ok_or_else(|| CommandError::InvalidArgs(format!("`{id}`: no chapter {index}")))?;
    let view = window_video_panel(cx).ok_or_else(|| {
        CommandError::Execution(format!("command `{id}` requires an active video panel"))
    })?;
    view.update(cx, |v, cx| v.seek_to_ms(i64::from(ms.max(0)), cx));
    Ok(json!({ "chapter": index, "ms": ms }))
}

fn step_chapter(id: &str, forward: bool, cx: &mut App) -> Result<Value, CommandError> {
    let starts = chapter_starts_ms(cx);
    let now = position_ms(cx);
    let step = if forward {
        next_chapter
    } else {
        previous_chapter
    };
    let next = window_state_mut::<ChaptersWiring>(cx)
        .and_then(|wiring| step(&starts, now, &mut wiring.prev_chapter));
    match next {
        Some(index) => seek_to_chapter(id, index, cx),
        None => Ok(Value::Null),
    }
}

fn has_chapters(cx: &App) -> CommandAvailability {
    if chapter_starts_ms(cx).is_empty() {
        CommandAvailability::Disabled(None)
    } else {
        CommandAvailability::Enabled
    }
}

fn register_chapter_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register(CommandDescriptor::custom(
            VIDEO_SEEK_CHAPTER,
            HotkeyWindow::Video,
        ));
        reg.register_handler(VIDEO_SEEK_CHAPTER, |args, _window, cx| {
            let index = args
                .get("index")
                .and_then(Value::as_i64)
                .and_then(|i| i32::try_from(i).ok())
                .ok_or_else(|| {
                    CommandError::InvalidArgs(format!("{VIDEO_SEEK_CHAPTER} requires `index`"))
                })?;
            seek_to_chapter(VIDEO_SEEK_CHAPTER, index, cx)
        });
        for (id, forward) in [
            ("VIDEO_NEXT_CHAPTER", true),
            ("VIDEO_PREVIOUS_CHAPTER", false),
        ] {
            reg.register_handler(id, move |_args, _window, cx| step_chapter(id, forward, cx));
            reg.set_availability(id, has_chapters);
        }
        reg.set_availability(VIDEO_SEEK_CHAPTER, has_chapters);
    });
}
