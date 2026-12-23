use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Bounds, ClipboardItem, Entity, Pixels, Point, Window};
use hikari_settings::WindowId;
use hikari_shell::{ContextMenuSpec, MenuItem, show_context_menu};
use hikari_vcs::{FileState, in_repo};

use super::actions::{Actions, PickedRef};
use super::rows::{Row, Section, can_change};
use super::service::SourceControl;
use super::text::tr;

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
            let full = in_repo(&root, &path);
            let one = vec![path.clone()];
            let app = source_control.app();
            let opened = full.clone();
            let (shown, of) = (path.clone(), *section);
            if of == Section::Conflicts {
                menu.row(
                    "source-control-resolve-conflicts",
                    "merge",
                    true,
                    move |it, window, cx| it.open_merge(&shown, window, cx),
                );
            } else {
                menu.row(
                    "source-control-open-changes",
                    "changes",
                    true,
                    move |it, _, cx| it.show_changes(of, &shown, cx),
                );
            }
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
                    move |it, window, cx| it.mark_resolved(path.clone(), window, cx),
                ),
                _ => {
                    let discarded = one.clone();
                    menu.change("source-control-stage", "stage", move |it, window, cx| {
                        it.stage(one.clone(), window, cx);
                    });
                    if !file.is_submodule {
                        menu.change(
                            "source-control-discard-ellipsis",
                            "discard",
                            move |it, window, cx| it.discard(discarded.clone(), window, cx),
                        );
                    }
                    if file.change == FileState::New {
                        menu.change(
                            "source-control-add-to-gitignore",
                            "hide",
                            move |it, window, cx| it.add_to_gitignore(path.clone(), window, cx),
                        );
                    }
                }
            }
            menu.separator();
            if let Some(in_project) = source_control.in_project(within.1, &full) {
                let app = Rc::clone(&app);
                menu.row(
                    "source-control-show-in-explorer",
                    "explorer",
                    true,
                    move |_, window, cx| app.show_in_explorer(&in_project, window, cx),
                );
            }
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
            let shown = stash.clone();
            menu.row(
                "source-control-stash-show",
                "changes",
                true,
                move |it, _, cx| it.show_stash(&shown, cx),
            );
            menu.separator();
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
    let Some(bar) = repo.side_bar().filter(|_| !repo.is_busy()) else {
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
