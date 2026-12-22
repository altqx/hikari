use std::path::PathBuf;
use std::pin::pin;
use std::sync::mpsc as blocking;

use futures::channel::mpsc;
use futures::{FutureExt as _, StreamExt as _, select_biased};
use gpui::{App, AsyncWindowContext, Window};
use hikari_shell::{LogSeverity, dialog_host_for};
use hikari_vcs::{AskpassBridge, GitEngine, SignInPrompt, VcsFailure};

use super::flow::{Stop, ask, say};
use super::questions::{self, SIGN_IN_DIALOG};

/// A prompt that Git or SSH waits on. Dropping `answer` refuses it.
pub(super) struct Asked {
    prompt: SignInPrompt,
    answer: blocking::Sender<String>,
}

pub(super) type PromptSender = mpsc::UnboundedSender<Asked>;

/// Runs `job` with a Git whose sign-in prompts go to `asked`. Without a `helper` they fail.
pub(super) fn with_prompts<T>(
    git: &GitEngine,
    helper: Option<PathBuf>,
    asked: PromptSender,
    job: impl FnOnce(&GitEngine) -> T,
) -> T {
    let bridge = AskpassBridge::start(move |prompt| {
        let (answer, answered) = blocking::channel();
        asked.unbounded_send(Asked { prompt, answer }).ok()?;
        answered.recv().ok()
    });
    match (helper, bridge) {
        (Some(helper), Ok(bridge)) => {
            let mut git = git.clone();
            git.set_askpass(&helper, &bridge);
            job(&git)
        }
        _ => job(git),
    }
}

/// Git asks for the user name and the password apart, and the user gives both at once.
struct GivenPassword {
    address: String,
    user: String,
    password: String,
}

/// Waits for `running` and shows its sign-in prompts meanwhile. After a refused one, it refuses
/// the rest, and the failure that follows is the user's choice.
pub(super) async fn answer_prompts<T>(
    running: impl Future<Output = Result<T, VcsFailure>>,
    mut prompts: mpsc::UnboundedReceiver<Asked>,
    cx: &mut AsyncWindowContext,
) -> Result<T, Stop> {
    let mut running = pin!(running.fuse());
    let mut given = None;
    let mut is_refused = false;
    let result = loop {
        let asked = select_biased! {
            result = running => break result,
            asked = prompts.select_next_some() => asked,
        };
        if is_refused {
            continue;
        }
        let ended = {
            let mut answering = pin!(answer(asked, &mut given, cx).fuse());
            select_biased! {
                result = running => Some(result),
                answered = answering => {
                    is_refused = answered.is_err();
                    None
                }
            }
        };
        if let Some(result) = ended {
            let _ = cx.update(|window, cx| close_dialog(SIGN_IN_DIALOG, window, cx));
            break result;
        }
    };
    result.map_err(|failure| {
        if is_refused {
            Stop::ByUser
        } else {
            Stop::Failed(failure)
        }
    })
}

/// Closes the dialog `id` if it is the top one, as Escape does.
pub(super) fn close_dialog(id: &str, window: &Window, cx: &mut App) {
    if let Some(host) = dialog_host_for(window.window_handle().window_id(), cx)
        && host.read(cx).top_id() == Some(id)
    {
        host.update(cx, |host, cx| {
            host.choose(None, cx);
        });
    }
}

async fn answer(
    asked: Asked,
    given: &mut Option<GivenPassword>,
    cx: &mut AsyncWindowContext,
) -> Result<(), Stop> {
    let answer = match asked.prompt {
        SignInPrompt::Touch => {
            say(cx, LogSeverity::Info, "source-control-touch-key");
            return Ok(());
        }
        SignInPrompt::UserName { address } => {
            let mut fields = None;
            ask(cx, |window, cx| {
                let (spec, body) = questions::sign_in(&address, None, window, cx);
                fields = Some(body);
                spec
            })
            .await?;
            let (user, password) = read(fields, cx)?;
            *given = Some(GivenPassword {
                address,
                user: user.clone(),
                password,
            });
            user
        }
        SignInPrompt::Password { address, user } => {
            let same = given
                .take()
                .filter(|given| given.address == address && given.user == user);
            match same {
                Some(given) => given.password,
                None => {
                    ask_secret(cx, |window, cx| {
                        questions::sign_in(&address, Some(&user), window, cx)
                    })
                    .await?
                }
            }
        }
        SignInPrompt::SshPassword { account } => {
            ask_secret(cx, |window, cx| {
                let about = "source-control-ssh-password-for";
                questions::secret(about, &account, window, cx)
            })
            .await?
        }
        SignInPrompt::Passphrase { key } => {
            ask_secret(cx, |window, cx| {
                let about = "source-control-passphrase-for";
                questions::secret(about, &key, window, cx)
            })
            .await?
        }
        SignInPrompt::Other(text) => {
            ask_secret(cx, |window, cx| {
                questions::secret("source-control-git-asks", &text, window, cx)
            })
            .await?
        }
        SignInPrompt::NewHost { host, fingerprint } => {
            ask(cx, |_, cx| questions::new_host(&host, &fingerprint, cx)).await?;
            "yes".to_owned()
        }
    };
    let _ = asked.answer.send(answer);
    Ok(())
}

type Fields = gpui::Entity<questions::SignInFields>;

async fn ask_secret(
    cx: &mut AsyncWindowContext,
    question: impl FnOnce(&mut Window, &mut App) -> (hikari_shell::DialogSpec, Fields),
) -> Result<String, Stop> {
    let mut fields = None;
    ask(cx, |window, cx| {
        let (spec, body) = question(window, cx);
        fields = Some(body);
        spec
    })
    .await?;
    Ok(read(fields, cx)?.1)
}

fn read(fields: Option<Fields>, cx: &AsyncWindowContext) -> Result<(String, String), Stop> {
    let fields = fields.ok_or(Stop::ByUser)?;
    Ok(fields.read_with(cx, |fields, cx| fields.user_and_secret(cx)))
}
