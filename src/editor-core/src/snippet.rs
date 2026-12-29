use std::collections::{BTreeMap, BTreeSet};

/// Half-open UTF-16 code-unit range `[from, to)` inside a snippet expansion or field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Place {
    pub from: usize,
    pub to: usize,
}

impl Place {
    pub const fn new(from: usize, to: usize) -> Self {
        Self { from, to }
    }
}

/// One tabstop in a snippet; `places[0]` is the primary default site and subsequent entries mirror it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub number: i32,
    pub places: Vec<Place>,
}

/// Expanded snippet text and its tabstops in walk order (`$1..$N`, then `$0` or end).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expansion {
    pub text: String,
    pub stops: Vec<Stop>,
}

/// Outcome of [`Walk::edited`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WalkAfter {
    Followed,
    Mirrored,
    Ended,
}

#[derive(Debug, Clone, Default)]
struct Node {
    text: Vec<u16>,
    number: i32,
    has_default: bool,
    children: Vec<Node>,
}

fn is_digit(c: u16) -> bool {
    (u16::from(b'0')..=u16::from(b'9')).contains(&c)
}

fn parse(
    input: &[u16],
    i: &mut usize,
    in_default: bool,
    unclosed: &mut BTreeSet<usize>,
    out: &mut Vec<Node>,
) -> bool {
    let literal = |out: &mut Vec<Node>, c: u16| {
        if out.last().is_none_or(|n| n.number >= 0) {
            out.push(Node {
                number: -1,
                ..Node::default()
            });
        }
        out.last_mut().unwrap().text.push(c);
    };
    while *i < input.len() {
        let c = input[*i];
        if c == u16::from(b'\\')
            && *i + 1 < input.len()
            && (input[*i + 1] == u16::from(b'$') || input[*i + 1] == u16::from(b'}'))
        {
            literal(out, input[*i + 1]);
            *i += 2;
            continue;
        }
        if in_default && c == u16::from(b'}') {
            *i += 1;
            return true;
        }
        if c == u16::from(b'$') && !unclosed.contains(i) {
            if let Some(stop) = stop_at(input, i, unclosed) {
                out.push(stop);
                continue;
            }
            if in_default && unclosed.contains(i) {
                return false;
            }
        }
        literal(out, c);
        *i += 1;
    }
    !in_default
}

fn stop_at(input: &[u16], i: &mut usize, unclosed: &mut BTreeSet<usize>) -> Option<Node> {
    let mut j = *i + 1;
    let braced = j < input.len() && input[j] == u16::from(b'{');
    if braced {
        j += 1;
    }
    let digits = j;
    let mut number = 0i32;
    while j < input.len() && is_digit(input[j]) {
        number = (number * 10 + i32::from(input[j] - u16::from(b'0'))).min(1000);
        j += 1;
    }
    if j == digits {
        return None;
    }
    let mut node = Node {
        text: Vec::new(),
        number,
        has_default: false,
        children: Vec::new(),
    };
    if braced {
        if j < input.len() && input[j] == u16::from(b':') {
            j += 1;
            node.has_default = true;
            if !parse(input, &mut j, true, unclosed, &mut node.children) {
                unclosed.insert(*i);
                return None;
            }
        } else if j < input.len() && input[j] == u16::from(b'}') {
            j += 1;
        } else {
            return None;
        }
    }
    *i = j;
    Some(node)
}

fn rank(number: i32) -> i32 {
    if number == 0 { 1001 } else { number }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Moved {
    Inside,
    Kept,
    Gone,
}

fn move_place(p: &mut Place, a: usize, removed: usize, added: usize, live: bool) -> Moved {
    let b = a + removed;
    let shift = |at: usize| at + added - removed;
    let inside = p.from <= a && b <= p.to && (live || removed > 0 || (a != p.from && a != p.to));
    if inside {
        p.to = shift(p.to);
        return Moved::Inside;
    }
    if b <= p.from {
        p.from = shift(p.from);
        p.to = shift(p.to);
    } else if a >= p.to {
    } else if a <= p.from && b >= p.to {
        return Moved::Gone;
    } else if a < p.from {
        p.from = a + added;
        p.to = shift(p.to);
    } else {
        p.to = a;
    }
    Moved::Kept
}

struct Renderer<'a> {
    defaults: BTreeMap<i32, &'a Node>,
    places: BTreeMap<i32, Vec<Place>>,
    text: Vec<u16>,
}

impl<'a> Renderer<'a> {
    fn new(nodes: &'a [Node]) -> Self {
        let mut r = Self {
            defaults: BTreeMap::new(),
            places: BTreeMap::new(),
            text: Vec::new(),
        };
        r.find_defaults(nodes);
        r
    }

    fn find_defaults(&mut self, nodes: &'a [Node]) {
        for node in nodes {
            if node.number < 0 {
                continue;
            }
            if node.has_default {
                self.defaults.entry(node.number).or_insert(node);
            }
            self.find_defaults(&node.children);
        }
    }

    fn plain(&self, number: i32, depth: u8) -> Vec<u16> {
        if depth > 10 {
            return Vec::new();
        }
        let Some(node) = self.defaults.get(&number) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for child in &node.children {
            if child.number < 0 {
                out.extend_from_slice(&child.text);
            } else {
                out.extend_from_slice(&self.plain(child.number, depth + 1));
            }
        }
        out
    }

    fn is_primary(&self, node: &'a Node) -> bool {
        match self.defaults.get(&node.number) {
            Some(&default_node) => std::ptr::eq(default_node, node),
            None => !self.places.contains_key(&node.number),
        }
    }

    fn emit(&mut self, nodes: &'a [Node]) {
        for node in nodes {
            if node.number < 0 {
                self.text.extend_from_slice(&node.text);
                continue;
            }
            let from = self.text.len();
            let first = self.is_primary(node);
            if first {
                self.emit(&node.children);
            } else {
                let text = self.plain(node.number, 0);
                self.text.extend_from_slice(&text);
            }
            let place = Place::new(from, self.text.len());
            let entry = self.places.entry(node.number).or_default();
            if first {
                entry.insert(0, place);
            } else {
                entry.push(place);
            }
        }
    }

    fn run(mut self, nodes: &'a [Node]) -> Expansion {
        self.emit(nodes);
        let text_utf16_len = self.text.len();
        let mut stops: Vec<Stop> = self
            .places
            .into_iter()
            .map(|(number, places)| Stop { number, places })
            .collect();
        stops.sort_by_key(|s| rank(s.number));
        if stops.last().is_none_or(|s| s.number != 0) {
            stops.push(Stop {
                number: 0,
                places: vec![Place::new(text_utf16_len, text_utf16_len)],
            });
        }
        Expansion {
            text: String::from_utf16_lossy(&self.text),
            stops,
        }
    }
}

/// Expands `$N`, `${N}`, and `${N:default}` placeholders into plain text and ordered UTF-16 stops.
pub fn expand(insert: &str) -> Expansion {
    let units: Vec<u16> = insert.encode_utf16().collect();
    let mut nodes = Vec::new();
    let mut i = 0;
    parse(&units, &mut i, false, &mut BTreeSet::new(), &mut nodes);
    Renderer::new(&nodes).run(&nodes)
}

#[derive(Clone, Copy)]
struct Edit {
    at: usize,
    removed: usize,
    added: usize,
}

/// Interactive tabstop walk over an expanded snippet inserted into a text field.
#[derive(Debug, Clone)]
pub struct Walk {
    text: Vec<u16>,
    stops: Vec<Stop>,
    extent: Place,
    index: usize,
    caret: usize,
}

impl Walk {
    /// Starts a walk over `expansion` placed at UTF-16 offset `at`; returns `None` if only `$0` exists.
    pub fn begin(text: &str, at: usize, expansion: &Expansion) -> Option<Self> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let exp_len = expansion.text.encode_utf16().count();
        if expansion.stops.len() < 2 || at + exp_len > units.len() {
            return None;
        }
        let mut stops = expansion.stops.clone();
        for stop in &mut stops {
            for place in &mut stop.places {
                place.from += at;
                place.to += at;
            }
        }
        let caret = stops[0].places[0].to;
        Some(Self {
            text: units,
            stops,
            extent: Place::new(at, at + exp_len),
            index: 0,
            caret,
        })
    }

    pub fn text(&self) -> String {
        String::from_utf16_lossy(&self.text)
    }

    pub fn stops(&self) -> &[Stop] {
        &self.stops
    }

    pub fn current(&self) -> Place {
        self.stops[self.index].places[0]
    }

    pub fn at_last(&self) -> bool {
        self.index + 1 == self.stops.len()
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn next_stop(&mut self) -> Place {
        if !self.at_last() {
            self.index += 1;
        }
        self.current()
    }

    pub fn previous_stop(&mut self) -> Place {
        if self.index > 0 {
            self.index -= 1;
        }
        self.current()
    }

    pub fn covers(&self, position_utf16: usize) -> bool {
        self.extent.from <= position_utf16 && position_utf16 <= self.extent.to
    }

    /// Updates stop spans after an edit producing `text` and UTF-16 `caret`; mirrors linked stops when active.
    pub fn edited(&mut self, text: &str, caret_utf16: usize) -> WalkAfter {
        let new_units: Vec<u16> = text.encode_utf16().collect();
        if new_units == self.text {
            return WalkAfter::Followed;
        }
        let old_size = self.text.len();
        let new_size = new_units.len();
        let caret = caret_utf16.min(new_size);

        let mut suffix = 0;
        let max_suffix = old_size.min(new_size - caret);
        while suffix < max_suffix
            && self.text[old_size - 1 - suffix] == new_units[new_size - 1 - suffix]
        {
            suffix += 1;
        }
        let mut prefix = 0;
        let max_prefix = old_size.min(new_size) - suffix;
        while prefix < max_prefix && self.text[prefix] == new_units[prefix] {
            prefix += 1;
        }
        let edit = Edit {
            at: prefix,
            removed: old_size - suffix - prefix,
            added: new_size - suffix - prefix,
        };

        if self.removes_snippet(edit) {
            return WalkAfter::Ended;
        }

        self.text = new_units;
        self.caret = caret;
        let current = self.stops[self.index].number;
        let source = self.follow(edit);
        if self.stops.last().is_none_or(|s| s.places.is_empty()) {
            return WalkAfter::Ended;
        }
        self.drop_empty_stops(current);
        if self.stops.len() < 2 {
            return WalkAfter::Ended;
        }
        if let Some(src) = source
            && self.mirror(src)
        {
            WalkAfter::Mirrored
        } else {
            WalkAfter::Followed
        }
    }

    fn removes_snippet(&self, edit: Edit) -> bool {
        if edit.removed == 0 {
            return false;
        }
        let a = edit.at;
        let b = edit.at + edit.removed;
        for place in &self.stops[self.index].places {
            if place.from <= a && b <= place.to {
                return false;
            }
        }
        let all = self.extent;
        if all.from == all.to {
            a < all.from && b > all.to
        } else {
            a <= all.from && b >= all.to
        }
    }

    fn follow(&mut self, edit: Edit) -> Option<usize> {
        move_place(&mut self.extent, edit.at, edit.removed, edit.added, true);
        let mut source = None;
        for (s, stop) in self.stops.iter_mut().enumerate() {
            let live = s == self.index;
            let mut kept = Vec::with_capacity(stop.places.len());
            for mut place in stop.places.drain(..) {
                let moved = move_place(&mut place, edit.at, edit.removed, edit.added, live);
                if moved == Moved::Gone {
                    continue;
                }
                if live && moved == Moved::Inside && source.is_none() {
                    source = Some(kept.len());
                }
                kept.push(place);
            }
            stop.places = kept;
        }
        source
    }

    fn drop_empty_stops(&mut self, current: i32) {
        self.stops.retain(|stop| !stop.places.is_empty());
        self.index = 0;
        while self.index + 1 < self.stops.len()
            && rank(self.stops[self.index].number) < rank(current)
        {
            self.index += 1;
        }
    }

    fn mirror(&mut self, source: usize) -> bool {
        let mut changed = false;
        let place_count = self.stops[self.index].places.len();
        for k in 0..place_count {
            if k == source {
                continue;
            }
            let from = self.stops[self.index].places[source];
            let to = self.stops[self.index].places[k];
            let wanted = self.text[from.from..from.to].to_vec();
            if self.text[to.from..to.to] == wanted[..] {
                continue;
            }
            let edit = Edit {
                at: to.from,
                removed: to.to - to.from,
                added: wanted.len(),
            };
            self.text.splice(to.from..to.to, wanted);
            if self.caret >= to.to {
                self.caret = self.caret + edit.added - edit.removed;
            }
            self.follow(edit);
            changed = true;
        }
        changed
    }
}

/// Mirrored text and UTF-16 caret returned by [`SnippetWalk::edited`] when linked stops changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirroredEdit {
    pub text: String,
    pub caret: usize,
}

/// Controller wrapper around [`Walk`] matching the edit box's active-walk lifecycle.
#[derive(Debug, Clone, Default)]
pub struct SnippetWalk {
    walk: Option<Walk>,
    active_changes: u64,
}

impl SnippetWalk {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active(&self) -> bool {
        self.walk.is_some()
    }

    pub fn active_changes(&self) -> u64 {
        self.active_changes
    }

    fn set(&mut self, walk: Option<Walk>) {
        let was = self.active();
        self.walk = walk;
        if was != self.active() {
            self.active_changes += 1;
        }
    }

    /// Starts a walk if `text` at UTF-16 offset `at` matches the expanded `insert` snippet.
    pub fn begin(&mut self, text: &str, at: usize, insert: &str) -> Option<Place> {
        let expansion = expand(insert);
        let text_u16: Vec<u16> = text.encode_utf16().collect();
        let exp_u16: Vec<u16> = expansion.text.encode_utf16().collect();
        if at + exp_u16.len() > text_u16.len() || text_u16[at..at + exp_u16.len()] != exp_u16[..] {
            self.set(None);
            return None;
        }
        self.set(Walk::begin(text, at, &expansion));
        self.walk.as_ref().map(Walk::current)
    }

    pub fn next_stop(&mut self) -> Option<Place> {
        let place = self.walk.as_mut()?.next_stop();
        if self.walk.as_ref().is_some_and(Walk::at_last) {
            self.set(None);
        }
        Some(place)
    }

    pub fn previous_stop(&mut self) -> Option<Place> {
        self.walk.as_mut().map(Walk::previous_stop)
    }

    pub fn edited(&mut self, text: &str, caret_utf16: usize) -> Option<MirroredEdit> {
        let after = self.walk.as_mut()?.edited(text, caret_utf16);
        match after {
            WalkAfter::Followed => None,
            WalkAfter::Ended => {
                self.set(None);
                None
            }
            WalkAfter::Mirrored => {
                let walk = self.walk.as_ref()?;
                Some(MirroredEdit {
                    text: walk.text(),
                    caret: walk.caret(),
                })
            }
        }
    }

    pub fn pressed_at(&mut self, position_utf16: isize) {
        if let Some(walk) = &self.walk
            && (position_utf16 < 0 || !walk.covers(position_utf16 as usize))
        {
            self.set(None);
        }
    }

    pub fn end(&mut self) {
        self.set(None);
    }
}
