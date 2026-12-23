use std::collections::BTreeSet;

use gpui::{App, AppContext as _, BorrowAppContext as _};
use hikari_ass::SaveOptions;
use hikari_document::{DocumentId, Selection, SubtitleDocument};
use hikari_hss::HssId;
use hikari_hss_session::{GeneratedLineAt, GeneratedView, HssBinding, ShownGeneratedLines};
use hikari_panel_video::VideoFrameSource as _;
use hikari_shell::{
    CommandError, CommandRegistry, SELECT_GENERATED_AT, WorkspaceHandle, command_window,
    generated_lines, picture_shows_generated_lines, show_line_in_grid, unseen_generated_sources,
};
use hikari_video::overlay::{
    FontLease, OverlayFrame, RenderError, RenderSnapshot, overlay_size_for,
};
use hikari_video::subtitle_render::{SubtitleRendererPort, render_overlay};
use serde_json::{Value, json};

use crate::video_source::separate_renderer;
use crate::video_wiring::{live_video, renderer_options};
use crate::window_media::for_window;

const SELECT_GENERATED_IN_GRID: &str = "grid.select_generated";
/// How far beside a thin letter a click may be, in pixels of the video.
const REACH: i32 = 2;

pub(crate) fn install(cx: &mut App) {
    cx.default_global::<CommandRegistry>();
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(SELECT_GENERATED_AT, |args, window, cx| {
            let shell = command_window(window.as_deref(), cx);
            let number = |name: &str| args.get(name).and_then(Value::as_f64);
            let place = number("x").zip(number("y"));
            let time = args.get("ms").and_then(Value::as_i64);
            let (Some(shell), Some(place), Some(time)) = (shell, place, time) else {
                return Err(CommandError::InvalidArgs("x, y and ms".to_owned()));
            };
            let document = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|workspace| workspace.0.read(cx).active_in(shell));
            let click = document.and_then(|document| {
                let click = for_window(shell, cx, |cx| Click::new(document, place, time, cx));
                Some((document, click??))
            });
            if let Some((document, click)) = click {
                select_when_found(document, click, cx);
            }
            Ok(Value::Null)
        });
    });
}

struct Click {
    document: SubtitleDocument,
    view: GeneratedView,
    unseen: BTreeSet<HssId>,
    options: SaveOptions,
    renderer: Box<dyn SubtitleRendererPort>,
    fonts: Vec<FontLease>,
    video: (i32, i32),
    at: (i32, i32),
    time_ms: i64,
}

impl Click {
    fn new(document: DocumentId, (x, y): (f64, f64), time_ms: i64, cx: &App) -> Option<Self> {
        let view = generated_lines(document, cx)?;
        if !picture_shows_generated_lines(document, cx) {
            return None;
        }
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let video = live_video(cx)?;
        let size = video.metadata()?;
        let (width, height) = (size.width.try_into().ok()?, size.height.try_into().ok()?);
        Some(Self {
            document: workspace.session(document, cx)?.document().clone(),
            view,
            unseen: unseen_generated_sources(document, cx),
            options: renderer_options(cx),
            renderer: separate_renderer(&*video.active_subtitle_factory())?,
            fonts: video.subtitle_fonts(),
            video: (width, height),
            at: (
                (x * f64::from(width)) as i32,
                (y * f64::from(height)) as i32,
            ),
            time_ms,
        })
    }

    fn line_under(mut self) -> Option<GeneratedLineAt> {
        let shown =
            ShownGeneratedLines::new(&self.document, &self.view, &self.unseen, self.time_ms)?;
        let size = overlay_size_for(self.video.0, self.video.1, None);
        let is_hit = |script| -> Result<bool, RenderError> {
            self.renderer.prepare(RenderSnapshot {
                script,
                fonts: self.fonts.clone(),
                default_family: String::new(),
                system_fonts: true,
            })?;
            let drawn = render_overlay(&mut *self.renderer, self.time_ms * 1000, size)?;
            Ok(is_drawn_at(&drawn, self.at))
        };
        shown.topmost(self.options, is_hit).ok().flatten()
    }
}

fn is_drawn_at(drawn: &OverlayFrame, (x, y): (i32, i32)) -> bool {
    let (left, top) = (x - drawn.x, y - drawn.y);
    let pixels = drawn.pixels.as_slice();
    let columns = (left - REACH).max(0)..(left + REACH + 1).min(drawn.width);
    let mut rows = (top - REACH).max(0)..(top + REACH + 1).min(drawn.height);
    !drawn.empty
        && rows.any(|row| {
            columns.clone().any(|column| {
                let alpha = row as usize * drawn.stride + column as usize * 4 + 3;
                pixels.get(alpha).is_some_and(|alpha| *alpha > 0)
            })
        })
}

fn select_when_found(document: DocumentId, click: Click, cx: &mut App) {
    cx.spawn(async move |cx| {
        let found = cx.background_spawn(async move { click.line_under() }).await;
        if let Some(found) = found {
            cx.update(|cx| select(document, &found, cx));
        }
    })
    .detach();
}

fn select(document: DocumentId, found: &GeneratedLineAt, cx: &mut App) {
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).session_entity(document));
    let Some(session) = session else {
        return;
    };
    let line = {
        let shown = session.read(cx).document();
        let source = HssBinding::of(shown).and_then(|binding| {
            let mut lines = shown.lines().map(|line| line.id);
            lines.find(|line| binding.hss_id(*line).as_ref() == Some(&found.source))
        });
        let Some(source) = source else {
            return;
        };
        source
    };
    session.update(cx, |session, cx| {
        session.commit_draft(cx);
        session.set_selection(Selection::single(line), cx);
    });
    show_line_in_grid(document, line, cx);
    let line = json!({ "line": line.0, "index": found.index });
    let _ = CommandRegistry::dispatch_global(SELECT_GENERATED_IN_GRID, &line, None, cx);
}
