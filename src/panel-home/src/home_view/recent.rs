use std::path::Path;

use gpui::{
    App, BorrowAppContext as _, ClickEvent, ClipboardItem, Context, FocusHandle, FontWeight,
    Global, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::menu_bar::{LiteralMenuItem, MenuItem};
use hikari_shell::widgets::icon;
use hikari_shell::{
    CommandRegistry, I18nHandle, LocaleDirectionExt as _, PushButtonKind, SettingsHandle,
    ToolButtonState, active_theme, colour_to_rgba, display_shortcut, icon_text_button,
    icon_tool_button, line_edit_key, line_field, push_button, segmented_buttons, text_tooltip,
    type_role_size,
};
use hikari_theme::ThemeMetrics;
use hikari_workspace::{RecentFiles, RecentKind, project_name};
use serde_json::{Value, json};

use super::{HomeEvent, HomePageView, direction, opened_text, tr};

const OPEN: &str = "home.recent.open";
const SHOW_IN_FOLDER: &str = "home.recent.show_in_folder";
const COPY_PATH: &str = "home.recent.copy_path";
const REMOVE: &str = "home.recent.remove";
const REMOVE_MISSING: &str = "home.recent.remove_missing";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum RecentTab {
    #[default]
    Files,
    Projects,
}

pub(super) struct RecentState {
    tab: RecentTab,
    filter: String,
    filter_focus: FocusHandle,
    keyboard: bool,
}

impl RecentState {
    pub(super) fn new(cx: &mut App) -> Self {
        register_recent_commands(cx);
        Self {
            tab: RecentTab::Files,
            filter: String::new(),
            filter_focus: cx.focus_handle(),
            keyboard: false,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct RecentRow {
    pub(super) path: String,
    name: String,
    folder: String,
    pub(super) missing: bool,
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

fn is_missing(projects: bool, path: &str) -> bool {
    let path = Path::new(path);
    if projects {
        !path.is_dir()
    } else {
        !path.exists()
    }
}

fn rows(projects: bool, cx: &App) -> Vec<RecentRow> {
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
                missing: is_missing(projects, path),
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

fn remove_missing(projects: bool, cx: &mut App) {
    let mut recent = load(projects, cx);
    if recent.prune(|path| is_missing(projects, path)) {
        write(&recent, projects, cx);
    }
}

fn open(projects: bool, path: &str, window: Option<&mut Window>, cx: &mut App) {
    if is_missing(projects, path) {
        return;
    }
    let (command, args) = if projects {
        ("GLOBAL_OPEN_FOLDER", json!({ "folder": path }))
    } else {
        ("GLOBAL_OPEN_SUBS", json!({ "file": path }))
    };
    if let Err(err) = CommandRegistry::dispatch_global(command, &args, window, cx) {
        eprintln!("{command}: {err}");
    }
}

/// The row a Recent context menu was opened on, for the menu's commands.
#[derive(Default)]
struct MenuRow(Option<(bool, String)>);

impl Global for MenuRow {}

fn register_recent_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() || cx.has_global::<MenuRow>() {
        return;
    }
    cx.set_global(MenuRow::default());
    fn row(cx: &App) -> Option<(bool, String)> {
        cx.try_global::<MenuRow>().and_then(|r| r.0.clone())
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(OPEN, |_, window, cx| {
            if let Some((projects, path)) = row(cx) {
                open(projects, &path, window, cx);
            }
            Ok(Value::Null)
        });
        reg.register_handler(SHOW_IN_FOLDER, |_, _, cx| {
            if let Some((_, path)) = row(cx) {
                cx.reveal_path(Path::new(&path));
            }
            Ok(Value::Null)
        });
        reg.register_handler(COPY_PATH, |_, _, cx| {
            if let Some((_, path)) = row(cx) {
                cx.write_to_clipboard(ClipboardItem::new_string(path));
            }
            Ok(Value::Null)
        });
        reg.register_handler(REMOVE, |_, _, cx| {
            if let Some((projects, path)) = row(cx) {
                remove(projects, &path, cx);
            }
            Ok(Value::Null)
        });
        reg.register_handler(REMOVE_MISSING, |_, _, cx| {
            if let Some((projects, _)) = row(cx) {
                remove_missing(projects, cx);
            }
            Ok(Value::Null)
        });
    });
}

/// qt-final's Recent row menu: Open, Show in folder, Copy path, Remove from list, Remove missing.
pub fn recent_menu_items(projects: bool, cx: &App) -> Vec<MenuItem> {
    let all = rows(projects, cx);
    let menu_path = cx
        .try_global::<MenuRow>()
        .and_then(|r| r.0.as_ref().map(|(_, path)| path.clone()));
    let row_missing = all
        .iter()
        .any(|r| r.missing && Some(&r.path) == menu_path.as_ref());
    let any_missing = all.iter().any(|r| r.missing);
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
        self.recent.tab == RecentTab::Projects && !rows(true, cx).is_empty()
    }

    pub(super) fn shown_recent(&self, cx: &App) -> (bool, Vec<RecentRow>, Vec<RecentRow>) {
        let projects = self.projects_shown(cx);
        let all = rows(projects, cx);
        let query = self.recent.filter.trim().to_lowercase();
        let shown = all
            .iter()
            .filter(|r| {
                query.is_empty()
                    || r.name.to_lowercase().contains(&query)
                    || r.path.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();
        (projects, all, shown)
    }

    fn open_menu(
        &mut self,
        index: usize,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let (projects, _, shown) = self.shown_recent(cx);
        let Some(row) = shown.get(index) else {
            return;
        };
        self.selected = Some(index);
        cx.global_mut::<MenuRow>().0 = Some((projects, row.path.clone()));
        cx.emit(HomeEvent::RecentMenu { position, projects });
        cx.notify();
    }

    pub(super) fn render_recent(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let dir = direction(cx);
        let (projects, all, shown) = self.shown_recent(cx);
        let has_projects = !rows(true, cx).is_empty();
        let files = rows(false, cx);
        let mut heading = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(12.0))
            .min_h(px(ThemeMetrics::CONTROL_HEIGHT))
            .child(
                div()
                    .text_size(type_role_size(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("home-recent", cx)),
            );
        if has_projects && files.len() + rows(true, cx).len() > 0 {
            let view = cx.weak_entity();
            heading = heading.child(segmented_buttons(
                "home-recent-tab",
                &[tr("home-files", cx), tr("home-projects", cx)],
                usize::from(projects),
                80.0,
                move |index, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.recent.tab = if index == 1 {
                            RecentTab::Projects
                        } else {
                            RecentTab::Files
                        };
                        this.selected = None;
                        cx.notify();
                    });
                },
                cx,
            ));
        }
        heading = heading.child(div().flex_1());
        if !all.is_empty() {
            heading = heading.child(
                line_field(
                    "home-filter",
                    &self.recent.filter_focus,
                    &self.recent.filter,
                    tr("home-filter", cx),
                    200.0,
                    window,
                    cx,
                )
                .on_key_down(cx.listener(Self::on_filter_key)),
            );
        }
        let framed = !all.is_empty();
        let mut boxed = div()
            .id("home-recent-box")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(120.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .when(framed, |d| {
                d.bg(colour_to_rgba(roles.panel()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
            });
        if all.is_empty() {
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
                            .text_size(type_role_size(12.5))
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr("home-files-and-projects-you-open", cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .gap(px(8.0))
                            .text_size(type_role_size(12.5))
                            .child(
                                push_button(
                                    "home-empty-import-text",
                                    tr("main-window-import-text", cx),
                                    PushButtonKind::Flat,
                                    true,
                                    cx,
                                )
                                .on_click(|_, window, cx| {
                                    super::dispatch("GLOBAL_IMPORT_TEXT", window, cx)
                                }),
                            )
                            .child(
                                push_button(
                                    "home-empty-import-settings",
                                    tr("hotkeys-import-settings", cx),
                                    PushButtonKind::Flat,
                                    true,
                                    cx,
                                )
                                .on_click(|_, window, cx| {
                                    super::dispatch("GLOBAL_IMPORT_LEGACY_SETTINGS", window, cx)
                                }),
                            ),
                    ),
            );
        } else if shown.is_empty() {
            let mut args = FluentArgs::new();
            args.set("arg1", self.recent.filter.trim().to_owned());
            let text = cx
                .global::<I18nHandle>()
                .0
                .read(cx)
                .format("home-nothing-matches", &args);
            boxed = boxed.items_center().justify_center().child(
                div()
                    .text_size(type_role_size(12.5))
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
        let focused = self.focus.is_focused(window);
        let keyboard = focused && self.recent.keyboard;
        let show_in_folder = tr("home-show-in-folder", cx);
        let remove_label = tr("home-remove", cx);
        let mut list = div()
            .id("home-recent-list")
            .flex()
            .flex_col()
            .size_full()
            .p(px(1.0))
            .overflow_y_scroll();
        for (index, row) in shown.into_iter().enumerate() {
            let current = focused && self.selected == Some(index);
            let opened = opened_text(row.opened, cx);
            let missing = row.missing;
            let open_path = row.path.clone();
            let remove_path = row.path.clone();
            let reveal_path = row.path.clone();
            let group = format!("home-recent-row-{index}");
            let trailing = if missing {
                icon_text_button(
                    ("home-remove", index),
                    "remove",
                    remove_label.clone(),
                    PushButtonKind::Flat,
                    true,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    remove(projects, &remove_path, cx);
                    this.selected = this.selected.map(|s| s.saturating_sub(1));
                    cx.stop_propagation();
                    cx.notify();
                }))
                .into_any_element()
            } else {
                icon_tool_button(
                    ("home-show-in-folder", index),
                    "show-in-folder",
                    ToolButtonState {
                        enabled: true,
                        ..ToolButtonState::default()
                    },
                    window,
                    cx,
                )
                .invisible()
                .group_hover(group.clone(), |s| s.visible())
                .tooltip(text_tooltip(show_in_folder.clone()))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.reveal_path(Path::new(&reveal_path));
                })
                .into_any_element()
            };
            list = list.child(
                div()
                    .id(("home-recent-row", index))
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
                        d.border_1().border_color(colour_to_rgba(roles.focus()))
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
                                                .text_size(type_role_size(11.5))
                                                .text_color(colour_to_rgba(roles.warning()))
                                                .child(tr("home-missing-706ad13d", cx)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .font_family("monospace")
                                    .text_size(type_role_size(11.5))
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
                            .text_size(type_role_size(12.5))
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(opened),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.selected = Some(index);
                        this.recent.keyboard = false;
                        window.focus(&this.focus, cx);
                        if event.click_count() >= 2 {
                            open(projects, &open_path, Some(window), cx);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.open_menu(index, event.position, cx);
                        }),
                    ),
            );
        }
        list
    }

    fn on_filter_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "down" => {
                self.recent.keyboard = true;
                self.selected = Some(0);
                window.focus(&self.focus, cx);
            }
            "escape" if !self.recent.filter.is_empty() => self.recent.filter.clear(),
            "escape" => window.focus(&self.focus, cx),
            _ => {
                if !line_edit_key(&mut self.recent.filter, event) {
                    return;
                }
                self.selected = None;
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn on_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (projects, _, shown) = self.shown_recent(cx);
        if shown.is_empty() {
            return;
        }
        let last = shown.len() - 1;
        let current = self.selected.unwrap_or(0).min(last);
        match event.keystroke.key.as_str() {
            "down" => self.selected = Some((current + 1).min(last)),
            "up" => self.selected = Some(current.saturating_sub(1)),
            "home" => self.selected = Some(0),
            "end" => self.selected = Some(last),
            "enter" => open(projects, &shown[current].path, Some(window), cx),
            "delete" => {
                remove(projects, &shown[current].path, cx);
                self.selected = Some(current.min(last.saturating_sub(1)));
            }
            "menu" => {
                let at = window.mouse_position();
                self.open_menu(current, at, cx);
            }
            _ => return,
        }
        self.recent.keyboard = true;
        cx.stop_propagation();
        cx.notify();
    }
}
