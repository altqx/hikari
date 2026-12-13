/// Maximum file size (bytes) eligible for line-by-line text diffing.
pub const FILE_DIFF_MAX_BYTES: usize = 256 * 1024;
/// Default number of unchanged context lines kept around each change.
pub const FILE_DIFF_DEFAULT_CONTEXT: usize = 3;

const MAX_EDITS: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDiffKind {
    Same,
    Added,
    Removed,
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiffLine {
    pub kind: FileDiffKind,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDiff {
    pub text: bool,
    pub added: usize,
    pub removed: usize,
    pub lines: usize,
    pub before_bytes: usize,
    pub after_bytes: usize,
    pub shown: Vec<FileDiffLine>,
}

fn lines_of(mut text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    while !text.is_empty() {
        match text.find('\n') {
            Some(end) => {
                let line = text[..end].strip_suffix('\r').unwrap_or(&text[..end]);
                out.push(line);
                text = &text[end + 1..];
            }
            None => {
                let line = text.strip_suffix('\r').unwrap_or(text);
                out.push(line);
                break;
            }
        }
    }
    out
}

fn edit_script(a: &[&str], b: &[&str]) -> Option<Vec<FileDiffKind>> {
    let n = a.len() as isize;
    let m = b.len() as isize;
    let max = (a.len() + b.len()).min(MAX_EDITS) as isize;
    let offset = max + 1;
    let mut v = vec![0isize; (2 * max + 3) as usize];
    let mut trace: Vec<Vec<isize>> = Vec::new();

    for d in 0..=max {
        let start = (offset - d) as usize;
        let end = (offset + d + 1) as usize;
        trace.push(v[start..end].to_vec());

        let mut k = -d;
        while k <= d {
            let ki = (offset + k) as usize;
            let mut x = if k == -d || (k != d && v[ki - 1] < v[ki + 1]) {
                v[ki + 1]
            } else {
                v[ki - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[ki] = x;

            if x >= n && y >= m {
                let mut out = Vec::new();
                for back in (1..=d).rev() {
                    let prev = &trace[back as usize];
                    let kk = x - y;
                    let down = kk == -back
                        || (kk != back
                            && prev[(kk - 1 + back) as usize] < prev[(kk + 1 + back) as usize]);
                    let prev_k = if down { kk + 1 } else { kk - 1 };
                    let prev_x = prev[(prev_k + back) as usize];
                    let prev_y = prev_x - prev_k;
                    while x > prev_x && y > prev_y {
                        out.push(FileDiffKind::Same);
                        x -= 1;
                        y -= 1;
                    }
                    out.push(if down {
                        FileDiffKind::Added
                    } else {
                        FileDiffKind::Removed
                    });
                    x = prev_x;
                    y = prev_y;
                }
                while x > 0 && y > 0 {
                    out.push(FileDiffKind::Same);
                    x -= 1;
                    y -= 1;
                }
                out.reverse();
                return Some(out);
            }
            k += 2;
        }
    }
    None
}

/// Computes a bounded Myers line diff between `before` and `after` with `context` lines around edits.
/// Returns a size-only summary (`text == false`) when either input is non-UTF-8, exceeds
/// [`FILE_DIFF_MAX_BYTES`], or requires more than `4000` line edits.
pub fn file_diff(before: Option<&[u8]>, after: &[u8], context: usize) -> FileDiff {
    let old_bytes = before.unwrap_or(&[]);
    let mut out = FileDiff {
        before_bytes: old_bytes.len(),
        after_bytes: after.len(),
        ..FileDiff::default()
    };
    if old_bytes.len() > FILE_DIFF_MAX_BYTES || after.len() > FILE_DIFF_MAX_BYTES {
        return out;
    }
    let (Ok(old_str), Ok(after_str)) = (std::str::from_utf8(old_bytes), std::str::from_utf8(after))
    else {
        return out;
    };
    let a = lines_of(old_str);
    let b = lines_of(after_str);
    let Some(script) = edit_script(&a, &b) else {
        return out;
    };

    out.text = true;
    out.lines = b.len();
    let mut all = Vec::with_capacity(script.len());
    let (mut ai, mut bi) = (0usize, 0usize);
    for kind in script {
        match kind {
            FileDiffKind::Removed => {
                all.push(FileDiffLine {
                    kind,
                    text: a[ai].to_owned(),
                });
                ai += 1;
                out.removed += 1;
            }
            FileDiffKind::Added => {
                all.push(FileDiffLine {
                    kind,
                    text: b[bi].to_owned(),
                });
                bi += 1;
                out.added += 1;
            }
            FileDiffKind::Same => {
                all.push(FileDiffLine {
                    kind,
                    text: b[bi].to_owned(),
                });
                ai += 1;
                bi += 1;
            }
            FileDiffKind::Gap => {}
        }
    }

    let mut near = vec![false; all.len()];
    if !all.is_empty() {
        let last = all.len() - 1;
        for (i, line) in all.iter().enumerate() {
            if line.kind != FileDiffKind::Same {
                let lo = i.saturating_sub(context);
                let hi = i.saturating_add(context).min(last);
                for slot in &mut near[lo..=hi] {
                    *slot = true;
                }
            }
        }
    }
    for (line, keep) in all.into_iter().zip(near) {
        if keep {
            out.shown.push(line);
        } else if out
            .shown
            .last()
            .is_none_or(|prev| prev.kind != FileDiffKind::Gap)
        {
            out.shown.push(FileDiffLine {
                kind: FileDiffKind::Gap,
                text: String::new(),
            });
        }
    }
    out
}
