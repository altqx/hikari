//! The template gallery: karaoke templates as cards that show the user's own Line, on the card and on the video,
//! before one is applied.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, ClickEvent, Context, Entity,
    FocusHandle, Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Subscription, Task, Window, accesskit, div, img, px,
};
use gpui_component::input::InputState;
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_hss::{GeneratorFailure, HssId};
use hikari_hss_compile::{CompileFailure, ProblemKind, lines_alone, lines_of_source};
use hikari_hss_generate::{LuaPermission, Stop, lua_codes, permission_to_try};
use hikari_hss_session::{
    GeneratedEditError, GeneratedView, HssBinding, StyleTemplates, TemplateSet,
    give_only_templates, give_templates, templates_of_style,
};
use hikari_panel_grid::context_menu::TEMPLATE_GALLERY as COMMAND;
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, ControlColours, FooterRole, ScrollBar, TextField, focus_outline, tab_focused,
};
use hikari_shell::{
    CommandError, CommandRegistry, DialogContent, DialogWindowSpec, GeneratedLinesChanged,
    GeneratedLinesStore, LayoutDirection, LineLoop, LocaleDirectionExt as _, Modality,
    SlowLinesStore, WorkspaceHandle, allow_hss_lua_codes, command_window, dialog_text_size,
    generated_lines, program_direction, remember_hss_lua,
};
use hikari_subtitle::LineId;
use hikari_tools::resample::script_resolution;
use hikari_tools_ui::generator_text;
use hikari_workspace::nearest_project_root;
use serde_json::{Value, json};

use super::dialog_window::{
    accept, body_text, close, footer, open_hosted, palette, plain_button, primary_button,
    scroll_list, section_label, tr, tr_args, tr_count,
};
use super::gallery_cards::{
    Card, CardSources, Section, code_of, save, saved_folder, trust_remembered,
};
use super::generated_lines::{Open, change, editable, enabled_if, open_in};
use super::message_box::{DefaultButton, Message, Severity, ask};
use crate::line_generators::LineGenerators;
use crate::line_pictures::{LinePicture, LinePictures, MakeScene, Scene, Stage};

const ID: &str = "templateGallery";
const COLUMNS: usize = 3;
const PICTURE: f32 = 240.0;
const WIDEST_PICTURE: f32 = 360.0;
const GAP: f32 = 12.0;
const FRAME: f32 = 4.0;
const LIST_HEIGHT: f32 = 430.0;
const NOTE_HEIGHT: f32 = 56.0;
const SCROLL_ROOM: f32 = 14.0;
/// So that crossing a card on the way to another doesn't change the video.
const REST: Duration = Duration::from_millis(120);

type Made = Arc<Mutex<Option<GeneratedView>>>;

/// What every card's Lines are made from, for other threads.
#[derive(Clone)]
struct Recipe {
    document: SubtitleDocument,
    source: HssId,
    style: String,
    file: PathBuf,
    project: Option<PathBuf>,
    generators: LineGenerators,
}

/// `before` with `set` for `style`, and the Lua that may run in it when the user trusts the set. `None` when some of
/// the file's own Lua still waits for their yes.
fn given(
    before: &SubtitleDocument,
    style: &str,
    set: &TemplateSet,
    permission: &LuaPermission,
) -> Option<(SubtitleDocument, LuaPermission)> {
    let mut after = before.clone();
    give_templates(&mut after, style, set).ok()?;
    let lua = {
        let (before, after) = (HssBinding::of(before)?, HssBinding::of(&after)?);
        permission_to_try(permission, before.blocks(), after.blocks())?
    };
    Some((after, lua))
}

impl Recipe {
    fn may_run_all(&self) -> bool {
        let lua = &self.generators.inputs.lua;
        HssBinding::of(&self.document).is_some_and(|binding| {
            permission_to_try(lua, binding.blocks(), binding.blocks()).is_some()
        })
    }

    fn changed(&self, card: &Card) -> Option<(SubtitleDocument, LuaPermission)> {
        let own = &self.generators.inputs.lua;
        if card.is_in_use && self.may_run_all() {
            return Some((self.document.clone(), own.clone()));
        }
        if !card.is_in_use
            && let Some(given) = given(&self.document, &self.style, &card.set, own)
        {
            return Some(given);
        }
        let mut alone = self.document.clone();
        give_only_templates(&mut alone, &self.style, &card.set).ok()?;
        let code = code_of(&card.set, &self.style).into_iter();
        Some((alone, LuaPermission::Only(Arc::new(code.collect()))))
    }

    fn scene(&self, card: &Card, made: &Made, stop: &Stop) -> Result<Scene, GeneratorFailure> {
        let failed = GeneratorFailure::NotSupported;
        let (document, lua) = self.changed(card).ok_or(failed.clone())?;
        let mut generators = self.generators.clone();
        generators.inputs.stop = stop.clone();
        generators.inputs.lua = lua;
        let view = generators.run_job(&self.file, self.project.as_deref(), |job| {
            lines_of_source(&document, &self.source, job)
        });
        let view = view.map_err(why_not_made)?;
        let alone = lines_alone(&document, &self.source, &view).ok_or(failed)?;
        *made.lock().unwrap_or_else(PoisonError::into_inner) = Some(view);
        Ok(Scene {
            script: alone.script,
            start_ms: alone.start_ms,
            end_ms: alone.end_ms,
        })
    }
}

fn why_not_made(failure: CompileFailure) -> GeneratorFailure {
    let CompileFailure::Refused { problems, .. } = failure else {
        return GeneratorFailure::NotSupported;
    };
    let failure = problems.into_iter().find_map(|problem| match problem.kind {
        ProblemKind::Generator(failure) => Some(failure),
        _ => None,
    });
    failure.unwrap_or(GeneratorFailure::NotSupported)
}

/// The Line of `open` that the gallery shows: `asked`, else the active one, else the file's first karaoke.
fn karaoke_line(open: &Open, asked: Option<LineId>, cx: &App) -> Option<LineId> {
    let session = open.session.read(cx);
    let document = session.document();
    let binding = HssBinding::of(document).filter(|binding| !binding.hss().is_read_only())?;
    let is_karaoke = |line: &LineId| {
        let block = binding.karaoke_block(*line);
        block.is_some_and(|block| !block.comment)
    };
    let first = asked.or(session.selection().active).filter(is_karaoke);
    first.or_else(|| document.lines().map(|line| line.id).find(is_karaoke))
}

struct Shown {
    card: Card,
    made: Made,
    focus: FocusHandle,
}

struct Gallery {
    open: Open,
    recipe: Recipe,
    effect: StyleTemplates,
    span_ms: (i64, i64),
    cards: BTreeMap<usize, Shown>,
    next_key: usize,
    pictures: Entity<LinePictures>,
    picture_height: f32,
    chosen: usize,
    /// The card on the video: the one under the pointer, else the chosen one.
    shown: usize,
    hovered: Option<usize>,
    on_video: Option<usize>,
    resting: Option<Task<()>>,
    scroll: ScrollHandle,
    line_loop: LineLoop,
    name: Option<Entity<InputState>>,
    problem: Option<&'static str>,
    is_applied: bool,
    _subscriptions: Vec<Subscription>,
}

fn recipe_for(open: &Open, line: LineId, cx: &App) -> Option<(Recipe, (i64, i64))> {
    let document = open.session.read(cx).document().clone();
    let (source, style) = {
        let binding = HssBinding::of(&document)?;
        let style = binding.karaoke_block(line)?.style.clone();
        (binding.hss_id(line)?, style)
    };
    let span_ms = {
        let line = document.line(line)?;
        let ms = |microseconds: i64| microseconds.div_euclid(1000);
        let (start, end) = (line.start.value, line.end.value);
        (ms(start.microseconds()), ms(end.microseconds()))
    };
    let file = {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let file = workspace.destination(open.id).map(Path::to_path_buf);
        file.unwrap_or_else(|| std::env::temp_dir().join("untitled.hss"))
    };
    let recipe = Recipe {
        source,
        project: nearest_project_root(&file),
        file,
        generators: LineGenerators::of(open.id, cx),
        document,
        style,
    };
    Some((recipe, span_ms))
}

fn open_gallery(open: Open, line: LineId, window: WindowId, cx: &mut App) -> Option<()> {
    let (recipe, span_ms) = recipe_for(&open, line, cx)?;
    let is_trusted = recipe.may_run_all();
    let sources = CardSources::of(&recipe.document, &recipe.style, is_trusted, cx);
    cx.spawn(async move |cx| {
        let cards = cx.background_spawn(async move { sources.cards() }).await;
        cx.update(|cx| show(open, recipe, cards, span_ms, window, cx));
    })
    .detach();
    Some(())
}

fn show(
    open: Open,
    recipe: Recipe,
    mut cards: Vec<Card>,
    span_ms: (i64, i64),
    window: WindowId,
    cx: &mut App,
) {
    trust_remembered(&mut cards, cx);
    let size = script_resolution(&recipe.document);
    let side = |side: i32| u32::try_from(side).unwrap_or(1);
    let stage = Stage::of_window(window, (side(size.width), side(size.height)), cx);
    open_hosted(ID, cx, move |opener, cx| {
        let picture_height = stage.height_for(PICTURE as u32) as f32;
        let width = (PICTURE * opener.scale_factor()).clamp(PICTURE, WIDEST_PICTURE);
        let pictures = LinePictures::stills(stage, width.round() as u32, cx);
        let mut spec = DialogWindowSpec::titled(ID, "hss-gallery-title");
        spec.modality = Modality::Window;
        let view = cx.new(|cx| {
            let mut gallery = Gallery::new(open, recipe, span_ms, window, pictures, cx);
            gallery.picture_height = picture_height;
            for card in cards {
                gallery.add(card, cx);
            }
            gallery.show_now(0, cx);
            gallery
        });
        spec.initial_focus = view.read(cx).cards.get(&0).map(|shown| shown.focus.clone());
        let on_enter = view.downgrade();
        spec.on_enter = Some(Rc::new(move |window, cx| {
            let _ = on_enter.update(cx, |gallery, cx| match gallery.name {
                Some(_) => gallery.save(window, cx),
                None => gallery.apply(cx),
            });
        }));
        let on_escape = view.downgrade();
        spec.admit_close = Some(Rc::new(move |cx| {
            let gallery = on_escape.upgrade();
            let Some(gallery) = gallery.filter(|gallery| gallery.read(cx).name.is_some()) else {
                return true;
            };
            cx.defer(move |cx| gallery.update(cx, Gallery::leave_name));
            false
        }));
        (view, spec)
    });
}

impl Gallery {
    fn new(
        open: Open,
        recipe: Recipe,
        span_ms: (i64, i64),
        window: WindowId,
        pictures: Entity<LinePictures>,
        cx: &mut Context<Self>,
    ) -> Self {
        let line_loop = LineLoop::new(window);
        let drawn = cx.observe(&pictures, |gallery: &mut Self, _, cx| {
            gallery.show_on_video(cx);
            cx.notify();
        });
        let mut subscriptions = vec![drawn, cx.on_release(Self::closed)];
        subscriptions.extend(line_loop.redraw_on_change(cx));
        Self {
            effect: templates_of_style(&recipe.document, &recipe.style),
            open,
            recipe,
            span_ms,
            cards: BTreeMap::new(),
            next_key: 0,
            pictures,
            picture_height: 0.0,
            chosen: 0,
            shown: 0,
            hovered: None,
            on_video: None,
            resting: None,
            scroll: ScrollHandle::new(),
            line_loop,
            name: None,
            problem: None,
            is_applied: false,
            _subscriptions: subscriptions,
        }
    }

    fn add(&mut self, card: Card, cx: &mut Context<Self>) -> usize {
        let key = self.next_key;
        self.next_key += 1;
        let set = card.set.clone().with_new_ids(&self.recipe.document);
        let shown = Shown {
            card: Card {
                set: set.unwrap_or_else(|_| card.set.clone()),
                ..card
            },
            made: Made::default(),
            focus: cx.focus_handle().tab_stop(true),
        };
        self.cards.insert(key, shown);
        self.order(key, cx);
        key
    }

    fn order(&mut self, key: usize, cx: &mut Context<Self>) {
        let Some(shown) = self.cards.get(&key).filter(|shown| shown.card.is_trusted) else {
            return;
        };
        let (recipe, card) = (self.recipe.clone(), shown.card.clone());
        let made = Arc::clone(&shown.made);
        let make: MakeScene = Box::new(move |stop| recipe.scene(&card, &made, stop));
        self.pictures
            .update(cx, |pictures, cx| pictures.order(key, make, cx));
    }

    /// The cards' keys as they are drawn, a row at a time.
    fn rows(&self, section: Section) -> Vec<Vec<usize>> {
        let of = self.cards.iter();
        let of = of.filter(|(_, shown)| shown.card.section == section);
        let keys: Vec<usize> = of.map(|(key, _)| *key).collect();
        keys.chunks(COLUMNS).map(<[usize]>::to_vec).collect()
    }

    fn choose(&mut self, key: usize, cx: &mut Context<Self>) {
        self.chosen = key;
        self.problem = None;
        self.show_now(key, cx);
    }

    fn show_now(&mut self, key: usize, cx: &mut Context<Self>) {
        self.resting = None;
        self.shown = key;
        self.pictures
            .update(cx, |pictures, cx| pictures.move_only(key, cx));
        self.show_on_video(cx);
        cx.notify();
    }

    fn hover(&mut self, key: usize, is_over: bool, cx: &mut Context<Self>) {
        if is_over {
            self.hovered = Some(key);
        } else if self.hovered == Some(key) {
            self.hovered = None;
        } else {
            return;
        }
        let wait = cx.background_executor().timer(REST);
        self.resting = Some(cx.spawn(async move |gallery, cx| {
            wait.await;
            let _ = gallery.update(cx, |gallery, cx| {
                let key = gallery.hovered.unwrap_or(gallery.chosen);
                if key != gallery.shown {
                    gallery.show_now(key, cx);
                }
            });
        }));
    }

    /// Shows the Line as the shown card makes it. Until that is ready the video keeps what it has.
    fn show_on_video(&mut self, cx: &mut Context<Self>) {
        if self.on_video == Some(self.shown) {
            return;
        }
        let Some(shown) = self.cards.get(&self.shown) else {
            return;
        };
        let view = if shown.card.is_in_use {
            None
        } else {
            let made = shown.made.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(made) = made.clone() else {
                return;
            };
            Some(self.with_others(made, cx))
        };
        self.on_video = Some(self.shown);
        try_lines(self.open.id, view, cx);
    }

    /// `made` beside the generated Lines of every other source.
    fn with_others(&self, made: GeneratedView, cx: &App) -> GeneratedView {
        let mut view = generated_lines(self.open.id, cx).unwrap_or_default();
        Arc::make_mut(&mut view.before_own).remove(&self.recipe.source);
        Arc::make_mut(&mut view.before_own)
            .extend(made.before_own.iter().map(|(id, own)| (id.clone(), *own)));
        Arc::make_mut(&mut view.lines).extend(
            made.lines
                .iter()
                .map(|(id, lines)| (id.clone(), lines.clone())),
        );
        let styles = Arc::make_mut(&mut view.styles);
        styles.retain(|style| !made.styles.iter().any(|newer| newer.name == style.name));
        styles.extend(made.styles.iter().cloned());
        view
    }

    fn closed(&mut self, cx: &mut App) {
        if self.line_loop.is_looping(cx) {
            self.line_loop.stop(cx);
        }
        if !self.is_applied {
            try_lines(self.open.id, None, cx);
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = self.cards.get(&self.chosen) else {
            return;
        };
        if !shown.card.is_trusted {
            self.ask_to_run(self.chosen, cx);
            return;
        }
        if shown.card.is_in_use {
            cx.defer(|cx| close(ID, cx));
            return;
        }
        let (set, style) = (&shown.card.set, self.recipe.style.clone());
        let own = hikari_shell::hss_lua_permission(self.open.id, cx);
        let before = self.open.session.read(cx).document();
        let codes = given(before, &style, set, &own).and_then(|(after, _)| {
            let after = HssBinding::of(&after)?;
            Some(lua_codes(after.blocks()))
        });
        let is_done = change(&self.open, "hss-gallery-step", cx, |document| {
            give_templates(document, &style, set).map_err(GeneratedEditError::from)
        });
        if is_done.is_none() {
            return;
        }
        if let Some(codes) = codes
            && own != LuaPermission::Allowed
        {
            allow_hss_lua_codes(self.open.id, codes, cx);
        }
        self.show_now(self.chosen, cx);
        self.is_applied = true;
        keep_until_made(self.open.id, cx);
        cx.defer(|cx| accept(ID, cx));
    }

    fn ask_to_run(&mut self, key: usize, cx: &mut Context<Self>) {
        let Some(shown) = self.cards.get(&key) else {
            return;
        };
        let title = [("title", shown.card.title.to_string())];
        let message = Message {
            id: "templateGalleryLua",
            severity: Severity::Warning,
            title: tr(cx, "hss-gallery-run-title"),
            text: tr_args(cx, "hss-gallery-run-text", &title),
            detail: Vec::new(),
            accept: tr(cx, "hss-gallery-run"),
            reject: Some(tr(cx, "documents-cancel")),
            default: DefaultButton::Reject,
            destructive: false,
        };
        let gallery = cx.weak_entity();
        let answered = move |yes: bool, cx: &mut App| {
            if yes {
                let _ = gallery.update(cx, |gallery, cx| gallery.trust(key, cx));
            }
        };
        cx.defer(move |cx| ask(message, Box::new(answered), cx));
    }

    fn trust(&mut self, key: usize, cx: &mut Context<Self>) {
        let Some(shown) = self.cards.get_mut(&key) else {
            return;
        };
        shown.card.is_trusted = true;
        if let Some(file) = shown.card.file.clone() {
            let code = code_of(&shown.card.set, "");
            remember_hss_lua(&file, &code.into_iter().collect::<BTreeSet<_>>(), cx);
        }
        self.order(key, cx);
        self.choose(key, cx);
    }

    fn ask_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.cards.get(&self.chosen) else {
            return;
        };
        let title = shown.card.title.clone();
        let field = cx.new(|cx| InputState::new(window, cx).default_value(title));
        field.update(cx, |field, cx| field.select_all(window, cx));
        window.focus(&field.focus_handle(cx), cx);
        self.name = Some(field);
        self.problem = None;
        cx.notify();
    }

    fn leave_name(&mut self, cx: &mut Context<Self>) {
        self.name = None;
        self.problem = None;
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = &self.name else {
            return;
        };
        let title = name.read(cx).value().trim().to_owned();
        let is_taken = |shown: &Shown| {
            shown.card.section == Section::Yours
                && shown.card.title.to_lowercase() == title.to_lowercase()
        };
        self.problem = if title.is_empty() {
            Some("hss-gallery-name-empty")
        } else if self.cards.values().any(is_taken) {
            Some("hss-gallery-name-taken")
        } else {
            None
        };
        cx.notify();
        let folder = saved_folder(cx).filter(|_| self.problem.is_none());
        let Some((folder, shown)) = folder.zip(self.cards.get(&self.chosen)) else {
            return;
        };
        let is_trusted = shown.card.is_trusted;
        let Some((mut card, code)) = save(&folder, &title, &shown.card.set) else {
            self.problem = Some("hss-gallery-not-saved");
            return;
        };
        if is_trusted {
            if let (Some(file), Some(code)) = (&card.file, code) {
                remember_hss_lua(file, &BTreeSet::from([code]), cx);
            }
            card.is_trusted = true;
        }
        self.name = None;
        let key = self.add(card, cx);
        self.go_to(key, window, cx);
    }

    fn ask_to_delete(&mut self, window: &Window, cx: &mut Context<Self>) {
        let key = self.chosen;
        let Some(shown) = self.cards.get(&key) else {
            return;
        };
        let Some(file) = shown.card.file.clone() else {
            return;
        };
        let title = [("title", shown.card.title.to_string())];
        let message = Message {
            id: "templateGalleryDelete",
            severity: Severity::Warning,
            title: tr(cx, "hss-gallery-delete-title"),
            text: tr_args(cx, "hss-gallery-delete-text", &title),
            detail: Vec::new(),
            accept: tr(cx, "hss-gallery-delete"),
            reject: Some(tr(cx, "documents-cancel")),
            default: DefaultButton::Reject,
            destructive: true,
        };
        let gallery = cx.weak_entity();
        let window = window.window_handle();
        let answered = move |yes: bool, cx: &mut App| {
            if !yes {
                return;
            }
            let _ = window.update(cx, |_, window, cx| {
                gallery.update(cx, |gallery, cx| gallery.delete(key, &file, window, cx))
            });
        };
        cx.defer(move |cx| ask(message, Box::new(answered), cx));
    }

    fn delete(&mut self, key: usize, file: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if std::fs::remove_file(file).is_err() && file.exists() {
            self.problem = Some("hss-gallery-not-deleted");
            cx.notify();
            return;
        }
        let order = self.order_on_screen();
        let at = order.iter().position(|of| *of == key).unwrap_or(0);
        let neighbour = order.get(at + 1).or(order.get(at.wrapping_sub(1)));
        self.cards.remove(&key);
        self.pictures
            .update(cx, |pictures, cx| pictures.forget(key, cx));
        self.hovered = None;
        if let Some(neighbour) = neighbour {
            self.go_to(*neighbour, window, cx);
        }
    }

    fn go_to(&mut self, key: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(shown) = self.cards.get(&key) {
            window.focus(&shown.focus, cx);
        }
        if let Some(row) = self.row_in_list(key) {
            self.scroll.scroll_to_item(row);
        }
        self.choose(key, cx);
    }

    fn order_on_screen(&self) -> Vec<usize> {
        let sections = Section::ALL.into_iter();
        let rows = sections.flat_map(|section| self.rows(section));
        rows.flatten().collect()
    }

    /// The place of the card's row among the list's children, which are section names and rows.
    fn row_in_list(&self, key: usize) -> Option<usize> {
        let mut at = 0;
        for section in Section::ALL {
            let rows = self.rows(section);
            if let Some(row) = rows.iter().position(|row| row.contains(&key)) {
                return Some(at + 1 + row);
            }
            at += if rows.is_empty() { 0 } else { rows.len() + 1 };
        }
        None
    }

    fn move_focus(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut cards = self.cards.iter();
        let focused = cards.find(|(_, shown)| shown.focus.is_focused(window));
        let Some(key) = focused.map(|(key, _)| *key) else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        let rows: Vec<Vec<usize>> = Section::ALL
            .into_iter()
            .flat_map(|section| self.rows(section))
            .collect();
        let Some(row) = rows.iter().position(|row| row.contains(&key)) else {
            return;
        };
        let column = rows[row].iter().position(|of| *of == key).unwrap_or(0);
        let order = self.order_on_screen();
        let at = order.iter().position(|of| *of == key).unwrap_or(0);
        let in_row = |row: Option<usize>| {
            let row = rows.get(row?)?;
            row.get(column).or(row.last()).copied()
        };
        let (back, forward) = match program_direction(cx) {
            LayoutDirection::Ltr => ("left", "right"),
            LayoutDirection::Rtl => ("right", "left"),
        };
        let to = match event.keystroke.key.as_str() {
            key if key == back => at.checked_sub(1).and_then(|at| order.get(at).copied()),
            key if key == forward => order.get(at + 1).copied(),
            "up" => in_row(row.checked_sub(1)),
            "down" => in_row(Some(row + 1)),
            "home" => order.first().copied(),
            "end" => order.last().copied(),
            _ => return,
        };
        cx.stop_propagation();
        if let Some(to) = to {
            self.go_to(to, window, cx);
        }
    }

    fn render_picture(&self, key: usize, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let text = |text: SharedString, cx: &App| {
            div()
                .text_size(dialog_text_size(12.0, cx))
                .text_color(p.muted)
                .child(text)
        };
        if !shown.card.is_trusted {
            let run = plain_button(
                "template-gallery-run",
                tr(cx, "hss-gallery-run-ask"),
                true,
                cx,
                {
                    let gallery = cx.weak_entity();
                    move |_, _, cx| {
                        let _ = gallery.update(cx, |gallery, cx| gallery.ask_to_run(key, cx));
                    }
                },
            );
            return div()
                .size_full()
                .p(px(10.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(text(tr(cx, "hss-gallery-holds-lua"), cx).text_center())
                .child(run)
                .into_any_element();
        }
        match self.pictures.read(cx).picture(key) {
            LinePicture::Waiting => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(text(tr(cx, "hss-reroll-making"), cx))
                .into_any_element(),
            LinePicture::Still(image) | LinePicture::Moving(image) => img(image)
                .id(("template-gallery-picture", key))
                .size_full()
                .rounded(px(3.0))
                .object_fit(ObjectFit::Fill)
                .into_any_element(),
            LinePicture::Failed(failure) => div()
                .p(px(8.0))
                .child(text(generator_text(&failure, cx), cx))
                .into_any_element(),
        }
    }

    fn render_card(&self, key: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let shown = &self.cards[&key];
        let is_chosen = self.chosen == key;
        let ring = tab_focused(&shown.focus, window, cx)
            .then(|| focus_outline(6.0, 1.0, &ControlColours::active(cx)));
        let in_use = shown.card.is_in_use.then(|| {
            div()
                .flex_shrink_0()
                .text_size(dialog_text_size(11.0, cx))
                .text_color(p.muted)
                .child(tr(cx, "hss-gallery-in-use"))
        });
        let label = match shown.card.is_in_use {
            true => format!("{}, {}", shown.card.title, tr(cx, "hss-gallery-in-use")).into(),
            false => shown.card.title.clone(),
        };
        div()
            .id(("template-gallery-card", key))
            .relative()
            .p(px(FRAME - 1.0))
            .rounded(px(6.0))
            .bg(p.field)
            .border_1()
            .border_color(if is_chosen { p.accent } else { p.line })
            .hover(|style| style.border_color(if is_chosen { p.accent } else { p.muted }))
            .cursor_pointer()
            .role(accesskit::Role::Button)
            .aria_label(label)
            .aria_selected(is_chosen)
            .track_focus(&shown.focus)
            .on_hover(cx.listener(move |gallery, is_over: &bool, _, cx| {
                gallery.hover(key, *is_over, cx);
            }))
            .on_click(cx.listener(move |gallery, event: &ClickEvent, _, cx| {
                if matches!(event, ClickEvent::Keyboard(_)) {
                    return;
                }
                gallery.choose(key, cx);
                if event.click_count() == 2 {
                    gallery.apply(cx);
                }
            }))
            .child(
                div()
                    .w(px(PICTURE))
                    .h(px(self.picture_height))
                    .overflow_hidden()
                    .rounded(px(3.0))
                    .child(self.render_picture(key, shown, cx)),
            )
            .child(
                div()
                    .w(px(PICTURE))
                    .pt(px(4.0))
                    .px(px(2.0))
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .justify_between()
                    .gap(px(6.0))
                    .child(div().truncate().child(shown.card.title.clone()))
                    .children(in_use),
            )
            .children(ring)
            .into_any_element()
    }

    fn render_note(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let problem = self.problem.map(|problem| {
            div()
                .text_color(p.raw_danger.to_hsla())
                .child(tr(cx, problem))
        });
        let note = div()
            .h(px(NOTE_HEIGHT))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(3.0));
        if let Some(name) = &self.name {
            let label = tr(cx, "hss-gallery-name");
            let save = cx.listener(|gallery, _: &ClickEvent, window, cx| gallery.save(window, cx));
            let leave = cx.listener(|gallery, _: &ClickEvent, _, cx| gallery.leave_name(cx));
            let field = TextField::new("template-gallery-name", name).aria_label(label.clone());
            let row = div()
                .flex()
                .flex_row_for(program_direction(cx))
                .items_center()
                .gap(px(8.0))
                .child(label)
                .child(div().w(px(260.0)).child(field))
                .child(
                    Button::new("template-gallery-save", tr(cx, "hss-gallery-save")).on_click(save),
                )
                .child(
                    Button::new("template-gallery-leave", tr(cx, "documents-cancel"))
                        .flat()
                        .on_click(leave),
                );
            return note.child(row).children(problem).into_any_element();
        }
        let shown = self.cards.get(&self.shown);
        let description = shown.map(|shown| shown.card.description.clone());
        let is_in_use = shown.is_some_and(|shown| shown.card.is_in_use);
        let count = |count: usize| i64::try_from(count).unwrap_or(i64::MAX);
        let style = [("style", self.recipe.style.clone())];
        let what = if is_in_use {
            tr_args(cx, "hss-gallery-keeps", &style)
        } else {
            let mut what = vec![tr_count(
                cx,
                "hss-gallery-changes",
                count(self.effect.karaoke),
                &style,
            )];
            let effect = &self.effect;
            let names = [("names", effect.removed_graphs.join(", "))];
            for (number, text) in [
                (effect.replaced, "hss-gallery-replaces"),
                (effect.removed_graphs.len(), "hss-gallery-removes-graphs"),
                (effect.staying, "hss-gallery-stays"),
                (effect.staying_graphs, "hss-gallery-graphs-stay"),
            ] {
                if number > 0 {
                    what.push(tr_count(cx, text, count(number), &names));
                }
            }
            what.join(" ").into()
        };
        let what = match problem {
            Some(problem) => problem,
            None => div().text_color(p.muted).child(what),
        };
        note.child(div().truncate().child(description.unwrap_or_default()))
            .child(what.text_size(dialog_text_size(12.0, cx)))
            .into_any_element()
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = program_direction(cx);
        let mut list: Vec<AnyElement> = Vec::new();
        for section in Section::ALL {
            let rows = self.rows(section);
            if rows.is_empty() {
                continue;
            }
            let above = if list.is_empty() { 0.0 } else { 4.0 };
            let name = section_label(tr(cx, section.title_id()), cx);
            list.push(name.pt(px(above)).pb(px(6.0)).into_any_element());
            for row in rows {
                let cards: Vec<AnyElement> = row
                    .into_iter()
                    .map(|key| self.render_card(key, window, cx))
                    .collect();
                let row = div().flex().flex_row_for(dir).flex_shrink_0();
                let row = row.gap(px(GAP)).pb(px(GAP));
                list.push(row.children(cards).into_any_element());
            }
        }
        let columns = COLUMNS as f32;
        let width = columns * (PICTURE + 2.0 * FRAME) + (columns - 1.0) * GAP + SCROLL_ROOM;
        body_text(
            div()
                .w(px(width))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .text_align_for(dir)
                .on_key_down(cx.listener(|gallery, event: &KeyDownEvent, window, cx| {
                    gallery.move_focus(event, window, cx);
                }))
                .child(scroll_list(
                    div().h(px(LIST_HEIGHT)),
                    "template-gallery-list",
                    &self.scroll,
                    ScrollBar::vertical("template-gallery-scroll-bar", &self.scroll).always_on(),
                    3.0,
                    list,
                ))
                .child(self.render_note(cx)),
        )
    }
}

impl DialogContent for Gallery {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let gallery = cx.entity();
        let is_looping = self.line_loop.is_looping(cx);
        let looping = Button::new("template-gallery-loop", tr(cx, "hss-gallery-loop"))
            .checked(is_looping)
            .disabled(!self.line_loop.has_video(cx))
            .on_click(move |_, _, cx| {
                gallery.update(cx, |gallery, cx| {
                    match gallery.line_loop.is_looping(cx) {
                        true => gallery.line_loop.stop(cx),
                        false => gallery.line_loop.start(gallery.span_ms, cx),
                    }
                    cx.notify();
                });
            });
        let chosen = self.cards.get(&self.chosen);
        let is_own = chosen.is_some_and(|shown| shown.card.file.is_some());
        let gallery = cx.entity();
        let keep = if is_own {
            Button::new("template-gallery-delete", tr(cx, "hss-gallery-delete-ask")).on_click(
                move |_, window, cx| {
                    gallery.update(cx, |gallery, cx| gallery.ask_to_delete(window, cx));
                },
            )
        } else {
            Button::new("template-gallery-keep", tr(cx, "hss-gallery-save-ask"))
                .disabled(self.name.is_some())
                .on_click(move |_, window, cx| {
                    gallery.update(cx, |gallery, cx| gallery.ask_name(window, cx));
                })
        };
        vec![looping.into_any_element(), keep.into_any_element()]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cancel = tr(cx, "documents-cancel");
        let cancel = plain_button("template-gallery-cancel", cancel, true, cx, |_, _, cx| {
            cx.defer(|cx| close(ID, cx));
        });
        let chosen = self.cards.get(&self.chosen);
        let can_apply = chosen.is_some_and(|shown| shown.card.is_trusted && !shown.card.is_in_use);
        let gallery = cx.entity();
        let apply = tr(cx, "hss-gallery-apply");
        let apply = primary_button(
            "template-gallery-apply",
            apply,
            can_apply && self.name.is_none(),
            cx,
            move |_, _, cx| gallery.update(cx, |gallery, cx| gallery.apply(cx)),
        );
        footer(vec![
            (FooterRole::Reject, cancel.into_any_element()),
            (FooterRole::Accept, apply.into_any_element()),
        ])
    }
}

fn try_lines(id: DocumentId, view: Option<GeneratedView>, cx: &mut App) {
    SlowLinesStore::global(cx).update(cx, |store, cx| store.try_lines(id, view, cx));
    cx.refresh_windows();
}

/// Keeps the tried Lines on the video until the applied templates have made theirs, so that the old ones don't
/// flash up in between.
fn keep_until_made(id: DocumentId, cx: &mut App) {
    let store = GeneratedLinesStore::global(cx);
    let kept: Rc<std::cell::RefCell<Option<Subscription>>> = Rc::default();
    let until = Rc::clone(&kept);
    let changes = cx.subscribe(&store, move |_, event: &GeneratedLinesChanged, cx| {
        let is_making = generated_lines(id, cx).is_some_and(|view| view.is_making());
        if event.document == id && !is_making && until.borrow_mut().take().is_some() {
            try_lines(id, None, cx);
        }
    });
    *kept.borrow_mut() = Some(changes);
}

fn asked_line(args: &Value) -> Option<LineId> {
    args["line"].as_u64().map(LineId)
}

pub(super) fn register(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(COMMAND, |args, window, cx| -> Result<Value, CommandError> {
            let open = open_in(window.as_deref(), cx)?;
            let shell = command_window(window.as_deref(), cx);
            let line = karaoke_line(&open, asked_line(args), cx);
            let opened = line
                .zip(shell)
                .and_then(|(line, shell)| open_gallery(open, line, shell, cx));
            Ok(json!({ "opened": opened.is_some() }))
        });
        reg.set_availability(COMMAND, |cx| {
            editable(cx).map_or_else(
                |unavailable| unavailable,
                |open| {
                    let has_karaoke = karaoke_line(&open, None, cx).is_some();
                    enabled_if(has_karaoke, "hss-gallery-no-karaoke")
                },
            )
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background_save::tests::Desk;
    use gpui::TestAppContext;
    use hikari_shell::{tried_lines, waiting_hss_lua};
    use std::fs;

    const SONG: &str = "HikariSub Source 1

[style Song]
font: 40 Arial

[karaoke kkkkkkkk] 0:01 0:03
style: Song
~ 0 hi
";

    #[gpui::test]
    fn cards_change_only_the_picture_until_one_that_may_run_is_applied(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("template-gallery", cx);
            let file = desk.folder.join("song.hss");
            fs::write(&file, SONG).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            let open = Open::of(id, cx).unwrap();
            let session = open.session.clone();
            let templates = |cx: &App| {
                let binding = HssBinding::of(session.read(cx).document()).unwrap();
                binding.blocks().count()
            };
            let before = templates(cx);

            let line = karaoke_line(&open, None, cx).unwrap();
            let (recipe, span) = recipe_for(&open, line, cx).unwrap();
            let sources = CardSources::of(&recipe.document, &recipe.style, true, cx);
            let shipped = sources.cards().remove(0);
            assert!(code_of(&shipped.set, "Song").is_some());
            let others = Card {
                is_trusted: false,
                ..shipped.clone()
            };
            let stage = Stage::of_window(WindowId(0), (1280, 720), cx);
            let pictures = LinePictures::stills(stage, 240, cx);
            let gallery = cx.new(|cx| Gallery::new(open, recipe, span, WindowId(0), pictures, cx));
            gallery.update(cx, |gallery, cx| {
                let others = gallery.add(others, cx);
                let shipped = gallery.add(shipped, cx);
                gallery.choose(others, cx);
                gallery.apply(cx);
                assert_eq!((templates(cx), tried_lines(id, cx)), (before, None));

                let view = GeneratedView::default();
                *gallery.cards[&shipped].made.lock().unwrap() = Some(view.clone());
                gallery.choose(shipped, cx);
                assert_eq!(tried_lines(id, cx), Some(view));
                assert_eq!(templates(cx), before);

                gallery.apply(cx);
                assert!(templates(cx) > before);
                assert_eq!(waiting_hss_lua(id, cx), None);
            });
            session.update(cx, |session, cx| session.undo(cx));
            assert_eq!(templates(cx), before);
            assert!(!session.read(cx).session().can_undo());
        });
    }
}
