use std::path::Path;

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Bounds, ClickEvent, ClipboardItem, Context,
    Entity, FocusHandle, FontWeight, Global, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement as _, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, accesskit, div, point, prelude::FluentBuilder as _,
    px, size,
};
use gpui_component::input::{Escape, InputEvent, InputState, MoveDown};
use hikari_i18n::FluentArgs;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{
    Button, ScrollBar, Segment, SegmentedButtons, TextField, focus_as_tab,
};
use hikari_shell::menu_bar::{LiteralMenuItem, MenuItem};
use hikari_shell::widgets::icon;
use hikari_shell::{
    CommandRegistry, I18nHandle, LocaleDirectionExt as _, SettingsHandle, ShowFocusedContextMenu,
    active_theme, colour_to_rgba, display_shortcut,
};
use hikari_theme::{ThemeMetrics, UiFont, UiFontStyled as _};
use hikari_workspace::{RecentFiles, RecentKind, is_missing_local_file, project_name};
use serde_json::{Value, json};

use super::{
    HEADING, HomeEvent, HomePageView, SMALL, TEXT, direction, opened_text, set_setting, setting,
    tr, tr_with,
};

const OPEN: &str = "home.recent.open";
const SHOW_IN_FOLDER: &str = "home.recent.show_in_folder";
const COPY_PATH: &str = "home.recent.copy_path";
const REMOVE: &str = "home.recent.remove";
const REMOVE_MISSING: &str = "home.recent.remove_missing";

const PROJECTS_TAB: &str = "projects";
const FILES_TAB: &str = "files";

pub(super) struct RecentState {
    files: Vec<RecentRow>,
    projects: Vec<RecentRow>,
    filter: Entity<InputState>,
    filter_hint: String,
    pub(super) list: FocusHandle,
    current: usize,
    keyboard: bool,
    scroll: ScrollHandle,
    presence: Task<()>,
    _subscriptions: [Subscription; 2],
}

impl RecentState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<HomePageView>) -> Self {
        register_recent_commands(cx);
        let filter = cx.new(|cx| InputState::new(window, cx));
        let list = cx.focus_handle().tab_stop(true);
        let subscriptions = [
            cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.recent.current = 0;
                    cx.notify();
                }
            }),
            cx.on_blur(&list, window, |this, _, cx| {
                this.recent.keyboard = false;
                cx.notify();
            }),
        ];
        Self {
            files: stored_rows(false, &[], cx),
            projects: stored_rows(true, &[], cx),
            filter,
            filter_hint: String::new(),
            list,
            current: 0,
            keyboard: false,
            scroll: ScrollHandle::new(),
            presence: Task::ready(()),
            _subscriptions: subscriptions,
        }
    }

    fn rows(&self, projects: bool) -> &[RecentRow] {
        if projects {
            &self.projects
        } else {
            &self.files
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RecentRow {
    path: String,
    name: String,
    folder: String,
    missing: bool,
    opened: Option<i64>,
}

fn kind(projects: bool) -> RecentKind {
    if projects {
        RecentKind::Projects
    } else {
        RecentKind::Subtitles
    }
}

fn load(projects: bool, cx: &App) -> RecentFiles {
    let mut recent = RecentFiles::new();
    if let Some(settings) = cx.try_global::<SettingsHandle>() {
        recent.load_from_hub(settings.0.read(cx).hub(), WindowId(0), kind(projects));
    }
    recent
}

fn is_missing(projects: bool, path: &str, is_remote_drive: fn(char) -> bool) -> bool {
    let exists = |path: &str| {
        if projects {
            Path::new(path).is_dir()
        } else {
            Path::new(path).exists()
        }
    };
    is_missing_local_file(path, exists, is_remote_drive)
}

/// The stored list, with what `known` says about missing paths: no look at the disk.
fn stored_rows(projects: bool, known: &[RecentRow], cx: &App) -> Vec<RecentRow> {
    let recent = load(projects, cx);
    recent
        .entries()
        .iter()
        .map(|path| {
            let p = Path::new(path);
            let name = if projects {
                project_name(p)
            } else {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.clone())
            };
            RecentRow {
                path: path.clone(),
                name,
                folder: p
                    .parent()
                    .filter(|d| !d.as_os_str().is_empty())
                    .map_or_else(|| path.clone(), |d| d.display().to_string()),
                missing: known.iter().any(|row| row.missing && row.path == *path),
                opened: recent.opened(path),
            }
        })
        .collect()
}

fn write(recent: &RecentFiles, projects: bool, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
        return;
    };
    let kind = kind(projects);
    let paths = recent.entries().to_vec();
    let records = recent.opened_records();
    settings.update(cx, |s, cx| {
        let _ = s.set(kind.paths_setting_id(), paths, cx);
        let _ = s.set(kind.opened_setting_id(), records, cx);
    });
}

fn remove(projects: bool, path: &str, cx: &mut App) {
    let mut recent = load(projects, cx);
    if recent.remove(path) {
        write(&recent, projects, cx);
    }
}

fn open(projects: bool, path: &str, window: Option<&mut Window>, cx: &mut App) {
    let (command, args) = if projects {
        ("GLOBAL_OPEN_FOLDER", json!({ "folder": path }))
    } else {
        ("file.open_recent", json!({ "path": path }))
    };
    if let Err(err) = CommandRegistry::dispatch_global(command, &args, window, cx) {
        eprintln!("{command}: {err}");
    }
}

/// The row a Recent context menu was opened on, for the menu's commands.
#[derive(Default)]
struct MenuRow(Option<MenuTarget>);

#[derive(Clone)]
struct MenuTarget {
    projects: bool,
    path: String,
    missing: Vec<String>,
}

impl Global for MenuRow {}

fn register_recent_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() || cx.has_global::<MenuRow>() {
        return;
    }
    cx.set_global(MenuRow::default());
    fn target(cx: &App) -> Option<MenuTarget> {
        cx.try_global::<MenuRow>().and_then(|r| r.0.clone())
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(OPEN, |_, window, cx| {
            if let Some(row) = target(cx) {
                open(row.projects, &row.path, window, cx);
            }
            Ok(Value::Null)
        });
        reg.register_handler(SHOW_IN_FOLDER, |_, _, cx| {
            if let Some(row) = target(cx) {
                cx.reveal_path(Path::new(&row.path));
            }
            Ok(Value::Null)
        });
        reg.register_handler(COPY_PATH, |_, _, cx| {
            if let Some(row) = target(cx) {
                cx.write_to_clipboard(ClipboardItem::new_string(row.path));
            }
            Ok(Value::Null)
        });
        reg.register_handler(REMOVE, |_, _, cx| {
            if let Some(row) = target(cx) {
                remove(row.projects, &row.path, cx);
            }
            Ok(Value::Null)
        });
        reg.register_handler(REMOVE_MISSING, |_, _, cx| {
            if let Some(row) = target(cx) {
                let mut recent = load(row.projects, cx);
                if recent.prune(|path| row.missing.iter().any(|missing| missing == path)) {
                    write(&recent, row.projects, cx);
                }
            }
            Ok(Value::Null)
        });
    });
}

fn recent_menu_items(
    projects: bool,
    row_missing: bool,
    any_missing: bool,
    cx: &App,
) -> Vec<MenuItem> {
    let row = |command: &'static str, label_ftl: &str, icon: &'static str| {
        LiteralMenuItem::new(command, tr(label_ftl, cx)).icon(icon)
    };
    let open_icon = if projects {
        "open-project"
    } else {
        "open-subtitles"
    };
    let remove_missing = if projects {
        "home-remove-missing-folders"
    } else {
        "home-remove-missing-files"
    };
    [
        row(OPEN, "home-open-e0ec5f95", open_icon)
            .shortcut(display_shortcut("Enter"))
            .enabled(!row_missing),
        row(SHOW_IN_FOLDER, "home-show-in-folder", "show-in-folder"),
        row(COPY_PATH, "home-copy-path", "copy-path"),
    ]
    .into_iter()
    .map(|item| MenuItem::Literal(Box::new(item)))
    .chain([MenuItem::Separator])
    .chain(
        [
            row(REMOVE, "home-remove-from-list", "remove").shortcut(display_shortcut("Delete")),
            row(REMOVE_MISSING, remove_missing, "remove").enabled(any_missing),
        ]
        .into_iter()
        .map(|item| MenuItem::Literal(Box::new(item))),
    )
    .collect()
}

impl HomePageView {
    fn projects_shown(&self, cx: &App) -> bool {
        !self.recent.projects.is_empty()
            && setting(ids::HOME_RECENT_TAB, cx) == PROJECTS_TAB.to_owned().into()
    }

    fn shown_recent(&self, cx: &App) -> (bool, Vec<RecentRow>) {
        let projects = self.projects_shown(cx);
        let query = self.recent.filter.read(cx).value().trim().to_lowercase();
        let shown = self
            .recent
            .rows(projects)
            .iter()
            .filter(|r| {
                query.is_empty()
                    || r.name.to_lowercase().contains(&query)
                    || r.path.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();
        (projects, shown)
    }

    pub(super) fn has_recent_rows(&self, cx: &App) -> bool {
        !self.shown_recent(cx).1.is_empty()
    }

    /// Follows the stored lists and looks in the background for files that are gone, so a drive
    /// that doesn't answer never holds up the window.
    pub(super) fn reload_recent(&mut self, cx: &mut Context<Self>) {
        self.recent.files = stored_rows(false, &self.recent.files, cx);
        self.recent.projects = stored_rows(true, &self.recent.projects, cx);
        let paths: Vec<(bool, String)> = [false, true]
            .into_iter()
            .flat_map(|projects| {
                self.recent
                    .rows(projects)
                    .iter()
                    .map(move |row| (projects, row.path.clone()))
            })
            .collect();
        let is_remote_drive = self.is_remote_drive;
        self.recent.presence = cx.spawn(async move |this, cx| {
            for (projects, path) in paths {
                let checked = path.clone();
                let missing = cx
                    .background_executor()
                    .spawn(async move { is_missing(projects, &checked, is_remote_drive) })
                    .await;
                let noted = this.update(cx, |this, cx| {
                    let rows = if projects {
                        &mut this.recent.projects
                    } else {
                        &mut this.recent.files
                    };
                    if let Some(row) = rows
                        .iter_mut()
                        .find(|row| row.path == path && row.missing != missing)
                    {
                        row.missing = missing;
                        cx.notify();
                    }
                });
                if noted.is_err() {
                    return;
                }
            }
        });
        cx.notify();
    }

    pub(super) fn reload_recent_if_stored_changed(&mut self, cx: &mut Context<Self>) {
        let changed = [false, true].into_iter().any(|projects| {
            let shown = self.recent.rows(projects);
            stored_rows(projects, shown, cx) != shown
        });
        if changed {
            self.reload_recent(cx);
        }
    }

    fn open_menu(&mut self, index: usize, anchor: Bounds<gpui::Pixels>, cx: &mut Context<Self>) {
        let (projects, shown) = self.shown_recent(cx);
        let Some(row) = shown.get(index) else {
            return;
        };
        self.recent.current = index;
        let missing: Vec<String> = self
            .recent
            .rows(projects)
            .iter()
            .filter(|row| row.missing)
            .map(|row| row.path.clone())
            .collect();
        let items = recent_menu_items(projects, row.missing, !missing.is_empty(), cx);
        cx.global_mut::<MenuRow>().0 = Some(MenuTarget {
            projects,
            path: row.path.clone(),
            missing,
        });
        cx.emit(HomeEvent::RecentMenu { anchor, items });
        cx.notify();
    }

    fn select_row(&mut self, index: usize) {
        self.recent.current = index;
        self.recent.scroll.scroll_to_item(index);
    }

    pub(super) fn focus_filter(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let shown = !self.recent.rows(self.projects_shown(cx)).is_empty();
        if shown {
            self.recent
                .filter
                .update(cx, |filter, cx| filter.focus(window, cx));
        }
        shown
    }

    pub(super) fn render_recent(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let dir = direction(cx);
        let (projects, shown) = self.shown_recent(cx);
        let has_rows = !self.recent.rows(projects).is_empty();
        let title = tr("home-recent", cx);
        let mut heading = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(12.0))
            .min_h(px(ThemeMetrics::CONTROL_HEIGHT))
            .child(
                div()
                    .id("home-recent-heading")
                    .role(accesskit::Role::Heading)
                    .aria_label(title.clone())
                    .type_role(HEADING, cx)
                    .child(title.clone()),
            );
        if !self.recent.projects.is_empty() {
            heading = heading.child(
                SegmentedButtons::new(
                    "home-recent-tab",
                    vec![
                        Segment::new(tr("home-files", cx)),
                        Segment::new(tr("home-projects", cx)),
                    ],
                    usize::from(projects),
                )
                .aria_label(title)
                .on_activate(cx.processor(|this, index, _, cx| {
                    this.recent.current = 0;
                    let tab = if index == 1 { PROJECTS_TAB } else { FILES_TAB };
                    set_setting(ids::HOME_RECENT_TAB, tab.to_owned(), cx);
                    cx.notify();
                })),
            );
        }
        heading = heading.child(div().flex_1());
        if has_rows {
            let hint = tr("home-filter", cx);
            if self.recent.filter_hint != hint {
                self.recent.filter_hint.clone_from(&hint);
                self.recent.filter.update(cx, |filter, cx| {
                    filter.set_placeholder(hint, window, cx);
                });
            }
            let name = if projects {
                "home-filter-recent-projects"
            } else {
                "home-filter-recent-files"
            };
            heading = heading.child(
                div()
                    .w(px(200.0))
                    .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                        focus_as_tab(&this.recent.list, window, cx);
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                        if this.recent.filter.read(cx).value().is_empty() {
                            focus_as_tab(&this.recent.list, window, cx);
                        } else {
                            this.recent
                                .filter
                                .update(cx, |filter, cx| filter.set_value("", window, cx));
                            this.recent.current = 0;
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(
                        TextField::new("home-filter", &self.recent.filter).aria_label(tr(name, cx)),
                    ),
            );
        }
        let mut boxed = div()
            .id("home-recent-box")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(120.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .when(has_rows, |d| {
                d.bg(colour_to_rgba(roles.panel()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
            });
        if !has_rows {
            boxed = boxed.items_center().justify_center().child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .children(icon(
                        "recent-subtitles",
                        32.0,
                        roles.muted(),
                        roles.accent(),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .type_role(TEXT, cx)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr("home-files-and-projects-you-open", cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .gap(px(8.0))
                            .type_role(TEXT, cx)
                            .child(
                                Button::new(
                                    "home-empty-import-text",
                                    tr("main-window-import-text", cx),
                                )
                                .flat()
                                .on_click(|_, window, cx| {
                                    super::dispatch("GLOBAL_IMPORT_TEXT", window, cx)
                                }),
                            )
                            .child(
                                Button::new(
                                    "home-empty-import-settings",
                                    tr("hotkeys-import-settings", cx),
                                )
                                .flat()
                                .on_click(|_, window, cx| {
                                    super::dispatch("GLOBAL_IMPORT_LEGACY_SETTINGS", window, cx)
                                }),
                            ),
                    ),
            );
        } else if shown.is_empty() {
            let mut args = FluentArgs::new();
            args.set(
                "arg1",
                self.recent.filter.read(cx).value().trim().to_owned(),
            );
            let text = cx
                .global::<I18nHandle>()
                .0
                .read(cx)
                .format("home-nothing-matches", &args);
            boxed = boxed.items_center().justify_center().child(
                div()
                    .type_role(TEXT, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .truncate()
                    .child(text),
            );
        } else {
            boxed = boxed.child(self.render_recent_rows(projects, shown, window, cx));
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.0))
            .child(heading)
            .child(boxed)
    }

    fn render_recent_rows(
        &mut self,
        projects: bool,
        shown: Vec<RecentRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let dir = direction(cx);
        let hover = colour_to_rgba(roles.hover());
        let select = colour_to_rgba(roles.select());
        let divider = colour_to_rgba(roles.line().with_alpha(
            if theme.theme_type.is_high_contrast() {
                255
            } else {
                128
            },
        ));
        let count = shown.len();
        let focused = self.recent.list.is_focused(window);
        let keyboard = focused && self.recent.keyboard;
        let show_in_folder = tr("home-show-in-folder", cx);
        let remove_label = tr("home-remove", cx);
        let ui_font = UiFont::current(cx);
        let folder_line = px((f32::from(ui_font.mono_line_height)
            * f32::from(ui_font.role_size(SMALL))
            / f32::from(ui_font.size))
        .round());
        let folder_font = ui_font.mono_family;
        let selected = self.recent.current.min(count - 1);
        let mut list = div()
            .id("home-recent-list")
            .role(accesskit::Role::List)
            .aria_label(tr(
                if projects {
                    "home-recent-projects"
                } else {
                    "home-recent-files"
                },
                cx,
            ))
            .track_focus(&self.recent.list)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_key_down(cx.listener(Self::on_list_key))
            .on_action(cx.listener(|this, _: &ShowFocusedContextMenu, _, cx| {
                this.open_current_row_menu(cx);
            }))
            .flex()
            .flex_col()
            .size_full()
            .track_scroll(&self.recent.scroll)
            .overflow_y_scroll();
        for (index, row) in shown.into_iter().enumerate() {
            let current = focused && selected == index;
            let opened = opened_text(row.opened, cx);
            let missing = row.missing;
            let open_path = row.path.clone();
            let remove_path = row.path.clone();
            let reveal_path = row.path.clone();
            let group = format!("home-recent-row-{index}");
            let trailing = if missing {
                Button::new(("home-remove", index), remove_label.clone())
                    .icon("remove")
                    .flat()
                    .min_width(0.0)
                    .no_focus()
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        remove(projects, &remove_path, cx);
                    })
                    .into_any_element()
            } else {
                div()
                    .invisible()
                    .group_hover(group.clone(), |s| s.visible())
                    .child(
                        Button::new(("home-show-in-folder", index), "")
                            .icon("show-in-folder")
                            .flat()
                            .tooltip(show_in_folder.clone())
                            .no_focus()
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                cx.reveal_path(Path::new(&reveal_path));
                            }),
                    )
                    .into_any_element()
            };
            let mut name = format!("{}, {}", row.name, row.path);
            if !opened.is_empty() {
                let mut args = FluentArgs::new();
                args.set("arg1", opened.clone());
                name.push_str(", ");
                name.push_str(&tr_with("home-last-opened-a5b04fc2", &args, cx));
            }
            if missing {
                name.push_str(", ");
                name.push_str(&tr("home-missing-aeb88850", cx));
            }
            list = list.child(
                div()
                    .id(("home-recent-row", index))
                    .role(accesskit::Role::ListItem)
                    .aria_label(name)
                    .aria_selected(selected == index)
                    .aria_position_in_set(index)
                    .aria_size_of_set(count)
                    .group(group)
                    .relative()
                    .flex()
                    .flex_row_for(dir)
                    .flex_none()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(6.0))
                    .when(current, |d| d.bg(select))
                    .when(!current, |d| d.hover(move |s| s.bg(hover)))
                    .when(current && keyboard, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .border_1()
                                .border_color(colour_to_rgba(roles.focus())),
                        )
                    })
                    .when(index + 1 < count, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(px(12.0))
                                .right(px(12.0))
                                .h(px(1.0))
                                .bg(divider),
                        )
                    })
                    .children(icon(
                        if projects {
                            "project"
                        } else {
                            "file-subtitles"
                        },
                        16.0,
                        roles.muted(),
                        roles.muted(),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row_for(dir)
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(colour_to_rgba(if missing {
                                                roles.muted()
                                            } else {
                                                roles.text()
                                            }))
                                            .truncate()
                                            .child(row.name),
                                    )
                                    .when(missing, |d| {
                                        d.child(
                                            div()
                                                .type_role(SMALL, cx)
                                                .text_color(colour_to_rgba(roles.warning()))
                                                .child(tr("home-missing-706ad13d", cx)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .type_role(SMALL, cx)
                                    .font_family(folder_font.clone())
                                    .line_height(folder_line)
                                    .text_color(colour_to_rgba(roles.muted()))
                                    .truncate()
                                    .child(row.folder),
                            ),
                    )
                    .child(trailing)
                    .child(
                        div()
                            .min_w(px(110.0))
                            .flex()
                            .when(!dir.is_rtl(), |d| d.justify_end())
                            .type_role(TEXT, cx)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(opened),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.recent.current = index;
                        this.recent.keyboard = false;
                        window.focus(&this.recent.list, cx);
                        if event.click_count() >= 2 && !missing {
                            open(projects, &open_path, Some(window), cx);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.recent.list, cx);
                            let at = Bounds::new(event.position, size(px(1.0), px(1.0)));
                            this.open_menu(index, at, cx);
                        }),
                    ),
            );
        }
        let scrolls = self.recent.scroll.max_offset().y > px(0.0);
        div().relative().size_full().child(list).when(scrolls, |d| {
            let bar = ScrollBar::vertical("home-recent-scroll", &self.recent.scroll).always_on();
            d.child(div().absolute().top_0().bottom_0().right_0().child(bar))
        })
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "tab" || event.keystroke.modifiers.modified() {
            return;
        }
        self.recent.keyboard = true;
        cx.notify();
        let (projects, shown) = self.shown_recent(cx);
        let Some(last) = shown.len().checked_sub(1) else {
            return;
        };
        let current = self.recent.current.min(last);
        match key {
            "down" => self.select_row((current + 1).min(last)),
            "up" => self.select_row(current.saturating_sub(1)),
            "home" => self.select_row(0),
            "end" => self.select_row(last),
            "enter" if shown[current].missing => {}
            "enter" => open(projects, &shown[current].path, Some(window), cx),
            "delete" => {
                self.recent.current = current;
                remove(projects, &shown[current].path, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn open_current_row_menu(&mut self, cx: &mut Context<Self>) {
        let count = self.shown_recent(cx).1.len();
        let Some(index) = count
            .checked_sub(1)
            .map(|last| self.recent.current.min(last))
        else {
            return;
        };
        let scroll = &self.recent.scroll;
        let Some(row) = scroll.bounds_for_item(index) else {
            return;
        };
        let at = point(row.left() + px(12.0), row.bottom() + scroll.offset().y);
        self.open_menu(index, Bounds::new(at, size(px(1.0), px(1.0))), cx);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gpui::{TestAppContext, VisualTestContext};
    use hikari_i18n::I18n;
    use hikari_settings::{Defaults, SettingValue};
    use hikari_shell::{I18nEntity, SettingsEntity, ensure_theme_initialized};

    use super::*;

    #[gpui::test]
    fn the_keyboard_opens_only_files_that_exist_and_takes_gone_ones_off_the_list(
        cx: &mut TestAppContext,
    ) {
        let here = std::env::current_exe().unwrap().display().to_string();
        let gone = format!("{here}.gone");
        let opened = Arc::new(Mutex::new(Vec::new()));
        cx.update(|cx| {
            gpui_component::init(cx);
            ensure_theme_initialized(cx);
            let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(i18n));
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            settings.update(cx, |settings, cx| {
                let paths = SettingValue::List(vec![gone.clone(), here.clone()]);
                settings
                    .set(RecentKind::Subtitles.paths_setting_id(), paths, cx)
                    .unwrap();
            });
            cx.set_global(SettingsHandle(settings));
            let mut commands = CommandRegistry::with_builtin_actions();
            let opens = opened.clone();
            commands.register_handler("file.open_recent", move |args, _, _| {
                opens.lock().unwrap().push(args["path"].clone());
                Ok(Value::Null)
            });
            cx.set_global(commands);
        });
        let (home, cx) =
            cx.add_window_view(|window, cx| HomePageView::new("1.0", |_| false, window, cx));
        home.update_in(cx, |home, window, cx| home.show(window, cx));
        cx.run_until_parked();
        let shown = |cx: &mut VisualTestContext| {
            home.read_with(cx, |home, cx| {
                let rows = home.shown_recent(cx).1;
                rows.into_iter()
                    .map(|row| (row.path, row.missing))
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(shown(cx), [(gone, true), (here.clone(), false)]);

        cx.simulate_keystrokes("enter");
        assert!(opened.lock().unwrap().is_empty());
        cx.simulate_keystrokes("down enter");
        assert_eq!(*opened.lock().unwrap(), [Value::from(here.clone())]);

        cx.simulate_keystrokes("up delete");
        cx.run_until_parked();
        assert_eq!(shown(cx), [(here, false)]);
    }
}
