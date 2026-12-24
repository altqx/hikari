use crate::lua_code::names_of;
use crate::motion::takes_video_frame_times;
use hikari_hss::{EffectKind, GeneratorFile, GraphBlock, HssBlock, encode_block};
use hikari_node_effects::{flatten_graph, parse_graph};

/// Which parts of the open video and sound can change the Lines of a file.
pub(crate) struct MediaReads {
    pub frame_times: bool,
    pub video_size: bool,
    pub sound: bool,
}

impl MediaReads {
    pub fn of(file: &GeneratorFile<'_>, video_size: Option<(u32, u32)>) -> Self {
        let has = |reads: fn(&HssBlock) -> bool| file.blocks.iter().any(reads);
        let has_templates = has(|block| matches!(block, HssBlock::Template(_)));
        let lua_asks = has_templates && has(reaches_host_functions);
        let measures = has_templates || has(|block| matches!(block, HssBlock::Graph(_)));
        Self {
            frame_times: lua_asks || has(takes_frame_times),
            video_size: lua_asks || measures && video_size.is_some_and(|size| widens(file, size)),
            sound: has(|block| matches!(block, HssBlock::Graph(graph) if hears_sound(graph))),
        }
    }
}

fn takes_frame_times(block: &HssBlock) -> bool {
    match block {
        HssBlock::Effect(effect) => effect.kind == EffectKind::Frames,
        HssBlock::Motion(motion) => takes_video_frame_times(motion),
        _ => false,
    }
}

/// Whether the Lines of `file` depend on the frame times of its video.
pub fn reads_frame_times(file: &GeneratorFile<'_>) -> bool {
    MediaReads::of(file, None).frame_times
}

const HOST_NAMES: [&str; 2] = ["_G", "tenv"];

/// Whether a template's Lua can get at `aegisub.video_size` and the like, which only these two names lead to.
fn reaches_host_functions(block: &HssBlock) -> bool {
    match block {
        HssBlock::Template(_) => {
            let text = encode_block(block);
            let text = String::from_utf8_lossy(&text);
            HOST_NAMES.iter().any(|name| text.contains(name))
        }
        HssBlock::Karaoke(karaoke) => names_of(karaoke)
            .iter()
            .any(|text| text.contains('!') || HOST_NAMES.iter().any(|name| text.contains(name))),
        _ => false,
    }
}

/// Karaoke is measured wider or narrower when the video has another shape than the script resolution.
fn widens(file: &GeneratorFile<'_>, (width, height): (u32, u32)) -> bool {
    let has_other_resolution = file.blocks.iter().any(|block| {
        let is_resolution = |line: &String| line.to_ascii_lowercase().contains("playres");
        matches!(block, HssBlock::Ass(ass) if ass.info.iter().any(is_resolution))
    });
    let Some((x, y)) = file.doc.header.playres.filter(|_| !has_other_resolution) else {
        return true;
    };
    [width, height, x, y].contains(&0)
        || u64::from(width) * u64::from(y) != u64::from(height) * u64::from(x)
}

fn hears_sound(graph: &GraphBlock) -> bool {
    let graph = parse_graph(&graph.body.join("\n"));
    let Some(flat) = graph.ok().and_then(|graph| flatten_graph(&graph).ok()) else {
        return true;
    };
    flat.nodes
        .iter()
        .any(|node| node.node_type == "audio.peaks")
}
