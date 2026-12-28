use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _, Global, Window};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_panel_video::{ANSWER_ASSOCIATION_COMMAND, AspectChoice, AssociationOfferPrompt};
use hikari_shell::{
    CommandError, CommandRegistry, I18nHandle, WindowDocumentChanged, WorkspaceChanged,
    WorkspaceHandle,
};
use hikari_workspace::{
    AssociationAnswer, AssociationLoad, AssociationOffer, MediaKind, association_load,
    association_offer, find_same_named_file, resolve_media_associations, saved_view,
};
use serde_json::{Value, json};

use crate::audio_wiring::main_dock;
use crate::lifecycle::hss_video::with_files_on_this_computer;
use crate::media_commands::{open_audio_with_track, open_keyframes, open_timecodes_path};
use crate::media_tabs::{is_dummy_media, seek_shown_video, window_showing};
use crate::tab_media::{tab_media, tab_media_paths, update_tab_media};
use crate::video_open::{VideoAudio, open_video_with_track_then};
use crate::video_wiring::ensure_video_panel_visible;
use crate::window_media::{
    for_document, for_window, main_window, media_window, window_video_panel,
};

#[derive(Default)]
struct PendingOffers(HashMap<DocumentId, AssociationOffer>);

impl Global for PendingOffers {}

/// Offers each opened subtitle file's associated media in the Video panel's bar, as qt-final does.
pub fn install_media_association(cx: &mut App) {
    cx.set_global(PendingOffers::default());
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&workspace, |_, event: &WorkspaceChanged, cx| match event {
            WorkspaceChanged::Opened(document) => {
                let came_with_media = tab_media(*document, cx).is_some();
                if !came_with_media {
                    offer_associations(*document, cx);
                }
                for_document(*document, cx, show_association_offer);
            }
            WorkspaceChanged::Closed(document) => {
                cx.global_mut::<PendingOffers>().0.remove(document);
                show_association_offer(cx);
            }
            _ => {}
        })
        .detach();
        cx.subscribe(&workspace, |_, event: &WindowDocumentChanged, cx| {
            for_window(event.window, cx, show_association_offer);
        })
        .detach();
    }
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            registry.register_handler(ANSWER_ASSOCIATION_COMMAND, answer_association);
        });
    }
}

/// Offers the media `document` names, whether it has other media already or not.
pub(crate) fn offer_associations(document: DocumentId, cx: &mut App) {
    cx.default_global::<PendingOffers>().0.remove(&document);
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let workspace = workspace.read(cx);
    let (Some(session), Some(path)) = (
        workspace.session(document, cx),
        workspace.source_file(document),
    ) else {
        return;
    };
    let windows = cfg!(windows);
    let named = with_files_on_this_computer(session.document(), path, cx);
    let mut associations = resolve_media_associations(
        named.as_ref().unwrap_or(session.document()),
        &path.to_string_lossy(),
        |p| Path::new(p).is_file(),
        windows,
    );
    for reference in [
        &mut associations.video,
        &mut associations.audio,
        &mut associations.keyframes,
        &mut associations.timecodes,
    ]
    .into_iter()
    .flatten()
    {
        if let Some(resolved) = reference.resolved.as_mut() {
            *resolved = native_separators(resolved);
        }
    }
    let directory_video = find_same_named_file(path, true)
        .map(|found| native_separators(&found.to_string_lossy()))
        .unwrap_or_default();
    let offer = association_offer(
        &associations,
        &directory_video,
        &tab_media_paths(document, cx),
    );
    if offer.asks() {
        cx.global_mut::<PendingOffers>().0.insert(document, offer);
    }
}

#[cfg(test)]
pub(crate) fn is_offered_media(document: DocumentId, cx: &App) -> bool {
    cx.global::<PendingOffers>().0.contains_key(&document)
}

fn native_separators(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_owned()
    }
}

fn active_document(cx: &App) -> Option<DocumentId> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_in(media_window(cx))
}

fn show_association_offer(cx: &mut App) {
    let asks =
        active_document(cx).is_some_and(|id| cx.global::<PendingOffers>().0.contains_key(&id));
    let shown_in = (main_dock(cx), main_window(cx));
    if let (true, (Some(dock), Some(window))) = (asks, shown_in) {
        let shell = media_window(cx);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                ensure_video_panel_visible(&dock, window, cx);
            });
            for_window(shell, cx, show_offer_in_panel);
        });
    } else {
        show_offer_in_panel(cx);
    }
}

fn show_offer_in_panel(cx: &mut App) {
    let prompt = active_document(cx)
        .and_then(|document| cx.global::<PendingOffers>().0.get(&document))
        .map(|offer| offer_prompt(offer, cx));
    if let Some(panel) = window_video_panel(cx) {
        panel.update(cx, |panel, cx| panel.set_association_offer(prompt, cx));
    }
}

/// Drops the shown tab's offer, as the user opens a video another way.
pub(crate) fn withdraw_offer(cx: &mut App) {
    let withdrawn = active_document(cx)
        .and_then(|document| cx.default_global::<PendingOffers>().0.remove(&document));
    if withdrawn.is_some() {
        show_association_offer(cx);
    }
}

fn offer_prompt(offer: &AssociationOffer, cx: &App) -> AssociationOfferPrompt {
    let tr = |id: &str, arg: Option<&str>| -> String {
        let Some(i18n) = cx.try_global::<I18nHandle>() else {
            return String::new();
        };
        let mut args = FluentArgs::new();
        if let Some(arg) = arg {
            args.set("arg1", arg.to_owned());
        }
        i18n.0.read(cx).runtime().format(id, &args)
    };
    let mut text = String::new();
    if offer.associated() {
        text.push_str(&tr("documents-associated-files", None));
        text.push('\n');
        for (id, path) in [
            ("documents-video", &offer.video),
            ("documents-audio", &offer.audio),
            ("documents-keyframes", &offer.keyframes),
            ("documents-timecodes", &offer.timecodes),
        ] {
            if !path.is_empty() {
                text.push_str(&tr(id, Some(path)));
                text.push('\n');
            }
        }
    }
    if !offer.directory_video.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        let name = Path::new(&offer.directory_video)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        text.push_str(&tr("documents-video-from-directory", Some(&name)));
    }
    if !offer.missing.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&tr("documents-linked-files-not-found", None));
        for missing in &offer.missing {
            let id = match missing.kind {
                MediaKind::Video => "documents-video",
                MediaKind::Audio => "documents-audio",
                MediaKind::Keyframes => "documents-keyframes",
                MediaKind::Timecodes => "documents-timecodes",
            };
            text.push('\n');
            text.push_str(&tr(id, Some(&missing.path)));
        }
    }
    let both = offer.associated() && !offer.directory_video.is_empty();
    let yes = tr("documents-yes", None);
    let associated_label = match (offer.associated(), both) {
        (false, _) => String::new(),
        (true, true) => tr("documents-load-associated", None),
        (true, false) => yes.clone(),
    };
    let directory_label = match (offer.directory_video.is_empty(), both) {
        (true, _) => String::new(),
        (false, true) => tr("documents-load-from-directory", None),
        (false, false) => yes,
    };
    AssociationOfferPrompt {
        text,
        associated_label,
        directory_label,
    }
}

fn answer_association(
    args: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let document = active_document(cx)
        .ok_or_else(|| CommandError::Execution("no subtitle document".into()))?;
    let answer = match args.get("answer").and_then(Value::as_u64) {
        Some(0) => AssociationAnswer::LoadAssociated,
        Some(1) => AssociationAnswer::LoadFromDirectory,
        _ => AssociationAnswer::No,
    };
    let offers = &mut cx.global_mut::<PendingOffers>().0;
    let Some(offer) = offers.remove(&document) else {
        return Ok(json!({ "loaded": false }));
    };
    let others = if args.get("applyToAll").and_then(Value::as_bool) == Some(true) {
        std::mem::take(offers)
    } else {
        HashMap::new()
    };
    let load = association_load(&offer, answer);
    let use_saved_track = answer == AssociationAnswer::LoadAssociated;
    load_associations(document, &load, use_saved_track, cx);
    for (other, offer) in others {
        load_associations(
            other,
            &association_load(&offer, answer),
            use_saved_track,
            cx,
        );
    }
    Ok(json!({ "loaded": load.loads_anything() }))
}

fn load_associations(
    document: DocumentId,
    load: &AssociationLoad,
    use_saved_track: bool,
    cx: &mut App,
) {
    let saved = cx.try_global::<WorkspaceHandle>().and_then(|workspace| {
        let workspace = workspace.0.read(cx);
        let session = workspace.session(document, cx)?;
        let named = workspace
            .source_file(document)
            .and_then(|path| with_files_on_this_computer(session.document(), path, cx));
        Some(saved_view(named.as_ref().unwrap_or(session.document())))
    });
    let audio_track = saved
        .as_ref()
        .filter(|_| use_saved_track)
        .and_then(|view| view.audio_track);
    match window_showing(document, cx) {
        Some(window) => {
            for_window(window, cx, |cx| load_into_shown_tab(load, audio_track, cx));
        }
        None => load_into_hidden_tab(document, load, audio_track, cx),
    }
    if load.video.is_empty() {
        return;
    }
    if let Some(saved) = saved {
        update_tab_media(document, cx, |media| {
            media.file_frame = saved.video_position;
            media.file_aspect = saved.aspect;
        });
    }
}

fn load_into_shown_tab(load: &AssociationLoad, audio_track: Option<i32>, cx: &mut App) {
    if !load.audio.is_empty() {
        open_audio_with_track(PathBuf::from(&load.audio), audio_track, cx);
    }
    if !load.video.is_empty() {
        let (audio, track) = if load.video_audio {
            (VideoAudio::Own, audio_track)
        } else {
            (VideoAudio::KeepLoaded, None)
        };
        open_video_with_track_then(PathBuf::from(&load.video), audio, track, |_, _| {}, cx);
    }
    if !load.keyframes.is_empty() {
        open_keyframes(PathBuf::from(&load.keyframes), cx);
    }
    if !load.timecodes.is_empty() {
        open_timecodes_path(Path::new(&load.timecodes), cx);
    }
}

fn load_into_hidden_tab(
    document: DocumentId,
    load: &AssociationLoad,
    audio_track: Option<i32>,
    cx: &mut App,
) {
    update_tab_media(document, cx, |media| {
        if !load.video.is_empty() {
            media.set_video(load.video.clone());
        }
        if !load.audio.is_empty() {
            media.set_audio(load.audio.clone());
        }
        if let Some(track) = audio_track.filter(|&track| track >= 0) {
            let target = if !load.audio.is_empty() {
                Some(load.audio.as_str())
            } else if !load.video.is_empty() && load.video_audio {
                Some(load.video.as_str())
            } else {
                None
            };
            if target.is_some_and(|path| !is_dummy_media(path)) {
                media.audio_track = Some(track);
            }
        }
        if !load.keyframes.is_empty() {
            media.keyframes = load.keyframes.clone();
        }
        if !load.timecodes.is_empty() {
            media.timecodes = load.timecodes.clone();
            media.frame_times = None;
        }
    });
}

/// Applies the frame and width / height a subtitle file keeps for its video.
pub(crate) fn show_saved_view(frame: Option<i64>, aspect: Option<f64>, cx: &mut App) {
    if let Some((panel, aspect)) = window_video_panel(cx).zip(aspect) {
        panel.update(cx, |panel, cx| {
            panel.set_aspect_choice(aspect_choice(aspect), cx);
        });
    }
    if let Some(frame) = frame {
        seek_shown_video(frame, cx);
    }
}

fn aspect_choice(width_over_height: f64) -> AspectChoice {
    [
        AspectChoice::Standard4x3,
        AspectChoice::Wide16x9,
        AspectChoice::Scope235,
    ]
    .into_iter()
    .find(|choice| {
        choice
            .override_ratio()
            .is_some_and(|r| (r - width_over_height).abs() < 1e-4)
    })
    .unwrap_or(AspectChoice::Custom(width_over_height))
}
