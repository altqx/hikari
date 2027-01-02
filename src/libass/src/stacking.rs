use crate::sys::ASS_Event;
use std::collections::HashSet;
use std::ffi::{CStr, c_char};
use std::ops::Range;

const BLOCK_SHIFT: usize = 6;
const BLOCK_SIZE: usize = 1 << BLOCK_SHIFT;

const STATE_UNKNOWN: u8 = 0;
const STATE_OWN_PLACE: u8 = 1;
const STATE_UNPLACED: u8 = 2;
const STATE_PLACED: u8 = 3;

#[derive(Clone, Copy)]
struct BlockRange {
    min_start: i64,
    max_end: i64,
}

pub(crate) struct LayerBatch {
    pub eids: Vec<usize>,
    pub times: Vec<i64>,
    pub to_mark_placed: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct ReplayPlan {
    pub batches: Vec<LayerBatch>,
    pub direct_placed: Vec<usize>,
    active_unplaced: Vec<(i32, usize)>,
    visited_eids: HashSet<usize>,
    queue_times: Vec<i64>,
    seen_times: HashSet<i64>,
    unplaced_chain: Vec<usize>,
    blockers: Vec<usize>,
}

impl ReplayPlan {
    fn clear(&mut self) {
        self.batches.clear();
        self.direct_placed.clear();
        self.active_unplaced.clear();
    }
}

#[derive(Default)]
pub(crate) struct StackingState {
    blocks: Vec<BlockRange>,
    states: Vec<u8>,
    animated: Vec<Option<bool>>,
    built_len: usize,
    any_placed: bool,
}

impl StackingState {
    pub(crate) fn reset_placed(&mut self) {
        if !self.any_placed {
            return;
        }
        for state in &mut self.states {
            if *state == STATE_PLACED {
                *state = STATE_UNPLACED;
            }
        }
        self.any_placed = false;
    }

    pub(crate) fn invalidate_all(&mut self) {
        self.blocks.clear();
        self.states.clear();
        self.animated.clear();
        self.built_len = 0;
        self.any_placed = false;
    }

    pub(crate) fn mark_placed(&mut self, eids: &[usize]) {
        if eids.is_empty() {
            return;
        }
        for &eid in eids {
            if let Some(slot) = self.states.get_mut(eid) {
                *slot = STATE_PLACED;
            }
        }
        self.any_placed = true;
    }

    fn ensure_built(&mut self, events: &[ASS_Event]) {
        if self.built_len == events.len() && (!self.blocks.is_empty() || events.is_empty()) {
            return;
        }
        self.blocks.clear();
        self.blocks.reserve(events.len().div_ceil(BLOCK_SIZE));
        for chunk in events.chunks(BLOCK_SIZE) {
            let mut min_start = i64::MAX;
            let mut max_end = i64::MIN;
            for ev in chunk {
                if ev.duration > 0 {
                    let end = ev.start.saturating_add(ev.duration);
                    if ev.start < min_start {
                        min_start = ev.start;
                    }
                    if end > max_end {
                        max_end = end;
                    }
                }
            }
            self.blocks.push(BlockRange { min_start, max_end });
        }
        self.states.clear();
        self.states.resize(events.len(), STATE_UNKNOWN);
        self.animated.clear();
        self.animated.resize(events.len(), None);
        self.built_len = events.len();
        self.any_placed = false;
    }

    pub(crate) fn shown_at(&mut self, events: &[ASS_Event], ms: i64) -> usize {
        self.ensure_built(events);
        let is_shown = |ev: &&ASS_Event| {
            ev.duration > 0 && ev.start <= ms && ms < ev.start.saturating_add(ev.duration)
        };
        self.blocks
            .iter()
            .zip(events.chunks(BLOCK_SIZE))
            .filter(|(block, _)| block.min_start <= ms && ms < block.max_end)
            .map(|(_, events)| events.iter().filter(is_shown).count())
            .sum()
    }

    /// The times around `ms` that show the same picture, or `None` when a shown event can move.
    ///
    /// # Safety
    /// `events` must be the live slice of events of the track being rendered.
    pub(crate) unsafe fn still_around(
        &mut self,
        events: &[ASS_Event],
        ms: i64,
    ) -> Option<Range<i64>> {
        self.ensure_built(events);
        let mut still = i64::MIN..i64::MAX;
        let mut narrow = |start: i64, end: i64| {
            if end <= ms {
                still.start = still.start.max(end);
            } else if start > ms {
                still.end = still.end.min(start);
            } else {
                still.start = still.start.max(start);
                still.end = still.end.min(end);
            }
        };
        for (b, block) in self.blocks.iter().enumerate() {
            if ms < block.min_start || ms >= block.max_end {
                narrow(block.min_start, block.max_end);
                continue;
            }
            let first = b << BLOCK_SHIFT;
            let last = (first + BLOCK_SIZE).min(events.len());
            for (ev, animated) in events[first..last]
                .iter()
                .zip(&mut self.animated[first..last])
            {
                if ev.duration <= 0 {
                    continue;
                }
                let end = ev.start.saturating_add(ev.duration);
                let is_shown = ev.start <= ms && ms < end;
                // SAFETY: `events` is live for the duration of this call.
                if is_shown && *animated.get_or_insert_with(|| unsafe { can_move(ev) }) {
                    return None;
                }
                narrow(ev.start, end);
            }
        }
        Some(still)
    }

    /// # Safety
    /// `events` must be the live slice of events of the track being rendered.
    pub(crate) unsafe fn plan_for_frame(
        &mut self,
        events: &[ASS_Event],
        ms: i64,
        plan: &mut ReplayPlan,
    ) {
        plan.clear();
        if events.is_empty() {
            return;
        }
        self.ensure_built(events);
        let blocks = &self.blocks;
        let states = &mut self.states;

        for (b, block) in blocks.iter().enumerate() {
            if ms < block.min_start || ms >= block.max_end {
                continue;
            }
            let first = b << BLOCK_SHIFT;
            let last = (first + BLOCK_SIZE).min(events.len());
            for eid in first..last {
                let ev = &events[eid];
                if ev.duration <= 0 || ev.start > ms || ms >= ev.start.saturating_add(ev.duration) {
                    continue;
                }
                // SAFETY: `events` is live for the duration of this call.
                if unsafe { classify_event(states, events, eid) } == STATE_UNPLACED {
                    plan.active_unplaced.push((ev.layer, eid));
                }
            }
        }
        if plan.active_unplaced.is_empty() {
            return;
        }

        plan.active_unplaced.sort_unstable();
        let active_len = plan.active_unplaced.len();
        let mut group_start = 0;
        while group_start < active_len {
            let layer = plan.active_unplaced[group_start].0;
            let mut group_end = group_start + 1;
            while group_end < active_len && plan.active_unplaced[group_end].0 == layer {
                group_end += 1;
            }

            plan.visited_eids.clear();
            plan.queue_times.clear();
            plan.seen_times.clear();
            plan.unplaced_chain.clear();
            plan.blockers.clear();

            for idx in group_start..group_end {
                let eid = plan.active_unplaced[idx].1;
                if plan.visited_eids.insert(eid) {
                    plan.unplaced_chain.push(eid);
                    let start = events[eid].start;
                    if plan.seen_times.insert(start) {
                        plan.queue_times.push(start);
                    }
                }
            }

            let mut head = 0;
            while head < plan.queue_times.len() {
                let t = plan.queue_times[head];
                head += 1;
                for (b, block) in blocks.iter().enumerate() {
                    if t < block.min_start || t >= block.max_end {
                        continue;
                    }
                    let first = b << BLOCK_SHIFT;
                    let last = (first + BLOCK_SIZE).min(events.len());
                    for eid in first..last {
                        let ev = &events[eid];
                        if ev.layer != layer
                            || ev.duration <= 0
                            || ev.start > t
                            || t >= ev.start.saturating_add(ev.duration)
                            || plan.visited_eids.contains(&eid)
                        {
                            continue;
                        }
                        // SAFETY: `events` is live for the duration of this call.
                        match unsafe { classify_event(states, events, eid) } {
                            STATE_OWN_PLACE => {}
                            STATE_PLACED => {
                                plan.visited_eids.insert(eid);
                                plan.blockers.push(eid);
                            }
                            STATE_UNPLACED => {
                                plan.visited_eids.insert(eid);
                                plan.unplaced_chain.push(eid);
                                if plan.seen_times.insert(ev.start) {
                                    plan.queue_times.push(ev.start);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            let single_start = plan.seen_times.len() == 1;
            let all_unplaced_active_at_ms = plan.unplaced_chain.iter().all(|&eid| {
                let ev = &events[eid];
                ev.start.saturating_add(ev.duration) > ms
            });
            let all_blockers_active_at_ms = plan.blockers.iter().all(|&eid| {
                let ev = &events[eid];
                ev.start.saturating_add(ev.duration) > ms
            });

            if single_start && all_unplaced_active_at_ms && all_blockers_active_at_ms {
                plan.direct_placed.extend_from_slice(&plan.unplaced_chain);
            } else {
                let mut times: Vec<i64> = plan
                    .queue_times
                    .iter()
                    .copied()
                    .filter(|&t| t < ms)
                    .collect();
                times.sort_unstable();

                let mut eids = Vec::with_capacity(plan.unplaced_chain.len() + plan.blockers.len());
                let mut to_mark_placed = Vec::with_capacity(plan.unplaced_chain.len());
                for &eid in &plan.unplaced_chain {
                    if events[eid].start < ms {
                        eids.push(eid);
                        to_mark_placed.push(eid);
                    } else {
                        plan.direct_placed.push(eid);
                    }
                }
                for &eid in &plan.blockers {
                    if events[eid].start < ms {
                        eids.push(eid);
                    }
                }
                eids.sort_unstable();
                eids.dedup();
                if !times.is_empty() && !eids.is_empty() {
                    plan.batches.push(LayerBatch {
                        eids,
                        times,
                        to_mark_placed,
                    });
                }
            }

            group_start = group_end;
        }
    }
}

/// # Safety
/// Every `ASS_Event` in `events` must come from a live `ASS_Track` with valid NUL-terminated
/// `effect` and `text` pointers (or null).
unsafe fn classify_event(states: &mut [u8], events: &[ASS_Event], eid: usize) -> u8 {
    let current = states[eid];
    if current != STATE_UNKNOWN {
        return current;
    }
    let ev = &events[eid];
    // SAFETY: caller guarantees `ev.effect` and `ev.text` are valid libass C strings or null.
    let state = if unsafe { has_own_place_raw(ev.effect, ev.text) } {
        STATE_OWN_PLACE
    } else {
        STATE_UNPLACED
    };
    states[eid] = state;
    state
}

/// # Safety
/// `ev.effect` and `ev.text` must be null or point to NUL-terminated C strings.
unsafe fn can_move(ev: &ASS_Event) -> bool {
    let bytes_of = |text: *const c_char| {
        if text.is_null() {
            return &[][..];
        }
        // SAFETY: `text` is non-null and NUL-terminated.
        unsafe { CStr::from_ptr(text) }.to_bytes()
    };
    !bytes_of(ev.effect).is_empty() || has_animated_tag(bytes_of(ev.text))
}

fn has_animated_tag(text: &[u8]) -> bool {
    const ANIMATED: [&[u8]; 5] = [b"k", b"K", b"t", b"move", b"fad"];
    text.split(|&b| b == b'\\').skip(1).any(|tag| {
        let tag = tag.trim_ascii_start();
        ANIMATED.iter().any(|name| tag.starts_with(name))
    })
}

/// # Safety
/// `effect` and `text` must be null or point to NUL-terminated C strings.
unsafe fn has_own_place_raw(effect: *const c_char, text: *const c_char) -> bool {
    if !effect.is_null() {
        // SAFETY: `effect` is non-null and NUL-terminated.
        let first = unsafe { *effect.cast::<u8>() };
        if first == b'B' || first == b'S' {
            // SAFETY: `effect` is non-null and NUL-terminated.
            let bytes = unsafe { CStr::from_ptr(effect) }.to_bytes();
            if effect_has_own_place(bytes) {
                return true;
            }
        }
    }
    if text.is_null() {
        return false;
    }
    let mut p = text.cast::<u8>();
    loop {
        // SAFETY: scanning up to the NUL terminator.
        let b = unsafe { *p };
        if b == 0 {
            return false;
        }
        if b == b'\\' {
            // SAFETY: `p` is before the NUL terminator, so `p.add(1)` is in-bounds.
            let next = unsafe { *p.add(1) };
            // SAFETY: skips `\{` (literal `{` in libass `ass_get_next_char`) or a single literal `\`.
            p = unsafe { p.add(if next == b'{' { 2 } else { 1 }) };
            continue;
        }
        if b == b'{' {
            // SAFETY: `p` points to '{' before the NUL terminator.
            let open = unsafe { p.add(1) };
            let mut q = open;
            loop {
                // SAFETY: scanning up to the NUL terminator.
                let qb = unsafe { *q };
                if qb == 0 {
                    return false;
                }
                if qb == b'}' {
                    // SAFETY: `[open, q)` lies within the NUL-terminated string.
                    let block =
                        unsafe { std::slice::from_raw_parts(open, q.offset_from(open) as usize) };
                    if block_has_own_place(block) {
                        return true;
                    }
                    // SAFETY: `q` points to '}' before the NUL terminator.
                    p = unsafe { q.add(1) };
                    break;
                }
                // SAFETY: `q` has not reached the NUL terminator.
                q = unsafe { q.add(1) };
            }
        } else {
            // SAFETY: `p` has not reached the NUL terminator.
            p = unsafe { p.add(1) };
        }
    }
}

fn effect_has_own_place(effect: &[u8]) -> bool {
    if effect.starts_with(b"Banner;") {
        return true;
    }
    if effect.starts_with(b"Scroll up;") || effect.starts_with(b"Scroll down;") {
        return effect.iter().filter(|&&b| b == b';').count() >= 3;
    }
    false
}

// Conservative match for tags that unconditionally clear `detect_collisions` in libass `ass_parse.c`.
fn block_has_own_place(block: &[u8]) -> bool {
    let mut i = 0;
    let len = block.len();
    while i < len {
        while i < len && block[i] != b'\\' {
            i += 1;
        }
        if i >= len {
            break;
        }
        i += 1;
        while i < len && matches!(block[i], b' ' | b'\t') {
            i += 1;
        }
        let name_start = i;
        while i < len && block[i] != b'(' && block[i] != b'\\' {
            i += 1;
        }
        if i == name_start || i >= len || block[i] != b'(' {
            continue;
        }
        let name = &block[name_start..i];
        i += 1;

        let mut nargs = 0usize;
        let mut has_backslash = false;
        let mut closed = false;
        loop {
            while i < len && matches!(block[i], b' ' | b'\t') {
                i += 1;
            }
            let arg_start = i;
            while i < len && !matches!(block[i], b',' | b'\\' | b')') {
                i += 1;
            }
            if i < len && block[i] == b',' {
                let mut arg_end = i;
                while arg_end > arg_start && matches!(block[arg_end - 1], b' ' | b'\t') {
                    arg_end -= 1;
                }
                if arg_end > arg_start {
                    nargs += 1;
                }
                i += 1;
            } else {
                if i < len && block[i] == b'\\' {
                    has_backslash = true;
                    while i < len && block[i] != b')' {
                        i += 1;
                    }
                }
                let mut arg_end = i;
                while arg_end > arg_start && matches!(block[arg_end - 1], b' ' | b'\t') {
                    arg_end -= 1;
                }
                if arg_end > arg_start {
                    nargs += 1;
                }
                if i < len && block[i] == b')' {
                    closed = true;
                    i += 1;
                }
                break;
            }
        }

        if !closed {
            continue;
        }
        match name {
            b"pos" | b"org" if !has_backslash && nargs == 2 => return true,
            b"move" if !has_backslash && (nargs == 4 || nargs == 6) => return true,
            b"t" => return true,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn own_place(effect: &str, text: &str) -> bool {
        let e = CString::new(effect).unwrap();
        let t = CString::new(text).unwrap();
        // SAFETY: `e` and `t` are valid NUL-terminated C strings.
        unsafe { has_own_place_raw(e.as_ptr(), t.as_ptr()) }
    }

    #[test]
    fn own_place_matches_libass_collision_opt_outs_conservatively() {
        for (effect, text, want) in [
            ("", "Plain dialogue", false),
            ("", "{\\an8}Top line", false),
            ("", "{\\pos(100,200)}Sign", true),
            ("", "{\\an7\\pos(10, 20)\\p1}m 0 0 l 10 10", true),
            ("", "{\\move(0,0,10,10)}Moving", true),
            ("", "{\\move(0,0,10,10,100,500)}Timed move", true),
            ("", "{\\org(640,360)}Origin", true),
            ("", "{\\t(0,500,\\alpha&HFF&)}Transform", true),
            ("", "{\\pos(100,)}Incomplete pos collides", false),
            ("", "{\\pos(100)}One-arg pos collides", false),
            ("", "{\\move(0,0,10)}Short move collides", false),
            ("", "{\\pos(100,200)Unclosed brace collides", false),
            ("", "\\{\\pos(100,200)}Escaped brace collides", false),
            (
                "",
                "\\\\{\\pos(100,200)}Double backslash then escaped brace",
                false,
            ),
            (
                "",
                "\\{\\pos(100,200)}{\\pos(10,20)}Escaped then real pos",
                true,
            ),
            ("", "Line\\N{\\pos(10,20)}After newline escape", true),
            (
                "",
                "{\\fnArial (Unclosed\\pos(10,20)}Swallowed by fn",
                false,
            ),
            ("", "{\\clip(0,0,10,10)\\pos(10,20)}After clip", true),
            ("Banner;20", "Scrolling banner", true),
            ("Scroll up;0;100;20", "Scrolling up", true),
            ("Scroll down;0;100;20", "Scrolling down", true),
            ("Scroll up;0;100", "Missing delay collides", false),
            ("Karaoke", "Unknown effect collides", false),
        ] {
            assert_eq!(
                own_place(effect, text),
                want,
                "effect={effect:?} text={text:?}"
            );
        }
    }

    #[test]
    fn only_pictures_without_animation_are_still() {
        for (effect, text, want) in [
            (
                "",
                "Plain line\\Nand {\\an8\\blur2\\fnkai\\pos(1,2)}more",
                true,
            ),
            ("", "{\\clip(0,0,10,10)\\1a&H80&}Clipped", true),
            ("", "{\\k20}Ka{\\kf30}ra", false),
            ("", "{\\K20}Ka", false),
            ("", "{\\an5\\t(0,500,\\fs40)}Grows", false),
            ("", "{\\ move(0,0,9,9)}Spaced", false),
            ("", "{\\fad(200,0)}Fades", false),
            ("", "{\\fade(255,0,255,0,1,2,3)}Fades", false),
            ("Banner;20", "Scrolls", false),
        ] {
            let (effect_c, text_c) = (CString::new(effect).unwrap(), CString::new(text).unwrap());
            let event = ASS_Event {
                start: 1_000,
                duration: 2_000,
                read_order: 0,
                layer: 0,
                style: 0,
                name: std::ptr::null_mut(),
                margin_l: 0,
                margin_r: 0,
                margin_v: 0,
                effect: effect_c.as_ptr().cast_mut(),
                text: text_c.as_ptr().cast_mut(),
                render_priv: std::ptr::null_mut(),
            };
            // SAFETY: `event` points to live CStrings for the test duration.
            let still = unsafe { StackingState::default().still_around(&[event], 1_500) };
            assert_eq!(still, want.then_some(1_000..3_000), "{effect:?} {text:?}");
        }
    }

    #[test]
    fn plan_excludes_positioned_signs_handles_long_chains_and_skips_revisits() {
        let sign_text = CString::new("{\\pos(100,200)\\blur4\\p1}m 0 0 l 500 0 500 500").unwrap();
        let plain_text = CString::new("Dialogue line").unwrap();
        let empty = CString::new("").unwrap();

        let make_ev = |layer: i32, start: i64, duration: i64, text: &CString| ASS_Event {
            start,
            duration,
            read_order: 0,
            layer,
            style: 0,
            name: std::ptr::null_mut(),
            margin_l: 0,
            margin_r: 0,
            margin_v: 0,
            effect: empty.as_ptr().cast_mut(),
            text: text.as_ptr().cast_mut(),
            render_priv: std::ptr::null_mut(),
        };

        let mut events = Vec::with_capacity(50_000);
        for i in 0..32i64 {
            events.push(make_ev(0, i * 2_000, 3_000, &plain_text));
        }
        let isolated_eid = events.len();
        events.push(make_ev(0, 100_000, 2_000, &plain_text));
        while events.len() < 50_000 {
            let idx = events.len() as i64;
            let start = (idx % 70) * 1_000;
            events.push(make_ev(0, start, 4_000, &sign_text));
        }

        let mut state = StackingState::default();
        let mut plan = ReplayPlan::default();

        // SAFETY: `events` points to live CStrings for the test duration.
        unsafe { state.plan_for_frame(&events, 101_000, &mut plan) };
        assert!(plan.batches.is_empty());
        assert_eq!(plan.direct_placed, vec![isolated_eid]);
        state.mark_placed(&plan.direct_placed);

        // SAFETY: `events` points to live CStrings for the test duration.
        unsafe { state.plan_for_frame(&events, 63_500, &mut plan) };
        assert_eq!(plan.batches.len(), 1);
        let batch = &plan.batches[0];
        assert_eq!(batch.eids, (0..32).collect::<Vec<_>>());
        assert_eq!(batch.times.len(), 32);
        assert_eq!(batch.times[0], 0);
        assert_eq!(batch.times[31], 62_000);
        state.mark_placed(&batch.to_mark_placed);
        state.mark_placed(&plan.direct_placed);

        for ms in [31_500, 15_500, 5_500, 1_000, 63_500] {
            // SAFETY: `events` points to live CStrings for the test duration.
            unsafe { state.plan_for_frame(&events, ms, &mut plan) };
            assert!(plan.batches.is_empty(), "seek to {ms} should not replay");
            assert!(plan.direct_placed.is_empty());
        }

        state.reset_placed();
        // SAFETY: `events` points to live CStrings for the test duration.
        unsafe { state.plan_for_frame(&events, 63_500, &mut plan) };
        assert_eq!(plan.batches.len(), 1);
        assert_eq!(plan.batches[0].eids, (0..32).collect::<Vec<_>>());
    }
}
