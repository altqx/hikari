use std::collections::BTreeMap;

const MAX_REPLAYED: usize = 16;

pub(crate) struct ShownLine<'a> {
    pub layer: i32,
    pub start: i64,
    pub end: i64,
    pub text: &'a [u8],
}

#[derive(Clone, Copy)]
struct Span {
    start: i64,
    run: usize,
    run_end: i64,
}

/// When the Lines that libass stacks begin, by layer. libass leaves a Line where it was first drawn, so where one
/// is depends on the frames drawn before; drawing at these times first puts every Line where playing would.
#[derive(Default)]
pub(crate) struct Stacking(Vec<Vec<Span>>);

impl Stacking {
    pub(crate) fn of<'a>(lines: impl Iterator<Item = ShownLine<'a>>) -> Self {
        let mut layers: BTreeMap<i32, Vec<(i64, i64)>> = BTreeMap::new();
        for line in lines.filter(|line| line.end > line.start && !has_own_place(line.text)) {
            let times = layers.entry(line.layer).or_default();
            times.push((line.start, line.end));
        }
        Self(layers.into_values().map(in_runs).collect())
    }

    /// The times to draw before `now`, in order, when `drawn` was drawn last.
    pub(crate) fn times_before(&self, now: i64, drawn: Option<i64>) -> Vec<i64> {
        let mut times: Vec<i64> = Vec::new();
        for spans in &self.0 {
            let begun = &spans[..spans.partition_point(|span| span.start <= now)];
            let Some(last) = begun.last() else { continue };
            let run = &begun[last.run..];
            if last.run_end <= now || run.len() < 2 {
                continue;
            }
            let starts = run.iter().map(|span| span.start);
            times.extend(starts.filter(|&start| start < now && drawn.is_none_or(|at| start > at)));
        }
        times.sort_unstable();
        times.dedup();
        times.split_off(times.len().saturating_sub(MAX_REPLAYED))
    }
}

/// Marks each unbroken run of overlapping times.
fn in_runs(mut times: Vec<(i64, i64)>) -> Vec<Span> {
    times.sort_unstable();
    let mut spans: Vec<Span> = Vec::with_capacity(times.len());
    for (at, (start, end)) in times.into_iter().enumerate() {
        let span = match spans.last() {
            Some(last) if start < last.run_end => Span {
                start,
                run: last.run,
                run_end: last.run_end.max(end),
            },
            _ => Span {
                start,
                run: at,
                run_end: end,
            },
        };
        spans.push(span);
    }
    spans
}

fn has_own_place(text: &[u8]) -> bool {
    let mut blocks = text.split(|&byte| byte == b'{').skip(1);
    blocks.any(|block| {
        let tags = block.split(|&byte| byte == b'}').next().unwrap_or_default();
        let mut tags = tags.split(|&byte| byte == b'\\').skip(1);
        tags.any(|tag| tag.starts_with(b"pos(") || tag.starts_with(b"move("))
    })
}
