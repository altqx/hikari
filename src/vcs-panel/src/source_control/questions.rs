use std::borrow::Cow;
use std::path::Path;

use gpui::{
    App, AppContext as _, Context, Div, Entity, EventEmitter, Focusable as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{ControlColours, FieldError, TextField, rgba};
use hikari_shell::{DialogButton, DialogButtonLook, DialogButtonRole, DialogSpec, dialog_host_for};
use hikari_vcs::{BranchNameProblem, LargeFile, LocalBranch, branch_name_problem};

use super::app::UnsavedDocument;
use super::text::{name_list, tr, tr_args, tr_name};

pub(super) const CANCEL: &str = "cancel";
pub(crate) const GO: &str = "go";
pub(super) const IGNORE: &str = "ignore";
pub(super) const USE_LFS: &str = "lfs";
pub(super) const NEW_BRANCH: &str = "branch";
pub(super) const STASH: &str = "stash";
pub(super) const FORCE: &str = "force";
pub(super) const USE_PASSWORD: &str = "password";
pub(super) const WITHOUT_IGNORE_FILE: &str = "without";

pub(super) const FIELD_WIDTH: f32 = 300.0;

pub(crate) fn button(
    id: &'static str,
    label: &'static str,
    role: DialogButtonRole,
) -> DialogButton {
    DialogButton {
        id: Cow::Borrowed(id),
        label_ftl: Cow::Borrowed(label),
        role,
    }
}

/// A question whose way on loses something, so Enter cancels.
pub(crate) fn danger(
    title: &'static str,
    message: impl Into<SharedString>,
    go_on: &'static str,
) -> DialogSpec {
    DialogSpec::new("sourceControlQuestion", title)
        .message(message)
        .buttons(vec![
            button(GO, go_on, DialogButtonRole::Danger),
            DialogButton::cancel(),
        ])
        .default_button(CANCEL)
}

pub(super) fn discard(paths: &[String], cx: &App) -> DialogSpec {
    let names = name_list(cx, paths.iter().map(String::as_str));
    let question = tr_args(
        cx,
        "source-control-discard-question",
        [("count", paths.len().into())],
    );
    danger(
        "source-control-discard-title",
        format!("{question}\n\n{names}"),
        "source-control-discard",
    )
}

pub(super) fn discard_part(is_line: bool, cx: &App) -> DialogSpec {
    let (title, question) = if is_line {
        (
            "source-control-discard-line-title",
            "source-control-discard-line-question",
        )
    } else {
        (
            "source-control-discard-change-title",
            "source-control-discard-change-question",
        )
    };
    danger(title, tr(cx, question), "source-control-discard")
}

pub(super) fn resolved_with_marks(path: &str, cx: &App) -> DialogSpec {
    danger(
        "source-control-marks-left-title",
        tr_name(cx, "source-control-marks-left-question", path),
        "source-control-marks-left-anyway",
    )
}

pub(super) fn loose_commits(count: usize, cx: &App) -> DialogSpec {
    let question = tr_args(
        cx,
        "source-control-loose-commits-question",
        [("count", count.into())],
    );
    DialogSpec::new(
        "sourceControlQuestion",
        "source-control-loose-commits-title",
    )
    .message(question)
    .buttons(vec![
        button(
            NEW_BRANCH,
            "source-control-new-branch",
            DialogButtonRole::Primary,
        ),
        button(
            GO,
            "source-control-loose-commits-leave",
            DialogButtonRole::Danger,
        ),
        DialogButton::cancel(),
    ])
}

pub(super) fn trust_wide(root: &Path, cx: &App) -> DialogSpec {
    danger(
        "source-control-trust-wide-title",
        tr_name(
            cx,
            "source-control-trust-wide-question",
            &root.to_string_lossy(),
        ),
        "source-control-trust-wide-now",
    )
}

pub(super) fn abort(is_merge: bool, cx: &App) -> DialogSpec {
    let (title, question, go_on) = if is_merge {
        (
            "source-control-abort-merge-title",
            "source-control-abort-merge-question",
            "source-control-abort-merge-now",
        )
    } else {
        (
            "source-control-abort-rebase-title",
            "source-control-abort-rebase-question",
            "source-control-abort-rebase-now",
        )
    };
    danger(title, tr(cx, question), go_on)
}

pub(super) fn leave_merge(cx: &App) -> DialogSpec {
    danger(
        "source-control-leave-merge-title",
        tr(cx, "source-control-leave-merge-question"),
        "source-control-leave-merge-now",
    )
}

pub(super) fn set_up_drivers(lines: &[String], cx: &App) -> DialogSpec {
    let mut message = tr(cx, "source-control-drivers-question").to_string();
    if !lines.is_empty() {
        let lines = tr_args(
            cx,
            "source-control-drivers-lines",
            [("lines", lines.join("\n").into())],
        );
        message = format!("{message}\n\n{lines}");
    }
    DialogSpec::new("sourceControlQuestion", "source-control-drivers-title")
        .message(message)
        .buttons(vec![
            button(GO, "source-control-drivers-now", DialogButtonRole::Primary),
            DialogButton::cancel(),
        ])
}

pub(super) fn drivers_are_set_up(outcome: String) -> DialogSpec {
    DialogSpec::new("sourceControlQuestion", "source-control-drivers-title")
        .message(outcome)
        .buttons(vec![DialogButton::ok()])
}

pub(super) fn drop_stash(message: &str, cx: &App) -> DialogSpec {
    danger(
        "source-control-drop-stash-title",
        tr_name(cx, "source-control-drop-stash-question", message),
        "source-control-drop-stash-now",
    )
}

pub(super) fn delete_branch(name: &str, cx: &App) -> DialogSpec {
    danger(
        "source-control-delete-branch-title",
        tr_name(cx, "source-control-delete-branch-question", name),
        "source-control-delete-branch-now",
    )
}

pub(super) fn delete_unmerged_branch(name: &str, cx: &App) -> DialogSpec {
    danger(
        "source-control-delete-branch-title",
        tr_name(cx, "source-control-delete-unmerged-question", name),
        "source-control-delete-anyway",
    )
}

/// `published_on` is the upstream that already has the last commit.
pub(super) fn undo_commit(published_on: Option<&str>, cx: &App) -> DialogSpec {
    let mut message = tr(cx, "source-control-undo-commit-question").to_string();
    if let Some(upstream) = published_on {
        message.push_str("\n\n");
        message.push_str(&tr_name(cx, "source-control-commit-is-published", upstream));
    }
    danger(
        "source-control-undo-commit-title",
        message,
        "source-control-undo-commit-now",
    )
}

pub(super) fn amend_published(upstream: &str, cx: &App) -> DialogSpec {
    danger(
        "source-control-amend-title",
        tr_name(cx, "source-control-commit-is-published", upstream),
        "source-control-amend-anyway",
    )
}

pub(super) fn merge(name: &str, into: &str, cx: &App) -> DialogSpec {
    let names = [("name", name.into()), ("into", into.into())];
    DialogSpec::new("sourceControlQuestion", "source-control-merge-title")
        .message(tr_args(cx, "source-control-merge-question", names))
        .buttons(vec![
            button(GO, "source-control-merge-now", DialogButtonRole::Primary),
            DialogButton::cancel(),
        ])
}

/// `on` is the remote branch that has other commits.
pub(super) fn rejected_push(on: &str, can_force: bool, cx: &App) -> DialogSpec {
    let mut buttons = vec![button(
        GO,
        "source-control-pull-and-push",
        DialogButtonRole::Primary,
    )];
    if can_force {
        buttons.push(button(
            FORCE,
            "source-control-force-push",
            DialogButtonRole::Danger,
        ));
    }
    buttons.push(DialogButton::cancel());
    DialogSpec::new("sourceControlQuestion", "source-control-rejected-title")
        .message(tr_name(cx, "source-control-rejected-question", on))
        .buttons(buttons)
        .default_button(GO)
}

pub(super) fn sign_in_first(host: &str, cx: &App) -> DialogSpec {
    DialogSpec::new(
        "sourceControlQuestion",
        "source-control-account-sign-in-title",
    )
    .message(tr_name(cx, "source-control-sign-in-first", host))
    .buttons(vec![
        button(
            GO,
            "source-control-account-sign-in",
            DialogButtonRole::Primary,
        ),
        button(
            USE_PASSWORD,
            "source-control-use-password",
            DialogButtonRole::Secondary,
        ),
        DialogButton::cancel(),
    ])
    .default_button(GO)
}

pub(super) fn force_push(on: &str, cx: &App) -> DialogSpec {
    danger(
        "source-control-force-push-title",
        tr_name(cx, "source-control-force-push-question", on),
        "source-control-force-push-now",
    )
}

pub(super) fn new_host(host: &str, fingerprint: &str, cx: &App) -> DialogSpec {
    DialogSpec::new(SIGN_IN_DIALOG, "source-control-new-host-title")
        .message(tr_name(cx, "source-control-new-host-question", host))
        .detail(fingerprint.to_owned())
        .buttons(vec![
            button(GO, "source-control-trust-host", DialogButtonRole::Secondary),
            DialogButton::cancel(),
        ])
        .default_button(CANCEL)
}

pub(super) fn remove_lock(root: &Path, cx: &App) -> DialogSpec {
    let name = root.file_name().unwrap_or(root.as_os_str());
    danger(
        "source-control-lock-title",
        tr_name(cx, "source-control-lock-question", &name.to_string_lossy()),
        "source-control-lock-remove",
    )
}

/// What else can be done with large files than to commit them.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct LargeFileWays {
    /// Git goes on following a file it knows, whatever `.gitignore` says.
    pub can_ignore: bool,
    pub has_lfs: bool,
}

pub(super) fn large_files(files: &[LargeFile], ways: LargeFileWays, cx: &App) -> DialogSpec {
    let sizes: Vec<String> = files
        .iter()
        .map(|file| {
            let values = [
                ("name", (&*file.path).into()),
                ("size", size(file.bytes).into()),
            ];
            tr_args(cx, "source-control-large-file", values).to_string()
        })
        .collect();
    let names = name_list(cx, sizes.iter().map(String::as_str));
    let why = tr(cx, "source-control-large-files-why");
    let mut buttons = Vec::new();
    if ways.can_ignore {
        buttons.push(button(
            IGNORE,
            "source-control-add-to-gitignore",
            DialogButtonRole::Primary,
        ));
    }
    if ways.has_lfs {
        buttons.push(button(
            USE_LFS,
            "source-control-track-with-lfs",
            DialogButtonRole::Secondary,
        ));
    }
    buttons.push(button(
        GO,
        "source-control-commit-anyway",
        DialogButtonRole::Secondary,
    ));
    buttons.push(DialogButton::cancel());
    DialogSpec::new("sourceControlQuestion", "source-control-large-files-title")
        .message(format!("{names}\n\n{why}"))
        .buttons(buttons)
}

fn size(bytes: u64) -> String {
    const MB: f64 = (1 << 20) as f64;
    let mb = bytes as f64 / MB;
    if mb < 1000.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1024.0)
    }
}

pub(super) fn unsaved_work(documents: &[UnsavedDocument], can_stash: bool, cx: &App) -> DialogSpec {
    let question = tr_args(
        cx,
        "source-control-unsaved-question",
        [("count", documents.len().into())],
    );
    let names = name_list(cx, documents.iter().map(|document| &*document.title));
    let mut buttons = vec![button(
        GO,
        "source-control-save-and-continue",
        DialogButtonRole::Primary,
    )];
    if can_stash {
        buttons.push(button(
            STASH,
            "source-control-stash-and-continue",
            DialogButtonRole::Secondary,
        ));
    }
    buttons.push(DialogButton::cancel());
    DialogSpec::new("sourceControlQuestion", "source-control-unsaved-title")
        .message(format!("{question}\n\n{names}"))
        .buttons(buttons)
}

pub(super) fn start_repository(gitignore: &str, cx: &App) -> DialogSpec {
    let about = tr(cx, "source-control-start-about");
    let lines = gitignore.lines().collect::<Vec<_>>().join("  ");
    DialogSpec::new("sourceControlQuestion", "source-control-start-title")
        .message(format!("{about}\n\n{lines}"))
        .buttons(vec![
            button(GO, "source-control-start-now", DialogButtonRole::Primary),
            button(
                WITHOUT_IGNORE_FILE,
                "source-control-start-without-gitignore",
                DialogButtonRole::Secondary,
            ),
            DialogButton::cancel(),
        ])
}

const NAME_DIALOG: &str = "sourceControlBranchName";

pub(super) struct Accepted;

/// Presses the dialog's way on when `body` says that Enter accepts it.
pub(super) fn accept_on_enter<V: EventEmitter<Accepted> + 'static>(
    body: &Entity<V>,
    dialog: &'static str,
    window: &Window,
    cx: &mut App,
) {
    let window = window.window_handle().window_id();
    cx.subscribe(body, move |_, _: &Accepted, cx| {
        if let Some(host) = dialog_host_for(window, cx)
            && host.read(cx).top_id() == Some(dialog)
        {
            host.update(cx, |host, cx| {
                host.choose(Some(GO), cx);
            });
        }
    })
    .detach();
}

pub(super) struct BranchName {
    field: Entity<InputState>,
    branches: Vec<LocalBranch>,
}

impl EventEmitter<Accepted> for BranchName {}

impl BranchName {
    pub fn text(&self, cx: &App) -> String {
        self.field.read(cx).value().trim().to_owned()
    }

    fn problem(&self, cx: &App) -> Option<BranchNameProblem> {
        branch_name_problem(&self.text(cx), &self.branches)
    }
}

impl Render for BranchName {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problem = match self.problem(cx) {
            Some(BranchNameProblem::NotAllowed) => {
                Some(tr(cx, "source-control-branch-name-not-allowed"))
            }
            Some(BranchNameProblem::Taken) => Some(tr_name(
                cx,
                "source-control-branch-name-taken",
                &self.text(cx),
            )),
            Some(BranchNameProblem::Empty) | None => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .w(px(FIELD_WIDTH))
            .child(
                TextField::new("branch-name", &self.field)
                    .aria_label(tr(cx, "source-control-branch-name"))
                    .error(problem.is_some()),
            )
            .children(problem.map(|problem| FieldError::new("branch-name-problem", problem)))
    }
}

/// Asks for a new local branch name, starting from `name`.
pub(super) fn branch_name(
    title: &'static str,
    accept: &'static str,
    name: &str,
    branches: Vec<LocalBranch>,
    window: &mut Window,
    cx: &mut App,
) -> (DialogSpec, Entity<BranchName>) {
    let name = SharedString::from(name.to_owned());
    let body = cx.new(|cx| {
        let field = cx.new(|cx| InputState::new(window, cx).default_value(name));
        cx.subscribe(
            &field,
            |this: &mut BranchName, _, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    cx.notify();
                    cx.refresh_windows();
                }
                InputEvent::PressEnter { .. } if this.problem(cx).is_none() => cx.emit(Accepted),
                _ => {}
            },
        )
        .detach();
        BranchName { field, branches }
    });
    let field = body.read(cx).field.clone();
    field.update(cx, |field, cx| {
        field.select_all(window, cx);
    });
    accept_on_enter(&body, NAME_DIALOG, window, cx);
    let state = body.clone();
    let spec = DialogSpec::new(NAME_DIALOG, title)
        .body(body.clone())
        .buttons(vec![
            button(GO, accept, DialogButtonRole::Primary),
            DialogButton::cancel(),
        ])
        .button_state(move |id, cx| {
            (id == GO).then(|| DialogButtonLook {
                label: None,
                enabled: state.read(cx).problem(cx).is_none(),
            })
        })
        .default_button(GO)
        .initial_focus(field.read(cx).focus_handle(cx));
    (spec, body)
}

pub(super) const SIGN_IN_DIALOG: &str = "sourceControlSignIn";

/// The fields that answer one sign-in prompt. Nothing keeps them after the dialog.
pub(super) struct SignInFields {
    user: Option<Entity<InputState>>,
    secret: Entity<InputState>,
    secret_label: &'static str,
    warning: Option<&'static str>,
}

impl EventEmitter<Accepted> for SignInFields {}

impl SignInFields {
    pub fn user_and_secret(&self, cx: &App) -> (String, String) {
        let user = self.user.as_ref();
        (
            user.map_or_else(String::new, |user| user.read(cx).value().trim().to_owned()),
            self.secret.read(cx).value().to_string(),
        )
    }

    fn is_complete(&self, cx: &App) -> bool {
        let (user, secret) = self.user_and_secret(cx);
        !secret.is_empty() && (self.user.is_none() || !user.is_empty())
    }
}

impl Render for SignInFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let user = self
            .user
            .as_ref()
            .map(|user| labelled("sign-in-user", tr(cx, "source-control-user-name"), user, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(FIELD_WIDTH))
            .children(
                self.warning
                    .map(|warning| FieldError::new("sign-in-warning", tr(cx, warning))),
            )
            .children(user)
            .child(labelled(
                "sign-in-secret",
                tr(cx, self.secret_label),
                &self.secret,
                cx,
            ))
    }
}

pub(crate) fn labelled(
    id: &'static str,
    label: SharedString,
    field: &Entity<InputState>,
    cx: &App,
) -> Div {
    let c = ControlColours::active(cx);
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(div().text_color(rgba(c.muted)).child(label.clone()))
        .child(TextField::new(id, field).aria_label(label))
}

/// Asks for the password or token at `address`, and for the user name unless Git has it.
pub(super) fn sign_in(
    address: &str,
    user: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> (DialogSpec, Entity<SignInFields>) {
    let site = address.split_once("://").map_or(address, |(_, site)| site);
    let about = match user.filter(|user| !user.is_empty()) {
        Some(user) => {
            let names = [("name", site.into()), ("user", user.into())];
            tr_args(cx, "source-control-sign-in-as", names)
        }
        None => tr_name(cx, "source-control-sign-in-to", site),
    };
    let label = "source-control-password-or-token";
    let warning = address
        .starts_with("http://")
        .then_some("source-control-sign-in-not-encrypted");
    sign_in_dialog(about, user.is_none(), label, warning, window, cx)
}

/// Asks for one secret, and names what it is for.
pub(super) fn secret(
    about: &'static str,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) -> (DialogSpec, Entity<SignInFields>) {
    let about = tr_name(cx, about, name);
    sign_in_dialog(about, false, "source-control-password", None, window, cx)
}

fn sign_in_dialog(
    about: SharedString,
    asks_user: bool,
    secret_label: &'static str,
    warning: Option<&'static str>,
    window: &mut Window,
    cx: &mut App,
) -> (DialogSpec, Entity<SignInFields>) {
    let body = cx.new(|cx| {
        let user = asks_user.then(|| cx.new(|cx| InputState::new(window, cx)));
        let secret = cx.new(|cx| InputState::new(window, cx).masked(true));
        for field in user.iter().chain([&secret]) {
            cx.subscribe(
                field,
                |this: &mut SignInFields, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => cx.refresh_windows(),
                    InputEvent::PressEnter { .. } if this.is_complete(cx) => cx.emit(Accepted),
                    _ => {}
                },
            )
            .detach();
        }
        SignInFields {
            user,
            secret,
            secret_label,
            warning,
        }
    });
    accept_on_enter(&body, SIGN_IN_DIALOG, window, cx);
    let fields = body.read(cx);
    let first = fields.user.as_ref().unwrap_or(&fields.secret);
    let first = first.read(cx).focus_handle(cx);
    let state = body.clone();
    let spec = DialogSpec::new(SIGN_IN_DIALOG, "source-control-sign-in")
        .message(about)
        .body(body.clone())
        .buttons(vec![
            button(GO, "source-control-sign-in", DialogButtonRole::Primary),
            DialogButton::cancel(),
        ])
        .button_state(move |id, cx| {
            (id == GO).then(|| DialogButtonLook {
                label: None,
                enabled: state.read(cx).is_complete(cx),
            })
        })
        .default_button(GO)
        .initial_focus(first);
    (spec, body)
}
