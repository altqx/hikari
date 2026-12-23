use crate::fields::{field, values};
use crate::{gradient_spec, layer_options, write_gradient};
use hikari_hss::{EffectBlock, EffectKind, ExtraItem, GraphBlock, HssBlock, TemplateBlock};
use hikari_hss_session::QuickerChange;
use hikari_node_effects::{GraphNode, GraphWire, graph_json, node_field, parse_graph};
use hikari_visual_tools::{GradientMaskShape, GradientMode};
use serde_json::json;

const FEW_SHADOW_STEPS: i32 = 4;

/// `block` with each change that can give the renderer less to draw. None of them is tried here.
pub fn quicker_blocks(block: &HssBlock) -> Vec<(QuickerChange, HssBlock)> {
    match block {
        HssBlock::Effect(effect) => {
            let quicker = match effect.kind {
                EffectKind::Gradient => wider_strips(effect),
                EffectKind::Layers => fewer_layers(effect),
                EffectKind::Frames | EffectKind::Other(_) => Vec::new(),
            };
            let block = |(change, effect)| (change, HssBlock::Effect(effect));
            quicker.into_iter().map(block).collect()
        }
        HssBlock::Template(template) => {
            let quicker = fewer_loops(template).into_iter();
            quicker
                .map(|(change, template)| (change, HssBlock::Template(template)))
                .collect()
        }
        HssBlock::Graph(graph) => {
            let quicker = fewer_copies(graph).into_iter();
            quicker
                .map(|(change, graph)| (change, HssBlock::Graph(graph)))
                .collect()
        }
        _ => Vec::new(),
    }
}

fn wider_strips(effect: &EffectBlock) -> Vec<(QuickerChange, EffectBlock)> {
    let Ok(spec) = gradient_spec(effect) else {
        return Vec::new();
    };
    let is_strips = matches!(
        spec.mode,
        GradientMode::Rect | GradientMode::Rotated | GradientMode::Skew | GradientMode::ClipEdge
    );
    let is_mask = spec.mode == GradientMode::Wedge && spec.shape != GradientMaskShape::Star;
    if !is_strips && !is_mask {
        return Vec::new();
    }
    let wider = |times: f64| {
        let mut spec = spec.clone();
        let width = if is_mask {
            &mut spec.spacing
        } else {
            &mut spec.strip
        };
        let from = *width;
        let to = from * times;
        *width = to;
        let mut wider = effect.clone();
        write_gradient(&mut wider, &spec);
        let change = if is_mask {
            QuickerChange::MaskSpacing { from, to }
        } else {
            QuickerChange::StripWidth { from, to }
        };
        gradient_spec(&wider).is_ok().then_some((change, wider))
    };
    [2.0, 4.0].into_iter().filter_map(wider).collect()
}

fn fewer_layers(effect: &EffectBlock) -> Vec<(QuickerChange, EffectBlock)> {
    let Ok(options) = layer_options(&effect.items) else {
        return Vec::new();
    };
    let mut quicker = Vec::new();
    let glows = values(&effect.items, "glow").count();
    let widest = options.glows.iter().map(|glow| glow.blur).enumerate();
    let widest = widest.max_by(|(_, a), (_, b)| a.total_cmp(b));
    if glows > 1
        && let Some((widest, _)) = widest
    {
        let mut fewer = effect.clone();
        let mut at = 0;
        fewer.items.retain(|item| {
            let is_glow = item.key() == "glow";
            let is_widest = is_glow && at == widest;
            at += usize::from(is_glow);
            !is_widest
        });
        let change = QuickerChange::Glows {
            from: glows,
            to: glows - 1,
        };
        quicker.push((change, fewer));
    }
    let to = options.steps.map_or(FEW_SHADOW_STEPS, |steps| steps / 2);
    if options.shadow && to >= 1 {
        let mut fewer = effect.clone();
        match fewer.items.iter_mut().find(|item| item.key() == "steps") {
            Some(ExtraItem::Field { value, .. }) => *value = Some(to.to_string()),
            _ => fewer.items.push(field("steps", to.to_string())),
        }
        let from = options.steps;
        quicker.push((QuickerChange::ShadowSteps { from, to }, fewer));
    }
    quicker
}

fn fewer_loops(template: &TemplateBlock) -> Vec<(QuickerChange, TemplateBlock)> {
    let loops = template.loops.iter().enumerate();
    loops
        .filter(|(_, known)| known.count > 1)
        .map(|(at, known)| {
            let mut fewer = template.clone();
            let to = known.count / 2;
            fewer.loops[at].count = to;
            let name = known.name.clone();
            let from = known.count;
            (QuickerChange::Loops { name, from, to }, fewer)
        })
        .collect()
}

fn fewer_copies(block: &GraphBlock) -> Vec<(QuickerChange, GraphBlock)> {
    let Ok(graph) = parse_graph(&block.body.join("\n")) else {
        return Vec::new();
    };
    let copies = |node: &GraphNode| {
        let is_wired = |wire: &GraphWire| wire.to.node == node.id && wire.to.port == "count";
        let is_repeat = node.node_type == "units.repeat" && !graph.wires.iter().any(is_wired);
        let count = is_repeat.then(|| node_field(node, "count").as_i64())?;
        count.filter(|count| *count > 1)
    };
    let nodes = graph.nodes.iter().enumerate();
    nodes
        .filter_map(|(at, node)| {
            let from = copies(node)?;
            let to = from / 2;
            let mut fewer = graph.clone();
            fewer.nodes[at].fields["count"] = json!(to);
            let mut quicker = block.clone();
            let body = format!("{:#}", graph_json(&fewer));
            quicker.body = body.lines().map(str::to_owned).collect();
            let node = node.id.clone();
            Some((QuickerChange::Copies { node, from, to }, quicker))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Generators;
    use hikari_hss::{CompileOptions, HssDocument, compile_to_ass, parse_hss};

    const FILE: &str = "HikariSub Source 1
seed: a2b3c4d5
playres: 640 360

[style Sign]
font: 40 Arial
border: 1 2 6

@aaaaaaaa 1 5
style: Sign
> {\\pos(320,180)\\clip(100,100,300,200)}Sign

@bbbbbbbb 1 5
style: Sign
> {\\pos(320,180)}Sign

[template tttttttt] line
style: Sign
loop: 9
body:
  {\\alpha&H80&}

[graph gggggggg] Sparks
body:
  {\"format\": 1, \"nodes\": [{\"id\": \"r\", \"type\": \"units.repeat\", \"fields\": {\"count\": 8}}], \"wires\": []}

[effect eeeeeeee] gradient
source: aaaaaaaa
mode: rect
tag: 1c &H000000FF &H00FF0000
from: 100 150
to: 300 150
strip: 5

[effect ffffffff] layers
source: bbbbbbbb
glow: 4 3 - &H80
glow: 12 6 - &HA0
shadow
steps: 6
";

    fn made(file: &HssDocument) -> usize {
        let options = CompileOptions::default();
        let compiled = compile_to_ass(file, None, &Generators::default(), &options);
        compiled.map_or(0, |ass| ass.document.lines().count())
    }

    #[test]
    fn a_quicker_block_changes_its_one_setting_and_makes_fewer_lines() {
        let read = parse_hss(FILE.as_bytes());
        assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
        let mut effects = read.document.clone();
        let blocks = std::mem::take(&mut effects.blocks);
        let (made_by_effects, others): (Vec<_>, Vec<_>) = blocks
            .into_iter()
            .partition(|block| !matches!(block, HssBlock::Template(_) | HssBlock::Graph(_)));
        effects.blocks = made_by_effects;
        let changes_of = |blocks: &[HssBlock]| -> Vec<QuickerChange> {
            let quicker = blocks.iter().flat_map(quicker_blocks);
            quicker.map(|(change, _)| change).collect()
        };
        assert_eq!(
            changes_of(&effects.blocks),
            [
                QuickerChange::StripWidth {
                    from: 5.0,
                    to: 10.0
                },
                QuickerChange::StripWidth {
                    from: 5.0,
                    to: 20.0
                },
                QuickerChange::Glows { from: 2, to: 1 },
                QuickerChange::ShadowSteps {
                    from: Some(6),
                    to: 3
                },
            ]
        );
        assert_eq!(
            changes_of(&others),
            [
                QuickerChange::Loops {
                    name: None,
                    from: 9,
                    to: 4
                },
                QuickerChange::Copies {
                    node: "r".to_owned(),
                    from: 8,
                    to: 4
                },
            ]
        );
        let before = made(&effects);
        for at in 0..effects.blocks.len() {
            for (change, block) in quicker_blocks(&effects.blocks[at]) {
                let mut quicker = effects.clone();
                quicker.blocks[at] = block;
                let after = made(&quicker);
                assert!(
                    0 < after && after < before,
                    "{change:?}: {before} to {after}"
                );
            }
        }
    }
}
