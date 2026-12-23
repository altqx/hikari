use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Global};
use hikari_os_hooks::{
    HandedOn, RequestCallback, SingleInstance, SingleInstanceLocation, SingleInstanceRequest,
    SingleInstanceRole, save_handed_on, take_handed_on,
};
use hikari_shell::{ForwardedLaunchQueue, LogSeverity, is_modal_dialog_open, log_notice};

use crate::lifecycle::{after_review, tr, tr_args};

const KEPT_SECS: i64 = 3600;
const RETRY: Duration = Duration::from_millis(250);
const CLAIM_TIMEOUT: Duration = Duration::from_secs(5);
const RECLAIM_EVERY: Duration = Duration::from_secs(1);

/// What the next start needs when launches came in too late for this one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct StartAgain {
    /// Files that couldn't be written to the hand-over file.
    pub files: Vec<String>,
    pub activation_token: String,
    pub program: Option<PathBuf>,
}

/// The one running app per user and display, and the files that one start leaves to the next.
#[derive(Clone)]
pub struct Handover {
    kept: Option<PathBuf>,
    instance: Rc<SingleInstance>,
    lists: Rc<RefCell<HandedOn>>,
    program_at_start: Option<PathBuf>,
    unopened: Rc<RefCell<Option<StartAgain>>>,
    leaving: Rc<Cell<bool>>,
}

impl Global for Handover {}

struct AskedWhileQuitting;
impl Global for AskedWhileQuitting {}

struct Waiting;
impl Global for Waiting {}

impl Handover {
    pub fn new(cache: &Path, location: SingleInstanceLocation) -> Self {
        let kept = SingleInstance::trusts_user_files()
            .then(|| cache.join(format!("HandedOn-{}.json", location.tag())));
        Self {
            kept,
            instance: Rc::new(SingleInstance::new(location)),
            lists: Rc::default(),
            program_at_start: running_program(),
            unopened: Rc::default(),
            leaving: Rc::default(),
        }
    }

    /// Adds the files an earlier start left. Their list stays until they are open.
    pub fn take_kept(&self, files: &mut Vec<String>) {
        let Some(kept) = &self.kept else {
            return;
        };
        let lists = take_handed_on(kept, KEPT_SECS);
        for file in lists.to_open.files() {
            if !files.contains(file) {
                files.push(file.clone());
            }
        }
        *self.lists.borrow_mut() = lists;
    }

    /// Whether the running app took `request`. If not, this start opens the files itself.
    /// The first start after an update passes `hand_over: false` and always opens.
    pub fn forwards(
        &self,
        request: &SingleInstanceRequest,
        hand_over: bool,
        wake: RequestCallback,
    ) -> bool {
        self.instance.set_on_request(wake);
        let forwarded =
            self.instance.claim(request, hand_over, CLAIM_TIMEOUT) == SingleInstanceRole::Forwarded;
        if forwarded {
            self.finish_to_open();
        }
        forwarded
    }

    pub fn received(&self) -> Vec<SingleInstanceRequest> {
        self.instance.drain_requests()
    }

    /// Keeps what is still unopened when the app quits, and takes over from an app that didn't answer.
    pub fn install(&self, cx: &mut App) {
        cx.set_global(self.clone());
        let this = self.clone();
        cx.on_app_quit(move |cx| {
            this.keep_unopened(cx);
            async {}
        })
        .detach();
        if self.instance.listening() {
            return;
        }
        let this = self.clone();
        cx.spawn(async move |cx| {
            while !this.leaving.get() && !this.instance.reclaim() {
                cx.background_executor().timer(RECLAIM_EVERY).await;
            }
        })
        .detach();
    }

    fn keep_unopened(&self, cx: &mut App) {
        if self.leaving.replace(true) {
            return;
        }
        *self.unopened.borrow_mut() =
            unopened_launches(cx).map(|(files, token)| self.keep(files, token));
    }

    fn keep(&self, files: Vec<String>, activation_token: String) -> StartAgain {
        let saved = files.is_empty()
            || self
                .kept
                .as_deref()
                .is_some_and(|kept| save_handed_on(kept, &files));
        let covered = |file: &String| files.contains(file);
        if saved && self.lists.borrow().to_open.files().iter().all(covered) {
            self.finish_to_open();
        }
        StartAgain {
            files: if saved { Vec::new() } else { files },
            activation_token,
            program: self.program_at_start.clone(),
        }
    }

    fn finish_to_open(&self) {
        std::mem::take(&mut self.lists.borrow_mut().to_open).finish();
    }

    fn release(&self) {
        self.lists.take();
        self.instance.release();
    }

    /// Lets the next start take over. Call once the app has closed.
    pub fn close(&self) -> Option<StartAgain> {
        self.release();
        self.unopened.take()
    }
}

/// Keeps what is still unopened, then lets the version an AppImage update starts become the running instance.
pub fn give_up_running_instance(cx: &mut App) {
    if let Some(handover) = cx.try_global::<Handover>().cloned() {
        handover.keep_unopened(cx);
        handover.release();
    }
}

/// Linux gives a path ending in " (deleted)" once an update has replaced the program.
fn running_program() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
}

/// Drops the lists of an earlier start once nothing of them waits or loads any more.
pub fn kept_files_opened(cx: &mut App) {
    after_review(finish_opened, cx);
}

fn finish_opened(cx: &mut App) {
    let waiting = cx
        .try_global::<ForwardedLaunchQueue>()
        .is_some_and(|queue| !queue.is_empty());
    if waiting || crate::background_open::is_loading(cx) || crate::windows::is_quitting(cx) {
        return;
    }
    if let Some(handover) = cx.try_global::<Handover>() {
        handover.finish_to_open();
    }
}

/// Names the files that aren't opened because the last two starts ended before they were open.
pub fn tell_given_up(cx: &mut App) {
    let Some(handover) = cx.try_global::<Handover>() else {
        return;
    };
    let given_up = std::mem::take(&mut handover.lists.borrow_mut().given_up);
    if given_up.files().is_empty() {
        return;
    }
    let names: Vec<_> = given_up.files().iter().map(|f| shown_name(f)).collect();
    let title = tr(cx, "session-files-not-opened").to_string();
    let names = [("arg1", names.join(", "))];
    let text = tr_args(cx, "session-closed-twice-while-opening", &names).to_string();
    log_notice(cx, LogSeverity::Warning, title, text);
    given_up.finish();
}

fn shown_name(file: &str) -> String {
    if hikari_shell::is_app_link(file) {
        return file.to_owned();
    }
    let name = Path::new(file).file_name();
    name.map_or_else(|| file.to_owned(), |n| n.to_string_lossy().into_owned())
}

fn unopened_launches(cx: &mut App) -> Option<(Vec<String>, String)> {
    let waiting = cx.default_global::<ForwardedLaunchQueue>().drain();
    let mut files = waiting.files;
    files.extend(waiting.link);
    let token = waiting.activation_token.unwrap_or_default();
    (cx.has_global::<AskedWhileQuitting>() || !files.is_empty()).then_some((files, token))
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
    use hikari_shell::ForwardedRequest;

    fn location(folder: &Path) -> SingleInstanceLocation {
        let name = folder.file_name().expect("a name").to_string_lossy();
        let place = |kind: &str| folder.join(kind).to_string_lossy().into_owned();
        if cfg!(windows) {
            SingleInstanceLocation {
                server: name.to_string(),
                lock: format!(r"Local\{name}"),
            }
        } else {
            SingleInstanceLocation {
                server: place("server"),
                lock: place("lock"),
            }
        }
    }

    fn handover(folder: &Path) -> Handover {
        Handover {
            kept: Some(folder.join("HandedOn-test.json")),
            ..Handover::new(folder, location(folder))
        }
    }

    fn start(folder: &Path) -> Handover {
        let start = handover(folder);
        let request = SingleInstanceRequest::default();
        assert!(!start.forwards(&request, false, std::sync::Arc::new(|| {})));
        start
    }

    fn kept(folder: &Path) -> Vec<String> {
        let mut files = Vec::new();
        handover(folder).take_kept(&mut files);
        files
    }

    fn lists(folder: &Path) -> usize {
        let entries = std::fs::read_dir(folder).expect("folder");
        let names = entries.flatten().map(|entry| entry.file_name());
        names
            .filter(|name| name.to_string_lossy().starts_with("HandedOn-"))
            .count()
    }

    fn queue(files: &[&str], cx: &mut App) {
        cx.default_global::<ForwardedLaunchQueue>()
            .take_request(ForwardedRequest {
                files: files.iter().map(|&file| file.to_owned()).collect(),
                activation_token: "token".into(),
                ..ForwardedRequest::default()
            });
    }

    #[gpui::test]
    fn launches_that_wait_while_closing_open_in_the_next_start(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-handover-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        cx.update(|cx| {
            queue(&["/waiting.ass", "hikarisub://settings/theme"], cx);
            let (files, token) = unopened_launches(cx).expect("starts again");
            assert_eq!(token, "token");
            let again = handover(&folder).keep(files, token);
            assert_eq!(again.files, Vec::<String>::new());
            assert_eq!(unopened_launches(cx), None);
            asked_while_quitting(cx);
            assert!(unopened_launches(cx).is_some());
        });

        let next = handover(&folder);
        let mut files = vec!["/own.ass".to_owned()];
        next.take_kept(&mut files);
        assert_eq!(
            files,
            ["/own.ass", "/waiting.ass", "hikarisub://settings/theme"]
        );
        cx.update(|cx| {
            cx.set_global(next);
            queue(&["/waiting.ass"], cx);
            kept_files_opened(cx);
            assert_eq!(lists(&folder), 1, "a file still waits");
            cx.global_mut::<ForwardedLaunchQueue>().drain();
            kept_files_opened(cx);
            assert_eq!(lists(&folder), 0);
        });
        let _ = std::fs::remove_dir_all(folder);
    }

    #[gpui::test]
    fn a_file_sent_before_an_update_starts_the_next_version_is_kept(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-update-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let updating = start(&folder);
        let late = SingleInstanceRequest {
            files: vec!["/late.ass".into()],
            ..SingleInstanceRequest::default()
        };
        let received = std::thread::scope(|scope| {
            let sent = scope.spawn(|| {
                let later = SingleInstance::new(location(&folder));
                later.claim(&late, true, Duration::from_secs(60))
            });
            let mut received = Vec::new();
            while !sent.is_finished() {
                received.extend(updating.received());
                std::thread::yield_now();
            }
            assert_eq!(sent.join().unwrap(), SingleInstanceRole::Forwarded);
            received
        });
        assert_eq!(received, [late]);

        cx.update(|cx| {
            updating.install(cx);
            queue(&["/late.ass"], cx);
            give_up_running_instance(cx);
            assert!(start(&folder).instance.listening());
            give_up_running_instance(cx);
        });
        let again = updating.close().expect("starts again");
        assert_eq!(again.files, Vec::<String>::new());
        assert_eq!(kept(&folder), ["/late.ass"]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[gpui::test]
    fn an_app_that_runs_alone_keeps_its_files_and_takes_no_place_while_it_quits(
        cx: &mut TestAppContext,
    ) {
        let folder = std::env::temp_dir().join(format!("hikari-alone-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let running = start(&folder);
        let alone = start(&folder);
        assert!(running.instance.listening() && !alone.instance.listening());

        cx.update(|cx| alone.install(cx));
        cx.run_until_parked();
        cx.update(|cx| {
            queue(&["/alone.ass"], cx);
            give_up_running_instance(cx);
        });
        assert_eq!(kept(&folder), ["/alone.ass"]);
        running.close();
        cx.executor().advance_clock(RECLAIM_EVERY * 2);
        cx.run_until_parked();
        assert!(!alone.instance.listening());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[gpui::test]
    fn files_two_starts_ended_on_are_named_and_not_opened_again(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-given-up-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        handover(&folder).keep(vec!["/bad.ass".into()], String::new());
        let taken = || {
            let start = handover(&folder);
            let mut files = Vec::new();
            start.take_kept(&mut files);
            (start, files)
        };
        for _ in 0..2 {
            assert_eq!(taken().1, ["/bad.ass"]);
        }

        let (third, files) = taken();
        assert_eq!(files, Vec::<String>::new());
        let named = third.lists.borrow().given_up.files().to_vec();
        assert_eq!(named, ["/bad.ass"]);
        cx.update(|cx| {
            cx.set_global(third);
            assert_eq!(lists(&folder), 1);
            tell_given_up(cx);
        });
        assert_eq!(lists(&folder), 0);
        let _ = std::fs::remove_dir_all(folder);
    }
}
