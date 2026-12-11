#![forbid(unsafe_code)]

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Mutex;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{ImageHrefResolver, Node, Options, Resolvers, Tree};

pub const DEFAULT_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_SVG_BYTES: usize = 128 * 1024;
pub const MAX_ICON_SIDE: u16 = 1024;
pub const MAX_TREE_NODES: usize = 4096;
pub const MAX_TREE_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn from_u32(rgb: u32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xff) as u8,
            g: ((rgb >> 8) & 0xff) as u8,
            b: (rgb & 0xff) as u8,
        }
    }

    fn hex(self) -> [u8; 7] {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        [
            b'#',
            HEX[(self.r >> 4) as usize],
            HEX[(self.r & 0xf) as usize],
            HEX[(self.g >> 4) as usize],
            HEX[(self.g & 0xf) as usize],
            HEX[(self.b >> 4) as usize],
            HEX[(self.b & 0xf) as usize],
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyParams {
    pub colour: Rgb,
    pub accent: Rgb,
    pub width: u16,
    pub height: u16,
    pub mirrored: bool,
}

impl KeyParams {
    pub fn expected_len(self) -> Option<usize> {
        if self.width == 0
            || self.height == 0
            || self.width > MAX_ICON_SIDE
            || self.height > MAX_ICON_SIDE
        {
            return None;
        }
        usize::from(self.width)
            .checked_mul(usize::from(self.height))?
            .checked_mul(4)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub renders: u64,
    pub evictions: u64,
    pub entries: usize,
    pub bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderError {
    EmptySvg,
    InputTooLarge,
    InvalidSize,
    ParseFailed,
    TooManyNodes,
}

pub fn tint_svg(svg: &[u8], colour: Rgb, accent: Rgb) -> Vec<u8> {
    const CURRENT: &[u8] = b"currentColor";
    const ACCENT_OPEN: &[u8] = b"<g id=\"accent\">";
    const GROUP_CLOSE: &[u8] = b"</g>";

    let base = colour.hex();
    let layer = accent.hex();
    let intermediate = if let Some(start) = find_bytes(svg, ACCENT_OPEN) {
        let after_open = start + ACCENT_OPEN.len();
        if let Some(rel_end) = find_bytes(&svg[after_open..], GROUP_CLOSE) {
            let end = after_open + rel_end;
            let group = replace_bytes(&svg[after_open..end], CURRENT, &layer);
            let mut out = Vec::with_capacity(svg.len() + 32);
            out.extend_from_slice(&svg[..start]);
            out.extend_from_slice(b"<g id=\"accent\" stroke=\"");
            out.extend_from_slice(&layer);
            out.extend_from_slice(b"\">");
            out.extend_from_slice(&group);
            out.extend_from_slice(&svg[end..]);
            out
        } else {
            svg.to_vec()
        }
    } else {
        svg.to_vec()
    };
    replace_bytes(&intermediate, CURRENT, &base)
}

pub fn rasterize_svg(
    svg: &[u8],
    colour: Rgb,
    accent: Rgb,
    width: u16,
    height: u16,
    mirrored: bool,
) -> Result<Vec<u8>, RenderError> {
    if svg.is_empty() {
        return Err(RenderError::EmptySvg);
    }
    if svg.len() > MAX_SVG_BYTES {
        return Err(RenderError::InputTooLarge);
    }
    if width == 0 || height == 0 || width > MAX_ICON_SIDE || height > MAX_ICON_SIDE {
        return Err(RenderError::InvalidSize);
    }

    let tinted = tint_svg(svg, colour, accent);
    let resolvers = Resolvers {
        image_href: ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = Tree::from_data(&tinted, &Options::default(), &resolvers)
        .map_err(|_| RenderError::ParseFailed)?;
    let mut nodes = 0usize;
    check_group(tree.root(), 0, &mut nodes)?;

    let size = tree.size();
    let (tw, th) = (size.width(), size.height());
    if !tw.is_finite() || !th.is_finite() || tw <= 0.0 || th <= 0.0 {
        return Err(RenderError::ParseFailed);
    }

    let sx = f32::from(width) / tw;
    let sy = f32::from(height) / th;
    if !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
        return Err(RenderError::InvalidSize);
    }
    // tiny-skia routes device-width <= 1 px strokes through its hairline rasteriser, which distorts closed subpaths and joins.
    let supersample = (sx <= 1.0 || sy <= 1.0)
        && u32::from(width) * 2 <= u32::from(MAX_ICON_SIDE)
        && u32::from(height) * 2 <= u32::from(MAX_ICON_SIDE);
    let mut bytes = if supersample {
        let rw = u32::from(width) * 2;
        let rh = u32::from(height) * 2;
        let mut pixmap = Pixmap::new(rw, rh).ok_or(RenderError::InvalidSize)?;
        resvg::render(
            &tree,
            Transform::from_scale(sx * 2.0, sy * 2.0),
            &mut pixmap.as_mut(),
        );
        downsample_2x(pixmap.data(), usize::from(width), usize::from(height))
    } else {
        let mut pixmap =
            Pixmap::new(u32::from(width), u32::from(height)).ok_or(RenderError::InvalidSize)?;
        resvg::render(&tree, Transform::from_scale(sx, sy), &mut pixmap.as_mut());
        pixmap.take()
    };
    if mirrored {
        flip_horizontal(&mut bytes, usize::from(width), usize::from(height));
    }
    Ok(bytes)
}

fn downsample_2x(src: &[u8], dst_w: usize, dst_h: usize) -> Vec<u8> {
    let src_stride = dst_w * 2 * 4;
    let mut out = vec![0u8; dst_w * dst_h * 4];
    for y in 0..dst_h {
        let r0 = &src[(y * 2) * src_stride..];
        let r1 = &src[(y * 2 + 1) * src_stride..];
        let dst_row = &mut out[y * dst_w * 4..(y + 1) * dst_w * 4];
        for x in 0..dst_w {
            let s0 = x * 8;
            let s1 = s0 + 4;
            let d = x * 4;
            for c in 0..4 {
                let sum = u16::from(r0[s0 + c])
                    + u16::from(r0[s1 + c])
                    + u16::from(r1[s0 + c])
                    + u16::from(r1[s1 + c]);
                dst_row[d + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}

fn check_group(
    group: &resvg::usvg::Group,
    depth: usize,
    nodes: &mut usize,
) -> Result<(), RenderError> {
    if depth > MAX_TREE_DEPTH {
        return Err(RenderError::TooManyNodes);
    }
    for child in group.children() {
        *nodes += 1;
        if *nodes > MAX_TREE_NODES {
            return Err(RenderError::TooManyNodes);
        }
        if let Node::Group(sub) = child {
            check_group(sub, depth + 1, nodes)?;
        }
    }
    Ok(())
}

fn flip_horizontal(rgba: &mut [u8], width: usize, height: usize) {
    let row_bytes = width * 4;
    for y in 0..height {
        let row = &mut rgba[y * row_bytes..(y + 1) * row_bytes];
        for x in 0..width / 2 {
            let l = x * 4;
            let r = (width - 1 - x) * 4;
            for c in 0..4 {
                row.swap(l + c, r + c);
            }
        }
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn replace_bytes(input: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = find_bytes(rest, needle) {
        out.extend_from_slice(&rest[..pos]);
        out.extend_from_slice(replacement);
        rest = &rest[pos + needle.len()..];
    }
    out.extend_from_slice(rest);
    out
}

trait KeyRef {
    fn role(&self) -> &str;
    fn params(&self) -> KeyParams;
}

impl PartialEq for dyn KeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.params() == other.params() && self.role() == other.role()
    }
}

impl Eq for dyn KeyRef + '_ {}

impl Hash for dyn KeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.role().hash(state);
        self.params().hash(state);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OwnedKey {
    role: String,
    params: KeyParams,
}

impl KeyRef for OwnedKey {
    fn role(&self) -> &str {
        &self.role
    }
    fn params(&self) -> KeyParams {
        self.params
    }
}

impl Hash for OwnedKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.role.hash(state);
        self.params.hash(state);
    }
}

impl<'a> Borrow<dyn KeyRef + 'a> for OwnedKey {
    fn borrow(&self) -> &(dyn KeyRef + 'a) {
        self
    }
}

struct BorrowedKey<'a> {
    role: &'a str,
    params: KeyParams,
}

impl KeyRef for BorrowedKey<'_> {
    fn role(&self) -> &str {
        self.role
    }
    fn params(&self) -> KeyParams {
        self.params
    }
}

struct Entry {
    key: OwnedKey,
    bytes: Vec<u8>,
    prev: Option<usize>,
    next: Option<usize>,
}

#[derive(Default)]
struct LruState {
    map: HashMap<OwnedKey, usize>,
    slots: Vec<Option<Entry>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    bytes: usize,
    hits: u64,
    misses: u64,
    renders: u64,
    evictions: u64,
}

impl LruState {
    fn detach(&mut self, idx: usize) {
        let (prev, next) = {
            let e = self.slots[idx].as_ref().expect("live slot");
            (e.prev, e.next)
        };
        match prev {
            Some(p) => self.slots[p].as_mut().expect("prev slot").next = next,
            None => self.head = next,
        }
        match next {
            Some(n) => self.slots[n].as_mut().expect("next slot").prev = prev,
            None => self.tail = prev,
        }
        let e = self.slots[idx].as_mut().expect("live slot");
        e.prev = None;
        e.next = None;
    }

    fn push_front(&mut self, idx: usize) {
        let old_head = self.head;
        {
            let e = self.slots[idx].as_mut().expect("live slot");
            e.prev = None;
            e.next = old_head;
        }
        if let Some(h) = old_head {
            self.slots[h].as_mut().expect("head slot").prev = Some(idx);
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
    }

    fn touch(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        self.detach(idx);
        self.push_front(idx);
    }

    fn evict_tail(&mut self) -> bool {
        let Some(idx) = self.tail else {
            return false;
        };
        self.detach(idx);
        let entry = self.slots[idx].take().expect("tail slot");
        self.map.remove(&entry.key);
        self.bytes -= entry.bytes.len();
        self.free.push(idx);
        self.evictions += 1;
        true
    }

    fn insert(&mut self, key: OwnedKey, bytes: Vec<u8>, max_bytes: usize) {
        if bytes.len() > max_bytes {
            return;
        }
        if let Some(&idx) = self.map.get(&key) {
            let old_len = self.slots[idx].as_ref().expect("live slot").bytes.len();
            self.bytes = self.bytes - old_len + bytes.len();
            self.slots[idx].as_mut().expect("live slot").bytes = bytes;
            self.touch(idx);
        } else {
            let size = bytes.len();
            let entry = Entry {
                key: key.clone(),
                bytes,
                prev: None,
                next: None,
            };
            let idx = if let Some(slot) = self.free.pop() {
                self.slots[slot] = Some(entry);
                slot
            } else {
                self.slots.push(Some(entry));
                self.slots.len() - 1
            };
            self.map.insert(key, idx);
            self.bytes += size;
            self.push_front(idx);
        }
        while self.bytes > max_bytes {
            if !self.evict_tail() {
                break;
            }
        }
    }
}

pub struct IconCache {
    inner: Mutex<LruState>,
    max_bytes: usize,
}

impl IconCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(LruState::default()),
            max_bytes,
        }
    }

    pub fn lookup_into(&self, role: &str, params: KeyParams, out: &mut [u8]) -> bool {
        let Some(expected) = params.expected_len() else {
            return false;
        };
        if out.len() != expected {
            return false;
        }
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let lookup = BorrowedKey { role, params };
        let key_ref: &dyn KeyRef = &lookup;
        if let Some(&idx) = state.map.get(key_ref) {
            state.touch(idx);
            state.hits += 1;
            let bytes = &state.slots[idx].as_ref().expect("live slot").bytes;
            if bytes.len() == out.len() {
                out.copy_from_slice(bytes);
                return true;
            }
        }
        state.misses += 1;
        false
    }

    pub fn render_and_insert_into(
        &self,
        role: &str,
        params: KeyParams,
        svg: &[u8],
        out: &mut [u8],
    ) -> bool {
        let Some(expected) = params.expected_len() else {
            return false;
        };
        if out.len() != expected {
            return false;
        }
        let Ok(pixels) = rasterize_svg(
            svg,
            params.colour,
            params.accent,
            params.width,
            params.height,
            params.mirrored,
        ) else {
            return false;
        };
        if pixels.len() != out.len() {
            return false;
        }
        out.copy_from_slice(&pixels);
        let key = OwnedKey {
            role: role.to_owned(),
            params,
        };
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.renders += 1;
        state.insert(key, pixels, self.max_bytes);
        true
    }

    pub fn clear(&self) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.map.clear();
        state.slots.clear();
        state.free.clear();
        state.head = None;
        state.tail = None;
        state.bytes = 0;
    }

    pub fn stats(&self) -> CacheStats {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        CacheStats {
            hits: state.hits,
            misses: state.misses,
            renders: state.renders,
            evictions: state.evictions,
            entries: state.map.len(),
            bytes: state.bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><rect x="2" y="2" width="12" height="12"/><g id="accent"><circle cx="8" cy="8" r="2" fill="currentColor"/></g></svg>"#;

    // parity: IconTests::tintPaintsTwoColoursOnly
    #[test]
    fn tint_matches_cpp_accent_and_base_rules() {
        let tinted = tint_svg(SAMPLE_SVG, Rgb::from_u32(0x1e2329), Rgb::from_u32(0x145c4c));
        let text = std::str::from_utf8(&tinted).unwrap();
        assert!(text.contains("stroke=\"#1e2329\""));
        assert!(text.contains("<g id=\"accent\" stroke=\"#145c4c\">"));
        assert!(text.contains("fill=\"#145c4c\""));
        assert!(!text.contains("currentColor"));
    }

    #[test]
    fn cache_hits_after_render_and_evicts_over_budget() {
        let cache = IconCache::new(2048);
        let p = KeyParams {
            colour: Rgb::from_u32(0x1e2329),
            accent: Rgb::from_u32(0x145c4c),
            width: 16,
            height: 16,
            mirrored: false,
        };
        let mut buf = vec![0u8; 16 * 16 * 4];
        assert!(!cache.lookup_into("a", p, &mut buf));
        assert!(cache.render_and_insert_into("a", p, SAMPLE_SVG, &mut buf));
        assert!(buf.iter().any(|&b| b != 0));

        let mut buf2 = vec![0u8; 16 * 16 * 4];
        assert!(cache.lookup_into("a", p, &mut buf2));
        assert_eq!(buf, buf2);

        assert!(cache.render_and_insert_into("b", p, SAMPLE_SVG, &mut buf2));
        assert!(cache.render_and_insert_into("c", p, SAMPLE_SVG, &mut buf2));
        let st = cache.stats();
        assert_eq!(st.entries, 2);
        assert_eq!(st.bytes, 2048);
        assert_eq!(st.evictions, 1);
        assert!(!cache.lookup_into("a", p, &mut buf2));
    }

    #[test]
    fn rejects_invalid_sizes_and_oversized_entries_never_enter_cache() {
        let cache = IconCache::new(512);
        let ok_params = KeyParams {
            colour: Rgb::from_u32(0xffffff),
            accent: Rgb::from_u32(0x00ff00),
            width: 16,
            height: 16,
            mirrored: false,
        };
        let mut buf = vec![0u8; 16 * 16 * 4];
        assert!(cache.render_and_insert_into("big", ok_params, SAMPLE_SVG, &mut buf));
        assert_eq!(cache.stats().entries, 0);
        assert_eq!(cache.stats().bytes, 0);

        let too_wide = KeyParams {
            width: MAX_ICON_SIDE + 1,
            ..ok_params
        };
        assert!(!cache.render_and_insert_into("huge", too_wide, SAMPLE_SVG, &mut buf));

        let mut wrong_len = vec![0u8; 10];
        assert!(!cache.lookup_into("big", ok_params, &mut wrong_len));
        assert!(!cache.render_and_insert_into("big", ok_params, SAMPLE_SVG, &mut wrong_len));
    }

    #[test]
    fn rejects_oversized_svg_and_deep_use_bomb_and_handles_huge_viewbox() {
        let huge_svg = vec![b' '; MAX_SVG_BYTES + 1];
        assert_eq!(
            rasterize_svg(&huge_svg, Rgb::from_u32(0), Rgb::from_u32(0), 16, 16, false),
            Err(RenderError::InputTooLarge)
        );

        let huge_vb = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100000000 100000000"><rect x="0" y="0" width="100000000" height="100000000" fill="currentColor"/></svg>"#;
        let pixels = rasterize_svg(
            huge_vb,
            Rgb::from_u32(0xff0000),
            Rgb::from_u32(0),
            16,
            16,
            false,
        )
        .unwrap();
        assert_eq!(pixels.len(), 16 * 16 * 4);

        let mut bomb = String::from(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><defs><rect id="g0" width="1" height="1"/>"##,
        );
        for i in 1..=14 {
            bomb.push_str(&format!(
                r##"<g id="g{i}"><use href="#g{p}"/><use href="#g{p}"/></g>"##,
                p = i - 1
            ));
        }
        bomb.push_str(r##"</defs><use href="#g14"/></svg>"##);
        let result = rasterize_svg(
            bomb.as_bytes(),
            Rgb::from_u32(0),
            Rgb::from_u32(0),
            16,
            16,
            false,
        );
        assert!(matches!(
            result,
            Err(RenderError::TooManyNodes | RenderError::ParseFailed)
        ));
    }

    // parity: IconTests::mirroredIconsPaintFlipped
    #[test]
    fn mirrored_flips_pixels_horizontally() {
        let asym = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="0" y="0" width="4" height="16" fill="currentColor"/></svg>"#;
        let normal = rasterize_svg(
            asym,
            Rgb::from_u32(0xff0000),
            Rgb::from_u32(0),
            16,
            16,
            false,
        )
        .unwrap();
        let flipped = rasterize_svg(
            asym,
            Rgb::from_u32(0xff0000),
            Rgb::from_u32(0),
            16,
            16,
            true,
        )
        .unwrap();
        assert!(normal[3] > 200);
        assert_eq!(normal[15 * 4 + 3], 0);
        assert_eq!(flipped[3], 0);
        assert!(flipped[15 * 4 + 3] > 200);
    }

    #[test]
    fn supersamples_1px_strokes_symmetrically() {
        let arrow = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 6.5L5.25 4L4.25 6.5L5.25 9z" fill="currentColor"/></svg>"#;
        let rgba = rasterize_svg(
            arrow,
            Rgb::from_u32(0x1e2329),
            Rgb::from_u32(0x145c4c),
            16,
            16,
            false,
        )
        .unwrap();
        let alpha = |x: usize, y: usize| rgba[(y * 16 + x) * 4 + 3];
        assert_eq!(alpha(2, 5), alpha(2, 7));
        assert_eq!(alpha(3, 4), alpha(3, 8));
        assert_eq!(alpha(5, 3), alpha(5, 9));
    }
}
