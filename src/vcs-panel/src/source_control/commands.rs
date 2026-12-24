use gpui::{App, BorrowAppContext as _, Entity, Window};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandRegistry, HotkeyWindow, MenuItem, PanelAction,
    active_shell_window, command_window, register_panel_menu, request_panel,
};
use hikari_vcs::hosts::HostKind;
use hikari_vcs::{CommitBlocked, SideBar, TrustMode};
use serde_json::{Value, json};

use super::actions::Actions;
use super::panel::PANEL_SOURCE_CONTROL;
use super::rows::can_change;
use super::service::{Repository, SourceControl, SourceControlHandle};
use super::text::tr;
use crate::pull_requests::{by_kind, pull_requests};

type Run = fn(&Actions<'_>, &mut Window, &mut App);

#[derive(Clone, Copy)]
enum Needs {
    Nothing,
    NewFolder,
    Repository,
    /// A current document that Git shows as changed.
    ChangedDocument,
    /// The rule asks more than the repository.
    Allowed(fn(&Actions<'_>, &App) -> bool),
    /// The rule says what is in the way, as a Fluent id.
    Unblocked(fn(&Actions<'_>, &App) -> Option<&'static str>),
    /// A repository that nothing else changes now and for which the rule holds.
    Idle(fn(&Repository, &SideBar<'_>) -> bool),
}

#[derive(Clone, Copy)]
struct Command {
    id: &'static str,
    name_ftl: &'static str,
    icon: &'static str,
    needs: Needs,
    run: Run,
}

pub(super) const SHOW: &str = "source_control.show";
pub(super) const FETCH: &str = "source_control.fetch";
pub(super) const PULL: &str = "source_control.pull";
pub(super) const PUSH: &str = "source_control.push";
pub(super) const SWITCH_BRANCH: &str = "source_control.switch_branch";
const PULL_REBASE: &str = "source_control.pull_rebase";
const COMMIT: &str = "source_control.commit";
const COMMIT_AND_PUSH: &str = "source_control.commit_and_push";
const CLONE: &str = "source_control.clone";
const START: &str = "source_control.start_repository";
const AMEND: &str = "source_control.amend";
const UNDO_COMMIT: &str = "source_control.undo_last_commit";
const STASH: &str = "source_control.stash";
const STASH_STAGED: &str = "source_control.stash_staged";
const APPLY_LATEST_STASH: &str = "source_control.apply_latest_stash";
const POP_LATEST_STASH: &str = "source_control.pop_latest_stash";
const DISCARD_ALL: &str = "source_control.discard_all";
const PUBLISH: &str = "source_control.publish";
pub(super) const OPEN_PULL_REQUEST: &str = "source_control.open_pull_request";
const CREATE_PULL_REQUEST: &str = "source_control.create_pull_request";
const NEW_BRANCH: &str = "source_control.new_branch";
const SHOW_IN_FOLDER: &str = "source_control.show_in_folder";
const OPEN_ON_SITE: &str = "source_control.open_on_site";
const SETTINGS: &str = "source_control.settings";
const WRITE_MESSAGE: &str = "source_control.write_message";
const REFRESH: &str = "source_control.refresh";
const SET_UP_DRIVERS: &str = "source_control.set_up_drivers";
const OPEN_CHANGES: &str = "source_control.open_changes";

const COMMANDS: &[Command] = &[
    Command {
        id: FETCH,
        name_ftl: "source-control-fetch",
        icon: "fetch",
        needs: Needs::Idle(|_, bar| bar.can_fetch()),
        run: |it, window, cx| it.fetch(window, cx),
    },
    Command {
        id: PULL,
        name_ftl: "source-control-pull",
        icon: "pull",
        needs: Needs::Idle(|_, bar| bar.can_pull()),
        run: |it, window, cx| it.pull(false, window, cx),
    },
    Command {
        id: PULL_REBASE,
        name_ftl: "source-control-pull-rebase",
        icon: "pull",
        needs: Needs::Idle(|_, bar| bar.can_pull()),
        run: |it, window, cx| it.pull(true, window, cx),
    },
    Command {
        id: PUSH,
        name_ftl: "source-control-push",
        icon: "push",
        needs: Needs::Idle(|_, bar| bar.pushed_branch().is_some()),
        run: |it, window, cx| it.push(window, cx),
    },
    Command {
        id: PUBLISH,
        name_ftl: "source-control-publish",
        icon: "publish",
        needs: Needs::Unblocked(|it, cx| it.publish_blocked(cx)),
        run: |it, window, cx| it.publish(window, cx),
    },
    Command {
        id: CREATE_PULL_REQUEST,
        name_ftl: "source-control-pr-create",
        icon: "pull-request-new",
        needs: Needs::Allowed(|it, cx| it.can_create_pull_request(cx)),
        run: |it, window, cx| it.create_pull_request(window, cx),
    },
    Command {
        id: OPEN_PULL_REQUEST,
        name_ftl: "source-control-pr-open",
        icon: "pull-request",
        needs: Needs::Allowed(|it, cx| it.has_pull_request(cx)),
        run: |it, window, cx| it.open_pull_request(window, cx),
    },
    Command {
        id: COMMIT,
        name_ftl: "source-control-commit",
        icon: "git-commit",
        needs: Needs::Idle(|repo, bar| {
            let blocked = bar.commit_button(&repo.message).blocked;
            matches!(blocked, None | Some(CommitBlocked::NoMessage))
        }),
        run: commit_or_ask_for_message,
    },
    Command {
        id: COMMIT_AND_PUSH,
        name_ftl: "source-control-commit-and-push",
        icon: "commit-push",
        needs: Needs::Idle(|repo, bar| {
            let can_commit = bar.commit_button(&repo.message).blocked.is_none();
            can_commit && bar.pushed_branch().is_some()
        }),
        run: |it, window, cx| it.commit_and_push(window, cx),
    },
    Command {
        id: AMEND,
        name_ftl: "source-control-amend",
        icon: "commit-amend",
        needs: Needs::Idle(|repo, bar| bar.can_amend(&repo.message)),
        run: |it, window, cx| it.amend(window, cx),
    },
    Command {
        id: WRITE_MESSAGE,
        name_ftl: "source-control-write-message",
        icon: "ai-assistant",
        needs: Needs::Allowed(|it, cx| it.can_write_message(cx)),
        run: |it, window, cx| it.write_message(window, cx),
    },
    Command {
        id: UNDO_COMMIT,
        name_ftl: "source-control-undo-commit",
        icon: "undo",
        needs: Needs::Idle(|_, bar| bar.can_change_last_commit()),
        run: |it, window, cx| it.undo_last_commit(window, cx),
    },
    Command {
        id: SWITCH_BRANCH,
        name_ftl: "source-control-switch-branch",
        icon: "branch",
        needs: Needs::Idle(|repo, _| can_change(repo)),
        run: |it, window, cx| it.pick_branch(window, cx),
    },
    Command {
        id: NEW_BRANCH,
        name_ftl: "source-control-new-branch",
        icon: "branch",
        needs: Needs::Idle(|repo, _| can_change(repo)),
        run: |it, window, cx| it.new_branch(None, window, cx),
    },
    Command {
        id: STASH,
        name_ftl: "source-control-stash-changes",
        icon: "stash",
        needs: Needs::Idle(|_, bar| bar.can_stash()),
        run: |it, window, cx| it.stash(false, window, cx),
    },
    Command {
        id: STASH_STAGED,
        name_ftl: "source-control-stash-staged",
        icon: "stash",
        needs: Needs::Idle(|_, bar| bar.can_stash_staged()),
        run: |it, window, cx| it.stash(true, window, cx),
    },
    Command {
        id: APPLY_LATEST_STASH,
        name_ftl: "source-control-stash-apply-latest",
        icon: "stash-apply",
        needs: Needs::Idle(|_, bar| bar.latest_stash().is_some()),
        run: |it, window, cx| it.apply_latest_stash(false, window, cx),
    },
    Command {
        id: POP_LATEST_STASH,
        name_ftl: "source-control-stash-pop-latest",
        icon: "stash-pop",
        needs: Needs::Idle(|_, bar| bar.latest_stash().is_some()),
        run: |it, window, cx| it.apply_latest_stash(true, window, cx),
    },
    Command {
        id: DISCARD_ALL,
        name_ftl: "source-control-discard-all",
        icon: "discard",
        needs: Needs::Idle(|repo, _| can_change(repo) && !repo.groups.changes.is_empty()),
        run: |it, window, cx| it.discard_all(window, cx),
    },
    Command {
        id: SET_UP_DRIVERS,
        name_ftl: "source-control-set-up-drivers",
        icon: "merge",
        needs: Needs::Idle(|_, bar| bar.can_set_up_drivers()),
        run: |it, window, cx| it.set_up_drivers(window, cx),
    },
    Command {
        id: OPEN_CHANGES,
        name_ftl: "source-control-open-changes",
        icon: "changes",
        needs: Needs::ChangedDocument,
        run: |it, _, cx| it.show_changes_of_document(cx),
    },
    Command {
        id: REFRESH,
        name_ftl: "source-control-refresh",
        icon: "refresh",
        needs: Needs::Repository,
        run: |it, _, cx| it.refresh(cx),
    },
    Command {
        id: CLONE,
        name_ftl: "source-control-clone-repository",
        icon: "clone-repository",
        needs: Needs::Nothing,
        run: |it, window, cx| it.clone_repository(window, cx),
    },
    Command {
        id: START,
        name_ftl: "source-control-start-repository",
        icon: "repository-new",
        needs: Needs::NewFolder,
        run: |it, window, cx| it.start_repository(window, cx),
    },
    Command {
        id: SHOW_IN_FOLDER,
        name_ftl: "source-control-show-in-folder",
        icon: "show-in-folder",
        needs: Needs::Repository,
        run: |it, _, cx| it.show_in_folder(cx),
    },
    Command {
        id: OPEN_ON_SITE,
        name_ftl: "source-control-pr-open-at-site",
        icon: "open-link",
        needs: Needs::Allowed(|it, cx| it.site_page(cx).is_some()),
        run: |it, _, cx| {
            if let Some(page) = it.site_page(cx) {
                cx.open_url(&page);
            }
        },
    },
    Command {
        id: SETTINGS,
        name_ftl: "source-control-settings",
        icon: "settings",
        needs: Needs::Nothing,
        run: |_, window, cx| open_settings(window, cx),
    },
];

fn open_settings(window: &mut Window, cx: &mut App) {
    let link = json!({ "link": format!("hikarisub://settings/{}", ids::SCM_GIT_PATH) });
    let _ = CommandRegistry::dispatch_global("GLOBAL_SETTINGS", &link, Some(window), cx);
}

fn commit_or_ask_for_message(actions: &Actions<'_>, window: &mut Window, cx: &mut App) {
    let blocked = actions.current(cx).and_then(|repo| {
        let button = repo.side_bar()?.commit_button(&repo.message);
        button.blocked
    });
    if blocked == Some(CommitBlocked::NoMessage) {
        request_panel(PANEL_SOURCE_CONTROL, PanelAction::Show, cx);
    } else {
        actions.commit(window, cx);
    }
}

impl Command {
    fn availability(
        self,
        source_control: &Entity<SourceControl>,
        shell: WindowId,
        cx: &App,
    ) -> CommandAvailability {
        let actions = Actions::new(source_control, shell);
        let source_control = source_control.read(cx);
        let can_run = match (self.needs, source_control.current(shell)) {
            (Needs::Nothing, _) | (Needs::Repository, Some(_)) => true,
            (Needs::NewFolder, repo) => {
                repo.is_none() && source_control.can_start_repository(shell, cx)
            }
            (Needs::ChangedDocument, _) => source_control.changes_of_document(shell).is_some(),
            (Needs::Allowed(rule), Some(_)) => rule(&actions, cx),
            (Needs::Unblocked(rule), Some(_)) => match rule(&actions, cx) {
                Some(reason) => return CommandAvailability::Disabled(Some(reason)),
                None => true,
            },
            (_, None) => {
                return CommandAvailability::Disabled(Some("source-control-needs-repository"));
            }
            (Needs::Idle(rule), Some(repo)) => {
                let bar = repo.side_bar().filter(|_| !repo.is_busy());
                let can_run = bar.is_some_and(|bar| rule(repo, &bar));
                if !can_run && repo.trust == TrustMode::Untrusted {
                    return CommandAvailability::Disabled(Some("source-control-trust-first"));
                }
                can_run
            }
        };
        if can_run {
            CommandAvailability::Enabled
        } else {
            CommandAvailability::Disabled(None)
        }
    }

    fn name(self, shell: WindowId, cx: &App) -> &'static str {
        let on_gitlab = match self.id {
            CREATE_PULL_REQUEST => "source-control-mr-create",
            OPEN_PULL_REQUEST => "source-control-mr-open",
            _ => return self.name_ftl,
        };
        let pull_requests = pull_requests(cx);
        let kind = pull_requests.and_then(|it| it.read(cx).site_kind(shell, cx));
        by_kind(kind.unwrap_or(HostKind::GitHub), self.name_ftl, on_gitlab)
    }

    fn row(self, source_control: &Entity<SourceControl>, shell: WindowId, cx: &App) -> MenuItem {
        let availability = self.availability(source_control, shell, cx);
        let row = MenuItem::literal(self.id, tr(cx, self.name(shell, cx)))
            .icon(self.icon)
            .enabled(availability == CommandAvailability::Enabled);
        match availability {
            CommandAvailability::Disabled(Some(reason)) => row.tooltip(tr(cx, reason)).into(),
            _ => row.into(),
        }
    }
}

pub(super) fn command_rows(
    ids: &[&str],
    source_control: &Entity<SourceControl>,
    shell: WindowId,
    cx: &App,
) -> Vec<MenuItem> {
    let command = |id: &&str| COMMANDS.iter().find(|command| command.id == *id);
    let commands = ids.iter().filter_map(command);
    commands
        .map(|command| command.row(source_control, shell, cx))
        .collect()
}

/// Registers the panel's commands and the rows of its ⋯ menu.
pub fn install_source_control_commands(cx: &mut App) {
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            for &command in COMMANDS {
                if registry.descriptor(command.id).is_none() {
                    registry.register(CommandDescriptor::custom(command.id, HotkeyWindow::Global));
                }
                registry.register_handler(command.id, move |_, window, cx| {
                    run_command(command.run, window, cx);
                    Ok(Value::Null)
                });
                registry.set_availability(command.id, move |cx| {
                    let shell = active_shell_window(cx);
                    match cx.try_global::<SourceControlHandle>() {
                        Some(handle) => command.availability(&handle.0, shell, cx),
                        None => CommandAvailability::Disabled(None),
                    }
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
    in_window(window, cx, move |shell, window, cx| {
        run(&Actions::new(&handle.0, shell), window, cx);
    });
}

pub(crate) fn in_window(
    window: Option<&mut Window>,
    cx: &mut App,
    run: impl FnOnce(WindowId, &mut Window, &mut App) + 'static,
) {
    let run = move |window: &mut Window, cx: &mut App| {
        if let Some(shell) = command_window(Some(&*window), cx) {
            run(shell, window, cx);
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
    let source_control = &handle.0;
    if source_control.read(cx).current(shell).is_none() {
        return Vec::new();
    }
    let rows = |ids: &[&str]| command_rows(ids, source_control, shell, cx);
    let stash = [STASH, STASH_STAGED, APPLY_LATEST_STASH, POP_LATEST_STASH];
    let mut items = rows(&[
        FETCH,
        PULL_REBASE,
        COMMIT_AND_PUSH,
        PUBLISH,
        CREATE_PULL_REQUEST,
    ]);
    items.push(MenuItem::Separator);
    items.extend(rows(&[AMEND, UNDO_COMMIT]));
    items.push(MenuItem::Separator);
    items.extend(rows(&[NEW_BRANCH]));
    items.push(
        MenuItem::submenu("source-control-stash", "source-control-stash", rows(&stash))
            .submenu_icon("stash"),
    );
    items.extend(rows(&[DISCARD_ALL, SET_UP_DRIVERS]));
    items.push(MenuItem::Separator);
    items.extend(rows(&[REFRESH, CLONE, SHOW_IN_FOLDER, OPEN_ON_SITE]));
    items.push(MenuItem::Separator);
    items.extend(rows(&[SETTINGS]));
    items
}
