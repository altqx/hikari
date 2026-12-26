//! Reroll…: six tries of a source's generated Lines, as moving pictures to choose from.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, ClickEvent, Context, Entity,
    FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, KeyboardButton, ObjectFit,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, accesskit, div, img, px,
};
use hikari_document::SubtitleDocument;
use hikari_export::ExportOptions;
use hikari_hss::{GeneratorFailure, HssId};
use hikari_hss_compile::{CompileFailure, CompileJob, ProblemKind, Reroll, Target};
use hikari_hss_generate::Stop;
use hikari_hss_session::GeneratedEditError;
use hikari_panel_grid::context_menu::REROLL_WITH_PREVIEWS as COMMAND;
use hikari_settings::WindowId;
use hikari_shell::controls::{ControlColours, FooterRole, focus_outline, tab_focused};
use hikari_shell::{
    CommandError, CommandRegistry, DialogContent, DialogWindowSpec, LayoutDirection,
    LocaleDirectionExt as _, Modality, WorkspaceHandle, command_window, dialog_text_size,
    program_direction,
};
use hikari_tools::resample::script_resolution;
use hikari_tools_ui::generator_text;
use hikari_workspace::nearest_project_root;
use serde_json::{Value, json};

use super::dialog_window::{
    accept, body_text, close, footer, open_hosted, palette, plain_button, tr, tr_args, tr_count,
};
use super::generated_lines::{Open, change, on_sources, open_in};
use crate::line_generators::LineGenerators;
use crate::line_pictures::{LinePicture, LinePictures, MakeScene, Scene, Stage};

const ID: &str = "rerollGeneratedLines";
const TRIES: usize = 6;
const COLUMNS: usize = 3;
const PICTURE: f32 = 240.0;
const WIDEST_PICTURE: f32 = 360.0;
const GAP: f32 = 12.0;

/// What every try is compiled from, for other threads.
#[derive(Clone)]
struct Recipe {
    document: SubtitleDocument,
    reroll: Reroll,
    file: PathBuf,
    project: Option<PathBuf>,
    generators: LineGenerators,
}

impl Recipe {
    fn scene(&self, seed: &HssId, stop: &Stop) -> Result<Scene, GeneratorFailure> {
        let mut generators = self.generators.clone();
        generators.inputs.stop = stop.clone();
        let tried = generators.run(&self.file, |generators| {
            let job = CompileJob {
                file: &self.file,
                project: self.project.as_deref(),
                output: &self.file,
                target: Target::Ass {
                    include_sources: false,
                    embed_fonts: false,
                },
                forced_only: false,
                no_sdh: false,
                app_version: "",
                export: ExportOptions::default(),
                generators,
            };
            self.reroll.try_seed(&self.document, seed, &job)
        });
        let tried = tried.map_err(why_not_made)?;
        Ok(Scene {
            script: tried.script,
            start_ms: tried.start_ms,
            end_ms: tried.end_ms,
        })
    }
}

fn why_not_made(failure: CompileFailure) -> GeneratorFailure {
    let CompileFailure::Refused { problems, .. } = failure else {
        return GeneratorFailure::NotSupported;
    };
    let mut kinds = problems.into_iter().map(|problem| problem.kind);
    let failure = kinds.find_map(|kind| match kind {
        ProblemKind::Generator(failure) => Some(failure),
        _ => None,
    });
    failure.unwrap_or(GeneratorFailure::NotSupported)
}

struct RerollWindow {
    open: Open,
    recipe: Recipe,
    pictures: Entity<LinePictures>,
    height: f32,
    seeds: Vec<HssId>,
    cards: Vec<FocusHandle>,
}

fn new_seeds() -> Option<Vec<HssId>> {
    (0..TRIES).map(|_| HssId::generate().ok()).collect()
}

fn reroll_of(open: &Open, cx: &App) -> Option<Reroll> {
    let session = open.session.read(cx);
    let active = session.selection().active?;
    Reroll::of(session.document(), active)
}

fn open_window(open: Open, window: WindowId, cx: &mut App) -> bool {
    let Some((reroll, seeds)) = reroll_of(&open, cx).zip(new_seeds()) else {
        return false;
    };
    let document = open.session.read(cx).document().clone();
    let workspace = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx));
    let file = workspace.and_then(|workspace| workspace.destination(open.id));
    let file = file.map_or_else(
        || std::env::temp_dir().join("untitled.hss"),
        Path::to_path_buf,
    );
    let size = script_resolution(&document);
    let side = |side: i32| u32::try_from(side).unwrap_or(1);
    let stage = Stage::of_window(window, (side(size.width), side(size.height)), cx);
    let recipe = Recipe {
        document,
        reroll,
        project: nearest_project_root(&file),
        file,
        generators: LineGenerators::of(open.id, cx),
    };
    open_hosted(ID, cx, move |opener, cx| {
        let height = stage.height_for(PICTURE as u32) as f32;
        let width = (PICTURE * opener.scale_factor()).clamp(PICTURE, WIDEST_PICTURE);
        let pictures = LinePictures::new(stage, width.round() as u32, cx);
        let cards: Vec<FocusHandle> = (0..TRIES)
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        let mut spec = DialogWindowSpec::titled(ID, "hss-reroll-title");
        spec.modality = Modality::Window;
        spec.initial_focus = cards.first().cloned();
        let view = cx.new(|cx| {
            cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
            let mut view = RerollWindow {
                open,
                recipe,
                pictures,
                height,
                seeds,
                cards,
            };
            view.order(cx);
            view
        });
        let on_enter = view.downgrade();
        spec.on_enter = Some(Rc::new(move |window, cx| {
            let _ = on_enter.update(cx, |view, cx| {
                if let Some(at) = view.focused(window) {
                    view.take(at, cx);
                }
            });
        }));
        (view, spec)
    });
    true
}

impl RerollWindow {
    fn order(&mut self, cx: &mut Context<Self>) {
        let seeds = self.seeds.iter().cloned().enumerate();
        self.pictures.update(cx, |pictures, cx| {
            for (at, seed) in seeds {
                let recipe = self.recipe.clone();
                let make: MakeScene = Box::new(move |stop| recipe.scene(&seed, stop));
                pictures.order(at, make, cx);
            }
        });
    }

    fn six_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(seeds) = new_seeds() else {
            return;
        };
        self.seeds = seeds;
        self.order(cx);
        if let Some(first) = self.cards.first() {
            window.focus(first, cx);
        }
        cx.notify();
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.cards.iter().position(|card| card.is_focused(window))
    }

    fn take(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.pictures.read(cx).picture(at).image().is_none() {
            return;
        }
        let Some(seed) = self.seeds.get(at) else {
            return;
        };
        let reroll = &self.recipe.reroll;
        change(&self.open, "hss-generated-reroll", cx, |document| {
            reroll
                .take(document, seed)
                .map_err(GeneratedEditError::from)
        });
        cx.defer(|cx| accept(ID, cx));
    }

    fn move_focus(&self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.focused(window) else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        let (back, forward) = match program_direction(cx) {
            LayoutDirection::Ltr => ("left", "right"),
            LayoutDirection::Rtl => ("right", "left"),
        };
        let to = match event.keystroke.key.as_str() {
            key if key == back => at.checked_sub(1),
            key if key == forward => Some(at + 1),
            "up" => at.checked_sub(COLUMNS),
            "down" => Some(at + COLUMNS),
            _ => return,
        };
        cx.stop_propagation();
        if let Some(card) = to.and_then(|to| self.cards.get(to)) {
            window.focus(card, cx);
            cx.notify();
        }
    }

    fn render_card(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let focus = &self.cards[at];
        let is_focused = focus.is_focused(window);
        let ring = tab_focused(focus, window, cx)
            .then(|| focus_outline(6.0, 1.0, &ControlColours::active(cx)));
        let shown = match self.pictures.read(cx).picture(at) {
            LinePicture::Waiting => Some(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(dialog_text_size(12.0, cx))
                    .text_color(p.muted)
                    .child(tr(cx, "hss-reroll-making"))
                    .into_any_element(),
            ),
            LinePicture::Still(image) | LinePicture::Moving(image) => Some(
                img(image)
                    .id(("reroll-picture", at))
                    .size_full()
                    .rounded(px(3.0))
                    .object_fit(ObjectFit::Fill)
                    .into_any_element(),
            ),
            LinePicture::Failed(_) => None,
        };
        div()
            .id(("reroll-try", at))
            .relative()
            .p(px(3.0))
            .rounded(px(6.0))
            .bg(p.field)
            .border_1()
            .border_color(if is_focused { p.accent } else { p.line })
            .hover(|style| style.border_color(p.accent))
            .cursor_pointer()
            .role(accesskit::Role::Button)
            .aria_label(tr_args(
                cx,
                "hss-reroll-try",
                &[("number", (at + 1).to_string())],
            ))
            .track_focus(focus)
            .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
                let is_enter = matches!(event, ClickEvent::Keyboard(key) if key.button == KeyboardButton::Enter);
                if !is_enter {
                    view.take(at, cx);
                }
            }))
            .child(
                div()
                    .w(px(PICTURE))
                    .h(px(self.height))
                    .overflow_hidden()
                    .rounded(px(3.0))
                    .children(shown),
            )
            .children(ring)
            .into_any_element()
    }
}

impl Render for RerollWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let cards: Vec<AnyElement> = (0..TRIES)
            .map(|at| self.render_card(at, window, cx))
            .collect();
        let shared = i64::try_from(self.recipe.reroll.shared_with).unwrap_or(i64::MAX);
        let pictures = self.pictures.read(cx);
        let failure = (0..TRIES).find_map(|at| match pictures.picture(at) {
            LinePicture::Failed(failure) => Some(failure),
            _ => None,
        });
        let note = if let Some(failure) = &failure {
            generator_text(failure, cx)
        } else if pictures.all_alike() {
            tr(cx, "hss-reroll-all-alike")
        } else if shared > 0 {
            tr_count(cx, "hss-reroll-also-changes", shared, &[])
        } else {
            SharedString::default()
        };
        let note_colour = if failure.is_some() { p.text } else { p.muted };
        let dir = program_direction(cx);
        let row = COLUMNS as f32;
        body_text(
            div()
                .w(px(row * (PICTURE + 8.0) + (row - 1.0) * GAP))
                .flex()
                .flex_col()
                .gap(px(GAP))
                .text_align_for(dir)
                .child(tr(cx, "hss-reroll-choose"))
                .child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .flex_wrap()
                        .gap(px(GAP))
                        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                            view.move_focus(event, window, cx);
                        }))
                        .children(cards),
                )
                .child(
                    div()
                        .min_h(px(18.0))
                        .text_size(dialog_text_size(12.0, cx))
                        .text_color(note_colour)
                        .child(note),
                ),
        )
    }
}

impl DialogContent for RerollWindow {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let view = cx.entity();
        let label = tr(cx, "hss-reroll-six-more");
        let more = plain_button("reroll-six-more", label, true, cx, move |_, window, cx| {
            view.update(cx, |view, cx| view.six_more(window, cx));
        });
        vec![more.into_any_element()]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let label = tr(cx, "documents-cancel");
        let cancel = plain_button("reroll-cancel", label, true, cx, |_, _, cx| {
            cx.defer(|cx| close(ID, cx));
        });
        footer(vec![(FooterRole::Reject, cancel.into_any_element())])
    }
}

pub(super) fn register(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(COMMAND, |_, window, cx| -> Result<Value, CommandError> {
            let open = open_in(window.as_deref(), cx)?;
            let shell = command_window(window.as_deref(), cx);
            let is_open = shell.is_some_and(|shell| open_window(open, shell, cx));
            Ok(json!({ "opened": is_open }))
        });
        reg.set_availability(COMMAND, |cx| {
            on_sources(cx, |open| reroll_of(open, cx).is_some())
        });
    });
}
