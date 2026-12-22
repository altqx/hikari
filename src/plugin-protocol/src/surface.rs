use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const MAX_NODES: usize = 2_000;
pub const MAX_DEPTH: usize = 24;
pub const MAX_ROWS: usize = 20_000;
pub const MAX_DRAW_OPS: usize = 10_000;
const MAX_MENU_ROWS: usize = 30;
const MAX_OPTIONS: usize = 200;
const MAX_TABS: usize = 20;

const MAX_LINE: usize = 500;
const MAX_TEXT: usize = 100_000;
const MAX_COUNT: i64 = 100_000;

const THEME_ROLES: [&str; 9] = [
    "accent", "text", "muted", "line", "danger", "warning", "success", "panel", "field",
];

#[derive(Clone, Copy)]
enum FieldType {
    Line,
    Text,
    Bool,
    Number,
    Count,
    Id,
    Icon,
    Colour,
    Path,
    Enum(&'static [&'static str]),
    Children,
    Options,
    Rows,
    TreeRows,
    Tabs,
    Draw,
    Menu,
    Tip,
    Dash,
    Points,
    Buttons,
    Node,
}

#[derive(Clone, Copy)]
struct FieldSpec {
    name: &'static str,
    ty: FieldType,
    required: bool,
}

const fn f(name: &'static str, ty: FieldType) -> FieldSpec {
    FieldSpec {
        name,
        ty,
        required: false,
    }
}

const fn req(name: &'static str, ty: FieldType) -> FieldSpec {
    FieldSpec {
        name,
        ty,
        required: true,
    }
}

const COMMON_FIELDS: &[FieldSpec] = &[
    req("kind", FieldType::Line),
    f("id", FieldType::Id),
    f("name", FieldType::Line),
    f("tooltip", FieldType::Line),
    f("disabled", FieldType::Bool),
    f("grow", FieldType::Bool),
];

fn kind_fields(kind: &str) -> Option<&'static [FieldSpec]> {
    Some(match kind {
        "label" => {
            const {
                &[
                    req("text", FieldType::Text),
                    f(
                        "style",
                        FieldType::Enum(&["heading", "body", "muted", "small"]),
                    ),
                    f("wrap", FieldType::Bool),
                ]
            }
        }
        "button" => {
            const {
                &[
                    req("id", FieldType::Id),
                    req("text", FieldType::Line),
                    f("style", FieldType::Enum(&["normal", "primary", "danger"])),
                    f("icon", FieldType::Icon),
                ]
            }
        }
        "icon_button" => {
            const {
                &[
                    req("id", FieldType::Id),
                    req("icon", FieldType::Icon),
                    req("name", FieldType::Line),
                    f("checked", FieldType::Bool),
                ]
            }
        }
        "text" => {
            const {
                &[
                    req("id", FieldType::Id),
                    f("value", FieldType::Text),
                    f("placeholder", FieldType::Line),
                    f("label", FieldType::Line),
                ]
            }
        }
        "text_area" => {
            const {
                &[
                    req("id", FieldType::Id),
                    f("value", FieldType::Text),
                    f("placeholder", FieldType::Line),
                    f("label", FieldType::Line),
                    f("rows", FieldType::Count),
                ]
            }
        }
        "number" => {
            const {
                &[
                    req("id", FieldType::Id),
                    f("value", FieldType::Number),
                    f("minimum", FieldType::Number),
                    f("maximum", FieldType::Number),
                    f("step", FieldType::Number),
                    f("decimals", FieldType::Count),
                    f("unit", FieldType::Line),
                    f("label", FieldType::Line),
                ]
            }
        }
        "time" => {
            const {
                &[
                    req("id", FieldType::Id),
                    f("value", FieldType::Number),
                    f("label", FieldType::Line),
                ]
            }
        }
        "check" => {
            const {
                &[
                    req("id", FieldType::Id),
                    req("text", FieldType::Line),
                    f("value", FieldType::Bool),
                ]
            }
        }
        "choice" | "radio" | "dropdown" => {
            const {
                &[
                    req("id", FieldType::Id),
                    req("options", FieldType::Options),
                    f("value", FieldType::Line),
                    f("label", FieldType::Line),
                ]
            }
        }
        "colour" => {
            const {
                &[
                    req("id", FieldType::Id),
                    f("value", FieldType::Colour),
                    f("alpha", FieldType::Bool),
                    f("label", FieldType::Line),
                ]
            }
        }
        "slider" => {
            const {
                &[
                    req("id", FieldType::Id),
                    f("value", FieldType::Number),
                    f("minimum", FieldType::Number),
                    f("maximum", FieldType::Number),
                    f("step", FieldType::Number),
                    f("label", FieldType::Line),
                ]
            }
        }
        "progress" => const { &[f("value", FieldType::Number), f("text", FieldType::Line)] },
        "list" => {
            const {
                &[
                    req("id", FieldType::Id),
                    req("rows", FieldType::Rows),
                    f("selected", FieldType::Line),
                    f("height", FieldType::Count),
                ]
            }
        }
        "tree" => {
            const {
                &[
                    req("id", FieldType::Id),
                    req("rows", FieldType::TreeRows),
                    f("selected", FieldType::Line),
                    f("height", FieldType::Count),
                ]
            }
        }
        "tabs" => {
            const {
                &[
                    req("id", FieldType::Id),
                    req("tabs", FieldType::Tabs),
                    f("selected", FieldType::Count),
                ]
            }
        }
        "group" => {
            const {
                &[
                    req("title", FieldType::Line),
                    req("children", FieldType::Children),
                ]
            }
        }
        "link" => const { &[req("id", FieldType::Id), req("text", FieldType::Line)] },
        "image" => {
            const {
                &[
                    req("src", FieldType::Path),
                    f("width", FieldType::Count),
                    f("height", FieldType::Count),
                ]
            }
        }
        "row" | "column" => const { &[req("children", FieldType::Children)] },
        "grid" => {
            const {
                &[
                    req("columns", FieldType::Count),
                    req("children", FieldType::Children),
                ]
            }
        }
        "empty" => const { &[req("text", FieldType::Line)] },
        "canvas" => {
            const {
                &[
                    req("id", FieldType::Id),
                    req("height", FieldType::Count),
                    f("width", FieldType::Count),
                    req("draw", FieldType::Draw),
                    req("name", FieldType::Line),
                    f("description", FieldType::Text),
                    f("hover", FieldType::Bool),
                    f("tip", FieldType::Tip),
                ]
            }
        }
        _ => return None,
    })
}

fn draw_op_fields(op: &str) -> Option<&'static [FieldSpec]> {
    Some(match op {
        "rect" => {
            const {
                &[
                    req("op", FieldType::Line),
                    req("x", FieldType::Number),
                    req("y", FieldType::Number),
                    req("w", FieldType::Number),
                    req("h", FieldType::Number),
                    f("fill", FieldType::Colour),
                    f("stroke", FieldType::Colour),
                    f("width", FieldType::Number),
                    f("radius", FieldType::Number),
                ]
            }
        }
        "line" => {
            const {
                &[
                    req("op", FieldType::Line),
                    req("x1", FieldType::Number),
                    req("y1", FieldType::Number),
                    req("x2", FieldType::Number),
                    req("y2", FieldType::Number),
                    req("stroke", FieldType::Colour),
                    f("width", FieldType::Number),
                    f("dash", FieldType::Dash),
                ]
            }
        }
        "polyline" => {
            const {
                &[
                    req("op", FieldType::Line),
                    req("points", FieldType::Points),
                    f("stroke", FieldType::Colour),
                    f("fill", FieldType::Colour),
                    f("width", FieldType::Number),
                    f("closed", FieldType::Bool),
                    f("dash", FieldType::Dash),
                ]
            }
        }
        "path" => {
            const {
                &[
                    req("op", FieldType::Line),
                    req("d", FieldType::Text),
                    f("fill", FieldType::Colour),
                    f("stroke", FieldType::Colour),
                    f("width", FieldType::Number),
                ]
            }
        }
        "ellipse" => {
            const {
                &[
                    req("op", FieldType::Line),
                    req("x", FieldType::Number),
                    req("y", FieldType::Number),
                    req("w", FieldType::Number),
                    req("h", FieldType::Number),
                    f("fill", FieldType::Colour),
                    f("stroke", FieldType::Colour),
                    f("width", FieldType::Number),
                ]
            }
        }
        "text" => {
            const {
                &[
                    req("op", FieldType::Line),
                    req("x", FieldType::Number),
                    req("y", FieldType::Number),
                    req("text", FieldType::Line),
                    f("fill", FieldType::Colour),
                    f("align", FieldType::Enum(&["left", "center", "right"])),
                    f("size", FieldType::Enum(&["body", "small"])),
                ]
            }
        }
        "image" => {
            const {
                &[
                    req("op", FieldType::Line),
                    req("x", FieldType::Number),
                    req("y", FieldType::Number),
                    req("w", FieldType::Number),
                    req("h", FieldType::Number),
                    req("src", FieldType::Path),
                ]
            }
        }
        _ => return None,
    })
}

fn in_quotes(s: &str) -> String {
    format!("\u{201C}{s}\u{201D}")
}

fn with_article(noun: &str) -> String {
    let vowel = noun
        .as_bytes()
        .first()
        .is_some_and(|b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u'));
    if vowel {
        format!("an {noun}")
    } else {
        format!("a {noun}")
    }
}

pub fn is_ass_colour(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("&H") else {
        return false;
    };
    let hex = rest.strip_suffix('&').unwrap_or(rest);
    (hex.len() == 6 || hex.len() == 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_surface_colour(s: &str) -> bool {
    THEME_ROLES.contains(&s) || is_ass_colour(s)
}

fn is_id_text(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn is_icon_role(s: &str) -> bool {
    let core = s.strip_prefix("own:").unwrap_or(s);
    !core.is_empty()
        && core.len() <= 64
        && core
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_package_image(s: &str) -> bool {
    if s.is_empty() || s.len() > 200 {
        return false;
    }
    for part in s.split('/') {
        if part.is_empty()
            || part.starts_with('.')
            || part.starts_with('-')
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            return false;
        }
    }
    s.ends_with(".png") || s.ends_with(".svg") || s.ends_with(".jpg")
}

#[derive(Default)]
struct JsonSurfaceChecker {
    nodes: usize,
    rows: usize,
    draw_ops: usize,
    ids: HashSet<String>,
}

impl JsonSurfaceChecker {
    fn node(&mut self, value: &Value, at: &str, depth: usize, root: bool) -> Option<String> {
        if depth > MAX_DEPTH {
            return Some(format!("{at}: nests deeper than {MAX_DEPTH} levels"));
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Some(format!(
                "{at}: the tree holds more than {MAX_NODES} widgets"
            ));
        }
        let Some(obj) = value.as_object() else {
            return Some(format!("{at}: must be a widget, a table with a kind"));
        };
        let Some(kind_val) = obj.get("kind") else {
            return Some(format!("{at}: needs {}", in_quotes("kind")));
        };
        let Some(kind) = kind_val.as_str() else {
            return Some(format!("{at}.kind: must be text"));
        };
        let Some(specific) = kind_fields(kind) else {
            return Some(format!("{at}: unknown kind {}", in_quotes(kind)));
        };
        let mut fields = Vec::with_capacity(COMMON_FIELDS.len() + specific.len() + 2);
        fields.extend_from_slice(COMMON_FIELDS);
        fields.extend_from_slice(specific);
        if root {
            fields.push(f("menu", FieldType::Menu));
            fields.push(f("drop", FieldType::Bool));
        }
        if let Some(problem) = self.object(value, &fields, at, &with_article(kind), depth) {
            return Some(problem);
        }
        if let Some(id) = obj.get("id").and_then(Value::as_str)
            && !self.ids.insert(id.to_owned())
        {
            return Some(format!("{at}.id: {} is used twice", in_quotes(id)));
        }
        if kind == "choice"
            && let Some(opts) = obj.get("options").and_then(Value::as_array)
            && !(2..=4).contains(&opts.len())
        {
            return Some(format!("{at}.options: a choice takes 2 to 4 options"));
        }
        None
    }

    fn object(
        &mut self,
        value: &Value,
        fields: &[FieldSpec],
        at: &str,
        what: &str,
        depth: usize,
    ) -> Option<String> {
        let Some(obj) = value.as_object() else {
            return Some(format!("{at}: must be a table"));
        };
        for (k, v) in obj {
            let Some(field) = fields.iter().rev().find(|spec| spec.name == k) else {
                return Some(format!("{at}: {} isn't a field of {what}", in_quotes(k)));
            };
            let place = format!("{at}.{k}");
            if let Some(problem) = self.check_field(v, *field, &place, depth) {
                return Some(problem);
            }
        }
        for field in fields {
            if field.required && !obj.contains_key(field.name) {
                return Some(format!("{at}: needs {}", in_quotes(field.name)));
            }
        }
        None
    }

    fn check_field(
        &mut self,
        v: &Value,
        field: FieldSpec,
        at: &str,
        depth: usize,
    ) -> Option<String> {
        match field.ty {
            FieldType::Line | FieldType::Text => {
                let Some(s) = v.as_str() else {
                    return Some(format!("{at}: must be text"));
                };
                let limit = if matches!(field.ty, FieldType::Line) {
                    MAX_LINE
                } else {
                    MAX_TEXT
                };
                if s.len() > limit {
                    return Some(format!("{at}: text exceeds {limit} bytes"));
                }
                None
            }
            FieldType::Bool => (!v.is_boolean()).then(|| format!("{at}: must be true or false")),
            FieldType::Number => (!v.is_number()).then(|| format!("{at}: must be a number")),
            FieldType::Count => {
                let ok = v.as_i64().is_some_and(|n| (0..=MAX_COUNT).contains(&n));
                (!ok).then(|| format!("{at}: must be a whole number from 0 to {MAX_COUNT}"))
            }
            FieldType::Id => {
                let ok = v.as_str().is_some_and(is_id_text);
                (!ok).then(|| format!("{at}: must be an id of 1 to 64 letters, digits, _ - . or :"))
            }
            FieldType::Icon => {
                let ok = v.as_str().is_some_and(is_icon_role);
                (!ok).then(|| format!("{at}: must be an icon role"))
            }
            FieldType::Colour => {
                let ok = v.as_str().is_some_and(is_surface_colour);
                (!ok).then(|| {
                    format!(
                        "{at}: must be a theme colour (accent, text, muted, line, danger, warning, success, panel, field) or an ASS colour such as &H0000FF&"
                    )
                })
            }
            FieldType::Path => {
                let ok = v.as_str().is_some_and(is_package_image);
                (!ok).then(|| format!("{at}: must be a .png, .svg or .jpg in the package"))
            }
            FieldType::Enum(choices) => {
                let ok = v.as_str().is_some_and(|s| choices.contains(&s));
                (!ok).then(|| format!("{at}: must be one of {}", choices.join(", ")))
            }
            FieldType::Children => self.check_list(v, at, MAX_NODES, |this, child, place| {
                this.node(child, &place, depth + 1, false)
            }),
            FieldType::Options => self.check_list(v, at, MAX_OPTIONS, |this, opt, place| {
                if let Some(s) = opt.as_str() {
                    if s.len() > MAX_LINE {
                        return Some(format!("{place}: text exceeds {MAX_LINE} bytes"));
                    }
                    return None;
                }
                this.object(
                    opt,
                    &[req("value", FieldType::Line), req("text", FieldType::Line)],
                    &place,
                    "an option",
                    depth,
                )
            }),
            FieldType::Rows => {
                let mut row_ids = HashSet::new();
                self.check_list(v, at, MAX_ROWS, |this, row, place| {
                    this.row(row, &place, &mut row_ids, false, 1)
                })
            }
            FieldType::TreeRows => {
                let mut row_ids = HashSet::new();
                self.check_list(v, at, MAX_ROWS, |this, row, place| {
                    this.row(row, &place, &mut row_ids, true, 1)
                })
            }
            FieldType::Tabs => self.check_list(v, at, MAX_TABS, |this, tab, place| {
                this.object(
                    tab,
                    &[req("text", FieldType::Line), req("body", FieldType::Node)],
                    &place,
                    "a tab",
                    depth,
                )
            }),
            FieldType::Draw => {
                self.draw_ops += v.as_array().map_or(0, Vec::len);
                if self.draw_ops > MAX_DRAW_OPS {
                    return Some(format!(
                        "{at}: the tree draws more than {MAX_DRAW_OPS} operations"
                    ));
                }
                self.check_list(v, at, MAX_DRAW_OPS, |this, op, place| {
                    this.draw_op(op, &place, depth)
                })
            }
            FieldType::Menu => {
                let mut menu_ids = HashSet::new();
                self.check_list(v, at, MAX_MENU_ROWS, |this, item, place| {
                    if let Some(p) = this.object(
                        item,
                        &[
                            req("id", FieldType::Id),
                            req("text", FieldType::Line),
                            f("checked", FieldType::Bool),
                            f("disabled", FieldType::Bool),
                        ],
                        &place,
                        "a menu row",
                        depth,
                    ) {
                        return Some(p);
                    }
                    let id = item["id"].as_str().unwrap();
                    if !menu_ids.insert(id.to_owned()) {
                        return Some(format!("{place}.id: {} is used twice", in_quotes(id)));
                    }
                    None
                })
            }
            FieldType::Tip => self.object(
                v,
                &[
                    req("x", FieldType::Number),
                    req("y", FieldType::Number),
                    req("text", FieldType::Line),
                ],
                at,
                "a tip",
                depth,
            ),
            FieldType::Dash => {
                let ok = v.as_array().is_some_and(|a| {
                    a.len() == 2 && a.iter().all(|n| n.as_f64().is_some_and(|x| x > 0.0))
                });
                (!ok).then(|| format!("{at}: must be two positive numbers, dash and gap"))
            }
            FieldType::Points => {
                let Some(arr) = v.as_array() else {
                    return Some(format!("{at}: must be a list of numbers"));
                };
                if arr.len() < 4
                    || arr.len() % 2 != 0
                    || arr.len() > 2 * MAX_DRAW_OPS
                    || !arr.iter().all(Value::is_number)
                {
                    return Some(format!("{at}: must be x, y pairs, at least two points"));
                }
                None
            }
            FieldType::Buttons => self.buttons(v, at, depth),
            FieldType::Node => self.node(v, at, depth + 1, false),
        }
    }

    fn row(
        &mut self,
        row: &Value,
        at: &str,
        ids: &mut HashSet<String>,
        nested: bool,
        depth: usize,
    ) -> Option<String> {
        if depth > MAX_DEPTH {
            return Some(format!("{at}: nests deeper than {MAX_DEPTH} levels"));
        }
        self.rows += 1;
        if self.rows > MAX_ROWS {
            return Some(format!("{at}: the list holds more than {MAX_ROWS} rows"));
        }
        let Some(obj) = row.as_object() else {
            return Some(format!("{at}: must be a row, a table with an id and text"));
        };
        let mut fields = vec![
            req("id", FieldType::Id),
            req("text", FieldType::Line),
            f("detail", FieldType::Line),
            f("icon", FieldType::Icon),
            f("muted", FieldType::Bool),
        ];
        if nested {
            fields.push(f("expanded", FieldType::Bool));
        }
        let mut plain = Map::new();
        let mut children: Option<&Value> = None;
        for (k, v) in obj {
            if nested && k == "children" {
                children = Some(v);
            } else {
                plain.insert(k.clone(), v.clone());
            }
        }
        let what = if nested { "a tree row" } else { "a row" };
        if let Some(p) = self.object(&Value::Object(plain), &fields, at, what, depth) {
            return Some(p);
        }
        let id = obj["id"].as_str().unwrap();
        if !ids.insert(id.to_owned()) {
            return Some(format!("{at}.id: {} is used twice", in_quotes(id)));
        }
        if let Some(ch) = children {
            let Some(arr) = ch.as_array() else {
                return Some(format!("{at}.children: must be a list"));
            };
            for (i, item) in arr.iter().enumerate() {
                if let Some(p) = self.row(
                    item,
                    &format!("{at}.children[{}]", i + 1),
                    ids,
                    true,
                    depth + 1,
                ) {
                    return Some(p);
                }
            }
        }
        None
    }

    fn draw_op(&mut self, op: &Value, at: &str, depth: usize) -> Option<String> {
        let Some(obj) = op.as_object() else {
            return Some(format!(
                "{at}: must be a drawing operation, a table with an op"
            ));
        };
        let Some(name) = obj.get("op").and_then(Value::as_str) else {
            return Some(format!("{at}: needs {}", in_quotes("op")));
        };
        let Some(fields) = draw_op_fields(name) else {
            return Some(format!("{at}: unknown operation {}", in_quotes(name)));
        };
        self.object(op, fields, at, &with_article(name), depth)
    }

    fn buttons(&mut self, v: &Value, at: &str, depth: usize) -> Option<String> {
        let mut defaults = 0usize;
        let mut cancels = 0usize;
        let mut ids = HashSet::new();
        if let Some(p) = self.check_list(v, at, 4, |this, btn, place| {
            if let Some(refused) = this.object(
                btn,
                &[
                    req("id", FieldType::Id),
                    req("text", FieldType::Line),
                    f("style", FieldType::Enum(&["normal", "primary", "danger"])),
                    f("default", FieldType::Bool),
                    f("cancel", FieldType::Bool),
                    f("stays_open", FieldType::Bool),
                ],
                &place,
                "a button",
                depth,
            ) {
                return Some(refused);
            }
            let id = btn["id"].as_str().unwrap();
            if !ids.insert(id.to_owned()) {
                return Some(format!("{place}.id: {} is used twice", in_quotes(id)));
            }
            if btn.get("default").and_then(Value::as_bool) == Some(true) {
                defaults += 1;
            }
            if btn.get("cancel").and_then(Value::as_bool) == Some(true) {
                cancels += 1;
            }
            None
        }) {
            return Some(p);
        }
        if v.as_array().is_none_or(Vec::is_empty) {
            return Some(format!("{at}: needs at least one button"));
        }
        if defaults > 1 || cancels > 1 {
            return Some(format!(
                "{at}: only one button may be the default, and only one may cancel"
            ));
        }
        None
    }

    fn check_list<F>(&mut self, v: &Value, at: &str, limit: usize, mut each: F) -> Option<String>
    where
        F: FnMut(&mut Self, &Value, String) -> Option<String>,
    {
        let Some(arr) = v.as_array() else {
            return Some(format!("{at}: must be a list"));
        };
        if arr.len() > limit {
            return Some(format!("{at}: holds more than {limit} items"));
        }
        for (i, item) in arr.iter().enumerate() {
            if let Some(p) = each(self, item, format!("{at}[{}]", i + 1)) {
                return Some(p);
            }
        }
        None
    }
}

/// Validates a JSON panel widget tree against the v1 declarative surface rules.
pub fn panel_tree_problem(tree: &Value) -> Option<String> {
    JsonSurfaceChecker::default().node(tree, "tree", 0, true)
}

/// Validates a JSON dialog spec (`title`, `body`, `buttons`, optional `width`/`height`).
pub fn dialog_problem(spec: &Value) -> Option<String> {
    let mut checker = JsonSurfaceChecker::default();
    checker.object(
        spec,
        &[
            req("title", FieldType::Line),
            req("body", FieldType::Node),
            req("buttons", FieldType::Buttons),
            f("width", FieldType::Count),
            f("height", FieldType::Count),
        ],
        "spec",
        "a dialog",
        0,
    )
}

/// Collects the initial input values from all valued widgets in a JSON widget tree.
pub fn input_values(tree: &Value) -> Value {
    let mut out = Map::new();
    collect_inputs(tree, &mut out);
    Value::Object(out)
}

fn collect_inputs(node: &Value, out: &mut Map<String, Value>) {
    let Some(obj) = node.as_object() else {
        return;
    };
    let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("");
    if let Some(id) = obj.get("id").and_then(Value::as_str) {
        let val = match kind {
            "text" | "text_area" | "colour" | "choice" | "radio" | "dropdown" => {
                Some(obj.get("value").cloned().unwrap_or_else(|| json!("")))
            }
            "check" => Some(obj.get("value").cloned().unwrap_or(Value::Bool(false))),
            "number" | "time" | "slider" => {
                Some(obj.get("value").cloned().unwrap_or_else(|| json!(0)))
            }
            "list" | "tree" => Some(obj.get("selected").cloned().unwrap_or_else(|| json!(""))),
            "tabs" => Some(obj.get("selected").cloned().unwrap_or_else(|| json!(0))),
            _ => None,
        };
        if let Some(v) = val {
            out.insert(id.to_owned(), v);
        }
    }
    if let Some(children) = obj.get("children").and_then(Value::as_array) {
        for child in children {
            collect_inputs(child, out);
        }
    }
    if let Some(tabs) = obj.get("tabs").and_then(Value::as_array) {
        for tab in tabs {
            if let Some(body) = tab.get("body") {
                collect_inputs(body, out);
            }
        }
    }
}

/// Flat arena-indexed widget tree matching WIT `hikari:plugin@1.0.0` `ui.widget-tree`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlatWidgetTree {
    pub nodes: Vec<FlatWidgetNode>,
    pub root: u32,
    pub menu: Vec<FlatMenuItem>,
    pub drop: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlatMenuItem {
    pub id: String,
    pub title: String,
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlatWidgetNode {
    pub id: Option<String>,
    pub name: Option<String>,
    pub tooltip: Option<String>,
    pub disabled: bool,
    pub grow: bool,
    pub kind: FlatWidgetKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FlatWidgetKind {
    Leaf,
    Choice { options: usize },
    List { rows: usize },
    Tree { parents: Vec<Option<u32>> },
    Canvas { draw_ops: usize },
    Container { children: Vec<u32> },
    Grid { columns: u32, children: Vec<u32> },
    Tabs { bodies: Vec<u32>, selected: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WidgetTreeError {
    EmptyTree,
    TooManyNodes(usize),
    InvalidRoot(u32),
    InvalidChild { parent: u32, child: u32 },
    Cycle(u32),
    TooDeep(usize),
    DuplicateId(String),
    TooManyRows(usize),
    TooManyDrawOps(usize),
    ChoiceOptionCount(usize),
    InvalidTreeParent { row: usize, parent: u32 },
    InvalidTabSelection { selected: u32, len: usize },
    ZeroGridColumns,
    UnreachableNodes { reachable: usize, total: usize },
}

/// Validates a flat arena-indexed `FlatWidgetTree` against the v1 structural and size caps.
pub fn validate_flat_widget_tree(tree: &FlatWidgetTree) -> Result<(), WidgetTreeError> {
    if tree.nodes.is_empty() {
        return Err(WidgetTreeError::EmptyTree);
    }
    if tree.nodes.len() > MAX_NODES {
        return Err(WidgetTreeError::TooManyNodes(tree.nodes.len()));
    }
    let root = tree.root as usize;
    if root >= tree.nodes.len() {
        return Err(WidgetTreeError::InvalidRoot(tree.root));
    }

    let mut seen_ids = HashSet::new();
    let mut visited = vec![false; tree.nodes.len()];
    let mut total_rows = 0usize;
    let mut total_draw_ops = 0usize;
    let mut stack = vec![(root, 1usize)];

    while let Some((idx, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(WidgetTreeError::TooDeep(depth));
        }
        if visited[idx] {
            return Err(WidgetTreeError::Cycle(idx as u32));
        }
        visited[idx] = true;

        let node = &tree.nodes[idx];
        if let Some(id) = &node.id
            && !id.is_empty()
            && !seen_ids.insert(id.as_str())
        {
            return Err(WidgetTreeError::DuplicateId(id.clone()));
        }

        let mut push_child = |child: u32| -> Result<(), WidgetTreeError> {
            let c = child as usize;
            if c >= tree.nodes.len() {
                return Err(WidgetTreeError::InvalidChild {
                    parent: idx as u32,
                    child,
                });
            }
            stack.push((c, depth + 1));
            Ok(())
        };

        match &node.kind {
            FlatWidgetKind::Leaf => {}
            FlatWidgetKind::Choice { options } => {
                if !(2..=4).contains(options) {
                    return Err(WidgetTreeError::ChoiceOptionCount(*options));
                }
            }
            FlatWidgetKind::List { rows } => {
                total_rows = total_rows.saturating_add(*rows);
                if total_rows > MAX_ROWS {
                    return Err(WidgetTreeError::TooManyRows(total_rows));
                }
            }
            FlatWidgetKind::Tree { parents } => {
                total_rows = total_rows.saturating_add(parents.len());
                if total_rows > MAX_ROWS {
                    return Err(WidgetTreeError::TooManyRows(total_rows));
                }
                for (row_idx, &parent) in parents.iter().enumerate() {
                    if let Some(p) = parent
                        && (p as usize) >= row_idx
                    {
                        return Err(WidgetTreeError::InvalidTreeParent {
                            row: row_idx,
                            parent: p,
                        });
                    }
                }
            }
            FlatWidgetKind::Canvas { draw_ops } => {
                total_draw_ops = total_draw_ops.saturating_add(*draw_ops);
                if total_draw_ops > MAX_DRAW_OPS {
                    return Err(WidgetTreeError::TooManyDrawOps(total_draw_ops));
                }
            }
            FlatWidgetKind::Container { children } => {
                for &c in children {
                    push_child(c)?;
                }
            }
            FlatWidgetKind::Grid { columns, children } => {
                if *columns == 0 {
                    return Err(WidgetTreeError::ZeroGridColumns);
                }
                for &c in children {
                    push_child(c)?;
                }
            }
            FlatWidgetKind::Tabs { bodies, selected } => {
                if !bodies.is_empty() && (*selected as usize) >= bodies.len() {
                    return Err(WidgetTreeError::InvalidTabSelection {
                        selected: *selected,
                        len: bodies.len(),
                    });
                }
                for &b in bodies {
                    push_child(b)?;
                }
            }
        }
    }

    let reachable = visited.iter().filter(|&&v| v).count();
    if reachable != tree.nodes.len() {
        return Err(WidgetTreeError::UnreachableNodes {
            reachable,
            total: tree.nodes.len(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree_problem(s: &str) -> String {
        let v: Value = serde_json::from_str(s).unwrap();
        panel_tree_problem(&v).unwrap_or_default()
    }

    fn dialog_refusal(s: &str) -> String {
        let v: Value = serde_json::from_str(s).unwrap();
        dialog_problem(&v).unwrap_or_default()
    }

    #[test]
    fn every_kind_the_docs_list_is_accepted() {
        let doc = concat!(
            r#"{"kind": "column", "menu": [{"id": "again", "text": "Check again", "checked": true}],"#,
            r#""children": ["#,
            r#"{"kind": "label", "text": "Heading", "style": "heading"},"#,
            r#"{"kind": "button", "id": "apply", "text": "Apply", "style": "primary"},"#,
            r#"{"kind": "icon_button", "id": "refresh", "icon": "refresh", "name": "Check again", "checked": false},"#,
            r#"{"kind": "text", "id": "filter", "value": "", "placeholder": "Search the lines", "grow": true},"#,
            r#"{"kind": "text_area", "id": "note", "rows": 3},"#,
            r#"{"kind": "number", "id": "gap", "value": 80, "minimum": 0, "unit": "ms", "decimals": 0},"#,
            r#"{"kind": "time", "id": "start", "value": 83450},"#,
            r#"{"kind": "check", "id": "comments", "text": "Keep comments", "value": true},"#,
            r#"{"kind": "choice", "id": "which", "options": ["All", "Errors", "Warnings"], "value": "All"},"#,
            r#"{"kind": "radio", "id": "edge", "options": [{"value": "s", "text": "Start"}, {"value": "e", "text": "End"}]},"#,
            r#"{"kind": "dropdown", "id": "glue", "options": ["space", "\\N"]},"#,
            r#"{"kind": "colour", "id": "primary", "value": "&H003DA3E8", "alpha": true},"#,
            r#"{"kind": "slider", "id": "zoom", "value": 0.5, "minimum": 0, "maximum": 1},"#,
            r#"{"kind": "progress", "value": 0.4, "text": "Checking 120 of 312"},"#,
            r#"{"kind": "list", "id": "problems", "rows": [{"id": "1", "text": "First line", "detail": "0:00.00", "icon": "notice-warning"}], "selected": "1"},"#,
            r#"{"kind": "tree", "id": "styles", "rows": [{"id": "a", "text": "A", "expanded": true, "children": [{"id": "b", "text": "B"}]}]},"#,
            r#"{"kind": "tabs", "id": "pages", "tabs": [{"text": "One", "body": {"kind": "empty", "text": "Nothing"}}]},"#,
            r#"{"kind": "group", "title": "Group", "children": [{"kind": "link", "id": "how", "text": "How the checks work"}]},"#,
            r#"{"kind": "image", "src": "media/logo.svg", "width": 16, "height": 16, "name": "Logo"},"#,
            r#"{"kind": "row", "children": []},"#,
            r#"{"kind": "grid", "columns": 2, "children": []},"#,
            r#"{"kind": "canvas", "id": "chart", "height": 160, "name": "Reading speed", "hover": true,"#,
            r#""tip": {"x": 10, "y": 4, "text": "Line 9"},"#,
            r#""draw": [{"op": "rect", "x": 0, "y": 0, "w": 10, "h": 20, "fill": "warning", "stroke": "text", "width": 1},"#,
            r#"{"op": "line", "x1": 0, "y1": 5, "x2": 300, "y2": 5, "stroke": "danger", "dash": [4, 3]},"#,
            r#"{"op": "polyline", "points": [0, 0, 5, 5, 10, 0], "stroke": "accent"},"#,
            r#"{"op": "path", "d": "M0 0 L10 10", "fill": "&H0000FF&"},"#,
            r#"{"op": "ellipse", "x": 1, "y": 1, "w": 4, "h": 4, "fill": "success"},"#,
            r#"{"op": "text", "x": 4, "y": 4, "text": "17 CPS", "fill": "danger", "align": "right", "size": "small"},"#,
            r#"{"op": "image", "x": 0, "y": 0, "w": 16, "h": 16, "src": "icon.png"}]}"#,
            r#"]}"#,
        );
        assert_eq!(tree_problem(doc), "");
    }

    #[test]
    fn a_refusal_names_the_place() {
        assert_eq!(
            tree_problem(
                r#"{"kind": "column", "children": [{"kind": "label", "text": "a"}, {"kind": "foo"}]}"#
            ),
            "tree.children[2]: unknown kind \u{201C}foo\u{201D}"
        );
        assert_eq!(
            tree_problem(r#"{"kind": "button", "text": "Apply"}"#),
            "tree: needs \u{201C}id\u{201D}"
        );
        assert_eq!(
            tree_problem(r#"{"kind": "label", "text": "a", "colour": "red"}"#),
            "tree: \u{201C}colour\u{201D} isn't a field of a label"
        );
        assert_eq!(
            tree_problem(r#"{"kind": "label", "text": 3}"#),
            "tree.text: must be text"
        );
        assert_eq!(
            tree_problem(r#"{"kind": "label"}"#),
            "tree: needs \u{201C}text\u{201D}"
        );
        assert_eq!(
            tree_problem(r#"["label"]"#),
            "tree: must be a widget, a table with a kind"
        );
        assert_eq!(
            tree_problem(r#"{"kind": "label", "text": "a", "style": "huge"}"#),
            "tree.style: must be one of heading, body, muted, small"
        );
        assert_eq!(
            tree_problem(r#"{"kind": "icon_button", "id": "x", "icon": "refresh"}"#),
            "tree: needs \u{201C}name\u{201D}"
        );
        assert_eq!(
            tree_problem(r#"{"kind": "image", "src": "../secret.png"}"#),
            "tree.src: must be a .png, .svg or .jpg in the package"
        );
    }

    #[test]
    fn ids_are_unique_across_the_tree() {
        assert_eq!(
            tree_problem(
                r#"{"kind": "row", "children": [{"kind": "button", "id": "go", "text": "A"}, {"kind": "button", "id": "go", "text": "B"}]}"#
            ),
            "tree.children[2].id: \u{201C}go\u{201D} is used twice"
        );
        assert_eq!(
            tree_problem(
                r#"{"kind": "list", "id": "l", "rows": [{"id": "1", "text": "A"}, {"id": "1", "text": "B"}]}"#
            ),
            "tree.rows[2].id: \u{201C}1\u{201D} is used twice"
        );
        assert_eq!(
            tree_problem(r#"{"kind": "button", "id": "a b", "text": "Go"}"#),
            "tree.id: must be an id of 1 to 64 letters, digits, _ - . or :"
        );
    }

    #[test]
    fn canvas_colours_are_theme_roles_or_subtitle_colours() {
        assert_eq!(
            tree_problem(concat!(
                r##"{"kind": "canvas", "id": "c", "height": 10, "name": "C","##,
                r##""draw": [{"op": "rect", "x": 0, "y": 0, "w": 1, "h": 1, "fill": "#ff0000"}]}"##,
            )),
            "tree.draw[1].fill: must be a theme colour (accent, text, muted, line, danger, warning, success, panel, field) or an ASS colour such as &H0000FF&"
        );
        assert_eq!(
            tree_problem(
                r#"{"kind": "canvas", "id": "c", "height": 10, "name": "C", "draw": [{"op": "spline"}]}"#
            ),
            "tree.draw[1]: unknown operation \u{201C}spline\u{201D}"
        );
        assert_eq!(
            tree_problem(r#"{"kind": "canvas", "id": "c", "height": 10, "draw": []}"#),
            "tree: needs \u{201C}name\u{201D}"
        );
        assert_eq!(
            tree_problem(concat!(
                r#"{"kind": "canvas", "id": "c", "height": 10, "name": "C","#,
                r#""draw": [{"op": "polyline", "points": [1, 2, 3], "stroke": "text"}]}"#,
            )),
            "tree.draw[1].points: must be x, y pairs, at least two points"
        );
    }

    #[test]
    fn choices_take_two_to_four_options() {
        assert_eq!(
            tree_problem(r#"{"kind": "choice", "id": "c", "options": ["one"]}"#),
            "tree.options: a choice takes 2 to 4 options"
        );
        assert_eq!(
            tree_problem(r#"{"kind": "dropdown", "id": "d", "options": ["one"]}"#),
            ""
        );
    }

    #[test]
    fn only_a_panels_root_carries_a_menu() {
        assert_eq!(
            tree_problem(concat!(
                r#"{"kind": "column", "children": [{"kind": "empty", "text": "a","#,
                r#""menu": [{"id": "x", "text": "X"}]}]}"#,
            )),
            "tree.children[1]: \u{201C}menu\u{201D} isn't a field of an empty"
        );
        assert_eq!(
            tree_problem(
                r#"{"kind": "column", "children": [], "menu": [{"id": "x", "text": "X"}, {"id": "x", "text": "Y"}]}"#
            ),
            "tree.menu[2].id: \u{201C}x\u{201D} is used twice"
        );
    }

    #[test]
    fn only_a_panels_root_takes_drops() {
        assert_eq!(
            tree_problem(r#"{"kind": "column", "drop": true, "children": []}"#),
            ""
        );
        assert_eq!(
            tree_problem(r#"{"kind": "column", "drop": "yes", "children": []}"#),
            "tree.drop: must be true or false"
        );
        assert_eq!(
            tree_problem(
                r#"{"kind": "column", "children": [{"kind": "empty", "text": "a", "drop": true}]}"#
            ),
            "tree.children[1]: \u{201C}drop\u{201D} isn't a field of an empty"
        );
    }

    #[test]
    fn trees_are_bounded() {
        let mut deep = json!({"kind": "label", "text": "x"});
        for _ in 0..=MAX_DEPTH {
            deep = json!({"kind": "column", "children": [deep]});
        }
        assert!(
            panel_tree_problem(&deep)
                .unwrap_or_default()
                .contains("nests deeper than")
        );

        let children: Vec<Value> = (0..MAX_NODES)
            .map(|_| json!({"kind": "label", "text": "x"}))
            .collect();
        let wide = json!({"kind": "column", "children": children});
        assert!(
            panel_tree_problem(&wide)
                .unwrap_or_default()
                .contains("more than 2000 widgets")
        );

        let line = json!({"op": "line", "x1": 0, "y1": 0, "x2": 9, "y2": 9, "stroke": "line"});
        let canvas = |id: &str, ops: usize| json!({"kind": "canvas", "id": id, "name": id, "height": 9, "draw": vec![line.clone(); ops]});
        let drawn = |second: usize| json!({"kind": "column", "children": [canvas("a", MAX_DRAW_OPS / 2), canvas("b", second)]});
        assert_eq!(panel_tree_problem(&drawn(MAX_DRAW_OPS / 2)), None);
        assert!(
            panel_tree_problem(&drawn(MAX_DRAW_OPS / 2 + 1))
                .unwrap_or_default()
                .contains("more than 10000 operations")
        );
    }

    #[test]
    fn a_dialog_has_a_title_a_body_and_its_buttons() {
        let body = r#""body": {"kind": "empty", "text": "a"}"#;
        assert_eq!(
            dialog_refusal(&format!(
                r#"{{"title": "Join", {body}, "buttons": [{{"id": "join", "text": "Join", "default": true, "style": "primary"}}, {{"id": "preview", "text": "Preview", "stays_open": true}}, {{"id": "cancel", "text": "Cancel", "cancel": true}}]}}"#
            )),
            ""
        );
        assert_eq!(
            dialog_refusal(&format!(r#"{{"title": "Join", {body}}}"#)),
            "spec: needs \u{201C}buttons\u{201D}"
        );
        assert_eq!(
            dialog_refusal(&format!(r#"{{"title": "Join", {body}, "buttons": []}}"#)),
            "spec.buttons: needs at least one button"
        );
        assert_eq!(
            dialog_refusal(&format!(
                r#"{{"title": "Join", {body}, "buttons": [{{"id": "a", "text": "A", "default": true}}, {{"id": "b", "text": "B", "default": true}}]}}"#
            )),
            "spec.buttons: only one button may be the default, and only one may cancel"
        );
        assert_eq!(
            dialog_refusal(
                r#"{"title": "Join", "body": {"kind": "nope"}, "buttons": [{"id": "a", "text": "A"}]}"#
            ),
            "spec.body: unknown kind \u{201C}nope\u{201D}"
        );
    }

    #[test]
    fn input_values_start_from_the_tree() {
        let tree: Value = serde_json::from_str(concat!(
            r#"{"kind": "column", "children": ["#,
            r#"{"kind": "text", "id": "filter"}, {"kind": "check", "id": "keep"}, {"kind": "number", "id": "gap", "value": 80},"#,
            r#"{"kind": "list", "id": "rows", "rows": [], "selected": "7"}, {"kind": "button", "id": "go", "text": "Go"},"#,
            r#"{"kind": "tabs", "id": "pages", "tabs": [{"text": "A", "body": {"kind": "dropdown", "id": "glue", "options": ["a"], "value": "a"}}]}"#,
            r#"]}"#,
        ))
        .unwrap();
        assert_eq!(
            input_values(&tree),
            json!({"filter": "", "keep": false, "gap": 80, "rows": "7", "pages": 0, "glue": "a"})
        );
    }
}
