#![no_main]

use hikari_vcs::{AssMergeResult, diff_ass, diff_ass_text, merge_ass_three_way};
use libfuzzer_sys::fuzz_target;

fn rendered(merged: &AssMergeResult) -> Vec<u8> {
    assert!(merged.is_clean());
    merged.render_resolved(&[], &[]).unwrap()
}

fn has_bom(file: &[u8]) -> bool {
    [&b"\xEF\xBB\xBF"[..], b"\xFF\xFE", b"\xFE\xFF"]
        .iter()
        .any(|bom| file.starts_with(bom))
}

fn share_one_line_end(files: [&[u8]; 2]) -> bool {
    let count = |end: &[u8]| {
        let ends = files.map(|file| file.windows(end.len()).filter(|at| *at == end).count());
        ends.iter().sum::<usize>()
    };
    let returns = count(b"\r");
    returns == 0 || (returns == count(b"\r\n") && returns == count(b"\n"))
}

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
    if let Some(merged) = merge_ass_three_way(base, ours, theirs) {
        let _ = merged.render_with_conflict_markers("ours", "theirs", 7);
    }
    if let Some(merged) = merge_ass_three_way(base, ours, base) {
        assert_eq!(rendered(&merged), ours);
    }
    if !has_bom(base)
        && !has_bom(theirs)
        && share_one_line_end([base, theirs])
        && let Some(merged) = merge_ass_three_way(base, base, theirs)
    {
        assert_eq!(rendered(&merged), theirs);
    }

    if let (Ok(a), Ok(b)) = (std::str::from_utf8(base), std::str::from_utf8(ours)) {
        let _ = diff_ass_text(a, b);
    }
});
