use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use gpui::{App, Global};

const PATIENCE: Duration = Duration::from_secs(1);

/// The folders whose drives still owe an answer. Without this global every question is answered in place.
struct Drives {
    patience: Duration,
    silent: HashMap<PathBuf, Weak<()>>,
}

impl Global for Drives {}

pub(crate) fn install(cx: &mut App) {
    install_with_patience(PATIENCE, cx);
}

pub(crate) fn install_with_patience(patience: Duration, cx: &mut App) {
    cx.set_global(Drives {
        patience,
        silent: HashMap::new(),
    });
}

/// The answer to `question` about `file`, or `None` when its drive doesn't answer soon. Until it does, further
/// questions about that folder get `None` at once.
pub(crate) fn ask_drive<T: Send + 'static>(
    file: &Path,
    question: impl FnOnce(&Path) -> T + Send + 'static,
    cx: &mut App,
) -> Option<T> {
    let patience = cx.try_global::<Drives>().map(|drives| drives.patience);
    ask_drive_for(patience.unwrap_or_default(), file, question, cx)
}

/// [`ask_drive`] with its own `patience`, for what the user asked for and waits for.
pub(crate) fn ask_drive_for<T: Send + 'static>(
    patience: Duration,
    file: &Path,
    question: impl FnOnce(&Path) -> T + Send + 'static,
    cx: &mut App,
) -> Option<T> {
    if !cx.has_global::<Drives>() {
        return Some(question(file));
    }
    let drives = cx.global_mut::<Drives>();
    drives.silent.retain(|_, asked| asked.strong_count() > 0);
    let folder = file.parent().unwrap_or(file).to_path_buf();
    if drives.silent.contains_key(&folder) {
        return None;
    }
    let asking = Arc::new(());
    let asked = Arc::downgrade(&asking);
    let (answer, answered) = channel();
    let file = file.to_path_buf();
    let ask = move || {
        let _asking = asking;
        let _ = answer.send(question(&file));
    };
    thread::Builder::new()
        .name("ask-drive".into())
        .spawn(ask)
        .ok()?;
    let answer = answered.recv_timeout(patience).ok();
    if answer.is_none() {
        drives.silent.insert(folder, asked);
    }
    answer
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::TestAppContext;
    use serde_json::Value;

    use super::*;
    use crate::background_save::tests::Desk;
    use crate::background_save::{drain, target_of};
    use crate::file_bars::changed_on_disk;
    use crate::lifecycle::save_active;

    #[gpui::test]
    fn a_save_goes_on_without_an_answer_and_still_never_replaces_a_change(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("silent", cx);
            desk.start.send(()).unwrap();
            let id = desk.open(cx);
            desk.save(id, "new", Some("a.ass"), cx);
            drain(cx);
            let file = desk.folder.join("a.ass");

            install_with_patience(Duration::from_secs(60), cx);
            assert_eq!(ask_drive(&file, Path::exists, cx), Some(true));
            let (wake, asleep) = channel::<()>();
            let sleep = move |_: &Path| asleep.recv().is_ok();
            assert_eq!(ask_drive_for(Duration::ZERO, &file, sleep, cx), None);
            assert_eq!(ask_drive(&file, Path::exists, cx), None, "without waiting");

            desk.type_text(id, "mine", cx);
            assert_eq!(save_active(None, cx).unwrap()["saving"], Value::Bool(true));
            drain(cx);
            assert!(desk.text("a.ass").contains("mine"));

            fs::write(&file, "theirs").unwrap();
            desk.type_text(id, "mine again", cx);
            assert_eq!(save_active(None, cx).unwrap()["saving"], Value::Bool(true));
            drain(cx);
            assert_eq!(desk.text("a.ass"), "theirs");
            assert!(desk.is_dirty(id, cx) && changed_on_disk(id, cx));

            let other_name = desk.folder.join("folder/../a.ass");
            fs::create_dir(desk.folder.join("folder")).unwrap();
            let (wake_other, asleep) = channel::<()>();
            let sleep = move |_: &Path| asleep.recv().is_ok();
            assert_eq!(ask_drive_for(Duration::ZERO, &other_name, sleep, cx), None);
            assert_ne!(target_of(&other_name, cx), target_of(&file, cx));

            wake.send(()).unwrap();
            wake_other.send(()).unwrap();
            for name in [&file, &other_name] {
                while ask_drive(name, Path::exists, cx).is_none() {
                    thread::yield_now();
                }
            }
            assert_eq!(target_of(&other_name, cx), target_of(&file, cx));
        });
    }
}
