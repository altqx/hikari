use hikari_document::LoadCompletion;
use hikari_task_pool::TaskPool;
use hikari_workspace::{BackgroundOpenCoordinator, OpenEntryPoint, PROGRESS_TOAST_DELAY};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[test]
fn background_open_defers_toast_and_loads_off_thread() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("hikari-bgopen-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("script.ass");
    std::fs::write(
        &path,
        b"[Script Info]\nTitle: BG\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello\n",
    )
    .unwrap();

    let pool = TaskPool::new(2);
    let mut coord = BackgroundOpenCoordinator::new();
    let t0 = Instant::now();
    let job = coord.start(
        &pool,
        path.clone(),
        OpenEntryPoint::FileOpen,
        None,
        None,
        t0,
    );
    assert_eq!(coord.active_count(), 1);

    let early = coord.toast_states(t0 + Duration::from_millis(100));
    if let Some(state) = early.first() {
        assert_eq!(state.job, job);
        assert!(!state.visible);
    }
    let late = coord.toast_states(t0 + PROGRESS_TOAST_DELAY);
    if let Some(state) = late.first() {
        assert!(state.visible);
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut completed = Vec::new();
    while completed.is_empty() && Instant::now() < deadline {
        completed = coord.poll_completions();
        if completed.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0].0, job);
    assert_eq!(completed[0].1, OpenEntryPoint::FileOpen);
    match &completed[0].2 {
        LoadCompletion::Loaded(staged) => {
            assert_eq!(staged.path, path);
            assert_eq!(staged.loaded.document.lines().count(), 1);
        }
        other => panic!("expected Loaded, got {other:?}"),
    }
    assert_eq!(coord.active_count(), 0);

    let _ = std::fs::remove_dir_all(&dir);
}
