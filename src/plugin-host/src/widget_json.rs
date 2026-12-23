use hikari_plugin_protocol::surface::MAX_DEPTH;
use serde_json::{Map, Value, json};

use crate::wit::hikari::plugin::ui::{
    DialogSpec, DrawOp, OptionItem, SelectWidget, TreeRow, WidgetKind, WidgetNode, WidgetTree,
};

struct Fields(Map<String, Value>);

impl Fields {
    fn new(key: &str, name: &str) -> Self {
        Self(Map::new()).with(key, name)
    }

    fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.0.insert(key.to_owned(), value.into());
        self
    }

    fn maybe<T: Clone + Into<Value>>(self, key: &str, value: &Option<T>) -> Self {
        match value {
            Some(value) => self.with(key, value.clone()),
            None => self,
        }
    }

    fn flag(self, key: &str, on: bool) -> Self {
        if on { self.with(key, true) } else { self }
    }

    fn list(self, key: &str, values: &[f64]) -> Self {
        if values.is_empty() {
            self
        } else {
            self.with(key, values.to_vec())
        }
    }
}

/// The JSON a panel is drawn from, for a tree that passed `validate_widget_tree`.
pub fn panel_tree_json(tree: &WidgetTree) -> Result<Value, String> {
    let mut root = node_json(tree, tree.root)?;
    if !tree.menu.is_empty() {
        root["menu"] = tree
            .menu
            .iter()
            .map(|item| {
                Fields::new("id", &item.id)
                    .with("text", item.title.as_str())
                    .flag("disabled", item.disabled)
                    .0
                    .into()
            })
            .collect::<Vec<Value>>()
            .into();
    }
    if tree.drop {
        root["drop"] = true.into();
    }
    Ok(root)
}

/// The JSON a dialog is drawn from, for a body that passed `validate_widget_tree`.
pub fn dialog_json(spec: &DialogSpec) -> Result<Value, String> {
    let buttons: Vec<Value> = spec
        .buttons
        .iter()
        .map(|b| {
            Fields::new("id", &b.id)
                .with("text", b.text.as_str())
                .maybe("style", &b.style)
                .0
                .into()
        })
        .collect();
    Ok(Fields::new("title", &spec.title)
        .with("body", node_json(&spec.body, spec.body.root)?)
        .with("buttons", buttons)
        .maybe("width", &spec.width)
        .maybe("height", &spec.height)
        .0
        .into())
}

fn children_json(tree: &WidgetTree, children: &[u32]) -> Result<Vec<Value>, String> {
    children.iter().map(|&ix| node_json(tree, ix)).collect()
}

fn node_json(tree: &WidgetTree, index: u32) -> Result<Value, String> {
    let node = &tree.nodes[index as usize];
    let fields = kind_json(tree, node)?
        .maybe("id", &node.id)
        .maybe("name", &node.name)
        .maybe("tooltip", &node.tooltip)
        .flag("disabled", node.disabled)
        .flag("grow", node.grow);
    Ok(fields.0.into())
}

fn kind_json(tree: &WidgetTree, node: &WidgetNode) -> Result<Fields, String> {
    let kind = |name: &str| Fields::new("kind", name);
    Ok(match &node.kind {
        WidgetKind::Label(w) => kind("label")
            .with("text", w.text.as_str())
            .maybe("style", &w.style)
            .flag("wrap", w.wrap),
        WidgetKind::Button(w) => kind("button")
            .with("text", w.text.as_str())
            .maybe("style", &w.style)
            .maybe("icon", &w.icon),
        WidgetKind::IconButton(w) => kind("icon_button")
            .with("icon", w.icon.as_str())
            .with("name", w.name.as_str())
            .flag("checked", w.checked),
        WidgetKind::Text(w) => kind(match w.multiline_rows {
            Some(_) => "text_area",
            None => "text",
        })
        .with("value", w.value.as_str())
        .maybe("placeholder", &w.placeholder)
        .maybe("label", &w.label)
        .maybe("rows", &w.multiline_rows),
        WidgetKind::Number(w) => kind("number")
            .with("value", w.value)
            .maybe("minimum", &w.minimum)
            .maybe("maximum", &w.maximum)
            .maybe("step", &w.step)
            .maybe("decimals", &w.decimals)
            .maybe("unit", &w.unit)
            .maybe("label", &w.label),
        WidgetKind::Time(w) => kind("time").with("value", w.value).maybe("label", &w.label),
        WidgetKind::Check(w) => kind("check")
            .with("text", w.text.as_str())
            .with("value", w.value),
        WidgetKind::Choice(w) => select_json("choice", w),
        WidgetKind::Radio(w) => select_json("radio", w),
        WidgetKind::Dropdown(w) => select_json("dropdown", w),
        WidgetKind::Colour(w) => kind("colour")
            .with("value", w.value.as_str())
            .flag("alpha", w.alpha)
            .maybe("label", &w.label),
        WidgetKind::Slider(w) => kind("slider")
            .with("value", w.value)
            .maybe("minimum", &w.minimum)
            .maybe("maximum", &w.maximum)
            .maybe("step", &w.step)
            .maybe("label", &w.label),
        WidgetKind::Progress(w) => kind("progress")
            .maybe("value", &w.value)
            .maybe("text", &w.text),
        WidgetKind::List(w) => {
            let rows: Vec<Value> = w
                .rows
                .iter()
                .map(|row| {
                    Fields::new("id", &row.id)
                        .with("text", row.text.as_str())
                        .maybe("detail", &row.detail)
                        .maybe("icon", &row.icon)
                        .0
                        .into()
                })
                .collect();
            kind("list")
                .with("rows", rows)
                .maybe("selected", &w.selected)
                .maybe("height", &w.height)
        }
        WidgetKind::Tree(w) => kind("tree")
            .with("rows", tree_rows_json(&w.rows)?)
            .maybe("selected", &w.selected)
            .maybe("height", &w.height),
        WidgetKind::Tabs(w) => {
            let tabs = w
                .tabs
                .iter()
                .map(|tab| Ok(json!({ "text": tab.title, "body": node_json(tree, tab.body)? })))
                .collect::<Result<Vec<Value>, String>>()?;
            kind("tabs").with("tabs", tabs).with("selected", w.selected)
        }
        WidgetKind::Group(w) => kind("group")
            .with("title", w.title.as_str())
            .with("children", children_json(tree, &w.children)?),
        WidgetKind::Link(w) => kind("link").with("text", w.text.as_str()),
        WidgetKind::Image(w) => kind("image")
            .with("src", w.src.as_str())
            .maybe("width", &w.width)
            .maybe("height", &w.height),
        WidgetKind::Row(children) => kind("row").with("children", children_json(tree, children)?),
        WidgetKind::Column(children) => {
            kind("column").with("children", children_json(tree, children)?)
        }
        WidgetKind::Grid(w) => kind("grid")
            .with("columns", w.columns)
            .with("children", children_json(tree, &w.children)?),
        WidgetKind::Empty(w) => kind("empty").with("text", w.text.as_str()),
        WidgetKind::Canvas(w) => kind("canvas")
            .with("height", w.height)
            .maybe("width", &w.width)
            .with("draw", w.draw.iter().map(draw_json).collect::<Vec<_>>())
            .with("name", w.name.as_str())
            .maybe("description", &w.description)
            .flag("hover", w.hover),
    })
}

fn select_json(kind: &str, w: &SelectWidget) -> Fields {
    let options: Vec<Value> = w
        .options
        .iter()
        .map(|OptionItem { value, label }| json!({ "value": value, "text": label }))
        .collect();
    Fields::new("kind", kind)
        .with("options", options)
        .maybe("value", &w.value)
        .maybe("label", &w.label)
}

fn tree_rows_json(rows: &[TreeRow]) -> Result<Vec<Value>, String> {
    let mut depths = Vec::with_capacity(rows.len());
    for row in rows {
        let depth = row.parent.map_or(1, |parent| depths[parent as usize] + 1);
        if depth > MAX_DEPTH {
            return Err(format!("tree rows nest deeper than {MAX_DEPTH} levels"));
        }
        depths.push(depth);
    }
    let mut children: Vec<Vec<Value>> = vec![Vec::new(); rows.len()];
    let mut top = Vec::new();
    for (ix, row) in rows.iter().enumerate().rev() {
        let mut own = std::mem::take(&mut children[ix]);
        own.reverse();
        let mut fields = Fields::new("id", &row.id)
            .with("text", row.text.as_str())
            .maybe("icon", &row.icon)
            .flag("expanded", row.expanded);
        if !own.is_empty() {
            fields = fields.with("children", own);
        }
        match row.parent {
            Some(parent) => children[parent as usize].push(fields.0.into()),
            None => top.push(fields.0.into()),
        }
    }
    top.reverse();
    Ok(top)
}

fn draw_json(op: &DrawOp) -> Value {
    let named = |name: &str| Fields::new("op", name);
    let boxed = |name: &str, x: f64, y: f64, w: f64, h: f64| {
        named(name)
            .with("x", x)
            .with("y", y)
            .with("w", w)
            .with("h", h)
    };
    let fields = match op {
        DrawOp::Rect(o) => boxed("rect", o.x, o.y, o.w, o.h)
            .maybe("fill", &o.fill)
            .maybe("stroke", &o.stroke)
            .maybe("width", &o.width)
            .maybe("radius", &o.radius),
        DrawOp::Line(o) => named("line")
            .with("x1", o.x1)
            .with("y1", o.y1)
            .with("x2", o.x2)
            .with("y2", o.y2)
            .with("stroke", o.stroke.as_str())
            .maybe("width", &o.width)
            .list("dash", &o.dash),
        DrawOp::Polyline(o) => named("polyline")
            .with(
                "points",
                o.points.iter().flat_map(|p| [p.x, p.y]).collect::<Vec<_>>(),
            )
            .maybe("stroke", &o.stroke)
            .maybe("fill", &o.fill)
            .maybe("width", &o.width)
            .flag("closed", o.closed)
            .list("dash", &o.dash),
        DrawOp::Path(o) => named("path")
            .with("d", o.d.as_str())
            .maybe("fill", &o.fill)
            .maybe("stroke", &o.stroke)
            .maybe("width", &o.width),
        DrawOp::Ellipse(o) => boxed("ellipse", o.x, o.y, o.w, o.h)
            .maybe("fill", &o.fill)
            .maybe("stroke", &o.stroke)
            .maybe("width", &o.width),
        DrawOp::Text(o) => named("text")
            .with("x", o.x)
            .with("y", o.y)
            .with("text", o.text.as_str())
            .maybe("fill", &o.fill)
            .maybe("align", &o.align)
            .maybe("size", &o.size),
        DrawOp::Image(o) => boxed("image", o.x, o.y, o.w, o.h).with("src", o.src.as_str()),
    };
    fields.0.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::validate_widget_tree;
    use crate::wit::hikari::plugin::ui::*;
    use hikari_plugin_protocol::surface::{dialog_problem, panel_tree_problem};

    fn node(id: Option<&str>, kind: WidgetKind) -> WidgetNode {
        WidgetNode {
            id: id.map(str::to_owned),
            name: None,
            tooltip: None,
            disabled: false,
            grow: false,
            kind,
        }
    }

    fn select() -> SelectWidget {
        SelectWidget {
            options: ["a", "b"]
                .map(|v| OptionItem {
                    value: v.into(),
                    label: v.to_uppercase(),
                })
                .into(),
            value: Some("b".into()),
            label: None,
        }
    }

    fn every_kind() -> WidgetTree {
        let row = |id: &str, parent| TreeRow {
            id: id.into(),
            text: id.into(),
            parent,
            expanded: parent.is_none(),
            icon: None,
        };
        let colour = || Some("accent".to_owned());
        let draw = vec![
            DrawOp::Rect(RectOp {
                x: 0.0,
                y: 0.0,
                w: 4.0,
                h: 4.0,
                fill: colour(),
                stroke: None,
                width: None,
                radius: Some(2.0),
            }),
            DrawOp::Line(LineOp {
                x1: 0.0,
                y1: 0.0,
                x2: 4.0,
                y2: 4.0,
                stroke: "&H0000FF&".into(),
                width: None,
                dash: vec![2.0, 1.0],
            }),
            DrawOp::Polyline(PolylineOp {
                points: vec![Point { x: 0.0, y: 1.0 }, Point { x: 2.0, y: 3.0 }],
                stroke: colour(),
                fill: None,
                width: None,
                closed: true,
                dash: vec![],
            }),
            DrawOp::Path(PathOp {
                d: "M0 0L1 1".into(),
                fill: None,
                stroke: colour(),
                width: None,
            }),
            DrawOp::Ellipse(EllipseOp {
                x: 0.0,
                y: 0.0,
                w: 4.0,
                h: 4.0,
                fill: None,
                stroke: colour(),
                width: None,
            }),
            DrawOp::Text(TextOp {
                x: 0.0,
                y: 0.0,
                text: "t".into(),
                fill: None,
                align: Some("center".into()),
                size: None,
            }),
            DrawOp::Image(ImageOp {
                x: 0.0,
                y: 0.0,
                w: 4.0,
                h: 4.0,
                src: "img/a.png".into(),
            }),
        ];
        let text = |rows| {
            WidgetKind::Text(TextWidget {
                value: "v".into(),
                placeholder: None,
                label: Some("L".into()),
                multiline_rows: rows,
            })
        };
        let mut nodes = vec![
            node(None, WidgetKind::Column((1..=20).collect())),
            node(
                None,
                WidgetKind::Label(LabelWidget {
                    text: "l".into(),
                    style: Some("muted".into()),
                    wrap: true,
                }),
            ),
            node(
                Some("button"),
                WidgetKind::Button(ButtonWidget {
                    text: "b".into(),
                    style: Some("primary".into()),
                    icon: None,
                }),
            ),
            node(
                Some("icon"),
                WidgetKind::IconButton(IconButtonWidget {
                    icon: "plugins".into(),
                    name: "n".into(),
                    checked: true,
                }),
            ),
            node(Some("text"), text(None)),
            node(Some("area"), text(Some(4))),
            node(
                Some("number"),
                WidgetKind::Number(NumberWidget {
                    value: 1.5,
                    minimum: Some(0.0),
                    maximum: None,
                    step: None,
                    decimals: Some(1),
                    unit: None,
                    label: None,
                }),
            ),
            node(
                Some("time"),
                WidgetKind::Time(TimeWidget {
                    value: 1000.0,
                    label: None,
                }),
            ),
            node(
                Some("check"),
                WidgetKind::Check(CheckWidget {
                    text: "c".into(),
                    value: false,
                }),
            ),
            node(Some("choice"), WidgetKind::Choice(select())),
            node(Some("radio"), WidgetKind::Radio(select())),
            node(Some("dropdown"), WidgetKind::Dropdown(select())),
            node(
                Some("colour"),
                WidgetKind::Colour(ColourWidget {
                    value: "&H00FFFFFF".into(),
                    alpha: true,
                    label: None,
                }),
            ),
            node(
                Some("slider"),
                WidgetKind::Slider(SliderWidget {
                    value: 3.0,
                    minimum: None,
                    maximum: Some(9.0),
                    step: None,
                    label: None,
                }),
            ),
            node(
                None,
                WidgetKind::Progress(ProgressWidget {
                    value: None,
                    text: Some("p".into()),
                }),
            ),
            node(
                Some("list"),
                WidgetKind::List(ListWidget {
                    rows: vec![ListRow {
                        id: "r".into(),
                        text: "r".into(),
                        detail: Some("d".into()),
                        icon: None,
                    }],
                    selected: Some("r".into()),
                    height: None,
                }),
            ),
            node(
                Some("tree"),
                WidgetKind::Tree(TreeWidget {
                    rows: vec![
                        row("a", None),
                        row("a1", Some(0)),
                        row("a2", Some(0)),
                        row("b", None),
                        row("a11", Some(1)),
                    ],
                    selected: None,
                    height: Some(80),
                }),
            ),
            node(
                Some("tabs"),
                WidgetKind::Tabs(TabsWidget {
                    tabs: vec![TabItem {
                        title: "T".into(),
                        body: 21,
                    }],
                    selected: 0,
                }),
            ),
            node(
                None,
                WidgetKind::Group(GroupWidget {
                    title: "G".into(),
                    children: vec![22, 23],
                }),
            ),
            node(
                None,
                WidgetKind::Grid(GridWidget {
                    columns: 2,
                    children: vec![24],
                }),
            ),
            node(
                Some("canvas"),
                WidgetKind::Canvas(CanvasWidget {
                    height: 40,
                    width: None,
                    draw,
                    name: "C".into(),
                    description: None,
                    hover: true,
                }),
            ),
            node(None, WidgetKind::Empty(EmptyWidget { text: "e".into() })),
            node(
                Some("link"),
                WidgetKind::Link(LinkWidget { text: "k".into() }),
            ),
            node(
                None,
                WidgetKind::Image(ImageWidget {
                    src: "img/a.png".into(),
                    width: Some(8),
                    height: None,
                }),
            ),
            node(None, WidgetKind::Row(vec![])),
        ];
        nodes[2].tooltip = Some("tip".into());
        nodes[4].disabled = true;
        WidgetTree {
            nodes,
            root: 0,
            menu: vec![MenuItem {
                id: "m".into(),
                title: "M".into(),
                disabled: true,
            }],
            drop: true,
        }
    }

    #[test]
    fn every_widget_kind_becomes_json_the_app_accepts() {
        let tree = every_kind();
        validate_widget_tree(&tree).unwrap();
        let shown = panel_tree_json(&tree).unwrap();
        assert_eq!(panel_tree_problem(&shown), None);
        assert_eq!(shown["menu"][0]["text"], "M");
        assert_eq!(shown["drop"], true);

        let children = shown["children"].as_array().unwrap();
        let of = |kind: &str| children.iter().find(|c| c["kind"] == kind).unwrap();
        assert_eq!(of("text_area")["rows"], 4);
        assert_eq!(
            of("choice")["options"][1],
            json!({"value": "b", "text": "B"})
        );
        let rows = &of("tree")["rows"];
        assert_eq!(rows[0]["children"][0]["children"][0]["id"], "a11");
        assert_eq!(rows[0]["children"][1]["id"], "a2");
        assert_eq!(rows[1]["id"], "b");
        assert_eq!(
            of("canvas")["draw"][2]["points"],
            json!([0.0, 1.0, 2.0, 3.0])
        );

        let mut body = every_kind();
        body.menu.clear();
        body.drop = false;
        let dialog = dialog_json(&DialogSpec {
            title: "D".into(),
            body,
            buttons: vec![DialogButton {
                id: "ok".into(),
                text: "OK".into(),
                style: Some("primary".into()),
            }],
            width: Some(320),
            height: None,
        })
        .unwrap();
        assert_eq!(dialog_problem(&dialog), None);
    }

    #[test]
    fn tree_rows_nested_too_deep_are_refused() {
        let rows: Vec<TreeRow> = (0..=MAX_DEPTH as u32)
            .map(|ix| TreeRow {
                id: ix.to_string(),
                text: String::new(),
                parent: ix.checked_sub(1),
                expanded: false,
                icon: None,
            })
            .collect();
        assert!(tree_rows_json(&rows[..MAX_DEPTH]).is_ok());
        assert!(tree_rows_json(&rows).is_err());
    }
}
