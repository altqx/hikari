use hikari_ass::{SaveOptions, encode_ass, load_ass, load_ass_cancellable};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

fn sample_script(lines: usize) -> Vec<u8> {
    let mut s = String::from(
        "[Script Info]\nScriptType: v4.00+\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        s.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line {i}\n"
        ));
    }
    s.into_bytes()
}

#[test]
fn cancellable_load_matches_plain_load_and_advances_progress() {
    let bytes = sample_script(3_500);
    let cancel = AtomicBool::new(false);
    let progress = AtomicU64::new(0);
    let loaded = load_ass_cancellable(&bytes, &cancel, &progress).expect("not cancelled");
    let plain = load_ass(&bytes);

    assert_eq!(progress.load(Ordering::Relaxed), bytes.len() as u64);
    assert_eq!(loaded.diagnostics, plain.diagnostics);
    assert_eq!(loaded.document.source, plain.document.source);
    assert_eq!(loaded.document.encoding, plain.document.encoding);
    assert_eq!(loaded.document.sections, plain.document.sections);
    assert_eq!(loaded.document.extradata, plain.document.extradata);
    assert_eq!(loaded.document.next_line_id, plain.document.next_line_id);
    assert_eq!(encode_ass(&loaded.document, SaveOptions::default()), bytes);
}

#[test]
fn pre_cancelled_load_returns_none() {
    let bytes = sample_script(3_500);
    let cancel = AtomicBool::new(true);
    let progress = AtomicU64::new(0);
    assert!(load_ass_cancellable(&bytes, &cancel, &progress).is_none());
    assert_eq!(progress.load(Ordering::Relaxed), 0);
}

#[test]
fn cancelling_from_another_thread_stops_load() {
    let bytes = Arc::new(sample_script(120_000));
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(AtomicU64::new(0));

    let cancel_thread = Arc::clone(&cancel);
    let progress_thread = Arc::clone(&progress);
    let stopper = std::thread::spawn(move || {
        while progress_thread.load(Ordering::Relaxed) == 0 {
            std::thread::yield_now();
        }
        cancel_thread.store(true, Ordering::Relaxed);
    });

    let loaded = load_ass_cancellable(&bytes, &cancel, &progress);
    stopper.join().expect("stopper thread");
    if loaded.is_none() {
        assert!(progress.load(Ordering::Relaxed) <= bytes.len() as u64);
    } else {
        assert_eq!(progress.load(Ordering::Relaxed), bytes.len() as u64);
    }
}
