use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    PromptLevel, Render, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _,
    px, size, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_fonts::{LoadAction, LoadChoice, PickerResolution};
use hikari_shell::{
    ButtonRole, DialogWindowSpec, I18nHandle, LocaleChanged, ToastHandle, ToastLevel, active_theme,
    check_box, close_dialog_window, colour_to_rgba, control_colours, field_frame,
    open_dialog_window, push_button, themed_icon, tool_button,
};

use crate::catalog_window::FontCatalogWindowState;
use crate::catalogs::FontCatalogsEvent;
use crate::collector_view::{BODY_TEXT_PX, text_tooltip, tr};
use crate::widgets::{
    NOTE_TEXT_PX, below, body_input, font_sample_preview, popup_frame, resolution_note, segmented,
    small_label, tr_arg,
};

pub const FONT_CATALOGS_DIALOG_ID: &str = "fontCatalogs";

const ROW_HEIGHT: f32 = 28.0;
const FONT_COLUMN: f32 = 170.0;
const CATALOGUES_COLUMN: f32 = 130.0;
const SAMPLE_TEXT_PX: f32 = 15.0;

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
    fonts: Vec<String>,
    show: ShowFonts,
    selected: BTreeSet<String>,
    current: Option<usize>,
    popover: Option<NamePopover>,
    renaming: String,
    resolve_request: u64,
    resolution: Option<PickerResolution>,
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
                            let font = this.current_font(cx);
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
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        subs.push(cx.on_release(|this, cx| {
            this.state.update(cx, |st, cx| st.close(cx));
        }));
        let mut view = Self {
            state,
            search,
            name,
            focus: cx.focus_handle(),
            fonts,
            show: ShowFonts::All,
            selected: BTreeSet::new(),
            current: None,
            popover: None,
            renaming: String::new(),
            resolve_request: 0,
            resolution: None,
            list_scroll: UniformListScrollHandle::new(),
            _subs: subs,
        };
        let font = view.state.read(cx).current_font().to_owned();
        view.select_font(Some(&font), cx);
        window.focus(&view.focus, cx);
        view
    }

    fn chosen(&self, cx: &App) -> String {
        self.state
            .read(cx)
            .selected_catalog()
            .unwrap_or_default()
            .to_owned()
    }

    fn members(&self, cx: &App) -> BTreeSet<String> {
        let chosen = self.chosen(cx);
        if chosen.is_empty() {
            return BTreeSet::new();
        }
        let st = self.state.read(cx);
        st.catalogs()
            .read(cx)
            .fonts_in_catalog(&chosen)
            .into_iter()
            .collect()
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
        self.resolve_request =
            catalogs.update(cx, |cats, _| cats.resolve_family(font, false, false, text));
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
        let chosen = self.chosen(cx);
        if chosen.is_empty() || names.is_empty() {
            return;
        }
        self.state.update(cx, |st, cx| {
            for name in &names {
                if add {
                    st.add_font(&chosen, name, cx);
                } else {
                    st.remove_font(&chosen, name, cx);
                }
            }
        });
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

    fn step_catalog(&mut self, by: isize, cx: &mut Context<Self>) {
        let names = self.state.read(cx).catalogs().read(cx).catalog_names();
        if names.is_empty() {
            return;
        }
        let chosen = self.chosen(cx);
        let at = names
            .iter()
            .position(|n| *n == chosen)
            .map_or(0, |at| at.saturating_add_signed(by).min(names.len() - 1));
        self.choose(names[at].clone(), cx);
    }

    fn choose(&mut self, name: String, cx: &mut Context<Self>) {
        self.state
            .update(cx, |st, cx| st.select_catalog(Some(name), cx));
        if self.show == ShowFonts::InChosen {
            let font = self.current_font(cx);
            self.select_font(font.as_deref(), cx);
        }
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
        let existing = self
            .state
            .read(cx)
            .catalogs()
            .read(cx)
            .catalog_names()
            .into_iter()
            .find(|n| n.eq_ignore_ascii_case(&text));
        match existing {
            Some(existing) if !renaming && existing != self.renaming => {
                tr_arg(cx, "fonts-already-exists", &existing)
            }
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
        self.renaming = if popover == NamePopover::Rename {
            self.chosen(cx)
        } else {
            String::new()
        };
        let text = self.renaming.clone();
        self.popover = Some(popover);
        self.name.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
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
                self.state.update(cx, |st, cx| st.create_catalog(&name, cx));
            }
            NamePopover::Rename if name != self.renaming => self.rename(name, window, cx),
            NamePopover::Rename => {}
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn rename(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.renaming.clone();
        let existing = self
            .state
            .read(cx)
            .catalogs()
            .read(cx)
            .catalog_names()
            .into_iter()
            .find(|n| n.eq_ignore_ascii_case(&name) && *n != old);
        let Some(existing) = existing else {
            self.state
                .update(cx, |st, cx| st.rename_catalog(&old, &name, cx));
            return;
        };
        let text = tr_arg(cx, "fonts-a-catalogue-named-already-exists", &existing);
        let detail = crate::collector_view::tr_args(
            cx,
            "fonts-merge-adds-the-fonts-of",
            &[("arg1", old.clone()), ("arg2", existing.clone())],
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
                Ok(0) => hikari_fonts::RenameClash::Replace,
                Ok(1) => hikari_fonts::RenameClash::Merge,
                _ => return,
            };
            let _ = state.update(cx, |st, cx| {
                st.rename_catalog_with_clash(&old, &existing, clash, cx)
            });
        })
        .detach();
    }

    fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.chosen(cx);
        if name.is_empty() {
            return;
        }
        let empty = self
            .state
            .read(cx)
            .catalogs()
            .read(cx)
            .fonts_in_catalog(&name)
            .is_empty();
        let text = tr_arg(cx, "fonts-delete-the-catalogue", &name);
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
                let _ = state.update(cx, |st, cx| st.delete_catalog(&name, cx));
            }
        })
        .detach();
    }

    fn load_file(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let state = self.state.clone();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = cx.update(|cx| load_catalogue_file(&state, &path, cx));
        })
        .detach();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                if self.popover.take().is_some() {
                    cx.notify();
                } else {
                    close_dialog_window(FONT_CATALOGS_DIALOG_ID, window, cx);
                }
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
    cx: &mut App,
) {
    let Some(preview) = state.update(cx, |st, cx| st.begin_load_file(path, cx)) else {
        post_toast(
            ToastLevel::Warning,
            tr(cx, "fonts-the-file-holds-no-font"),
            cx,
        );
        return;
    };
    let choices: HashMap<String, LoadChoice> = preview
        .parsed
        .iter()
        .filter(|c| !preview.identical_catalogs.contains(&c.name))
        .map(|c| {
            (
                c.name.clone(),
                LoadChoice {
                    action: LoadAction::Merge,
                    new_name: String::new(),
                },
            )
        })
        .collect();
    let loaded = state.update(cx, |st, cx| st.apply_pending_load(&choices, cx));
    if loaded > 0 {
        let text = crate::collector_view::tr_count(cx, "fonts-loaded-font-catalogues", loaded);
        post_toast(ToastLevel::Info, text, cx);
    }
}

fn post_toast(level: ToastLevel, text: String, cx: &mut App) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |host, cx| {
            host.push(level, text, Some(Duration::from_secs(5)), cx);
        });
    }
}

impl FontCatalogWindowView {
    fn render_catalogues(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = control_colours(cx);
        let chosen = self.chosen(cx);
        let has_chosen = !chosen.is_empty();
        let catalogs = self.state.read(cx).catalogs().read(cx);
        let rows: Vec<(String, usize)> = catalogs
            .catalog_names()
            .into_iter()
            .map(|n| {
                let size = catalogs.fonts_in_catalog(&n).len();
                (n, size)
            })
            .collect();
        let tool = |id: &'static str, icon: &str, tip: &str, enabled: bool, cx: &App| {
            tool_button(id, icon, false, window, cx)
                .tooltip(text_tooltip(tr(cx, tip)))
                .when(!enabled, |el| el.opacity(0.4).cursor_default())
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
            .child(below(
                tool(
                    "font-catalog-new",
                    "add",
                    "fonts-new-catalogue-484b1163",
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_name_popover(NamePopover::New, window, cx)
                }))
                .into_any_element(),
                new_popover,
                0.0,
            ))
            .child(below(
                tool(
                    "font-catalog-rename",
                    "edit",
                    "fonts-rename-7b95d5f7",
                    has_chosen,
                    cx,
                )
                .when(has_chosen, |el| {
                    el.on_click(cx.listener(|this, _, window, cx| {
                        this.open_name_popover(NamePopover::Rename, window, cx)
                    }))
                })
                .into_any_element(),
                rename_popover,
                0.0,
            ))
            .child(
                tool(
                    "font-catalog-delete",
                    "delete",
                    "fonts-delete",
                    has_chosen,
                    cx,
                )
                .when(has_chosen, |el| {
                    el.on_click(cx.listener(|this, _, window, cx| this.ask_delete(window, cx)))
                }),
            )
            .child(div().mx(px(4.0)).w(px(1.0)).h(px(18.0)).bg(c.line))
            .child(
                tool(
                    "font-catalog-load",
                    "import",
                    "fonts-load-from-a-file",
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.load_file(cx))),
            )
            .child(
                tool(
                    "font-catalog-from-subtitles",
                    "fonts-from-subtitles",
                    "fonts-add-fonts-from-subtitles-970d76e0",
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let chosen = this.chosen(cx);
                    let view = cx.entity().downgrade();
                    crate::from_subtitles_view::open_fonts_from_subtitles_then(
                        chosen,
                        Some(Rc::new(move |name: String, cx: &mut App| {
                            let _ = view.update(cx, |this, cx| this.choose(name, cx));
                        })),
                        cx,
                    );
                })),
            );
        let mut list = div()
            .id("font-catalog-catalogues")
            .flex_1()
            .min_h(px(120.0))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .p(px(1.0))
            .bg(c.field)
            .border_1()
            .border_color(c.line);
        if rows.is_empty() {
            list = list.child(
                div()
                    .p(px(10.0))
                    .text_color(c.muted)
                    .child(tr(cx, "fonts-no-catalogues-yet")),
            );
        }
        for (index, (name, size)) in rows.into_iter().enumerate() {
            let on = name == chosen;
            let picked = name.clone();
            list = list.child(
                div()
                    .id(("font-catalog-catalogue", index))
                    .relative()
                    .h(px(ROW_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .when(on, |el| {
                        el.bg(c.select).child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .w(px(3.0))
                                .h_full()
                                .bg(c.accent),
                        )
                    })
                    .when(!on, |el| el.hover(move |s| s.bg(c.raised)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.choose(picked.clone(), cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .when(on, |el| el.font_weight(FontWeight::SEMIBOLD))
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(px(NOTE_TEXT_PX))
                            .text_color(c.muted)
                            .child(size.to_string()),
                    ),
            );
        }
        div()
            .w(px(200.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(small_label(tr(cx, "fonts-catalogues"), c.muted))
            .child(toolbar)
            .child(list)
            .into_any_element()
    }

    fn render_name_popover(
        &self,
        popover: NamePopover,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = control_colours(cx);
        let danger = colour_to_rgba(active_theme(cx).roles.danger());
        let problem = self.name_problem(cx);
        let text = self.name.read(cx).value().trim().to_owned();
        let (title, accept) = match popover {
            NamePopover::New => (
                tr(cx, "fonts-new-catalogue-484b1163"),
                tr(cx, "fonts-create"),
            ),
            NamePopover::Rename => (
                tr_arg(cx, "fonts-rename-2a673de3", &self.renaming),
                tr(cx, "fonts-rename-7b95d5f7"),
            ),
        };
        let enabled = problem.is_empty() && (popover == NamePopover::Rename || !text.is_empty());
        let focused = self.name.read(cx).focus_handle(cx).is_focused(window);
        popup_frame("font-catalog-name-popover", cx)
            .w(px(264.0))
            .p(px(12.0))
            .gap(px(8.0))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.popover = None;
                cx.notify();
            }))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(
                field_frame(focused, true, cx)
                    .w(px(240.0))
                    .px(px(4.0))
                    .child(body_input(&self.name)),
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
                    .child(
                        push_button(
                            "font-catalog-name-accept",
                            None,
                            accept,
                            ButtonRole::Primary,
                            enabled,
                            window,
                            cx,
                        )
                        .when(enabled, |el| {
                            el.on_click(
                                cx.listener(|this, _, window, cx| this.commit_name(window, cx)),
                            )
                        }),
                    )
                    .child(
                        push_button(
                            "font-catalog-name-cancel",
                            None,
                            tr(cx, "fonts-cancel"),
                            ButtonRole::Normal,
                            true,
                            window,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.popover = None;
                            cx.notify();
                        })),
                    ),
            )
            .text_color(c.text)
            .into_any_element()
    }

    fn render_fonts(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = control_colours(cx);
        let chosen = self.chosen(cx);
        let shown = Rc::new(self.shown(cx));
        let members = Rc::new(self.members(cx));
        let selected = Rc::new(self.selected.clone());
        let current = self.current;
        let catalogs = self.state.read(cx).catalogs().clone();
        let sample = catalogs.read(cx).resolved_preview_text();
        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let search_row =
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    field_frame(search_focused, true, cx)
                        .flex_1()
                        .pl(px(28.0))
                        .child(div().absolute().left(px(7.0)).top(px(4.0)).when_some(
                            themed_icon("search", 14.0, c.muted, window, cx),
                            |el, i| el.child(i),
                        ))
                        .child(body_input(&self.search)),
                )
                .child(
                    tool_button("font-catalog-refresh", "refresh", false, window, cx)
                        .tooltip(text_tooltip(tr(
                            cx,
                            "fonts-refresh-fonts-reads-the-installed",
                        )))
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
            .child(div().text_color(c.muted).child(tr(cx, "fonts-show")))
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
        let header = div()
            .h(px(26.0))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .pl(px(10.0))
            .bg(c.raised)
            .border_b_1()
            .border_color(c.line)
            .text_size(px(NOTE_TEXT_PX))
            .text_color(c.muted)
            .child(div().w(px(20.0)))
            .child(
                div()
                    .w(px(FONT_COLUMN))
                    .child(tr(cx, "fonts-font-8a5b4a2e")),
            )
            .child(
                div()
                    .w(px(CATALOGUES_COLUMN))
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
        let can_toggle = !chosen.is_empty();
        let rows = uniform_list(
            "font-catalog-list",
            count,
            cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                let c = control_colours(cx);
                let catalogs = catalogs.read(cx);
                range
                    .map(|index| {
                        let font = shown[index].clone();
                        let is_selected = selected.contains(&font);
                        let member = members.contains(&font);
                        let held = catalogs.catalogs_of(&font);
                        let held = if held.is_empty() {
                            "—".to_owned()
                        } else {
                            held.join(", ")
                        };
                        let toggled = font.clone();
                        div()
                            .id(("font-catalog-row", index))
                            .relative()
                            .h(px(ROW_HEIGHT))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .pl(px(10.0))
                            .when(is_selected, |el| el.bg(c.select))
                            .when(is_selected && current == Some(index), |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .w(px(3.0))
                                        .h_full()
                                        .bg(c.accent),
                                )
                            })
                            .when(!is_selected, |el| el.hover(move |s| s.bg(c.raised)))
                            .on_click(cx.listener(
                                move |this: &mut FontCatalogWindowView,
                                      event: &ClickEvent,
                                      window,
                                      cx| {
                                    window.focus(&this.focus, cx);
                                    this.click_row(index, event, cx);
                                },
                            ))
                            .child(
                                div()
                                    .id(("font-catalog-member", index))
                                    .w(px(20.0))
                                    .child(check_box(
                                        ("font-catalog-member-box", index),
                                        member,
                                        can_toggle,
                                        "",
                                        cx,
                                    ))
                                    .when(can_toggle, |el| {
                                        el.on_click(cx.listener(
                                            move |this: &mut FontCatalogWindowView, _, _, cx| {
                                                cx.stop_propagation();
                                                this.set_membership(
                                                    vec![toggled.clone()],
                                                    !member,
                                                    cx,
                                                );
                                            },
                                        ))
                                    }),
                            )
                            .child(div().w(px(FONT_COLUMN)).truncate().child(font.clone()))
                            .child(
                                div()
                                    .w(px(CATALOGUES_COLUMN))
                                    .truncate()
                                    .text_size(px(NOTE_TEXT_PX))
                                    .text_color(c.muted)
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
            .flex_1()
            .min_h(px(200.0))
            .flex()
            .flex_col()
            .p(px(1.0))
            .bg(c.field)
            .border_1()
            .border_color(c.line)
            .child(header);
        table = if count == 0 {
            table.child(
                div()
                    .pl(px(12.0))
                    .pt(px(10.0))
                    .text_color(c.muted)
                    .child(tr(cx, "fonts-no-fonts-match")),
            )
        } else {
            table.child(rows)
        };
        let current_font = self.current_font(cx).unwrap_or_default();
        let preview = if current_font.is_empty() {
            div()
                .h(px(100.0))
                .flex_shrink_0()
                .bg(c.field)
                .border_1()
                .border_color(c.line)
                .into_any_element()
        } else {
            let text = self
                .state
                .read(cx)
                .catalogs()
                .read(cx)
                .resolved_preview_text();
            font_sample_preview(
                "font-catalog-preview",
                &current_font,
                text,
                44.0,
                100.0,
                [false; 4],
                cx,
            )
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
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FontCatalogWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = control_colours(cx);
        let warning = colour_to_rgba(active_theme(cx).roles.warning());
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
                .text_color(if autosave.failed { warning } else { c.muted })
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
        let close = push_button(
            "font-catalog-close",
            None,
            tr(cx, "fonts-close"),
            ButtonRole::Primary,
            true,
            window,
            cx,
        )
        .on_click(|_, window, cx| close_dialog_window(FONT_CATALOGS_DIALOG_ID, window, cx));
        div()
            .id("font-catalog-window")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(colour_to_rgba(active_theme(cx).roles.panel()))
            .text_color(c.text)
            .text_size(px(BODY_TEXT_PX))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_key_down(event, window, cx)
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .gap(px(16.0))
                    .pt(px(30.0))
                    .px(px(24.0))
                    .child(self.render_catalogues(window, cx))
                    .child(self.render_fonts(window, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .p(px(24.0))
                    .children(status)
                    .child(div().flex_1())
                    .child(close),
            )
    }
}

fn open_window(font: Option<String>, then_new: bool, cx: &mut App) {
    let Some(state) = cx
        .try_global::<crate::FontCatalogWindowHandle>()
        .map(|h| h.0.clone())
    else {
        return;
    };
    state.update(cx, |st, cx| st.open_for(font.unwrap_or_default(), None, cx));
    if hikari_shell::raise_dialog_window(FONT_CATALOGS_DIALOG_ID, cx) {
        return;
    }
    let spec = DialogWindowSpec {
        id: FONT_CATALOGS_DIALOG_ID,
        title: tr(cx, "fonts-manage-font-catalogues").into(),
        size: size(px(864.0), px(637.0)),
        minimum: size(px(640.0), px(480.0)),
        modal: false,
        resizable: true,
    };
    open_dialog_window(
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
