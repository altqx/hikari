use std::collections::BTreeSet;

use hikari_ass::ass_line_text;
use hikari_document::{CommandRefusal, DocumentId, DocumentSession, SubtitleDocument};
use hikari_node_effects::{
    DocumentGraph, GraphEnd, GraphNode, GraphTarget, GraphWire, NodeEffectProblem, NodeGraph,
    RefusedWire, WireRefusal, add_graph, apply_node_effect_session, chosen_sources,
    document_graphs, edit_graph, field_spec, file_run, free_node_id, graph_candidates,
    graph_from_json, graph_json, is_graph_name, is_node_id, laid_out_graph, node_spec,
    port_type_name, run_document_graph, run_node_effect, runs_its_own_graphs, validate_graph,
    wire_refusal, with_wire, without_node,
};
use hikari_subtitle::{Line, LineFields, LineId};
use serde_json::{Map, Value, json};

use crate::host::ApiHost;
use crate::nodes::problems_json;
use crate::operations::resolve_document;
use crate::registry::{Api, ApiError, ApiResult, Caller, errors, fail, fail_with};
use crate::write_ops::{column_text, locked_lines_error};

fn format_ass_line(line: &Line) -> String {
    let mut out = Vec::new();
    ass_line_text(line, &line.view(), &[], &mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn graph_at_line(document: &SubtitleDocument, line: u64) -> Option<DocumentGraph> {
    document_graphs(document)
        .into_iter()
        .find(|g| g.line.0 == line)
}

fn no_graph(line: u64) -> ApiResult {
    fail_with(
        errors::NOT_FOUND,
        format!("No graph Line has id {line}."),
        json!({ "line": line }),
    )
}

fn no_effects() -> ApiResult {
    fail(errors::UNAVAILABLE, "Node effects are not available.")
}

fn graph_param(params: &Value) -> Result<NodeGraph, Box<ApiError>> {
    graph_from_json(&params["graph"]).map_err(|problem| {
        Box::new(ApiError::with_data(
            errors::INVALID_PARAMS,
            format!("The graph cannot be read: {}", problem.message),
            json!({ "problems": problems_json(&[problem]) }),
        ))
    })
}

fn graph_result(graph: &NodeGraph) -> Map<String, Value> {
    let problems = validate_graph(graph);
    let mut obj = Map::new();
    obj.insert("graph".to_owned(), graph_json(graph));
    obj.insert("valid".to_owned(), Value::Bool(problems.is_empty()));
    obj.insert("problems".to_owned(), problems_json(&problems));
    obj
}

fn end_of(text: &str) -> Option<GraphEnd> {
    let (node, port) = text.split_once('.')?;
    if node.is_empty() || port.is_empty() {
        return None;
    }
    Some(GraphEnd {
        node: node.to_owned(),
        port: port.to_owned(),
    })
}

fn wire_refusal_text(refused: &RefusedWire) -> String {
    match refused.reason {
        WireRefusal::UnknownNode => "a wire end names no node".to_owned(),
        WireRefusal::NotAnOutput => "`from` is not an output of its node".to_owned(),
        WireRefusal::NotAnInput => "`to` is not an input of its node".to_owned(),
        WireRefusal::SameNode => "a wire cannot join a node to itself".to_owned(),
        WireRefusal::Loop => "the wire would make a loop".to_owned(),
        WireRefusal::Types => format!(
            "a {} output cannot feed a {} input",
            port_type_name(refused.from),
            port_type_name(refused.to)
        ),
    }
}

fn add_step(graph: &mut NodeGraph, step: &Value, added: &mut Vec<Value>) -> Result<(), String> {
    let Some(node_type) = step.get("type").and_then(Value::as_str) else {
        return Err("add needs a type".to_owned());
    };
    if node_spec(node_type).is_none() {
        return Err(format!(
            "no node type \"{node_type}\"; nodes.catalogue lists them"
        ));
    }
    let id = if let Some(raw_id) = step.get("node").and_then(Value::as_str) {
        if !is_node_id(raw_id) {
            return Err("a node id holds letters, digits, '_' and '-' only".to_owned());
        }
        if graph.nodes.iter().any(|n| n.id == raw_id) {
            return Err(format!("the graph already has a node \"{raw_id}\""));
        }
        raw_id.to_owned()
    } else {
        free_node_id(graph, node_type)
    };
    let fields = step
        .get("fields")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    added.push(Value::String(id.clone()));
    graph.nodes.push(GraphNode {
        id,
        node_type: node_type.to_owned(),
        fields,
        at: None,
        collapsed: false,
        bypass: false,
        shown: Vec::new(),
    });
    Ok(())
}

fn connect_step(graph: &mut NodeGraph, step: &Value) -> Result<(), String> {
    let (Some(from_s), Some(to_s)) = (
        step.get("from").and_then(Value::as_str),
        step.get("to").and_then(Value::as_str),
    ) else {
        return Err("connect needs from and to, as \"node.port\"".to_owned());
    };
    let (Some(from), Some(to)) = (end_of(from_s), end_of(to_s)) else {
        return Err("a wire end is \"node.port\"".to_owned());
    };
    let wire = GraphWire::new(from, to);
    if let Some(refused) = wire_refusal(graph, &wire) {
        return Err(wire_refusal_text(&refused));
    }
    *graph = with_wire(std::mem::take(graph), wire);
    Ok(())
}

fn disconnect_step(graph: &mut NodeGraph, step: &Value) -> Result<(), String> {
    let Some(to_s) = step.get("to").and_then(Value::as_str) else {
        return Err("disconnect needs to, as \"node.port\"".to_owned());
    };
    let Some(to) = end_of(to_s) else {
        return Err("disconnect needs to, as \"node.port\"".to_owned());
    };
    let before = graph.wires.len();
    graph
        .wires
        .retain(|w| !(w.to.node == to.node && w.to.port == to.port));
    if graph.wires.len() == before {
        return Err(format!("no wire reaches {to_s}"));
    }
    Ok(())
}

fn remove_step(graph: &mut NodeGraph, step: &Value) -> Result<(), String> {
    let Some(id) = step.get("node").and_then(Value::as_str) else {
        return Err("remove needs a node".to_owned());
    };
    if !graph.nodes.iter().any(|n| n.id == id) {
        return Err(format!("no node \"{id}\""));
    }
    *graph = without_node(std::mem::take(graph), id);
    Ok(())
}

fn set_step(graph: &mut NodeGraph, step: &Value) -> Result<(), String> {
    let (Some(id), Some(field), Some(value)) = (
        step.get("node").and_then(Value::as_str),
        step.get("field").and_then(Value::as_str),
        step.get("value"),
    ) else {
        return Err("set needs a node, a field and a value".to_owned());
    };
    let Some(node) = graph.nodes.iter_mut().find(|n| n.id == id) else {
        return Err(format!("no node \"{id}\""));
    };
    let Some(spec) = node_spec(&node.node_type) else {
        return Err(format!("{} has no field \"{field}\"", node.node_type));
    };
    if field_spec(&spec, field).is_none() {
        return Err(format!("{} has no field \"{field}\"", node.node_type));
    }
    if !node.fields.is_object() {
        node.fields = Value::Object(Map::new());
    }
    if let Some(obj) = node.fields.as_object_mut() {
        if value.is_null() {
            obj.remove(field);
        } else {
            obj.insert(field.to_owned(), value.clone());
        }
    }
    Ok(())
}

fn effect_problems_json(problems: &[NodeEffectProblem]) -> Value {
    Value::Array(
        problems
            .iter()
            .map(|p| {
                let mut obj = Map::new();
                if !p.node.is_empty() {
                    obj.insert("node".to_owned(), Value::String(p.node.clone()));
                }
                if let Some(line) = p.line {
                    obj.insert("line".to_owned(), Value::from(line.0));
                }
                obj.insert("message".to_owned(), Value::String(p.message.clone()));
                Value::Object(obj)
            })
            .collect(),
    )
}

fn restrict_sources(options: &mut hikari_node_effects::NodeEffectOptions<'_>, params: &Value) {
    if let Some(arr) = params.get("sources").and_then(Value::as_array) {
        let lines: BTreeSet<LineId> = arr.iter().filter_map(Value::as_u64).map(LineId).collect();
        options.sources = Some(lines);
    }
}

pub(crate) fn refusal_error(refusal: CommandRefusal, session: &DocumentSession) -> ApiResult {
    match refusal {
        CommandRefusal::StaleRevision => fail_with(
            errors::STALE_REVISION,
            "The Document changed since that revision; read it again.",
            json!({ "current": session.revision() }),
        ),
        CommandRefusal::ReadOnly => fail(
            errors::READ_ONLY,
            "The Document is read-only: a macro is running on it, or HikariSub can't write its file again.",
        ),
        CommandRefusal::Protected => fail(
            errors::PROTECTED,
            "The comparison reference cannot be changed.",
        ),
        CommandRefusal::InvalidDraft => fail_with(
            errors::REFUSED,
            "The Line editor holds a change that cannot be committed.",
            json!({ "reason": "invalid_draft" }),
        ),
        CommandRefusal::GroupBreak => {
            let lines: Vec<u64> = session.last_group_break().iter().map(|l| l.0).collect();
            fail_with(
                errors::REFUSED,
                "The edits would break a Line group.",
                json!({ "reason": "group_break", "lines": lines }),
            )
        }
        CommandRefusal::LockedLines => locked_lines_error(session.last_locked_lines()),
        CommandRefusal::UnknownLine => fail(
            errors::NOT_FOUND,
            "An edit names a Line that no longer exists.",
        ),
        CommandRefusal::Invalid => fail_with(
            errors::REFUSED,
            "The edits were refused.",
            json!({ "reason": "invalid" }),
        ),
    }
}

pub(crate) fn check_writable(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> Result<DocumentId, Box<ApiError>> {
    let Some(docs) = host.documents.as_deref() else {
        return Err(Box::new(ApiError::new(
            errors::UNAVAILABLE,
            "No documents are available.",
        )));
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(id) else {
        return Err(Box::new(ApiError::with_data(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        )));
    };
    if session.is_protected() || docs.reference() == Some(id) {
        return Err(Box::new(ApiError::new(
            errors::PROTECTED,
            "The comparison reference cannot be changed.",
        )));
    }
    if session.is_read_only() {
        return Err(Box::new(ApiError::new(
            errors::READ_ONLY,
            "The Document is read-only: a macro is running on it, or HikariSub can't write its file again.",
        )));
    }
    Ok(id)
}

pub(crate) fn op_effects_graphs(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        );
    };
    let graphs: Vec<Value> = document_graphs(session.document())
        .into_iter()
        .map(|g| {
            let valid = g
                .graph
                .as_ref()
                .is_ok_and(|graph| validate_graph(graph).is_empty());
            json!({
                "line": g.line.0,
                "name": g.name,
                "style": g.style,
                "valid": valid,
            })
        })
        .collect();
    Ok(json!({
        "document": id.0,
        "revision": session.revision(),
        "graphs": graphs,
    }))
}

pub(crate) fn op_effects_graph(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        );
    };
    let line = params["line"].as_u64().unwrap_or(0);
    let Some(g) = graph_at_line(session.document(), line) else {
        return no_graph(line);
    };
    let mut out = match &g.graph {
        Ok(graph) => graph_result(graph),
        Err(problem) => {
            let mut obj = Map::new();
            obj.insert("graph".to_owned(), Value::Null);
            obj.insert("valid".to_owned(), Value::Bool(false));
            obj.insert(
                "problems".to_owned(),
                problems_json(std::slice::from_ref(problem)),
            );
            obj
        }
    };
    out.insert("line".to_owned(), Value::from(line));
    out.insert("name".to_owned(), Value::String(g.name));
    out.insert("style".to_owned(), Value::String(g.style));
    out.insert("revision".to_owned(), Value::from(session.revision()));
    Ok(Value::Object(out))
}

pub(crate) fn op_effects_edit(params: &Value) -> ApiResult {
    let mut graph = graph_param(params)?;
    let mut added = Vec::new();
    let steps = params["steps"].as_array().cloned().unwrap_or_default();
    for (i, step) in steps.iter().enumerate() {
        let op = step.get("op").and_then(Value::as_str).unwrap_or("");
        let res = match op {
            "add" => add_step(&mut graph, step, &mut added),
            "connect" => connect_step(&mut graph, step),
            "disconnect" => disconnect_step(&mut graph, step),
            "remove" => remove_step(&mut graph, step),
            _ => set_step(&mut graph, step),
        };
        if let Err(msg) = res {
            return fail_with(
                errors::INVALID_PARAMS,
                format!("Step {i} ({op}): {msg}."),
                json!({ "step": i as u64 }),
            );
        }
    }
    let mut out = graph_result(&graph);
    out.insert("added".to_owned(), Value::Array(added));
    Ok(Value::Object(out))
}

pub(crate) fn op_effects_preview(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(effects) = host.effects else {
        return no_effects();
    };
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        );
    };
    let document = session.document();
    let mut graph_at = None;
    let mut name = "preview".to_owned();
    let mut style = String::new();
    let mut graph: Option<NodeGraph> = None;
    if let Some(line) = params.get("line").and_then(Value::as_u64) {
        let Some(g) = graph_at_line(document, line) else {
            return no_graph(line);
        };
        name = g.name;
        style = g.style;
        graph_at = Some(g.line);
        match g.graph {
            Ok(parsed) => graph = Some(parsed),
            Err(problem) if params.get("graph").is_none() => {
                return fail_with(
                    errors::REFUSED,
                    format!("The graph Line cannot be read: {}", problem.message),
                    json!({ "reason": "unreadable" }),
                );
            }
            Err(_) => {}
        }
    }
    if params.get("graph").is_some() {
        graph = Some(graph_param(params)?);
    }
    let Some(mut graph) = graph else {
        return fail(
            errors::INVALID_PARAMS,
            "Give a graph Line, a graph, or both.",
        );
    };
    if let Some(s) = params.get("style").and_then(Value::as_str) {
        style = s.to_owned();
    }
    if let Some(n) = params.get("name").and_then(Value::as_str) {
        name = n.to_owned();
    }
    if style.is_empty() && !graph.all_styles {
        return fail(
            errors::INVALID_PARAMS,
            "Give the Style whose karaoke Lines the graph runs on.",
        );
    }
    let mut options = effects.options();
    options.trust_lua = false;
    restrict_sources(&mut options, params);
    let candidates = graph_candidates(document, &style, &graph);
    let sources: Vec<_> = candidates.iter().map(|line| line.id).collect();
    let file_run = graph_at.and_then(|line| file_run(document, line, graph.seed, sources));
    if let Some(run) = &file_run {
        graph.seed = run.seed;
        options.line_seeds.clone_from(&run.line_seeds);
        options.before_lines = run.before_lines.as_ref();
    }
    let run = run_node_effect(document, &name, &style, &graph, options);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(20);
    let shown = run.lines.len().min(limit);
    let lines: Vec<Value> = run.lines[..shown]
        .iter()
        .map(|l| Value::String(format_ass_line(l)))
        .collect();
    Ok(json!({
        "ran": run.ran && run.problems.is_empty(),
        "complete": run.complete,
        "sources": run.sources.len() as u64,
        "generated": run.lines.len() as u64,
        "lines": lines,
        "problems": effect_problems_json(&run.problems),
    }))
}

pub(crate) fn op_effects_save(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let id = check_writable(host, caller, params)?;
    let graph = laid_out_graph(graph_param(params)?);

    let (line_id, revision, step_name, before, previous) = {
        let Some(docs) = host.documents.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session_mut(id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", id.0),
                json!({ "document": id.0 }),
            );
        };
        let before = caller.reviewed.then(|| session.document().clone());
        let previous = session.content_id();

        if let Some(raw_line) = params.get("line").and_then(Value::as_u64) {
            let Some(g) = graph_at_line(session.document(), raw_line) else {
                return no_graph(raw_line);
            };
            if let Err(refusal) = edit_graph(session, g.line, &graph) {
                return refusal_error(refusal, session);
            }
            (g.line.0, session.revision(), "Edit graph", before, previous)
        } else {
            let (Some(name), Some(style)) = (
                params.get("name").and_then(Value::as_str),
                params.get("style").and_then(Value::as_str),
            ) else {
                return fail(
                    errors::INVALID_PARAMS,
                    "A new graph needs a name and a Style; give line to replace a graph.",
                );
            };
            if !is_graph_name(name) {
                return fail(
                    errors::INVALID_PARAMS,
                    format!("\"{name}\" cannot name a graph."),
                );
            }
            for existing in document_graphs(session.document()) {
                if existing.name == name {
                    return fail_with(
                        errors::REFUSED,
                        format!("The Document already has a graph \"{name}\"."),
                        json!({ "reason": "name_taken", "line": existing.line.0 }),
                    );
                }
            }
            let label = if caller.label.is_empty() {
                "New graph".to_owned()
            } else {
                format!("{}: New graph", caller.label)
            };
            let style = column_text(style);
            let added = match add_graph(session, name, &style, &graph, Some(&label)) {
                Ok(lid) => lid,
                Err(refusal) => return refusal_error(refusal, session),
            };
            (added.0, session.revision(), "New graph", before, previous)
        }
    };

    if let (Some(before_doc), Some(review), Some(docs)) = (
        before,
        host.review.as_deref_mut(),
        host.documents.as_deref(),
    ) && let Some(session) = docs.session(id)
    {
        review.record_document_edit(
            id,
            &caller.id,
            &caller.label,
            step_name,
            &before_doc,
            previous,
            session,
        );
    }
    if let Some(docs) = host.documents.as_deref_mut() {
        docs.committed(id);
    }
    api.document_changed(host, id);

    let mut out = graph_result(&graph);
    out.insert("line".to_owned(), Value::from(line_id));
    out.insert("revision".to_owned(), Value::from(revision));
    Ok(Value::Object(out))
}

pub(crate) fn op_effects_apply(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.effects.is_none() {
        return no_effects();
    }
    let id = check_writable(host, caller, params)?;
    let line = params["line"].as_u64().unwrap_or(0);

    let (run, owners) = {
        let Some(effects) = host.effects else {
            return no_effects();
        };
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session(id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", id.0),
                json!({ "document": id.0 }),
            );
        };
        let document = session.document();
        let Some(g) = graph_at_line(document, line) else {
            return no_graph(line);
        };
        if runs_its_own_graphs(document) {
            return fail_with(
                errors::REFUSED,
                "A .hss file makes its graphs' Lines itself, so there is nothing to apply; effects.save changes the graph.",
                json!({ "reason": "applies_itself" }),
            );
        }
        let mut options = effects.options();
        options.trust_lua = false;
        let mut owners = None;
        if params.get("sources").is_some() {
            let mut all_opts = effects.options();
            all_opts.trust_lua = false;
            if let Ok(all) = run_document_graph(document, g.line, all_opts) {
                owners = Some(all);
            }
            restrict_sources(&mut options, params);
        } else if let Ok(ref parsed) = g.graph {
            let chosen = chosen_sources(document, &g.name, &g.style, parsed);
            if chosen.is_some() && parsed.target == GraphTarget::Karaoke {
                let mut owner_opts = effects.options();
                owner_opts.trust_lua = false;
                owners = Some(run_node_effect(
                    document, &g.name, &g.style, parsed, owner_opts,
                ));
            }
            options.sources = chosen;
        }
        let run = match run_document_graph(document, g.line, options) {
            Ok(r) => r,
            Err(problem) => {
                return fail_with(
                    errors::REFUSED,
                    format!("The graph Line cannot be read: {}", problem.message),
                    json!({ "reason": "unreadable" }),
                );
            }
        };
        if !run.ran || !run.problems.is_empty() {
            return fail_with(
                errors::REFUSED,
                "The graph doesn't run, so nothing was applied.",
                json!({ "reason": "problems", "problems": effect_problems_json(&run.problems) }),
            );
        }
        (run, owners)
    };

    let (revision, changed, before, previous) = {
        let Some(docs) = host.documents.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session_mut(id) else {
            return fail(errors::NOT_FOUND, "The Document was closed.");
        };
        let before = caller.reviewed.then(|| session.document().clone());
        let previous = session.content_id();
        match apply_node_effect_session(session, &run, owners.as_ref()) {
            Ok(()) => (session.revision(), true, before, previous),
            Err(CommandRefusal::Invalid) => (session.revision(), false, None, previous),
            Err(refusal) => return refusal_error(refusal, session),
        }
    };

    if changed {
        if let (Some(before_doc), Some(review), Some(docs)) = (
            before,
            host.review.as_deref_mut(),
            host.documents.as_deref(),
        ) && let Some(session) = docs.session(id)
        {
            review.record_document_edit(
                id,
                &caller.id,
                &caller.label,
                "Apply node effect",
                &before_doc,
                previous,
                session,
            );
        }
        if let Some(docs) = host.documents.as_deref_mut() {
            docs.committed(id);
        }
        api.document_changed(host, id);
    }

    Ok(json!({
        "revision": revision,
        "generated": run.lines.len() as u64,
        "sources": run.applied.len() as u64,
        "changed": changed,
    }))
}
