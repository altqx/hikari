use std::sync::{Mutex, OnceLock};

use hikari_node_effects::{
    GraphProblem, PortSpec, node_catalogue as engine_node_catalogue, node_fields_schema,
    port_type_name,
};
use serde_json::{Map, Value, json};

use crate::ordered_json::OrderedJson;
use crate::registry::ApiResult;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodePort {
    pub name: String,
    pub port_type: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NodeType {
    pub id: String,
    pub category: String,
    pub summary: String,
    pub inputs: Vec<NodePort>,
    pub outputs: Vec<NodePort>,
    pub params: Value,
    pub since: i64,
}

pub struct NodeCatalogue {
    types: Vec<NodeType>,
}

impl NodeCatalogue {
    pub fn add(&mut self, node: NodeType) -> bool {
        if self.types.iter().any(|known| known.id == node.id) {
            return false;
        }
        self.types.push(node);
        true
    }

    pub fn types(&self) -> &[NodeType] {
        &self.types
    }

    pub fn to_json(&self, category: Option<&str>) -> Vec<Value> {
        self.types
            .iter()
            .filter(|t| category.is_none_or(|c| t.category == c))
            .map(node_type_to_json)
            .collect()
    }

    pub fn to_ordered_json(&self) -> OrderedJson {
        OrderedJson::Array(self.types.iter().map(node_type_to_ordered_json).collect())
    }
}

fn ports_from_specs(specs: &[PortSpec]) -> Vec<NodePort> {
    specs
        .iter()
        .map(|p| NodePort {
            name: p.name.clone(),
            port_type: port_type_name(p.port_type).to_owned(),
        })
        .collect()
}

fn engine_nodes() -> NodeCatalogue {
    let mut catalogue = NodeCatalogue { types: Vec::new() };
    for spec in engine_node_catalogue() {
        catalogue.add(NodeType {
            id: spec.id.clone(),
            category: spec.category.clone(),
            summary: spec.summary.clone(),
            inputs: ports_from_specs(&spec.inputs),
            outputs: ports_from_specs(&spec.outputs),
            params: node_fields_schema(spec),
            since: i64::from(spec.since),
        });
    }
    catalogue
}

fn ports_to_json(ports: &[NodePort]) -> Value {
    Value::Array(
        ports
            .iter()
            .map(|p| {
                json!({
                    "name": p.name,
                    "type": p.port_type,
                })
            })
            .collect(),
    )
}

fn node_type_to_json(node: &NodeType) -> Value {
    json!({
        "id": node.id,
        "category": node.category,
        "summary": node.summary,
        "inputs": ports_to_json(&node.inputs),
        "outputs": ports_to_json(&node.outputs),
        "params": node.params,
        "since": node.since,
    })
}

fn node_type_to_ordered_json(node: &NodeType) -> OrderedJson {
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
        (
            "inputs".to_owned(),
            OrderedJson::Array(
                node.inputs
                    .iter()
                    .map(|p| {
                        OrderedJson::Object(vec![
                            ("name".to_owned(), OrderedJson::String(p.name.clone())),
                            ("type".to_owned(), OrderedJson::String(p.port_type.clone())),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "outputs".to_owned(),
            OrderedJson::Array(
                node.outputs
                    .iter()
                    .map(|p| {
                        OrderedJson::Object(vec![
                            ("name".to_owned(), OrderedJson::String(p.name.clone())),
                            ("type".to_owned(), OrderedJson::String(p.port_type.clone())),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("params".to_owned(), OrderedJson::from_value(&node.params)),
        ("since".to_owned(), OrderedJson::Int(node.since)),
    ])
}

pub fn node_catalogue() -> &'static Mutex<NodeCatalogue> {
    static CATALOGUE: OnceLock<Mutex<NodeCatalogue>> = OnceLock::new();
    CATALOGUE.get_or_init(|| Mutex::new(engine_nodes()))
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
    let nodes = node_catalogue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .to_json(category);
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
        let engine = engine_node_catalogue();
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
