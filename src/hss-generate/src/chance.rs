use hikari_hss::{HssBlock, TemplateBlock};
use hikari_node_effects::{node_spec, parse_graph};

/// Its seed only shifts the ones of the nodes under it.
const BUILD: &str = "output.build";

fn draws_random(template: &TemplateBlock) -> bool {
    let conditions = template.if_cond.iter().chain(&template.unless_cond);
    let mut code = template.body.iter().chain(conditions);
    code.any(|code| code.contains("random"))
}

/// Whether the block's Lines depend on its seed, so that a new one changes them.
pub fn uses_chance(block: &HssBlock) -> bool {
    match block {
        HssBlock::Template(template) => draws_random(template),
        HssBlock::Graph(graph) => parse_graph(&graph.body.join("\n")).is_ok_and(|graph| {
            let drawing = graph.nodes.iter().filter(|node| node.node_type != BUILD);
            drawing.into_iter().any(|node| {
                let spec = node_spec(&node.node_type);
                spec.is_some_and(|spec| spec.fields.iter().any(|field| field.name == "seed"))
            })
        }),
        _ => false,
    }
}
