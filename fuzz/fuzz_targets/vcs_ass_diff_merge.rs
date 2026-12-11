#![no_main]

use hikari_vcs::{diff_ass, diff_ass_text, merge_ass_three_way};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    if input.len() < 3 {
        return;
    }
    let a_end = input.len() / 3;
    let b_end = (input.len() * 2) / 3;
    let base = &input[..a_end];
    let ours = &input[a_end..b_end];
    let theirs = &input[b_end..];

    let _ = diff_ass(base, ours);
    let merged = merge_ass_three_way(base, ours, theirs);
    let _ = merged.render_with_conflict_markers("ours", "theirs", 7);

    if let (Ok(a), Ok(b)) = (std::str::from_utf8(base), std::str::from_utf8(ours)) {
        let _ = diff_ass_text(a, b);
    }
});
