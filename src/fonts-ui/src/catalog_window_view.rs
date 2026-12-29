use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Point, PromptLevel, Render, ScrollHandle, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, Window, accesskit, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_fonts::{LoadAction, LoadChoice, PickerResolution, RenameClash};
use hikari_settings::{
    ClashAction as TierClashAction, ClashChoice, Tier, WindowId, ids, remember_save_tier,
    remembered_save_tier,
};
use hikari_shell::style_preview::StyleSample;
use hikari_shell::{
    AppDialog, ClashAction, ClashReviewSpec, ClashRow, ClashRowResult, DialogContent,
    DialogWindowSpec, FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nHandle,
    LocaleChanged, LocaleDirectionExt as _, LogNoticeRequest, LogSeverity, OpenFileRequest,
    SettingsHandle,
    controls::{
        Button, CheckBox, ControlColours, FieldLook, ScrollBar, TierSaveButton, TierTransfer,
        ToolButton, field_frame, icon_element, rgba, tier_transfer_menu,
    },
    dialog_body, dialog_window_handle, open_clash_review, post_notice, program_direction,
    show_context_menu, show_dialog_window, with_text_menu,
};

use crate::catalog_window::FontCatalogWindowState;
use crate::catalogs::{CatalogLoadCounts, CatalogLoadPreview, FontCatalogsEvent};
use crate::collector_view::{BODY_TEXT_PX, text_tooltip, tr, tr_args, tr_count};
use crate::tiered_catalogs::{CatalogKey, CatalogRow, same_name};
use crate::widgets::{
    NOTE_TEXT_PX, below, body_input, font_preview_style, font_sample, font_sample_preview,
    measured, popup_frame, resolution_note, segmented, small_label, tr_arg,
};

pub const FONT_CATALOGS_DIALOG_ID: &str = "fontCatalogs";
const CLASHES_DIALOG_ID: &str = "fontCatalogClashes";
const SAVE_TIER_LIST: &str = "fontCatalogs";
const NATURAL_WIDTH: f32 = 816.0;

const ROW_HEIGHT: f32 = 28.0;
const FONT_COLUMN: f32 = 170.0;
const CATALOGUES_COLUMN: f32 = 130.0;
const SAMPLE_TEXT_PX: f32 = 15.0;
const PREVIEW_SIDE_MARGIN: u32 = 120;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ShowFonts {
    #[default]
    All,
    InChosen,
    InNone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NamePopover {
    New,
    Rename,
}

/// The Manage font catalogues window over [`FontCatalogWindowState`].
pub struct FontCatalogWindowView {
    state: Entity<FontCatalogWindowState>,
    search: Entity<InputState>,
    name: Entity<InputState>,
    focus: FocusHandle,
    catalogues_focus: FocusHandle,
    close_focus: FocusHandle,
    chosen_row_bounds: Rc<Cell<Bounds<Pixels>>>,
    tier_button_bounds: Rc<Cell<Bounds<Pixels>>>,
    new_button_bounds: Rc<Cell<Bounds<Pixels>>>,
    rename_button_bounds: Rc<Cell<Bounds<Pixels>>>,
    fonts: Vec<String>,
    show: ShowFonts,
    selected: BTreeSet<String>,
    current: Option<usize>,
    popover: Option<NamePopover>,
    renaming: Option<CatalogKey>,
    resolve_request: u64,
    resolution: Option<PickerResolution>,
    catalogues_scroll: ScrollHandle,
    list_scroll: UniformListScrollHandle,
    _subs: Vec<Subscription>,
}

impl FontCatalogWindowView {
    pub fn new(
        state: Entity<FontCatalogWindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr(cx, "fonts-search-fonts")));
        let name =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr(cx, "fonts-catalogue-name")));
        let catalogs = state.read(cx).catalogs().clone();
        catalogs.update(cx, |c, cx| c.scan_fonts_once(cx));
        let fonts = catalogs.read(cx).all_fonts();
        let mut subs = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.select(Some(0), cx);
                }
            }),
            cx.subscribe_in(
                &name,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.commit_name(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe(
                &catalogs,
                |this, catalogs, event: &FontCatalogsEvent, cx| {
                    match event {
                        FontCatalogsEvent::ResolutionReady {
                            request_id,
                            resolution,
                        } if *request_id == this.resolve_request => {
                            this.resolution = Some(resolution.clone());
                        }
                        FontCatalogsEvent::FontsChanged(_) | FontCatalogsEvent::FacesUpdated => {
                            let font = this
                                .current_font(cx)
                                .or_else(|| Some(this.state.read(cx).current_font().to_owned()));
                            this.fonts = catalogs.read(cx).all_fonts();
                            this.select_font(font.as_deref(), cx);
                        }
                        FontCatalogsEvent::CatalogsChanged if this.show != ShowFonts::All => {
                            let font = this.current_font(cx);
                            this.select_font(font.as_deref(), cx);
                        }
                        _ => {}
                    }
                    cx.notify();
                },
            ),
        ];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe_in(&i18n, window, |this, _, _: &LocaleChanged, window, cx| {
                    for (field, text) in [
                        (&this.search, "fonts-search-fonts"),
                        (&this.name, "fonts-catalogue-name"),
                    ] {
                        let text = tr(cx, text);
                        field.update(cx, |field, cx| field.set_placeholder(text, window, cx));
                    }
                    cx.notify();
                }),
            );
        }
        let mut view = Self {
            state,
            search,
            name,
            focus: cx.focus_handle(),
            catalogues_focus: cx.focus_handle().tab_stop(true),
            chosen_row_bounds: Rc::default(),
            tier_button_bounds: Rc::default(),
            new_button_bounds: Rc::default(),
            rename_button_bounds: Rc::default(),
            close_focus: cx.focus_handle().tab_stop(true),
            fonts,
            show: ShowFonts::All,
            selected: BTreeSet::new(),
            current: None,
            popover: None,
            renaming: None,
            resolve_request: 0,
            resolution: None,
            catalogues_scroll: ScrollHandle::new(),
            list_scroll: UniformListScrollHandle::new(),
            _subs: subs,
        };
        let font = view.state.read(cx).current_font().to_owned();
        view.select_font(Some(&font), cx);
        view
    }

    fn chosen(&self, cx: &App) -> Option<CatalogKey> {
        self.state.read(cx).chosen().cloned()
    }

    fn chosen_name(&self, cx: &App) -> String {
        self.chosen(cx).map(|key| key.name).unwrap_or_default()
    }

    /// The chosen catalogue unless the project's copy hides it, which leaves it only to copy or move.
    fn editable(&self, cx: &App) -> Option<CatalogKey> {
        let (_, row) = self.state.read(cx).chosen_row(cx)?;
        (!row.hidden).then_some(row.key)
    }

    fn members(&self, cx: &App) -> BTreeSet<String> {
        let Some(chosen) = self.chosen(cx) else {
            return BTreeSet::new();
        };
        let catalogs = self.state.read(cx).catalogs().read(cx);
        catalogs.fonts_of(&chosen).into_iter().collect()
    }

    fn shown(&self, cx: &App) -> Vec<String> {
        let term = self.search.read(cx).value().trim().to_lowercase();
        let members = self.members(cx);
        let catalogs = self.state.read(cx).catalogs().read(cx);
        self.fonts
            .iter()
            .filter(|f| term.is_empty() || f.to_lowercase().contains(&term))
            .filter(|f| self.show != ShowFonts::InChosen || members.contains(*f))
            .filter(|f| self.show != ShowFonts::InNone || catalogs.catalogs_of(f).is_empty())
            .cloned()
            .collect()
    }

    fn current_font(&self, cx: &App) -> Option<String> {
        self.current.and_then(|at| self.shown(cx).get(at).cloned())
    }

    fn select_font(&mut self, font: Option<&str>, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let row = font
            .filter(|f| !f.is_empty())
            .and_then(|f| {
                shown
                    .iter()
                    .position(|s| s == f)
                    .or_else(|| shown.iter().position(|s| s.eq_ignore_ascii_case(f)))
            })
            .unwrap_or(0);
        self.select(Some(row), cx);
        if self.current == Some(row) {
            self.list_scroll
                .scroll_to_item_strict(row.saturating_sub(2), ScrollStrategy::Top);
        }
    }

    fn select(&mut self, row: Option<usize>, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let row = row.filter(|r| *r < shown.len());
        self.current = row;
        self.selected = row.map(|r| shown[r].clone()).into_iter().collect();
        if let Some(r) = row {
            self.list_scroll
                .scroll_to_item(r.saturating_sub(2), ScrollStrategy::Top);
        }
        self.refresh_preview(cx);
        cx.notify();
    }

    fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        self.resolution = None;
        let Some(font) = self.current_font(cx) else {
            return;
        };
        let catalogs = self.state.read(cx).catalogs().clone();
        let text = catalogs.read(cx).resolved_preview_text();
        self.resolve_request = catalogs.update(cx, |cats, cx| {
            cats.resolve_family(font, true, false, text, cx)
        });
    }

    fn click_row(&mut self, row: usize, event: &ClickEvent, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let Some(font) = shown.get(row).cloned() else {
            return;
        };
        let modifiers = event.modifiers();
        if modifiers.control || modifiers.platform {
            if !self.selected.remove(&font) {
                self.selected.insert(font);
            }
            self.current = Some(row);
        } else if modifiers.shift
            && let Some(anchor) = self.current
        {
            self.selected = shown[row.min(anchor)..=row.max(anchor)]
                .iter()
                .cloned()
                .collect();
        } else {
            self.select(Some(row), cx);
            return;
        }
        self.refresh_preview(cx);
        cx.notify();
    }

    fn set_membership(&mut self, names: Vec<String>, add: bool, cx: &mut Context<Self>) {
        if let Some(chosen) = self.editable(cx) {
            self.state
                .update(cx, |st, cx| st.set_fonts(&chosen, &names, add, cx));
        }
    }

    fn toggle_selected(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let names: Vec<String> = shown
            .iter()
            .filter(|f| self.selected.contains(*f))
            .cloned()
            .collect();
        let Some(first) = names.first().cloned() else {
            return;
        };
        let lead = self
            .current_font(cx)
            .filter(|f| self.selected.contains(f))
            .unwrap_or(first);
        let add = !self.members(cx).contains(&lead);
        self.set_membership(names, add, cx);
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.shown(cx).len();
        if count == 0 {
            return;
        }
        let row = self
            .current
            .map_or(0, |r| r.saturating_add_signed(by).min(count - 1));
        self.select(Some(row), cx);
    }

    fn choose(&mut self, key: CatalogKey, cx: &mut Context<Self>) {
        self.change_chosen(cx, |st, cx| st.choose(key, cx));
    }

    fn step_catalogue(&mut self, by: isize, cx: &mut Context<Self>) {
        self.change_chosen(cx, |st, cx| st.step(by, cx));
    }

    fn change_chosen(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut FontCatalogWindowState, &mut Context<FontCatalogWindowState>),
    ) {
        let font = self.current_font(cx);
        self.state.update(cx, change);
        if self.show == ShowFonts::InChosen {
            self.select_font(font.as_deref(), cx);
        }
    }

    /// The catalogue in use that already has the name typed in the popover.
    fn existing_name(&self, name: &str, cx: &App) -> Option<String> {
        let catalogs = self.state.read(cx).catalogs().read(cx);
        let existing = catalogs.catalogs().find_no_case(name)?.name.clone();
        let own = self.renaming.as_ref().map(|key| key.name.as_str());
        (own != Some(existing.as_str())).then_some(existing)
    }

    fn name_problem(&self, cx: &App) -> String {
        let text = self.name.read(cx).value().trim().to_owned();
        let renaming = self.popover == Some(NamePopover::Rename);
        if text.is_empty() {
            return if renaming {
                tr(cx, "fonts-enter-a-name-for-the")
            } else {
                String::new()
            };
        }
        match self.existing_name(&text, cx) {
            Some(existing) if !renaming => tr_arg(cx, "fonts-already-exists", &existing),
            _ => String::new(),
        }
    }

    fn open_name_popover(
        &mut self,
        popover: NamePopover,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popover == Some(popover) {
            self.popover = None;
            cx.notify();
            return;
        }
        self.renaming = match popover {
            NamePopover::Rename => self.editable(cx),
            NamePopover::New => None,
        };
        let text = self
            .renaming
            .as_ref()
            .map(|key| key.name.clone())
            .unwrap_or_default();
        self.popover = Some(popover);
        self.name.update(cx, |s, cx| s.set_value(text, window, cx));
        cx.notify();
    }

    fn show_name_popover(
        &mut self,
        popover: NamePopover,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_name_popover(popover, window, cx);
        if self.popover.is_some() {
            self.name.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    /// The tier "New catalogue" saves in: the one saved in last while a project is open.
    fn save_tier(&self, cx: &App) -> Tier {
        if !self.state.read(cx).catalogs().read(cx).has_project() {
            return Tier::Mine;
        }
        cx.try_global::<SettingsHandle>()
            .and_then(|settings| {
                let rows = settings
                    .0
                    .read(cx)
                    .list(ids::WORKSPACE_SAVE_TIERS, WindowId(0));
                remembered_save_tier(&rows, SAVE_TIER_LIST)
            })
            .unwrap_or(Tier::Project)
    }

    fn commit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popover) = self.popover else {
            return;
        };
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() || !self.name_problem(cx).is_empty() {
            return;
        }
        self.popover = None;
        match popover {
            NamePopover::New => {
                let tier = self.save_tier(cx);
                self.state
                    .update(cx, |st, cx| st.create_catalog(&name, tier, cx));
            }
            NamePopover::Rename => self.rename(name, window, cx),
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn rename(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = self.renaming.clone().filter(|key| key.name != name) else {
            return;
        };
        let Some(existing) = self.existing_name(&name, cx) else {
            self.state.update(cx, |st, cx| {
                st.rename_catalog(&old, &name, RenameClash::Cancel, cx)
            });
            return;
        };
        let text = tr_arg(cx, "fonts-a-catalogue-named-already-exists", &existing);
        let detail = tr_args(
            cx,
            "fonts-merge-adds-the-fonts-of",
            &[("arg1", old.name.clone()), ("arg2", existing.clone())],
        );
        let answers = [
            tr(cx, "fonts-replace"),
            tr(cx, "fonts-merge"),
            tr(cx, "fonts-cancel"),
        ];
        let answers: Vec<&str> = answers.iter().map(String::as_str).collect();
        let reply = window.prompt(PromptLevel::Warning, &text, Some(&detail), &answers, cx);
        let state = self.state.clone();
        cx.spawn(async move |_, cx| {
            let clash = match reply.await {
                Ok(0) => RenameClash::Replace,
                Ok(1) => RenameClash::Merge,
                _ => return,
            };
            state.update(cx, |st, cx| st.rename_catalog(&old, &existing, clash, cx));
        })
        .detach();
    }

    fn open_tier_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, row)) = self.state.read(cx).chosen_row(cx) else {
            return;
        };
        let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let view = cx.entity().downgrade();
        let tier = row.key.tier();
        let menu = tier_transfer_menu(tier, true, at, &i18n, cx, move |transfer, window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.transfer(row.key.clone(), transfer, window, cx);
            });
        });
        show_context_menu(window, cx, menu);
    }

    fn transfer(
        &mut self,
        key: CatalogKey,
        transfer: TierTransfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clash = self.state.read(cx).catalogs().read(cx).catalog_clash(&key);
        let Some(clash) = clash else {
            self.state.update(cx, |st, cx| {
                st.transfer_catalog(&key, &ClashChoice::default(), transfer, cx)
            });
            return;
        };
        let (title, accept) = match transfer {
            TierTransfer::Copy => ("fonts-copy-font-catalogue", "fonts-copy"),
            TierTransfer::Move => ("fonts-move-font-catalogue", "fonts-move"),
        };
        let text = match key.tier() {
            Tier::Mine => "fonts-the-project-already-has-a",
            Tier::Project => "fonts-you-already-have-a-catalogue",
        };
        let mut spec = ClashReviewSpec::new(
            CLASHES_DIALOG_ID,
            tr(cx, title),
            tr_arg(cx, text, &clash.name),
            vec![ClashRow {
                name: clash.name.into(),
                suggestion: clash.suggestion.into(),
                ..ClashRow::default()
            }],
        );
        let accept = SharedString::from(tr(cx, accept));
        spec.accept_text = Some(Rc::new(move |_| accept.clone()));
        spec.name_heading = Some(tr(cx, "fonts-catalogue").into());
        spec.allow_commas = true;
        let catalogs = self.state.read(cx).catalogs().clone();
        let from = key.tier();
        spec.name_taken = Some(Rc::new(move |name, _, cx| {
            catalogs
                .read(cx)
                .catalog_rows()
                .iter()
                .any(|row| row.key.tier() != from && same_name(&row.key.name, name))
        }));
        let state = self.state.clone();
        review(spec, window, cx, move |results, _, cx| {
            let Some(result) = results.into_iter().next() else {
                return;
            };
            let choice = ClashChoice {
                action: match result.action {
                    ClashAction::Replace => TierClashAction::Replace,
                    ClashAction::Rename => TierClashAction::Rename,
                    ClashAction::Skip | ClashAction::Merge => TierClashAction::Skip,
                },
                new_name: result.new_name,
            };
            state.update(cx, |st, cx| {
                st.transfer_catalog(&key, &choice, transfer, cx)
            });
        });
    }

    fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.editable(cx) else {
            return;
        };
        let empty = self.members(cx).is_empty();
        let text = tr_arg(cx, "fonts-delete-the-catalogue", &key.name);
        let detail = tr(
            cx,
            if empty {
                "fonts-it-holds-no-fonts"
            } else {
                "fonts-its-fonts-stay-installed-and"
            },
        );
        let answers = [tr(cx, "fonts-delete"), tr(cx, "fonts-cancel")];
        let answers: Vec<&str> = answers.iter().map(String::as_str).collect();
        let reply = window.prompt(PromptLevel::Warning, &text, Some(&detail), &answers, cx);
        let state = self.state.clone();
        cx.spawn(async move |_, cx| {
            if let Ok(0) = reply.await {
                state.update(cx, |st, cx| st.delete_catalog(&key, cx));
            }
        })
        .detach();
    }

    fn load_file(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(backend) = cx
            .try_global::<FileDialogService>()
            .map(|service| service.backend().clone())
        else {
            return;
        };
        let title = "fonts-choose-font-catalogue-file";
        let request = OpenFileRequest {
            role: FileDialogRole::Custom("fontCatalog"),
            prompt_ftl: title.into(),
            filters: vec![FileFilter::new(
                "fonts-font-catalogue-files",
                ["toml", "txt"],
            )],
            multiple: false,
            initial_dir: None,
        };
        let (state, window) = (self.state.clone(), window.window_handle());
        backend.open_files(
            request,
            PathBuf::new(),
            tr(cx, title).into(),
            cx,
            Box::new(move |outcome, cx| {
                let FileDialogOutcome::Selected(paths) = outcome else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let _ = window.update(cx, |_, window, cx| {
                    load_catalogue_file(&state, &path, window, cx);
                });
            }),
        );
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                if self.popover.take().is_some() {
                    cx.notify();
                } else {
                    close_catalogs(cx);
                }
            }
            "enter" if self.popover.is_some() => cx.stop_propagation(),
            "up" | "down" if self.catalogues_focus.is_focused(window) => {
                let by = if event.keystroke.key == "up" { -1 } else { 1 };
                self.step_catalogue(by, cx);
            }
            key @ ("menu" | "f10")
                if self.catalogues_focus.is_focused(window)
                    && (key == "menu" || event.keystroke.modifiers.shift)
                    && self.state.read(cx).catalogs().read(cx).has_project() =>
            {
                let at = self.chosen_row_bounds.get().bottom_left();
                self.open_tier_menu(at, window, cx);
            }
            "up" | "down" | "space" if !self.focus.is_focused(window) => {}
            "up" => self.step(-1, cx),
            "down" => self.step(1, cx),
            "space" => self.toggle_selected(cx),
            _ => {}
        }
    }
}

fn load_catalogue_file(
    state: &Entity<FontCatalogWindowState>,
    path: &std::path::Path,
    window: &mut Window,
    cx: &mut App,
) {
    let catalogs = state.read(cx).catalogs().clone();
    let Some(preview) = catalogs.read(cx).preview_load_file(path) else {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let notice = LogNoticeRequest::new(
            LogSeverity::Warning,
            tr(cx, "fonts-load-font-catalogues"),
            tr(cx, "fonts-the-file-holds-no-font"),
        );
        post_notice(cx, notice.details(file));
        return;
    };
    let apply = move |preview: &CatalogLoadPreview, results: Vec<ClashRowResult>, cx: &mut App| {
        let choices: HashMap<String, LoadChoice> = results
            .into_iter()
            .map(|result| {
                let action = match result.action {
                    ClashAction::Merge => LoadAction::Merge,
                    ClashAction::Replace => LoadAction::Replace,
                    ClashAction::Rename => LoadAction::Rename,
                    ClashAction::Skip => LoadAction::Skip,
                };
                let new_name = result.new_name;
                (result.name.to_string(), LoadChoice { action, new_name })
            })
            .collect();
        let counts = catalogs.update(cx, |cats, cx| {
            cats.apply_load_preview(preview, &choices, cx)
        });
        post_loaded(counts, &preview.file_name, cx);
    };
    if preview.clashes.is_empty() {
        apply(&preview, Vec::new(), cx);
        return;
    }
    let spec = load_review(state, &preview, cx);
    review(spec, window, cx, move |results, _, cx| {
        apply(&preview, results, cx);
    });
}

fn load_review(
    state: &Entity<FontCatalogWindowState>,
    preview: &CatalogLoadPreview,
    cx: &App,
) -> ClashReviewSpec {
    let mut taken = state.read(cx).catalogs().read(cx).catalog_names();
    taken.extend(preview.parsed.iter().map(|c| c.name.clone()));
    let is_taken = move |name: &str| taken.iter().any(|t| same_name(t, name));
    let rows = preview.clashes.iter().map(|clash| {
        let here = ("arg1", clash.local_count.to_string());
        let difference = if clash.new_in_file_count > 0 {
            let new = ("arg2", clash.new_in_file_count.to_string());
            tr_args(cx, "fonts-here-new", &[here, new])
        } else {
            let there = ("arg2", clash.file_count.to_string());
            tr_args(cx, "fonts-here-in-the-file", &[here, there])
        };
        let suggestion = (2usize..)
            .map(|n| {
                let parts = [("arg1", clash.name.clone()), ("arg2", n.to_string())];
                tr_args(cx, "fonts-text", &parts)
            })
            .find(|name| !is_taken(name));
        ClashRow {
            name: clash.name.clone().into(),
            occurrence: 0,
            difference: difference.into(),
            suggestion: suggestion.unwrap_or_default().into(),
        }
    });
    let rows: Vec<ClashRow> = rows.collect();
    let total = preview.parsed.len();
    let text = tr_args(
        cx,
        "fonts-of-catalogues-in-already-exist",
        &[
            ("arg1", rows.len().to_string()),
            ("arg2", total.to_string()),
            ("arg3", preview.file_name.clone()),
        ],
    );
    let added = total - rows.len() - preview.identical;
    let details = [
        (added > 0).then(|| tr(cx, "fonts-the-file-s-new-catalogues")),
        (preview.identical > 0).then(|| tr(cx, "fonts-those-with-the-same-fonts")),
    ];
    let title = tr(cx, "fonts-load-font-catalogues");
    let mut spec = ClashReviewSpec::new(CLASHES_DIALOG_ID, title, text, rows);
    spec.detail = details
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
        .into();
    spec.added = added;
    spec.action = ClashAction::Merge;
    spec.can_merge = true;
    spec.allow_commas = true;
    spec.name_heading = Some(tr(cx, "fonts-catalogue").into());
    spec.difference_heading = Some(tr(cx, "fonts-fonts-fd226a15").into());
    spec.name_taken = Some(Rc::new(move |name, others, _| {
        is_taken(name) || others.iter().any(|other| same_name(other, name))
    }));
    let accept: Vec<SharedString> = (0..=total)
        .map(|count| match count {
            1 => tr(cx, "fonts-load-1-catalogue").into(),
            _ => tr_count(cx, "fonts-load-catalogues", count).into(),
        })
        .collect();
    spec.accept_text = Some(Rc::new(move |count| {
        accept.get(count).cloned().unwrap_or_default()
    }));
    spec
}

fn post_loaded(counts: CatalogLoadCounts, file: &str, cx: &mut App) {
    let total = counts.total();
    if total == 0 {
        return;
    }
    let parts: Vec<String> = [
        ("fonts-new", counts.added),
        ("fonts-merged", counts.merged),
        ("fonts-replaced", counts.replaced),
        ("fonts-renamed", counts.renamed),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(id, count)| tr_count(cx, id, count))
    .collect();
    let text = if total == 1 {
        tr(cx, "fonts-loaded-1-font-catalogue")
    } else {
        tr_count(cx, "fonts-loaded-font-catalogues", total)
    };
    let from = [("arg1", file.to_owned()), ("arg2", parts.join(", "))];
    let title = tr(cx, "fonts-load-font-catalogues");
    let notice = LogNoticeRequest::new(LogSeverity::Info, title, text).details(tr_args(
        cx,
        "fonts-from-528d9dbc",
        &from,
    ));
    post_notice(cx, notice);
}

/// Asks about each clash; `done` gets the answers unless the user cancelled.
fn review(
    spec: ClashReviewSpec,
    window: &mut Window,
    cx: &mut App,
    done: impl FnOnce(Vec<ClashRowResult>, &mut Window, &mut App) + 'static,
) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    open_clash_review(spec, i18n, window, cx, move |results, window, cx| {
        if let Some(results) = results {
            done(results, window, cx);
        }
    });
}

fn remember_tier(tier: Tier, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    settings.update(cx, |settings, cx| {
        let rows = settings.list(ids::WORKSPACE_SAVE_TIERS, WindowId(0));
        let rows = remember_save_tier(rows, SAVE_TIER_LIST, tier);
        let _ = settings.set(ids::WORKSPACE_SAVE_TIERS, rows, cx);
    });
}

impl FontCatalogWindowView {
    fn render_catalogues(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let chosen = self.chosen(cx);
        let editable = self.editable(cx).is_some();
        let hidden = chosen.is_some() && !editable;
        let catalogs = self.state.read(cx).catalogs().read(cx);
        let has_project = catalogs.has_project();
        let rows = catalogs.catalog_rows();
        let tool = |id: &'static str, icon: &'static str, tip: &str, enabled: bool, cx: &App| {
            ToolButton::new(id, icon, tr(cx, tip)).disabled(!enabled)
        };
        let name_popover = self
            .popover
            .map(|p| self.render_name_popover(p, window, cx));
        let (new_popover, rename_popover) = match self.popover {
            Some(NamePopover::New) => (name_popover, None),
            Some(NamePopover::Rename) => (None, name_popover),
            None => (None, None),
        };
        let toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(measured(
                &self.new_button_bounds,
                below(
                    tool(
                        "font-catalog-new",
                        "add",
                        "fonts-new-catalogue-484b1163",
                        true,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show_name_popover(NamePopover::New, window, cx)
                    }))
                    .into_any_element(),
                    new_popover,
                ),
            ))
            .child(measured(
                &self.rename_button_bounds,
                below(
                    tool(
                        "font-catalog-rename",
                        "edit",
                        "fonts-rename-7b95d5f7",
                        editable,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show_name_popover(NamePopover::Rename, window, cx)
                    }))
                    .into_any_element(),
                    rename_popover,
                ),
            ))
            .child(
                tool(
                    "font-catalog-delete",
                    "delete",
                    "fonts-delete",
                    editable,
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| this.ask_delete(window, cx))),
            )
            .children(has_project.then(|| {
                measured(
                    &self.tier_button_bounds,
                    div().child(
                        tool(
                            "font-catalog-tiers",
                            "panel-menu",
                            "fonts-more-options",
                            chosen.is_some(),
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            let at = this.tier_button_bounds.get().bottom_left();
                            this.open_tier_menu(at, window, cx);
                        })),
                    ),
                )
            }))
            .child(div().mx(px(4.0)).w(px(1.0)).h(px(18.0)).bg(rgba(c.line)))
            .child(
                tool(
                    "font-catalog-load",
                    "import",
                    "fonts-load-from-a-file",
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| this.load_file(window, cx))),
            )
            .child(
                tool(
                    "font-catalog-from-subtitles",
                    "fonts-from-subtitles",
                    "fonts-add-fonts-from-subtitles-970d76e0",
                    !hidden,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let chosen = this.chosen_name(cx);
                    let view = cx.entity().downgrade();
                    crate::from_subtitles_view::open_fonts_from_subtitles_then(
                        chosen,
                        Some(Rc::new(move |name: String, cx: &mut App| {
                            let _ = view.update(cx, |this, cx| {
                                let catalogs = this.state.read(cx).catalogs().read(cx);
                                if let Some(key) = catalogs.catalog_key(&name) {
                                    this.choose(key, cx);
                                }
                            });
                        })),
                        cx,
                    );
                })),
            );
        let mut list = div()
            .id("font-catalog-catalogues")
            .track_focus(&self.catalogues_focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .track_scroll(&self.catalogues_scroll)
            .overflow_y_scroll();
        if rows.is_empty() {
            list = list.child(
                div()
                    .p(px(10.0))
                    .text_color(rgba(c.muted))
                    .child(tr(cx, "fonts-no-catalogues-yet")),
            );
        }
        let mut group = None;
        for (index, row) in rows.into_iter().enumerate() {
            let tier = row.key.tier();
            if has_project && group.replace(tier) != Some(tier) {
                let heading = match tier {
                    Tier::Project => "fonts-this-project",
                    Tier::Mine => "fonts-yours",
                };
                list = list.child(
                    div()
                        .flex_shrink_0()
                        .pl(px(8.0))
                        .pt(px(6.0))
                        .pb(px(2.0))
                        .child(small_label(tr(cx, heading), rgba(c.muted))),
                );
            }
            let on = chosen.as_ref() == Some(&row.key);
            let element = self.render_catalogue_row(index, row, on, has_project, &c, cx);
            list = list.child(if on {
                measured(&self.chosen_row_bounds, div().child(element))
                    .flex_shrink_0()
                    .into_any_element()
            } else {
                element
            });
        }
        div()
            .w(px(200.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(small_label(tr(cx, "fonts-catalogues"), rgba(c.muted)))
            .child(toolbar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(120.0))
                    .flex()
                    .flex_col()
                    .p(px(1.0))
                    .bg(rgba(c.field))
                    .border_1()
                    .border_color(rgba(c.line))
                    .child(list)
                    .child(
                        ScrollBar::vertical("font-catalog-catalogues-bar", &self.catalogues_scroll)
                            .at_edge(),
                    ),
            )
            .when(hidden, |el| {
                el.child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "fonts-hidden-by-the-project-s-122192d4")),
                )
            })
            .into_any_element()
    }

    fn render_catalogue_row(
        &self,
        index: usize,
        row: CatalogRow,
        on: bool,
        has_project: bool,
        c: &ControlColours,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let raised = c.raised;
        let name = if row.hidden {
            tr_arg(cx, "fonts-hidden-by-the-project-s-bf5db5f2", &row.key.name)
        } else {
            row.key.name.clone()
        };
        let (left, right) = (row.key.clone(), row.key.clone());
        div()
            .id(("font-catalog-catalogue", index))
            .role(accesskit::Role::ListItem)
            .aria_label(name)
            .relative()
            .h(px(ROW_HEIGHT))
            .flex_shrink_0()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .when(on, |el| {
                el.bg(rgba(c.select)).child(
                    div()
                        .absolute()
                        .end_for(dir.flipped(), px(0.0))
                        .top_0()
                        .w(px(3.0))
                        .h_full()
                        .bg(rgba(c.accent)),
                )
            })
            .when(!on, |el| el.hover(move |s| s.bg(rgba(raised))))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.catalogues_focus, cx);
                this.choose(left.clone(), cx);
            }))
            .when(has_project, |el| {
                el.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.catalogues_focus, cx);
                        this.choose(right.clone(), cx);
                        this.open_tier_menu(event.position, window, cx);
                    }),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(row.hidden, |el| el.text_color(rgba(c.muted)))
                    .when(on, |el| el.font_weight(FontWeight::SEMIBOLD))
                    .child(row.key.name),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(NOTE_TEXT_PX))
                    .text_color(rgba(c.muted))
                    .child(row.fonts.to_string()),
            )
            .into_any_element()
    }

    fn render_name_popover(
        &self,
        popover: NamePopover,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let danger = rgba(c.danger);
        let problem = self.name_problem(cx);
        let text = self.name.read(cx).value().trim().to_owned();
        let renaming = self.renaming.as_ref().map_or("", |key| key.name.as_str());
        let (title, accept) = match popover {
            NamePopover::New => (
                tr(cx, "fonts-new-catalogue-484b1163"),
                tr(cx, "fonts-create"),
            ),
            NamePopover::Rename => (
                tr_arg(cx, "fonts-rename-2a673de3", renaming),
                tr(cx, "fonts-rename-7b95d5f7"),
            ),
        };
        let enabled = problem.is_empty() && (popover == NamePopover::Rename || !text.is_empty());
        let focused = self.name.read(cx).focus_handle(cx).is_focused(window);
        let i18n = cx.try_global::<I18nHandle>().map(|h| h.0.clone());
        let accept = match (popover, i18n) {
            (NamePopover::New, Some(i18n)) => {
                let catalogs = self.state.read(cx).catalogs().read(cx);
                let (tier, has_project) = (self.save_tier(cx), catalogs.has_project());
                TierSaveButton::new("font-catalog-new-save", &i18n, accept, tier, has_project)
                    .disabled(!enabled)
                    .on_save({
                        let view = cx.entity().downgrade();
                        move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| this.commit_name(window, cx));
                        }
                    })
                    .on_tier_change({
                        let view = cx.entity().downgrade();
                        move |tier, _, cx| {
                            remember_tier(tier, cx);
                            let _ = view.update(cx, |_, cx| cx.notify());
                        }
                    })
                    .into_any_element()
            }
            _ => Button::new("font-catalog-name-accept", accept)
                .primary()
                .disabled(!enabled)
                .on_click(cx.listener(|this, _, window, cx| this.commit_name(window, cx)))
                .into_any_element(),
        };
        popup_frame("font-catalog-name-popover", cx)
            .w(px(264.0))
            .p(px(12.0))
            .gap(px(8.0))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(
                with_text_menu(
                    field_frame(
                        FieldLook {
                            editing: focused,
                            ..FieldLook::default()
                        },
                        &c,
                    ),
                    &self.name,
                    window,
                    cx,
                )
                .w(px(240.0))
                .px(px(4.0))
                .child(body_input(&self.name, cx)),
            )
            .when(!problem.is_empty(), |el| {
                el.child(div().w(px(240.0)).text_color(danger).child(problem))
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(accept)
                    .child(
                        Button::new("font-catalog-name-cancel", tr(cx, "fonts-cancel")).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.popover = None;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .text_color(rgba(c.text))
            .into_any_element()
    }

    fn render_fonts(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let chosen = self.chosen_name(cx);
        let can_toggle = self.editable(cx).is_some();
        let shown = Rc::new(self.shown(cx));
        let members = Rc::new(self.members(cx));
        let selected = Rc::new(self.selected.clone());
        let current = self.current;
        let catalogs = self.state.read(cx).catalogs().clone();
        let sample = catalogs.read(cx).resolved_preview_text();
        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let search_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                with_text_menu(
                    field_frame(
                        FieldLook {
                            editing: search_focused,
                            ..FieldLook::default()
                        },
                        &c,
                    ),
                    &self.search,
                    window,
                    cx,
                )
                .flex_1()
                .pl(px(28.0))
                .child(div().absolute().left(px(7.0)).top(px(4.0)).when_some(
                    icon_element("search", 14.0, c.muted, false, window, cx),
                    |el, i| el.child(i),
                ))
                .child(body_input(&self.search, cx)),
            )
            .child(
                ToolButton::new(
                    "font-catalog-refresh",
                    "refresh",
                    tr(cx, "fonts-refresh-fonts"),
                )
                .tip(tr(cx, "fonts-refresh-fonts-reads-the-installed"))
                .on_click(cx.listener(|this, _, _, cx| {
                    let font = this.current_font(cx);
                    let catalogs = this.state.read(cx).catalogs().clone();
                    catalogs.update(cx, |cats, cx| cats.refresh_fonts(cx));
                    this.fonts = catalogs.read(cx).all_fonts();
                    this.select_font(font.as_deref(), cx);
                })),
            );
        let in_label = if chosen.is_empty() {
            tr(cx, "fonts-in-the-catalogue")
        } else {
            tr_arg(cx, "fonts-in-13314509", &chosen)
        };
        let labels = [
            (tr(cx, "fonts-all-fonts"), true),
            (in_label, !chosen.is_empty()),
            (tr(cx, "fonts-not-in-a-catalogue"), true),
        ];
        let widest = labels
            .iter()
            .map(|(l, _)| l.chars().count())
            .max()
            .unwrap_or(0) as f32;
        let view = cx.entity().downgrade();
        let show_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(div().text_color(rgba(c.muted)).child(tr(cx, "fonts-show")))
            .child(segmented(
                "font-catalog-show",
                &labels,
                self.show as usize,
                Some(widest * 7.0 + 24.0),
                Rc::new(move |index: usize, _: &mut Window, cx: &mut App| {
                    let _ = view.update(cx, |this, cx| {
                        this.show = match index {
                            1 => ShowFonts::InChosen,
                            2 => ShowFonts::InNone,
                            _ => ShowFonts::All,
                        };
                        this.select(Some(0), cx);
                    });
                }),
                cx,
            ));
        let dir = program_direction(cx);
        let header = div()
            .h(px(26.0))
            .flex_shrink_0()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(10.0))
            .ps_for(dir, px(10.0))
            .bg(rgba(c.raised))
            .border_b_1()
            .border_color(rgba(c.line))
            .text_size(px(NOTE_TEXT_PX))
            .text_color(rgba(c.muted))
            .child(div().w(px(20.0)).flex_shrink_0())
            .child(
                div()
                    .w(px(FONT_COLUMN))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .truncate()
                    .child(tr(cx, "fonts-font-8a5b4a2e")),
            )
            .child(
                div()
                    .w(px(CATALOGUES_COLUMN))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .truncate()
                    .child(tr(cx, "fonts-catalogues")),
            )
            .child(
                div()
                    .id("font-catalog-sample-heading")
                    .flex_1()
                    .tooltip(text_tooltip(tr(cx, "fonts-drawn-by-hikarisub-not-by")))
                    .child(tr(cx, "fonts-sample")),
            );
        let count = shown.len();
        let catalogue = chosen.clone();
        let rows = uniform_list(
            "font-catalog-list",
            count,
            cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                let c = ControlColours::active(cx);
                let view = cx.entity().downgrade();
                let catalogs = catalogs.read(cx);
                range
                    .map(|index| {
                        let font = shown[index].clone();
                        let is_selected = selected.contains(&font);
                        let member = members.contains(&font);
                        let from_video = catalogs.is_from_video(&font);
                        let held = catalogs.catalogs_of(&font);
                        let held = if held.is_empty() {
                            "—".to_owned()
                        } else {
                            held.join(", ")
                        };
                        let toggled = font.clone();
                        let member_name = tr_args(
                            cx,
                            "fonts-in-b901f49a",
                            &[("arg1", font.clone()), ("arg2", catalogue.clone())],
                        );
                        div()
                            .id(("font-catalog-row", index))
                            .role(accesskit::Role::ListItem)
                            .aria_label(font.clone())
                            .relative()
                            .w_full()
                            .h(px(ROW_HEIGHT))
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .gap(px(10.0))
                            .ps_for(dir, px(10.0))
                            .cursor_pointer()
                            .when(is_selected, |el| el.bg(rgba(c.select)))
                            .when(is_selected && current == Some(index), |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .end_for(dir.flipped(), px(0.0))
                                        .top_0()
                                        .w(px(3.0))
                                        .h_full()
                                        .bg(rgba(c.accent)),
                                )
                            })
                            .when(!is_selected, |el| el.hover(move |s| s.bg(rgba(c.raised))))
                            .on_click(cx.listener(
                                move |this: &mut FontCatalogWindowView,
                                      event: &ClickEvent,
                                      window,
                                      cx| {
                                    window.focus(&this.focus, cx);
                                    this.click_row(index, event, cx);
                                },
                            ))
                            .child({
                                let view = view.clone();
                                div()
                                    .id(("font-catalog-member", index))
                                    .w(px(20.0))
                                    .flex_shrink_0()
                                    .child(
                                        CheckBox::new(("font-catalog-member-box", index), "")
                                            .aria_label(member_name)
                                            .checked(member)
                                            .disabled(!can_toggle)
                                            .on_toggle(move |checked, _, cx| {
                                                cx.stop_propagation();
                                                let _ = view.update(cx, |this, cx| {
                                                    this.set_membership(
                                                        vec![toggled.clone()],
                                                        checked,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    )
                            })
                            .child(
                                div()
                                    .w(px(FONT_COLUMN))
                                    .flex_shrink_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_row_for(dir)
                                    .items_baseline()
                                    .gap(px(6.0))
                                    .child(div().min_w_0().truncate().child(font.clone()))
                                    .when(from_video, |el| {
                                        el.child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(px(NOTE_TEXT_PX))
                                                .text_color(rgba(c.muted))
                                                .child(tr(cx, "fonts-from-the-video")),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w(px(CATALOGUES_COLUMN))
                                    .flex_shrink_0()
                                    .overflow_hidden()
                                    .truncate()
                                    .text_size(px(NOTE_TEXT_PX))
                                    .text_color(rgba(c.muted))
                                    .child(held),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(SharedString::from(font))
                                    .text_size(px(SAMPLE_TEXT_PX))
                                    .child(sample.clone()),
                            )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.list_scroll)
        .flex_1();
        let mut table = div()
            .id("font-catalog-table")
            .role(accesskit::Role::List)
            .aria_label(tr(cx, "fonts-fonts-fd226a15"))
            .flex_1()
            .min_h(px(200.0))
            .flex()
            .flex_col()
            .p(px(1.0))
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(c.line))
            .child(header);
        table = if count == 0 {
            table.child(
                div()
                    .pl(px(12.0))
                    .pt(px(10.0))
                    .text_color(rgba(c.muted))
                    .child(tr(cx, "fonts-no-fonts-match")),
            )
        } else {
            let list_bar = self.list_scroll.0.borrow().base_handle.clone();
            table.child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(rows)
                    .child(ScrollBar::vertical("font-catalog-list-bar", &list_bar).at_edge()),
            )
        };
        let current_font = self.current_font(cx).unwrap_or_default();
        let preview = if current_font.is_empty() {
            div()
                .h(px(100.0))
                .flex_shrink_0()
                .bg(rgba(c.field))
                .border_1()
                .border_color(rgba(c.line))
                .into_any_element()
        } else {
            let text = self
                .state
                .read(cx)
                .catalogs()
                .read(cx)
                .resolved_preview_text();
            let sample = StyleSample {
                fit_margin: Some(PREVIEW_SIDE_MARGIN),
                ..font_sample(&current_font, &text, font_preview_style())
            };
            font_sample_preview("font-catalog-preview", sample, 100.0, window, cx)
                .into_any_element()
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(search_row)
            .child(show_row)
            .child(table)
            .child(preview)
            .children(resolution_note(self.resolution.as_ref(), window, cx))
            .into_any_element()
    }
}

impl Focusable for FontCatalogWindowView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.popover.is_some() {
            self.name.focus_handle(cx)
        } else {
            self.close_focus.clone()
        }
    }
}

impl Render for FontCatalogWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let body = div()
            .id("font-catalog-window")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .text_color(rgba(c.text))
            .text_size(px(BODY_TEXT_PX))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_key_down(event, window, cx)
            }))
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                let button = match this.popover {
                    Some(NamePopover::New) => &this.new_button_bounds,
                    Some(NamePopover::Rename) => &this.rename_button_bounds,
                    None => return,
                };
                if !button.get().contains(&event.position) {
                    this.popover = None;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .h(px(541.0))
                    .flex_grow_1()
                    .min_h(px(200.0))
                    .flex()
                    .flex_row()
                    .gap(px(16.0))
                    .pt(px(6.0))
                    .child(self.render_catalogues(window, cx))
                    .child(self.render_fonts(window, cx)),
            );
        dialog_body(NATURAL_WIDTH, body)
    }
}

fn close_catalogs(cx: &mut App) {
    if let Some(handle) = dialog_window_handle(FONT_CATALOGS_DIALOG_ID, cx) {
        handle.reject(cx);
    }
}

impl AppDialog for FontCatalogWindowView {
    fn enter(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        close_catalogs(cx);
    }
}

impl DialogContent for FontCatalogWindowView {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let c = ControlColours::active(cx);
        let warning = rgba(c.warning);
        let autosave = self
            .state
            .read(cx)
            .catalogs()
            .read(cx)
            .autosave_state()
            .clone();
        let status = (autosave.failed || !autosave.status.is_empty()).then(|| {
            div()
                .id("font-catalog-status")
                .text_color(if autosave.failed {
                    warning
                } else {
                    rgba(c.muted)
                })
                .tooltip(text_tooltip(tr(
                    cx,
                    "fonts-catalogues-are-saved-automatically-to",
                )))
                .child(tr(
                    cx,
                    if autosave.failed {
                        "fonts-not-saved-the-safety-copy"
                    } else {
                        "fonts-saved"
                    },
                ))
        });
        status
            .into_iter()
            .map(IntoElement::into_any_element)
            .collect()
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            Button::new("font-catalog-close", tr(cx, "fonts-close"))
                .primary()
                .track_focus(&self.close_focus)
                .on_click(|_, _, cx| close_catalogs(cx))
                .into_any_element(),
        ]
    }
}

fn open_window(font: Option<String>, then_new: bool, cx: &mut App) {
    let Some(state) = cx
        .try_global::<crate::FontCatalogWindowHandle>()
        .map(|h| h.0.clone())
    else {
        return;
    };
    state.update(cx, |st, cx| st.open_for(font.unwrap_or_default(), cx));
    if let Some(handle) = dialog_window_handle(FONT_CATALOGS_DIALOG_ID, cx) {
        handle.raise(cx);
        return;
    }
    let mut spec =
        DialogWindowSpec::titled(FONT_CATALOGS_DIALOG_ID, "fonts-manage-font-catalogues");
    spec.resizable = true;
    let closed = state.clone();
    spec.on_reject = Some(Rc::new(move |_, cx| {
        closed.update(cx, |st, cx| st.close(cx));
    }));
    show_dialog_window(
        spec,
        move |window, cx| {
            cx.new(|cx| {
                let mut view = FontCatalogWindowView::new(state.clone(), window, cx);
                if then_new {
                    view.open_name_popover(NamePopover::New, window, cx);
                }
                view
            })
        },
        cx,
    );
}

/// Opens Manage font catalogues with `font` selected, or raises it when already open.
pub fn open_font_catalogs(font: Option<String>, cx: &mut App) {
    open_window(font, false, cx);
}

/// Opens Manage font catalogues on `font` with the New catalogue popover open.
pub fn start_new_font_catalog(font: String, cx: &mut App) {
    open_window(Some(font), true, cx);
}
