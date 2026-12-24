use std::time::Duration;

use futures::{FutureExt as _, select_biased};
use gpui::{
    App, AppContext as _, AsyncWindowContext, Context, Entity, EventEmitter, Focusable as _,
    IntoElement, ParentElement as _, Render, Styled as _, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::{DialogButton, DialogButtonLook, DialogButtonRole, DialogSpec};
use hikari_vcs::{Committer, GitEngine};

use super::flow::{Flow, Stop, ask};
use super::questions::{Accepted, FIELD_WIDTH, GO, accept_on_enter, button, labelled};
use super::text::tr;

pub(super) const COMMITTER_DIALOG: &str = "sourceControlCommitter";
const LONGEST_LOOK: Duration = Duration::from_secs(5);

/// Asks who is committing when Git doesn't know, and keeps the answer in the user's Git settings.
pub(super) async fn name_committer(flow: &Flow, cx: &mut AsyncWindowContext) -> Result<(), Stop> {
    let Some(known) = flow.job(cx, GitEngine::missing_committer).await? else {
        return Ok(());
    };
    let account = of_account(flow, cx).await.unwrap_or_default();
    let either = |known: String, other| if known.is_empty() { other } else { known };
    let suggested = Committer {
        name: either(known.name, account.name),
        email: either(known.email, account.email),
    };
    let mut asked = None;
    ask(cx, |window, cx| {
        let (spec, fields) = who_is_committing(suggested, window, cx);
        asked = Some(fields);
        spec
    })
    .await?;
    let answer = asked.map(|fields| fields.read_with(cx, |fields, cx| fields.committer(cx)));
    let committer = answer.ok_or(Stop::ByUser)?;
    flow.job(cx, move |git, root| git.set_committer(root, &committer))
        .await
}

/// The same, for a pull that may merge or rebase.
pub(super) async fn name_committer_to_pull(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
) -> Result<(), Stop> {
    if flow.job(cx, GitEngine::pull_may_commit).await? {
        name_committer(flow, cx).await?;
    }
    Ok(())
}

async fn of_account(flow: &Flow, cx: &mut AsyncWindowContext) -> Option<Committer> {
    let (hosts, addresses) = flow.source_control.read_with(cx, |it, _| {
        Some((it.hosts()?, it.repository(&flow.root)?.addresses()))
    })?;
    let looking = cx.background_spawn(async move { hosts.committer(&addresses) });
    let mut looking = looking.fuse();
    let mut too_long = cx.background_executor().timer(LONGEST_LOOK).fuse();
    select_biased! {
        found = looking => found,
        () = too_long => None,
    }
}

struct CommitterFields {
    name: Entity<InputState>,
    email: Entity<InputState>,
}

impl EventEmitter<Accepted> for CommitterFields {}

impl CommitterFields {
    fn committer(&self, cx: &App) -> Committer {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        Committer {
            name: text(&self.name),
            email: text(&self.email),
        }
    }
}

impl Render for CommitterFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = tr(cx, "source-control-committer-name");
        let email = tr(cx, "source-control-committer-email");
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(FIELD_WIDTH))
            .child(labelled("committer-name", name, &self.name, cx))
            .child(labelled("committer-email", email, &self.email, cx))
    }
}

fn who_is_committing(
    suggested: Committer,
    window: &mut Window,
    cx: &mut App,
) -> (DialogSpec, Entity<CommitterFields>) {
    let body = cx.new(|cx| {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(suggested.name));
        let email = cx.new(|cx| InputState::new(window, cx).default_value(suggested.email));
        for field in [&name, &email] {
            cx.subscribe(
                field,
                |this: &mut CommitterFields, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => cx.refresh_windows(),
                    InputEvent::PressEnter { .. } if this.committer(cx).is_complete() => {
                        cx.emit(Accepted);
                    }
                    _ => {}
                },
            )
            .detach();
        }
        CommitterFields { name, email }
    });
    accept_on_enter(&body, COMMITTER_DIALOG, window, cx);
    let first = body.read(cx).name.read(cx).focus_handle(cx);
    let state = body.clone();
    let spec = DialogSpec::new(COMMITTER_DIALOG, "source-control-committer-title")
        .message(tr(cx, "source-control-committer-about"))
        .body(body.clone())
        .buttons(vec![
            button(GO, "source-control-committer-go", DialogButtonRole::Primary),
            DialogButton::cancel(),
        ])
        .button_state(move |id, cx| {
            (id == GO).then(|| DialogButtonLook {
                label: None,
                enabled: state.read(cx).committer(cx).is_complete(),
            })
        })
        .default_button(GO)
        .initial_focus(first);
    (spec, body)
}
