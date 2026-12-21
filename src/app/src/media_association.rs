use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _, Global, Window};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_panel_video::{
    ANSWER_ASSOCIATION_COMMAND, AspectChoice, AssociationOfferPrompt, active_video_panel,
};
use hikari_shell::{
    CommandError, CommandRegistry, I18nHandle, MediaSessionHandle, WorkspaceChanged,
    WorkspaceHandle,
};
use hikari_workspace::{
    AssociationAnswer, AssociationLoad, AssociationOffer, MediaKind, TabMediaPaths,
    association_load, association_offer, find_same_named_file, resolve_media_associations,
    saved_view,
};
use serde_json::{Value, json};

use crate::audio_wiring::{AppAudioHandle, main_dock, open_audio_file_in_background};
use crate::media_commands::{keyframes_file, timecodes_file};
use crate::video_wiring::{LiveVideoHandle, ensure_video_panel_visible, open_video_file};

#[derive(Default)]
struct PendingOffers(HashMap<DocumentId, AssociationOffer>);

impl Global for PendingOffers {}

/// Offers each opened subtitle file's associated media in the Video panel's bar, as qt-final does.
pub fn install_media_association(cx: &mut App) {
    cx.set_global(PendingOffers::default());
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&workspace, |_, event: &WorkspaceChanged, cx| match event {
            WorkspaceChanged::Opened(document) => {
                offer_associations(*document, cx);
                show_association_offer(cx);
            }
            WorkspaceChanged::Activated(_) => show_association_offer(cx),
            WorkspaceChanged::Closed(document) => {
                cx.global_mut::<PendingOffers>().0.remove(document);
                show_association_offer(cx);
            }
            _ => {}
        })
        .detach();
    }
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            registry.register_handler(ANSWER_ASSOCIATION_COMMAND, answer_association);
        });
    }
}

fn offer_associations(document: DocumentId, cx: &mut App) {
    cx.global_mut::<PendingOffers>().0.remove(&document);
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let workspace = workspace.read(cx);
    let (Some(session), Some(path)) = (
        workspace.session(document, cx),
        workspace.destination(document),
    ) else {
        return;
    };
    let windows = cfg!(windows);
    let mut associations = resolve_media_associations(
        session.document(),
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
    let offer = association_offer(&associations, &directory_video, &shown_media(cx));
    if offer.asks() {
        cx.global_mut::<PendingOffers>().0.insert(document, offer);
    }
}

fn shown_media(cx: &App) -> TabMediaPaths {
    let text = |path: Option<PathBuf>| {
        path.map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    TabMediaPaths {
        video: text(cx.try_global::<LiveVideoHandle>().and_then(|h| h.0.path())),
        audio: text(
            cx.try_global::<AppAudioHandle>()
                .and_then(|h| h.path.clone()),
        ),
        keyframes: text(keyframes_file(cx)),
        timecodes: text(timecodes_file(cx)),
    }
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
        .active_document()
}

fn show_association_offer(cx: &mut App) {
    let prompt = active_document(cx)
        .and_then(|document| cx.global::<PendingOffers>().0.get(&document))
        .map(|offer| offer_prompt(offer, cx));
    let window = cx.active_window().or_else(|| cx.windows().first().copied());
    if let (true, Some(dock), Some(window)) = (prompt.is_some(), main_dock(cx), window) {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                ensure_video_panel_visible(&dock, window, cx);
            });
            set_panel_offer(prompt, cx);
        });
    } else {
        set_panel_offer(prompt, cx);
    }
}

fn set_panel_offer(prompt: Option<AssociationOfferPrompt>, cx: &mut App) {
    if let Some(panel) = active_video_panel(cx) {
        panel.update(cx, |panel, cx| panel.set_association_offer(prompt, cx));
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
    window: Option<&mut Window>,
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
    if args.get("applyToAll").and_then(Value::as_bool) == Some(true) {
        offers.clear();
    }
    let load = association_load(&offer, answer);
    load_associations(document, &load, window, cx);
    Ok(json!({ "loaded": load.loads_anything() }))
}

fn load_associations(
    document: DocumentId,
    load: &AssociationLoad,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    if !load.video.is_empty() {
        let saved = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
            ws.0.read(cx)
                .session(document, cx)
                .map(|s| saved_view(s.document()))
        });
        let dock = main_dock(cx);
        match open_video_file(Path::new(&load.video), dock.as_ref(), window, cx) {
            Ok(meta) => {
                if let (Some(panel), Some(saved)) = (active_video_panel(cx), saved) {
                    let frame = saved
                        .video_position
                        .map(i64::from)
                        .filter(|frame| *frame > 0 && *frame < meta.frame_count);
                    panel.update(cx, |panel, cx| {
                        if let Some(aspect) = saved.aspect {
                            panel.set_aspect_choice(aspect_choice(aspect), cx);
                        }
                        if let Some(frame) = frame {
                            panel.seek_to_frame(frame, cx);
                        }
                    });
                    if let (Some(frame), Some(media)) = (
                        frame,
                        cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()),
                    ) {
                        media.update(cx, |media, cx| {
                            media.update_timeline(|t| t.set_current_frame(Some(frame)), cx);
                        });
                    }
                }
            }
            Err(err) => eprintln!("associated video skipped: {err}"),
        }
    }
    if !load.audio.is_empty() {
        open_audio_file_in_background(PathBuf::from(&load.audio), cx);
    }
    if !load.keyframes.is_empty() {
        let args = json!({ "file": load.keyframes });
        let _ = CommandRegistry::dispatch_global("GLOBAL_OPEN_KEYFRAMES", &args, None, cx);
    }
    if !load.timecodes.is_empty() {
        let args = json!({ "file": load.timecodes });
        let _ = CommandRegistry::dispatch_global("GLOBAL_OPEN_TIMECODES", &args, None, cx);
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
