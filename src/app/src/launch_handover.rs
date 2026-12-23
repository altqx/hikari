use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Global};
use hikari_os_hooks::{
    SingleInstancePayload, SingleInstanceServer, save_handed_on, take_handed_on,
};
use hikari_shell::{ForwardedLaunchQueue, is_modal_dialog_open};

const KEPT_SECS: i64 = 3600;
const RETRY: Duration = Duration::from_millis(250);

/// What the next start needs when launches came in too late for this one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct StartAgain {
    /// Files that couldn't be written to the hand-over file.
    pub files: Vec<String>,
    pub activation_token: String,
    pub program: Option<PathBuf>,
}

/// qt-final's `takeHandedOn`/`saveHandedOn`: files sent while the app closes open in the next start.
#[derive(Clone)]
pub struct Handover {
    kept: PathBuf,
    program_at_start: Option<PathBuf>,
    server: Rc<RefCell<Option<SingleInstanceServer>>>,
    unopened: Rc<RefCell<Option<StartAgain>>>,
}

impl Global for Handover {}

struct AskedWhileQuitting;
impl Global for AskedWhileQuitting {}

struct Waiting;
impl Global for Waiting {}

impl Handover {
    pub fn new(cache: PathBuf, instance: &str) -> Self {
        Self {
            kept: cache.join(format!("HandedOn-{instance}.json")),
            program_at_start: running_program(),
            server: Rc::default(),
            unopened: Rc::default(),
        }
    }

    pub fn take_kept(&self, files: &mut Vec<String>) {
        files.extend(take_handed_on(&self.kept, KEPT_SECS));
    }

    pub fn listen(&self, server: SingleInstanceServer) {
        *self.server.borrow_mut() = Some(server);
    }

    pub fn received(&self) -> Vec<SingleInstancePayload> {
        self.server
            .borrow()
            .as_ref()
            .map(SingleInstanceServer::drain)
            .unwrap_or_default()
    }

    /// Keeps what is still unopened when the app quits.
    pub fn install(&self, cx: &mut App) {
        cx.set_global(self.clone());
        cx.on_app_quit(|cx| {
            give_up_running_instance(cx);
            async {}
        })
        .detach();
    }

    fn close(&self, cx: &mut App) {
        let Some(server) = self.server.take() else {
            return;
        };
        let again = unopened_launches(server.close(), cx).map(|(files, token)| {
            let saved = files.is_empty() || save_handed_on(&self.kept, &files);
            StartAgain {
                files: if saved { Vec::new() } else { files },
                activation_token: token,
                program: self.program_at_start.clone(),
            }
        });
        *self.unopened.borrow_mut() = again;
    }

    pub fn start_again(&self) -> Option<StartAgain> {
        self.unopened.take()
    }
}

/// Keeps what is still unopened, then lets the version an AppImage update starts become the running instance.
pub fn give_up_running_instance(cx: &mut App) {
    if let Some(handover) = cx.try_global::<Handover>().cloned() {
        handover.close(cx);
    }
}

/// Linux gives a path ending in " (deleted)" once an update has replaced the program.
fn running_program() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
}

fn unopened_launches(
    late: Vec<SingleInstancePayload>,
    cx: &mut App,
) -> Option<(Vec<String>, String)> {
    let waiting = cx.default_global::<ForwardedLaunchQueue>().drain();
    let asked = cx.has_global::<AskedWhileQuitting>() || !late.is_empty();
    let mut token = waiting.activation_token.unwrap_or_default();
    let mut files = waiting.files;
    files.extend(waiting.link);
    for payload in late {
        files.extend(payload.files);
        if !payload.activation_token.is_empty() {
            token = payload.activation_token;
        }
    }
    (asked || !files.is_empty()).then_some((files, token))
}

/// A launch without files while the quit review is open starts the app again if the quit goes on.
pub fn asked_while_quitting(cx: &mut App) {
    cx.set_global(AskedWhileQuitting);
}

pub fn quit_cancelled(cx: &mut App) {
    if cx.has_global::<AskedWhileQuitting>() {
        cx.remove_global::<AskedWhileQuitting>();
    }
}

/// Runs `open` now, or once no question is open. Calls made while waiting share one retry.
pub fn when_free(open: fn(&mut App), cx: &mut App) {
    if !is_modal_dialog_open(cx) {
        open(cx);
        return;
    }
    if cx.has_global::<Waiting>() {
        return;
    }
    cx.set_global(Waiting);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(RETRY).await;
        cx.update(|cx| {
            cx.remove_global::<Waiting>();
            when_free(open, cx);
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use hikari_os_hooks::{AcquireOutcome, InstanceEndpoint, acquire_if_free, acquire_or_forward};
    use hikari_shell::ForwardedRequest;

    #[gpui::test]
    fn a_file_sent_before_an_update_starts_the_next_version_is_kept(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-update-{}", std::process::id()));
        let endpoint = InstanceEndpoint::for_scope(&folder, "update").expect("an endpoint");
        let handover = Handover::new(folder.clone(), endpoint.id());
        let server = acquire_if_free(endpoint.clone(), None).expect("a free endpoint");
        handover.listen(server.expect("the running instance"));
        let late = SingleInstancePayload {
            files: vec!["/late.ass".into()],
            ..SingleInstancePayload::default()
        };
        let sent = acquire_or_forward(endpoint.clone(), &late, None);
        assert!(matches!(sent, Ok(AcquireOutcome::Forwarded)));

        cx.update(|cx| {
            handover.install(cx);
            give_up_running_instance(cx);
            let next_version = acquire_if_free(endpoint, None).expect("the endpoint is free");
            assert!(next_version.is_some());
            give_up_running_instance(cx);
        });
        let again = handover.start_again().expect("starts again");
        assert_eq!(again.files, Vec::<String>::new());
        let mut files = Vec::new();
        handover.take_kept(&mut files);
        assert_eq!(files, ["/late.ass"]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[gpui::test]
    fn launches_that_come_while_closing_open_in_the_next_start(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-handover-{}", std::process::id()));
        let handover = Handover::new(folder.clone(), "test");
        let late = SingleInstancePayload {
            files: vec!["/late.ass".into()],
            activation_token: "token".into(),
            ..SingleInstancePayload::default()
        };
        cx.update(|cx| {
            let mut queue = ForwardedLaunchQueue::new();
            queue.take_request(ForwardedRequest {
                files: vec!["/waiting.ass".into(), "hikarisub://settings/theme".into()],
                ..ForwardedRequest::default()
            });
            cx.set_global(queue);
            let (files, token) = unopened_launches(vec![late], cx).expect("starts again");
            assert_eq!(token, "token");
            assert!(save_handed_on(&handover.kept, &files));
            assert_eq!(unopened_launches(Vec::new(), cx), None);
            asked_while_quitting(cx);
            assert!(unopened_launches(Vec::new(), cx).is_some());
        });

        let mut files = vec!["/own.ass".to_owned()];
        handover.take_kept(&mut files);
        handover.take_kept(&mut files);
        assert_eq!(
            files,
            [
                "/own.ass",
                "/waiting.ass",
                "hikarisub://settings/theme",
                "/late.ass"
            ]
        );
        let _ = std::fs::remove_dir_all(folder);
    }
}
