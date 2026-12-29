use hikari_node_effects::{
    GraphProblem, NodeSpec, PortSpec, node_catalogue, node_fields_schema, port_type_name,
};
use serde_json::{Map, Value, json};

use crate::ordered_json::OrderedJson;
use crate::registry::ApiResult;

fn ports_to_json(ports: &[PortSpec]) -> Value {
    Value::Array(
        ports
            .iter()
            .map(|p| {
                json!({
                    "name": p.name,
                    "type": port_type_name(p.port_type),
                })
            })
            .collect(),
    )
}

fn ports_to_ordered_json(ports: &[PortSpec]) -> OrderedJson {
    OrderedJson::Array(
        ports
            .iter()
            .map(|p| {
                OrderedJson::Object(vec![
                    ("name".to_owned(), OrderedJson::String(p.name.clone())),
                    (
                        "type".to_owned(),
                        OrderedJson::String(port_type_name(p.port_type).to_owned()),
                    ),
                ])
            })
            .collect(),
    )
}

fn node_to_json(node: &NodeSpec) -> Value {
    json!({
        "id": node.id,
        "category": node.category,
        "summary": node.summary,
        "inputs": ports_to_json(&node.inputs),
        "outputs": ports_to_json(&node.outputs),
        "params": node_fields_schema(node),
        "since": node.since,
    })
}

fn node_to_ordered_json(node: &NodeSpec) -> OrderedJson {
    OrderedJson::Object(vec![
        ("id".to_owned(), OrderedJson::String(node.id.clone())),
        (
            "category".to_owned(),
            OrderedJson::String(node.category.clone()),
        ),
        (
            "summary".to_owned(),
            OrderedJson::String(node.summary.clone()),
        ),
        ("inputs".to_owned(), ports_to_ordered_json(&node.inputs)),
        ("outputs".to_owned(), ports_to_ordered_json(&node.outputs)),
        (
            "params".to_owned(),
            OrderedJson::from_value(&node_fields_schema(node)),
        ),
        ("since".to_owned(), OrderedJson::Int(i64::from(node.since))),
    ])
}

pub(crate) fn nodes_to_ordered_json() -> OrderedJson {
    OrderedJson::Array(node_catalogue().iter().map(node_to_ordered_json).collect())
}

pub(crate) fn problems_json(problems: &[GraphProblem]) -> Value {
    Value::Array(
        problems
            .iter()
            .map(|p| {
                let mut obj = Map::new();
                if !p.node.is_empty() {
                    obj.insert("node".to_owned(), Value::String(p.node.clone()));
                }
                if !p.port.is_empty() {
                    obj.insert("port".to_owned(), Value::String(p.port.clone()));
                }
                obj.insert("message".to_owned(), Value::String(p.message.clone()));
                Value::Object(obj)
            })
            .collect(),
    )
}

pub(crate) fn op_nodes_catalogue(params: &Value) -> ApiResult {
    let category = params.get("category").and_then(Value::as_str);
    let nodes: Vec<Value> = node_catalogue()
        .iter()
        .filter(|node| category.is_none_or(|c| node.category == c))
        .map(node_to_json)
        .collect();
    Ok(json!({ "nodes": nodes }))
}

pub(crate) fn op_nodes_validate(params: &Value) -> ApiResult {
    let problems = match hikari_node_effects::graph_from_json(&params["graph"]) {
        Ok(graph) => hikari_node_effects::validate_graph(&graph),
        Err(problem) => vec![problem],
    };
    Ok(json!({
        "valid": problems.is_empty(),
        "problems": problems_json(&problems),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_catalogue_matches_engine_and_includes_textures_image_defaults() {
        let out = op_nodes_catalogue(&json!({})).expect("catalogue");
        let nodes = out["nodes"].as_array().expect("nodes array");
        let engine = node_catalogue();
        assert_eq!(nodes.len(), engine.len());
        let img = nodes
            .iter()
            .find(|n| n["id"].as_str() == Some("textures.image"))
            .expect("textures.image present");
        assert_eq!(img["category"], "textures");
        assert_eq!(
            img["inputs"],
            json!([{ "name": "offset", "type": "Point" }])
        );
        assert_eq!(
            img["outputs"],
            json!([{ "name": "texture", "type": "Texture" }])
        );
        let props = &img["params"]["properties"];
        assert_eq!(props["scale"]["default"], 100);
        assert_eq!(props["channel"]["default"], "luma");
        assert_eq!(props["repeat"]["default"], "none");
        assert_eq!(props["space"]["default"], "screen");
    }
}
