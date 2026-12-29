/// Granularity at which deterministic `math.random` / `units.particles` draws are seeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RandomScope {
    Graph,
    Line,
    Unit,
    Element,
}

/// Parses `"graph"`, `"line"`, `"unit"`, or `"element"`.
pub fn scope_named(name: &str) -> Option<RandomScope> {
    match name {
        "graph" => Some(RandomScope::Graph),
        "line" => Some(RandomScope::Line),
        "unit" => Some(RandomScope::Unit),
        "element" => Some(RandomScope::Element),
        _ => None,
    }
}

/// Computes the effective scope of a Random/Particles node under an `output.build`.
pub fn effective_scope(
    node_scope: RandomScope,
    build_scope: Option<RandomScope>,
    build_per: &str,
) -> RandomScope {
    let Some(bs) = build_scope else {
        return node_scope;
    };
    if node_scope != RandomScope::Element {
        return node_scope;
    }
    if bs == RandomScope::Line && build_per == "unit" {
        return RandomScope::Unit;
    }
    bs
}

/// Deterministic evaluation coordinates folded into a seeded draw.
#[derive(Debug, Clone, Copy, Default)]
pub struct RandomPlace<'a> {
    pub line_start_ms: i64,
    pub line_text: &'a str,
    pub kind: i32,
    pub syl: i32,
    pub ch: i32,
    pub furi: i32,
    pub loops: &'a [(i32, i32)],
    /// Mixed into every scope below the graph's, so each source Line of a `.hss` draws its own numbers.
    pub line_seed: Option<u64>,
}

pub(crate) fn hash_text(text: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in text {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// SplitMix64 mixing step matching `qt-final`'s `node_random::mix`.
pub fn mix(mut h: u64, v: u64) -> u64 {
    h ^= v
        .wrapping_add(0x9e37_79b9_7f4a_7c15)
        .wrapping_add(h << 6)
        .wrapping_add(h >> 2);
    let mut z = h;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Computes the deterministic 64-bit seed from graph seed, node seed/id, and evaluation place.
pub fn seed(
    scope: RandomScope,
    place: &RandomPlace<'_>,
    graph_seed: u64,
    node_seed: i32,
    graph_id: &str,
) -> u64 {
    let mut h = mix(graph_seed, i64::from(node_seed) as u64);
    h = mix(h, hash_text(graph_id.as_bytes()));
    if scope == RandomScope::Graph {
        return h;
    }
    if let Some(line_seed) = place.line_seed {
        h = mix(h, line_seed);
    }
    h = mix(h, place.line_start_ms as u64);
    h = mix(h, hash_text(place.line_text.as_bytes()));
    if scope == RandomScope::Line {
        return h;
    }
    h = mix(h, place.kind as u64);
    h = mix(h, (place.syl + 1) as u64);
    h = mix(h, (place.ch + 1) as u64);
    h = mix(h, (place.furi + 1) as u64);
    if scope == RandomScope::Unit {
        return h;
    }
    for &(loop_node, index) in place.loops {
        h = mix(mix(h, loop_node as u64), index as u64);
    }
    h
}

/// Converts a 64-bit mixed hash into a uniform double in `[0, 1)`.
pub fn unit_draw(h: u64) -> f64 {
    ((h >> 11) as f64) * (1.0_f64 / ((1_u64 << 53) as f64))
}
