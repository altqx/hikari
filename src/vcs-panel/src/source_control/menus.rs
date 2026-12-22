use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, BorrowAppContext as _, Bounds, ClipboardItem, Entity, Pixels, Point, Window};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandDescriptor, CommandRegistry, ContextMenuSpec, HotkeyWindow, MenuItem, command_window,
    register_panel_menu, show_context_menu,
};

use super::actions::{Actions, PickedRef};
use super::rows::{Row, Section, can_change};
use super::service::{SourceControl, SourceControlHandle};
use super::text::tr;
use crate::views::PANEL_SOURCE_CONTROL;

type RowAction = Rc<dyn Fn(&Actions<'_>, &mut Window, &mut App)>;

struct Menu<'a> {
    cx: &'a App,
    can_change: bool,
    items: Vec<MenuItem>,
    actions: HashMap<&'static str, RowAction>,
}

impl<'a> Menu<'a> {
    fn new(can_change: bool, cx: &'a App) -> Self {
        Self {
            cx,
            can_change,
            items: Vec::new(),
            actions: HashMap::new(),
        }
    }

    fn row(
        &mut self,
        label: &'static str,
        icon: &'static str,
        is_enabled: bool,
        action: impl Fn(&Actions<'_>, &mut Window, &mut App) + 'static,
    ) {
        let row = MenuItem::literal(label, tr(self.cx, label))
            .icon(icon)
            .enabled(is_enabled);
        self.items.push(row.into());
        self.actions.insert(label, Rc::new(action));
    }

    /// A row that changes the repository.
    fn change(
        &mut self,
        label: &'static str,
        icon: &'static str,
        action: impl Fn(&Actions<'_>, &mut Window, &mut App) + 'static,
    ) {
        self.row(label, icon, self.can_change, action);
    }

    fn separator(&mut self) {
        if !matches!(self.items.last(), None | Some(MenuItem::Separator)) {
            self.items.push(MenuItem::Separator);
        }
    }

    fn spec(
        self,
        (source_control, shell): (&Entity<SourceControl>, WindowId),
        at: Point<Pixels>,
    ) -> ContextMenuSpec {
        let (actions, source_control) = (self.actions, source_control.clone());
        ContextMenuSpec::new(at, self.items).on_activate(move |id, _, window, cx| {
            let Some(action) = actions.get(id) else {
                return false;
            };
            action(&Actions::new(&source_control, shell), window, cx);
            true
        })
    }
}

pub(super) fn show_row_menu(
    within: (&Entity<SourceControl>, WindowId),
    row: &Row,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let source_control = within.0.read(cx);
    let Some(repo) = source_control.current(within.1) else {
        return;
    };
    let root = repo.root.clone();
    let mut menu = Menu::new(can_change(repo), cx);
    match row {
        Row::Heading { section, .. } => heading_rows(&mut menu, *section),
        Row::File { section, file } => {
            let path = file.path.clone();
            let full = root.join(&path);
            let one = vec![path.clone()];
            let app = source_control.app();
            let opened = full.clone();
            menu.row("source-control-open-file", "open-subtitles", true, {
                let app = Rc::clone(&app);
                move |_, window, cx| app.open_file(&opened, window, cx)
            });
            menu.separator();
            match section {
                Section::Staged => menu.change(
                    "source-control-unstage",
                    "unstage",
                    move |it, window, cx| it.unstage(one.clone(), window, cx),
                ),
                Section::Conflicts => menu.change(
                    "source-control-mark-resolved",
                    "check-passed",
                    move |it, window, cx| it.stage(one.clone(), window, cx),
                ),
                _ => {
                    let discarded = one.clone();
                    menu.change("source-control-stage", "stage", move |it, window, cx| {
                        it.stage(one.clone(), window, cx);
                    });
                    menu.change(
                        "source-control-discard-ellipsis",
                        "discard",
                        move |it, window, cx| it.discard(discarded.clone(), window, cx),
                    );
                    if file.change == hikari_vcs::FileState::New {
                        menu.change(
                            "source-control-add-to-gitignore",
                            "hide",
                            move |it, window, cx| it.add_to_gitignore(path.clone(), window, cx),
                        );
                    }
                }
            }
            menu.separator();
            let copied = full.to_string_lossy().into_owned();
            menu.row(
                "source-control-copy-path",
                "copy-path",
                true,
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone())),
            );
            menu.row(
                "source-control-show-in-folder",
                "show-in-folder",
                true,
                move |_, _, cx| app.show_in_folder(&full, cx),
            );
        }
        Row::Branch(branch) => {
            let picked = PickedRef::Branch(branch.name.clone());
            ref_rows(&mut menu, &picked, branch.current);
            menu.separator();
            let (renamed, deleted) = (branch.name.clone(), branch.name.clone());
            menu.change(
                "source-control-rename-branch",
                "edit",
                move |it, window, cx| {
                    it.rename_branch(renamed.clone(), window, cx);
                },
            );
            if !branch.current {
                menu.change(
                    "source-control-delete-branch",
                    "delete",
                    move |it, window, cx| it.delete_branch(deleted.clone(), window, cx),
                );
            }
        }
        Row::RemoteBranch(branch) => {
            let picked = PickedRef::RemoteBranch(branch.name.clone());
            ref_rows(&mut menu, &picked, false);
        }
        Row::Tag(tag) => ref_rows(&mut menu, &PickedRef::Tag(tag.name.clone()), false),
        Row::Stash(stash) => {
            let (applied, popped, dropped) = (stash.clone(), stash.clone(), stash.clone());
            menu.change(
                "source-control-stash-apply",
                "stash-apply",
                move |it, window, cx| {
                    it.apply_stash(&applied, false, window, cx);
                },
            );
            menu.change(
                "source-control-stash-pop",
                "stash-pop",
                move |it, window, cx| {
                    it.apply_stash(&popped, true, window, cx);
                },
            );
            menu.separator();
            menu.change(
                "source-control-stash-drop",
                "delete",
                move |it, window, cx| {
                    it.drop_stash(&dropped, window, cx);
                },
            );
        }
    }
    if menu.items.is_empty() {
        return;
    }
    let spec = menu.spec(within, at);
    show_context_menu(window, cx, spec);
}

fn heading_rows(menu: &mut Menu<'_>, section: Section) {
    match section {
        Section::Staged => {
            menu.change("source-control-unstage-all", "unstage", |it, window, cx| {
                it.unstage_all(window, cx);
            })
        }
        Section::Changes => {
            menu.change("source-control-stage-all", "stage", |it, window, cx| {
                it.stage_all(window, cx);
            });
            menu.change("source-control-discard-all", "discard", |it, window, cx| {
                it.discard_all(window, cx);
            });
        }
        Section::Branches => {
            menu.change("source-control-new-branch", "branch", |it, window, cx| {
                it.new_branch(None, window, cx)
            })
        }
        _ => {}
    }
}

fn ref_rows(menu: &mut Menu<'_>, picked: &PickedRef, is_current: bool) {
    let (switched, from, merged) = (picked.clone(), picked.clone(), picked.clone());
    if !is_current {
        menu.change(
            "source-control-switch-to",
            "branch",
            move |it, window, cx| {
                it.switch_to(switched.clone(), window, cx);
            },
        );
    }
    menu.change(
        "source-control-new-branch-from-here",
        "add",
        move |it, window, cx| it.new_branch(Some(from.clone()), window, cx),
    );
    if !is_current {
        menu.change(
            "source-control-merge-into-current",
            "merge",
            move |it, window, cx| it.merge(merged.clone(), window, cx),
        );
    }
}

pub(super) fn show_commit_menu(
    within: (&Entity<SourceControl>, WindowId),
    below: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(repo) = within.0.read(cx).current(within.1) else {
        return;
    };
    let Some(bar) = repo.side_bar().filter(|_| !repo.is_busy) else {
        return;
    };
    let can_commit = bar.commit_button(&repo.message).blocked.is_none();
    let mut menu = Menu::new(true, cx);
    menu.row(
        "source-control-commit-and-push",
        "commit-push",
        can_commit && bar.pushed_branch().is_some(),
        |it, window, cx| it.commit_and_push(window, cx),
    );
    menu.row(
        "source-control-amend",
        "commit-amend",
        bar.can_amend(&repo.message),
        |it, window, cx| it.amend(window, cx),
    );
    let spec = menu.spec(within, below.bottom_left());
    show_context_menu(window, cx, spec.below(below));
}

type Run = fn(&Actions<'_>, &mut Window, &mut App);

const FETCH: &str = "source_control.fetch";
const PULL: &str = "source_control.pull";
const PULL_REBASE: &str = "source_control.pull_rebase";
const PUSH: &str = "source_control.push";
const COMMIT_AND_PUSH: &str = "source_control.commit_and_push";
const CLONE: &str = "source_control.clone";
const AMEND: &str = "source_control.amend";
const UNDO_COMMIT: &str = "source_control.undo_last_commit";
const STASH: &str = "source_control.stash";
const STASH_STAGED: &str = "source_control.stash_staged";
const APPLY_LATEST_STASH: &str = "source_control.apply_latest_stash";
const POP_LATEST_STASH: &str = "source_control.pop_latest_stash";
const DISCARD_ALL: &str = "source_control.discard_all";
const NEW_BRANCH: &str = "source_control.new_branch";
const SHOW_IN_FOLDER: &str = "source_control.show_in_folder";
const REFRESH: &str = "source_control.refresh";

const COMMANDS: [(&str, Run); 16] = [
    (FETCH, |it, window, cx| it.fetch(window, cx)),
    (PULL, |it, window, cx| it.pull(false, window, cx)),
    (PULL_REBASE, |it, window, cx| it.pull(true, window, cx)),
    (PUSH, |it, window, cx| it.push(window, cx)),
    (COMMIT_AND_PUSH, |it, window, cx| {
        it.commit_and_push(window, cx);
    }),
    (CLONE, |it, window, cx| it.clone_repository(window, cx)),
    (AMEND, |it, window, cx| it.amend(window, cx)),
    (UNDO_COMMIT, |it, window, cx| {
        it.undo_last_commit(window, cx)
    }),
    (STASH, |it, window, cx| it.stash(false, window, cx)),
    (STASH_STAGED, |it, window, cx| it.stash(true, window, cx)),
    (APPLY_LATEST_STASH, |it, window, cx| {
        it.apply_latest_stash(false, window, cx);
    }),
    (POP_LATEST_STASH, |it, window, cx| {
        it.apply_latest_stash(true, window, cx);
    }),
    (DISCARD_ALL, |it, window, cx| it.discard_all(window, cx)),
    (NEW_BRANCH, |it, window, cx| it.new_branch(None, window, cx)),
    (SHOW_IN_FOLDER, |it, _, cx| it.show_in_folder(cx)),
    (REFRESH, |it, _, cx| it.refresh(cx)),
];

/// Registers the panel's commands and the rows of its ⋯ menu.
pub fn install_source_control_commands(cx: &mut App) {
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            for (id, run) in COMMANDS {
                registry.register(CommandDescriptor::custom(id, HotkeyWindow::Global));
                registry.register_handler(id, move |_, window, cx| {
                    run_command(run, window, cx);
                    Ok(serde_json::Value::Null)
                });
            }
        });
    }
    register_panel_menu(cx, PANEL_SOURCE_CONTROL, panel_rows);
}

fn run_command(run: Run, window: Option<&mut Window>, cx: &mut App) {
    let Some(handle) = cx.try_global::<SourceControlHandle>().cloned() else {
        return;
    };
    let run = move |window: &mut Window, cx: &mut App| {
        if let Some(shell) = command_window(Some(&*window), cx) {
            run(&Actions::new(&handle.0, shell), window, cx);
        }
    };
    match window {
        Some(window) => run(window, cx),
        None => {
            let Some(window) = cx.active_window() else {
                return;
            };
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| run(window, cx));
            });
        }
    }
}

fn panel_rows(cx: &mut App) -> Vec<MenuItem> {
    let shell = command_window(None, cx);
    let (Some(shell), Some(handle)) = (shell, cx.try_global::<SourceControlHandle>()) else {
        return Vec::new();
    };
    let source_control = handle.0.read(cx);
    let Some(repo) = source_control.current(shell) else {
        return Vec::new();
    };
    let bar = repo.side_bar().filter(|_| !repo.is_busy);
    let row = |command: &'static str, label: &str, icon: &'static str, is_enabled: bool| {
        MenuItem::from(
            MenuItem::literal(command, tr(cx, label))
                .icon(icon)
                .enabled(is_enabled),
        )
    };
    let can_commit = bar.is_some_and(|bar| bar.commit_button(&repo.message).blocked.is_none());
    let has_stash = bar.is_some_and(|bar| bar.latest_stash().is_some());
    let stash_rows = vec![
        row(
            STASH,
            "source-control-stash-changes",
            "stash",
            bar.is_some_and(|bar| bar.can_stash()),
        ),
        row(
            STASH_STAGED,
            "source-control-stash-staged",
            "stash",
            bar.is_some_and(|bar| bar.can_stash_staged()),
        ),
        row(
            APPLY_LATEST_STASH,
            "source-control-stash-apply-latest",
            "stash-apply",
            has_stash,
        ),
        row(
            POP_LATEST_STASH,
            "source-control-stash-pop-latest",
            "stash-pop",
            has_stash,
        ),
    ];
    vec![
        row(
            FETCH,
            "source-control-fetch",
            "fetch",
            bar.is_some_and(|bar| bar.can_fetch()),
        ),
        row(
            PULL_REBASE,
            "source-control-pull-rebase",
            "pull",
            bar.is_some_and(|bar| bar.can_pull()),
        ),
        row(
            COMMIT_AND_PUSH,
            "source-control-commit-and-push",
            "commit-push",
            can_commit && bar.is_some_and(|bar| bar.pushed_branch().is_some()),
        ),
        MenuItem::Separator,
        row(
            AMEND,
            "source-control-amend",
            "commit-amend",
            bar.is_some_and(|bar| bar.can_amend(&repo.message)),
        ),
        row(
            UNDO_COMMIT,
            "source-control-undo-commit",
            "undo",
            bar.is_some_and(|bar| bar.can_change_last_commit()),
        ),
        MenuItem::Separator,
        row(
            NEW_BRANCH,
            "source-control-new-branch",
            "branch",
            can_change(repo),
        ),
        MenuItem::submenu("source-control-stash", "source-control-stash", stash_rows)
            .submenu_icon("stash"),
        row(
            DISCARD_ALL,
            "source-control-discard-all",
            "discard",
            can_change(repo) && !repo.groups.changes.is_empty(),
        ),
        MenuItem::Separator,
        row(REFRESH, "source-control-refresh", "refresh", true),
        row(
            CLONE,
            "source-control-clone-repository",
            "clone-repository",
            true,
        ),
        row(
            SHOW_IN_FOLDER,
            "source-control-show-in-folder",
            "show-in-folder",
            true,
        ),
    ]
}
