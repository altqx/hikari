#![no_main]

use hikari_hss::{diff_hss, merge_hss, parse_hss};
use libfuzzer_sys::fuzz_target;

fn check_clean_merge(base: &[u8], ours: &[u8], theirs: &[u8], expected: Option<&[u8]>) {
    let Ok(merge) = merge_hss(base, ours, theirs) else {
        return;
    };
    let _ = merge.render_with_conflict_markers("ours", "theirs", 7);
    if !merge.is_clean() {
        assert!(expected.is_none());
        return;
    }
    let merged = merge.render_resolved(&[]).expect("nothing to answer");
    assert!(!parse_hss(merged.as_bytes()).document.is_read_only());
    if let Some(expected) = expected {
        let left = diff_hss(expected, merged.as_bytes()).expect("both files read");
        assert!(left.rows.is_empty());
    }
}

fuzz_target!(|input: &[u8]| {
    let mut sides = input.splitn(3, |b| *b == 0);
    let base = sides.next().unwrap_or_default();
    let ours = sides.next().unwrap_or_default();
    let theirs = sides.next().unwrap_or_default();
    check_clean_merge(base, ours, theirs, None);
    check_clean_merge(base, base, ours, Some(ours));
    check_clean_merge(base, ours, base, Some(ours));
    check_clean_merge(base, ours, ours, Some(ours));
});
