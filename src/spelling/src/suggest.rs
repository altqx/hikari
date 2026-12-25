fn char_bitmask_ascii(bytes: &[u8]) -> u64 {
    let mut mask = 0u64;
    for &b in bytes {
        mask |= 1u64 << (b & 63);
    }
    mask
}

fn char_bitmask_chars(chars: &[char]) -> u64 {
    let mut mask = 0u64;
    for &c in chars {
        mask |= 1u64 << ((c as u32) & 63);
    }
    mask
}

/// Returns `true` when `needle` appears in order as a subsequence of `haystack`.
pub fn is_subsequence<T: PartialEq>(needle: &[T], haystack: &[T]) -> bool {
    if needle.len() > haystack.len() {
        return false;
    }
    let mut ni = 0usize;
    for item in haystack {
        if ni == needle.len() {
            return true;
        }
        if *item == needle[ni] {
            ni += 1;
        }
    }
    ni == needle.len()
}

fn banded_levenshtein<T: PartialEq>(a: &[T], b: &[T], max_dist: usize) -> Option<usize> {
    let mut a = a;
    let mut b = b;
    while let (Some(fa), Some(fb)) = (a.first(), b.first()) {
        if fa != fb {
            break;
        }
        a = &a[1..];
        b = &b[1..];
    }
    while let (Some(la), Some(lb)) = (a.last(), b.last()) {
        if la != lb {
            break;
        }
        a = &a[..a.len() - 1];
        b = &b[..b.len() - 1];
    }

    let m = a.len();
    let n = b.len();
    let len_diff = m.abs_diff(n);
    if len_diff > max_dist {
        return None;
    }
    if m == 0 {
        return Some(n);
    }
    if n == 0 {
        return Some(m);
    }
    let max_dist = max_dist.min(m.max(n));
    if len_diff == max_dist {
        let (short, long) = if m < n { (a, b) } else { (b, a) };
        return is_subsequence(short, long).then_some(max_dist);
    }
    if max_dist == 0 {
        return (a == b).then_some(0);
    }

    let inf = max_dist + 1;
    let mut stack_row = [0usize; 65];
    let mut heap_row;
    let row: &mut [usize] = if n < stack_row.len() {
        &mut stack_row[..=n]
    } else {
        heap_row = vec![inf; n + 1];
        &mut heap_row[..=n]
    };

    let init_end = n.min(max_dist);
    for (j, slot) in row.iter_mut().enumerate().take(init_end + 1) {
        *slot = j;
    }
    for slot in &mut row[init_end + 1..] {
        *slot = inf;
    }

    for (i, ca) in a.iter().enumerate() {
        let row_idx = i + 1;
        let j_lo = row_idx.saturating_sub(max_dist).max(1);
        let j_hi = row_idx.saturating_add(max_dist).min(n);

        let mut prev_diag = if j_lo == 1 { row[0] } else { row[j_lo - 1] };
        if j_lo == 1 {
            row[0] = row_idx;
        } else {
            row[j_lo - 1] = inf;
        }

        let mut row_min = if j_lo == 1 { row_idx } else { inf };
        for j in j_lo..=j_hi {
            let saved = row[j];
            let sub = prev_diag + usize::from(*ca != b[j - 1]);
            let del = saved + 1;
            let ins = row[j - 1] + 1;
            let cell = sub.min(del).min(ins);
            row[j] = cell;
            prev_diag = saved;
            if cell < row_min {
                row_min = cell;
            }
        }
        if j_hi < n {
            row[j_hi + 1] = inf;
        }
        if row_min > max_dist {
            return None;
        }
    }

    let dist = row[n];
    (dist <= max_dist).then_some(dist)
}

/// Computes Levenshtein edit distance between `a` and `b` when it is at most `max_dist`,
/// using length, character-bitmask, and subsequence pre-filters before banded DP.
pub fn bounded_edit_distance(a: &str, b: &str, max_dist: usize) -> Option<usize> {
    if a.is_ascii() && b.is_ascii() {
        let ab = a.as_bytes();
        let bb = b.as_bytes();
        if ab.len().abs_diff(bb.len()) > max_dist {
            return None;
        }
        let ma = char_bitmask_ascii(ab);
        let mb = char_bitmask_ascii(bb);
        let lb = (ma & !mb).count_ones().max((mb & !ma).count_ones()) as usize;
        if lb > max_dist {
            return None;
        }
        return banded_levenshtein(ab, bb, max_dist);
    }

    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.len().abs_diff(b_chars.len()) > max_dist {
        return None;
    }
    let ma = char_bitmask_chars(&a_chars);
    let mb = char_bitmask_chars(&b_chars);
    let lb = (ma & !mb).count_ones().max((mb & !ma).count_ones()) as usize;
    if lb > max_dist {
        return None;
    }
    banded_levenshtein(&a_chars, &b_chars, max_dist)
}

/// Ranks candidates from `words` within `max_dist` edits of `word`, ordered by `(distance, word)`.
pub fn suggest_from_words<'a>(
    word: &str,
    words: impl IntoIterator<Item = &'a str>,
    max_dist: usize,
) -> Vec<String> {
    let mut scored: Vec<(usize, &str)> = Vec::new();
    if word.is_ascii() {
        let wb = word.as_bytes();
        let wlen = wb.len();
        let wmask = char_bitmask_ascii(wb);
        let mut word_chars: Option<Vec<char>> = None;
        for cand in words {
            if cand.is_ascii() {
                let cb = cand.as_bytes();
                if wlen.abs_diff(cb.len()) > max_dist {
                    continue;
                }
                let cmask = char_bitmask_ascii(cb);
                let lb = (wmask & !cmask)
                    .count_ones()
                    .max((cmask & !wmask).count_ones()) as usize;
                if lb > max_dist {
                    continue;
                }
                if let Some(d) = banded_levenshtein(wb, cb, max_dist) {
                    scored.push((d, cand));
                }
            } else {
                let wc = word_chars.get_or_insert_with(|| word.chars().collect());
                let cc: Vec<char> = cand.chars().collect();
                if wc.len().abs_diff(cc.len()) > max_dist {
                    continue;
                }
                let cmask = char_bitmask_chars(&cc);
                let lb = (wmask & !cmask)
                    .count_ones()
                    .max((cmask & !wmask).count_ones()) as usize;
                if lb > max_dist {
                    continue;
                }
                if let Some(d) = banded_levenshtein(wc, &cc, max_dist) {
                    scored.push((d, cand));
                }
            }
        }
    } else {
        let wc: Vec<char> = word.chars().collect();
        let wlen = wc.len();
        let wmask = char_bitmask_chars(&wc);
        let max_byte_delta = max_dist.saturating_mul(4);
        let mut cc_buf: Vec<char> = Vec::new();
        for cand in words {
            if cand.len() > word.len().saturating_add(max_byte_delta)
                || word.len() > cand.len().saturating_add(max_byte_delta)
            {
                continue;
            }
            cc_buf.clear();
            cc_buf.extend(cand.chars());
            if wlen.abs_diff(cc_buf.len()) > max_dist {
                continue;
            }
            let cmask = char_bitmask_chars(&cc_buf);
            let lb = (wmask & !cmask)
                .count_ones()
                .max((cmask & !wmask).count_ones()) as usize;
            if lb > max_dist {
                continue;
            }
            if let Some(d) = banded_levenshtein(&wc, &cc_buf, max_dist) {
                scored.push((d, cand));
            }
        }
    }
    scored.sort_unstable();
    scored.into_iter().map(|(_, w)| w.to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_edit_distance(a: &str, b: &str) -> usize {
        let a: Vec<char> = a.chars().collect();
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, &ca) in a.iter().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, &cb) in b.iter().enumerate() {
                let kept = row[j + 1];
                let cost = usize::from(ca != cb);
                row[j + 1] = (row[j + 1] + 1).min(row[j] + 1).min(prev + cost);
                prev = kept;
            }
        }
        row[b.len()]
    }

    #[test]
    fn bounded_edit_distance_matches_reference_across_ascii_unicode_and_subsequence_cases() {
        let corpus = [
            "",
            "a",
            "ab",
            "ba",
            "abc",
            "ac",
            "axbxc",
            "subtitle",
            "subtitles",
            "subtltle",
            "subtitl",
            "dialogue",
            "dialoge",
            "zażółć",
            "zażół",
            "zażółćx",
            "日本語",
            "日本",
            "日本語テスト",
        ];
        for &a in &corpus {
            for &b in &corpus {
                let exact = reference_edit_distance(a, b);
                for max_dist in 0..=3 {
                    let expected = (exact <= max_dist).then_some(exact);
                    assert_eq!(
                        bounded_edit_distance(a, b, max_dist),
                        expected,
                        "a={a:?} b={b:?} max_dist={max_dist}"
                    );
                }
            }
        }
    }

    #[test]
    fn large_max_dist_does_not_overflow_or_drop_matches() {
        for max_dist in [usize::MAX / 4 + 1, usize::MAX - 1, usize::MAX] {
            assert_eq!(
                bounded_edit_distance("subtitle", "dialogue", max_dist),
                Some(reference_edit_distance("subtitle", "dialogue"))
            );
            assert_eq!(
                bounded_edit_distance("zażółć", "日本語テスト", max_dist),
                Some(reference_edit_distance("zażółć", "日本語テスト"))
            );
            assert_eq!(bounded_edit_distance("abc", "abc", max_dist), Some(0));
            assert_eq!(bounded_edit_distance("", "abc", max_dist), Some(3));

            let unicode =
                suggest_from_words("zażółć", ["日本語", "zażółćx", "other", "zażół"], max_dist);
            assert_eq!(unicode, vec!["zażół", "zażółćx", "other", "日本語"]);

            let ascii =
                suggest_from_words("subtitle", ["zażółć", "dialogue", "subtitles"], max_dist);
            assert_eq!(ascii, vec!["subtitles", "dialogue", "zażółć"]);
        }
    }
}
