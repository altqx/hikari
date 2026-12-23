use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use hikari_document::{DocumentSession, SessionSerial, SubtitleDocument};
use hikari_node_effects::{
    NodeGraph, document_graphs, flatten_graph, graph_name_of, is_lua_node, node_field, parse_graph,
    runs_its_own_graphs,
};
use hikari_subtitle::{Line, Record, SectionKind};

use crate::macro_transaction::macro_line_of;
use crate::template_preview::{TemplateKind, is_karaoke_line, template_kind_of};

pub type SharedLuaTrust = Rc<RefCell<LuaTrust>>;

/// Which open documents may run the Lua in their templates and graphs. Trust covers the code the
/// document held when it was given; other code asks again.
#[derive(Default)]
pub struct LuaTrust {
    approved: BTreeMap<SessionSerial, Vec<TrustState>>,
    answers: RefCell<BTreeMap<SessionSerial, Answer>>,
}

struct Answer {
    version: u64,
    approvals: usize,
    trusted: bool,
}

#[derive(Default)]
struct TrustState {
    templates: String,
    fields: BTreeSet<String>,
    head: String,
    graph_lua: BTreeSet<String>,
    templates_hold_lua: bool,
}

impl TrustState {
    fn covers(&self, now: &Self) -> bool {
        self.templates == now.templates
            && self.head == now.head
            && now.fields.is_subset(&self.fields)
            && now.graph_lua.is_subset(&self.graph_lua)
    }
}

impl LuaTrust {
    pub fn trusts(&self, session: &DocumentSession) -> bool {
        let (document, version) = (session.serial(), session.version());
        let approvals = self.approved.get(&document).map_or(0, Vec::len);
        if let Some(answer) = self.answers.borrow().get(&document)
            && (answer.version, answer.approvals) == (version, approvals)
        {
            return answer.trusted;
        }
        let trusted = approvals > 0 && self.covers(document, &state_of(session, true));
        self.answers.borrow_mut().insert(
            document,
            Answer {
                version,
                approvals,
                trusted,
            },
        );
        trusted
    }

    /// Like [`Self::trusts`], for a run that reads the document without the line being edited.
    pub fn trusts_without_draft(&self, session: &DocumentSession) -> bool {
        self.covers(session.serial(), &state_of(session, false))
    }

    /// Like [`Self::trusts`], for the document with `graph` added to it.
    pub fn trusts_with_graph(&self, session: &DocumentSession, graph: &NodeGraph) -> bool {
        let mut now = state_of(session, true);
        add_lua_of(graph, &mut now.graph_lua);
        flatten_graph(graph).is_ok() && self.covers(session.serial(), &now)
    }

    /// Whether a caller other than the user's own click may run the templater on the document as it
    /// is, without the line being edited: its templates hold no Lua, or the document is trusted.
    pub fn templater_may_run(&self, session: &DocumentSession) -> bool {
        self.may_run(session, false)
    }

    /// Like [`Self::templater_may_run`], for a run that commits the line being edited first.
    pub fn templater_may_run_with_draft(&self, session: &DocumentSession) -> bool {
        self.may_run(session, true)
    }

    fn may_run(&self, session: &DocumentSession, with_draft: bool) -> bool {
        let now = state_of(session, with_draft);
        !now.templates_hold_lua || self.covers(session.serial(), &now)
    }

    pub fn trust(&mut self, session: &DocumentSession) {
        let now = state_of(session, true);
        if !self.covers(session.serial(), &now) {
            self.approved.entry(session.serial()).or_default().push(now);
        }
    }

    fn covers(&self, document: SessionSerial, now: &TrustState) -> bool {
        self.approved
            .get(&document)
            .is_some_and(|states| states.iter().any(|state| state.covers(now)))
    }
}

/// Whether `line` is a template that runs Lua: a code line, or one with an `!expression!`.
pub fn template_holds_lua(line: &Line) -> bool {
    template_kind_of(line)
        .is_some_and(|kind| kind == TemplateKind::Code || macro_line_of(line).text.contains('!'))
}

fn form_of(line: &Line) -> String {
    let m = macro_line_of(line);
    format!("{}:{}{}\n{}", m.style.len(), m.style, m.effect, m.text)
}

fn field_of(line: &Line, whole: bool) -> String {
    let m = macro_line_of(line);
    let mut field = format!("{}:{}{}", m.style.len(), m.style, m.actor);
    if field.contains('!') {
        field.push('\n');
        field.push_str(&m.raw);
        field.push('\x1f');
        field.push_str(&m.text);
        field.push('\x1f');
        field.push_str(&m.translation);
    } else if whole {
        field.push('\n');
        field.push_str(&m.effect);
        field.push('\x1f');
        field.push_str(&m.text);
        field.push('\x1f');
        field.push_str(&m.translation);
    }
    field
}

fn head_of(doc: &SubtitleDocument) -> String {
    let mut out = String::new();
    let push_bytes = |out: &mut String, bytes: &[u8]| {
        out.push_str(&bytes.len().to_string());
        out.push(':');
        out.push_str(&String::from_utf8_lossy(bytes));
    };
    for section in &doc.parts().sections {
        for record in section.records.iter() {
            if section.kind == SectionKind::ScriptInfo {
                if let Record::Property(prop) = record {
                    out.push('I');
                    push_bytes(&mut out, &prop.key);
                    push_bytes(&mut out, &prop.value);
                }
            } else if section.kind == SectionKind::Styles
                && let Record::Style(style) = record
            {
                out.push('S');
                push_bytes(&mut out, &style.name);
                for field in &style.fields {
                    push_bytes(&mut out, field);
                }
            }
        }
    }
    out
}

fn add_graph_lua(line: &Line, out: &mut BTreeSet<String>) {
    let Ok(text) = std::str::from_utf8(&line.text) else {
        return;
    };
    if let Ok(graph) = parse_graph(text) {
        add_lua_of(&graph, out);
    }
}

/// The code of each Lua node in `graph`, and of those in its groups.
pub fn lua_of_graph(graph: &NodeGraph) -> BTreeSet<String> {
    let mut code = BTreeSet::new();
    add_lua_of(graph, &mut code);
    code
}

fn add_lua_of(graph: &NodeGraph, out: &mut BTreeSet<String>) {
    let Ok(flat) = flatten_graph(graph) else {
        return;
    };
    for node in flat.nodes.iter().filter(|n| is_lua_node(n)) {
        let code = ["code", "inputs", "outputs", "path_expression"].map(|f| node_field(node, f));
        out.insert(format!("{}{code:?}", node.node_type));
    }
}

fn for_each_run_line(session: &DocumentSession, with_draft: bool, mut f: impl FnMut(&Line)) {
    let draft = if with_draft {
        session.draft_record()
    } else {
        None
    };
    for line in session.document().lines() {
        if let Some(ref d) = draft
            && d.id == line.id
        {
            f(d);
        } else {
            f(line);
        }
    }
}

fn state_of(session: &DocumentSession, with_draft: bool) -> TrustState {
    let mut out = TrustState::default();
    let mut whole = false;
    for_each_run_line(session, with_draft, |line| {
        if template_kind_of(line).is_some() {
            let form = form_of(line);
            out.templates
                .push_str(&format!("{}:{}:{form}", line.id.0, form.len()));
            whole = whole || template_holds_lua(line);
        }
        if !whole && is_karaoke_line(line) {
            let m = macro_line_of(line);
            whole = m.style.contains('!') || m.actor.contains('!');
        }
        if graph_name_of(line).is_some() {
            add_graph_lua(line, &mut out.graph_lua);
        }
    });
    if runs_its_own_graphs(session.document()) {
        for graph in document_graphs(session.document()) {
            if let Ok(graph) = graph.graph {
                add_lua_of(&graph, &mut out.graph_lua);
            }
        }
    }
    if !out.templates.is_empty() {
        for_each_run_line(session, with_draft, |line| {
            if is_karaoke_line(line) {
                out.fields.insert(field_of(line, whole));
            }
        });
    }
    out.templates_hold_lua = whole && !out.templates.is_empty();
    if whole {
        out.head = head_of(session.document());
    }
    out
}
