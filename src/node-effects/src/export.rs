use hikari_cmath_sys::ExactMaths;
use std::collections::BTreeSet;
use std::f64::consts::PI;

use hikari_document::{Command, DocumentSession};
use hikari_seams::{NodeDrawing, NodeTags, NodeValue};
use hikari_subtitle::{IntField, LineId, SharedLine};

use crate::build::{SeedContext, effective_graph_seed};
use crate::catalogue::{PluginNodesHeld, PortType};
use crate::eval::{
    CInput, CNode, Compiled, ImageLoading, Kind, NodeEffectProblem, ProblemSeverity, UNWIRED,
    UnitKind, clip_tag_of, colour_of, compile, constant_of, gradient_at, to_thousandths,
};
use crate::graph::{NodeGraph, document_graphs, flatten_graph, node_field};
use crate::karaoke_layout::number_text;
use crate::math_ops::{self, LuaOperands, LuaPoint, MathPoint, Operands};
use crate::random::{self, RandomScope};
use crate::tags::{
    TagPrecision, TagValueKind, format_tag_alpha, format_tag_colour, format_tag_int,
    format_tag_number, format_tag_value, node_tag_spec, resolve_tag_decimals,
};
use crate::textures::{
    self, CellsOutput, MixOp, NoiseKind, PatternShape, TextureFields, TextureRecipe,
};
use crate::validation::{is_lua_node, parse_move_path, validate_graph};

const RAW_NODE_EXPORT_RUNTIME_LUA: &str = include_str!("node_export_runtime.lua");
const RAW_NODE_EXPORT_BUILD_RUNTIME_LUA: &str = include_str!("node_export_build_runtime.lua");
const RAW_NODE_EXPORT_TEXTURE_RUNTIME_LUA: &str = include_str!("node_export_texture_runtime.lua");

/// One Comment line of an exported karaoke template; inherits the graph's Style.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateLine {
    pub layer: i32,
    pub effect: String,
    pub text: String,
}

/// Target template dialect: `KaraOK` or stock Karaoke Templater 2.1.7 (`Stock`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TemplateFormat {
    KaraOK,
    #[default]
    Stock,
}

/// Summary returned after inserting exported template lines into a [`DocumentSession`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TemplateExportResult {
    pub lines: usize,
    pub has_build: bool,
}

#[derive(Debug, Clone)]
struct Scalar {
    constant: Option<NodeValue>,
    lua: String,
    var: bool,
    max_decimals: Option<u8>,
}

impl Scalar {
    fn constant(v: NodeValue) -> Self {
        let max_decimals = match v {
            NodeValue::Number(n) if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 => Some(0),
            _ => None,
        };
        Self {
            constant: Some(v),
            lua: String::new(),
            var: false,
            max_decimals,
        }
    }

    fn lua(code: String) -> Self {
        Self {
            constant: None,
            lua: code,
            var: false,
            max_decimals: None,
        }
    }

    fn lua_with_decimals(code: String, max_decimals: Option<u8>) -> Self {
        Self {
            constant: None,
            lua: code,
            var: false,
            max_decimals,
        }
    }

    fn variable(name: &str, kara_ok: bool) -> Self {
        let lua = format!("${name}");
        let max_decimals = if is_integer_template_var(&lua) {
            Some(0)
        } else {
            Some(u8::from(kara_ok))
        };
        Self {
            constant: None,
            lua,
            var: true,
            max_decimals,
        }
    }

    fn constant_number(&self) -> Option<f64> {
        match self.constant {
            Some(NodeValue::Number(v)) => Some(v),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
struct PointSym {
    x: Scalar,
    y: Scalar,
}

#[derive(Debug, Clone)]
enum Sym {
    Scalar(Scalar),
    Point(PointSym),
    Tags(NodeTags),
    Drawing(NodeDrawing),
    Traced { rec: String, scale: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Line,
    Unit,
}

#[derive(Debug, Clone)]
struct Context {
    scope: Scope,
    unit_kind: UnitKind,
    highlights: usize,
    loop_node: usize,
    in_build: bool,
    build_node: usize,
    build_scope: Option<RandomScope>,
    build_per: String,
    build_seed_offset: u64,
    active_loops: BTreeSet<usize>,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            scope: Scope::Unit,
            unit_kind: UnitKind::Syl,
            highlights: UNWIRED,
            loop_node: UNWIRED,
            in_build: false,
            build_node: UNWIRED,
            build_scope: None,
            build_per: String::new(),
            build_seed_offset: 0,
            active_loops: BTreeSet::new(),
        }
    }
}

fn is_integer_template_var(lua: &str) -> bool {
    matches!(
        lua,
        "$start"
            | "$end"
            | "$mid"
            | "$dur"
            | "$lstart"
            | "$lend"
            | "$ldur"
            | "$kdur"
            | "$i"
            | "$si"
            | "$ci"
            | "$li"
            | "$layer"
            | "$syln"
            | "$syl"
    )
}

fn format_lua_tag_expr(expr: &str, decimals: u8) -> String {
    let d = decimals.min(crate::tags::MAX_TAG_PRECISION);
    if d == 0 {
        return format!(
            "!(function(v) if v ~= v or math.abs(v) == math.huge then return \"0\" end \
             local r = v >= 0 and math.floor(v + 0.5) or -math.floor(-v + 0.5); \
             return r == 0 and \"0\" or string.format(\"%.0f\", r) end)({expr})!"
        );
    }
    let scale = 10_u64.pow(u32::from(d));
    format!(
        "!(function(v) if v ~= v or math.abs(v) == math.huge then return \"0\" end \
         if math.abs(v) >= 1e15 then local r = v >= 0 and math.floor(v + 0.5) or -math.floor(-v + 0.5); \
         return r == 0 and \"0\" or string.format(\"%.0f\", r) end \
         local vs = v * {scale}; local r = (vs >= 0 and math.floor(vs + 0.5) or -math.floor(-vs + 0.5)) / {scale}; \
         if r == 0 then return \"0\" end \
         local s = string.format(\"%.{d}f\", r); \
         local e = #s; while s:byte(e) == 48 do e = e - 1 end; if s:byte(e) == 46 then e = e - 1 end; \
         s = s:sub(1, e); return s == \"-0\" and \"0\" or s end)({expr})!"
    )
}

fn flatten_lua_runtime(raw: &str) -> String {
    let mut out = String::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("--") {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(trimmed);
    }
    out
}

fn lua_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn operand(s: &Scalar) -> String {
    let Some(c) = &s.constant else {
        return if s.var {
            format!("({})", s.lua)
        } else {
            s.lua.clone()
        };
    };
    match c {
        NodeValue::Number(v) => {
            if *v < 0.0 {
                format!("({})", number_text(*v))
            } else {
                number_text(*v)
            }
        }
        NodeValue::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        NodeValue::Text(t) => lua_string(t),
        NodeValue::Colour(col) => lua_string(&format_tag_colour(*col)),
        _ => "nil".to_owned(),
    }
}

fn template_safe(text: &str) -> bool {
    !text.contains('!') && !text.contains('$')
}

fn is_line_template_keyword(word: &str) -> bool {
    matches!(
        word,
        "pre-line"
            | "line"
            | "syl"
            | "furi"
            | "char"
            | "all"
            | "repeat"
            | "loop"
            | "notext"
            | "keeptags"
            | "noblank"
            | "multi"
            | "fx"
            | "fxgroup"
    )
}

fn template_id(graph: &str, emit: &str) -> String {
    let mut out = String::with_capacity(graph.len() + emit.len() + 2);
    for b in format!("{graph}_{emit}").bytes() {
        if b.is_ascii_alphanumeric() {
            out.push((b as char).to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    if is_line_template_keyword(&out) {
        out.push('_');
    }
    out
}

fn unit_kind_of(unit: &str) -> UnitKind {
    match unit {
        "line" => UnitKind::Line,
        "char" => UnitKind::Char,
        "furi" => UnitKind::Furi,
        _ => UnitKind::Syl,
    }
}

fn scope_code(name: &str) -> i32 {
    random::scope_named(name).unwrap_or(RandomScope::Element) as i32
}

fn lua_number(v: f64) -> String {
    if v.is_nan() {
        "(0/0)".to_owned()
    } else if v.is_infinite() {
        if v > 0.0 { "(1/0)" } else { "(-1/0)" }.to_owned()
    } else {
        format!("{v:?}")
    }
}

fn lua_cat(a: String, b: String) -> String {
    if a == "\"\"" {
        return b;
    }
    if b == "\"\"" {
        return a;
    }
    format!("{a} .. {b}")
}

fn units_refusal(kind: Kind) -> &'static str {
    match kind {
        Kind::ClipGradient => "cuts units into gradient strips, which a template can't write",
        Kind::Array => "copies units on a grid, circle or path, which a template can't write",
        Kind::Particles => "places particles inside another loop, which a template can't",
        Kind::Build => "builds one Line from pieces, which a template can't write yet",
        Kind::Repeat => "repeats inside another repeat, which a template can't",
        Kind::TextureLevels => "traces a texture inside another loop, which a template can't",
        _ => "gives units the templater can't go through",
    }
}

fn text_modifier(unit_text: &str) -> &'static str {
    match unit_text {
        "raw" => "keeptags",
        "none" => "notext",
        _ => "",
    }
}

struct Units {
    for_each: usize,
    unit: String,
    skip_blank: bool,
    highlights: usize,
    loop_node: usize,
    count: i32,
    multi: bool,
    fx: Option<String>,
}

struct TemplateWriter<'a> {
    c: &'a Compiled,
    name: &'a str,
    all_styles: bool,
    kara_ok: bool,
    trust_lua: bool,
    needs_runtime: bool,
    needs_build_runtime: bool,
    needs_texture_runtime: bool,
    texture_defs: Vec<String>,
    texture_names: BTreeSet<String>,
    has_build: bool,
    build_helpers: Vec<String>,
    emitted_path_fns: BTreeSet<String>,
    unit: String,
    problems: Vec<NodeEffectProblem>,
}

impl<'a> TemplateWriter<'a> {
    fn new(
        c: &'a Compiled,
        name: &'a str,
        all_styles: bool,
        format: TemplateFormat,
        trust_lua: bool,
    ) -> Self {
        Self {
            c,
            name,
            all_styles,
            kara_ok: format == TemplateFormat::KaraOK,
            trust_lua,
            needs_runtime: false,
            needs_build_runtime: false,
            needs_texture_runtime: false,
            texture_defs: Vec::new(),
            texture_names: BTreeSet::new(),
            has_build: false,
            build_helpers: Vec::new(),
            emitted_path_fns: BTreeSet::new(),
            unit: String::new(),
            problems: Vec::new(),
        }
    }

    fn node(&self, i: usize) -> &'a CNode {
        &self.c.nodes[i]
    }

    fn wire(&self, i: usize, port: &str) -> &'a CInput {
        let n = self.node(i);
        &n.inputs[n.in_idx(port)]
    }

    fn wired(&self, i: usize, port: &str) -> bool {
        self.wire(i, port).node != UNWIRED
    }

    fn refuse<T>(&mut self, i: usize, message: impl Into<String>) -> Option<T> {
        let p = NodeEffectProblem {
            node: self.node(i).graph.id.clone(),
            line: None,
            message: message.into(),
            severity: ProblemSeverity::Error,
        };
        if !self.problems.contains(&p) {
            self.problems.push(p);
        }
        None
    }

    fn lines(&mut self) -> Vec<TemplateLine> {
        let mut out = Vec::new();
        let mut merged_builds = Vec::new();
        for (emit_rank, &emit) in self.c.emits.iter().enumerate() {
            let u = self.wire(emit, "units").node;
            if u != UNWIRED && self.node(u).kind == Kind::Build {
                if let Some(fn_name) = self.emit_build_helper(emit, u, emit_rank) {
                    merged_builds.push(fn_name);
                }
            } else if let Some(more) = self.emit_lines(emit) {
                out.extend(more);
            }
        }
        if !merged_builds.is_empty() && self.problems.is_empty() {
            let id = template_id(self.name, "build");
            let cur_var = format!("hk_cur_{id}");
            let call = if merged_builds.len() == 1 {
                format!("{}(orgline, meta)", merged_builds[0])
            } else {
                let all_fn = format!("hk_b_{id}");
                let mut body = format!("function {all_fn}(ol,meta) local _all={{}} ");
                for fn_name in &merged_builds {
                    body.push_str(&format!(
                        "local _r={fn_name}(ol,meta) for _i=1,#_r do _r[_i]._seq=#_all+1 _all[#_all+1]=_r[_i] end "
                    ));
                }
                body.push_str("return hk_sort_built(_all) end");
                self.build_helpers.push(body);
                format!("{all_fn}(orgline, meta)")
            };
            let all_mod = if self.all_styles { " all" } else { "" };
            if self.kara_ok {
                out.push(TemplateLine {
                    layer: 0,
                    effect: format!("code line{all_mod}"),
                    text: format!(
                        "{cur_var} = {call}; fxgroup[{}] = (#{cur_var} > 0)",
                        lua_string(&id)
                    ),
                });
                out.push(TemplateLine {
                    layer: 0,
                    effect: format!("template line notext fxgroup {id}{all_mod}"),
                    text: format!(
                        "!maxloop(#{cur_var})!!hk_apply_built(line, {cur_var}[j], restyle)!"
                    ),
                });
            } else {
                out.push(TemplateLine {
                    layer: 0,
                    effect: format!("code syl{all_mod}"),
                    text: format!(
                        "if syl.i == 0 then {cur_var} = {call} end; fxgroup[{}] = (syl.i == 0 and #{cur_var} > 0)",
                        lua_string(&id)
                    ),
                });
                out.push(TemplateLine {
                    layer: 0,
                    effect: format!("template syl notext fxgroup {id}{all_mod}"),
                    text: format!(
                        "!maxloop(#{cur_var})!!hk_apply_built(line, {cur_var}[j], restyle)!"
                    ),
                });
            }
        }
        if self.needs_runtime && self.problems.is_empty() {
            let mut once = flatten_lua_runtime(RAW_NODE_EXPORT_RUNTIME_LUA);
            if self.needs_build_runtime {
                once.push(' ');
                once.push_str(&flatten_lua_runtime(RAW_NODE_EXPORT_BUILD_RUNTIME_LUA));
            }
            if self.needs_texture_runtime {
                let (cos, sin): (Vec<String>, Vec<String>) = textures::polygon_turns()
                    .map(|(c, s)| (lua_number(c), lua_number(s)))
                    .unzip();
                once.push_str(&format!(
                    " local hk_tx_rc, hk_tx_rs = {{{}}}, {{{}}} ",
                    cos.join(","),
                    sin.join(",")
                ));
                once.push_str(&flatten_lua_runtime(RAW_NODE_EXPORT_TEXTURE_RUNTIME_LUA));
                for def in &self.texture_defs {
                    once.push(' ');
                    once.push_str(def);
                }
            }
            for fn_code in &self.build_helpers {
                once.push(' ');
                once.push_str(fn_code);
            }
            out.insert(
                0,
                TemplateLine {
                    layer: 0,
                    effect: "code once".to_owned(),
                    text: once,
                },
            );
        }
        out
    }

    fn seed_args(&mut self, i: usize, scope_name: &str, ctx: &Context) -> String {
        self.needs_runtime = true;
        let sc = scope_code(scope_name);
        let gs = self.c.flat.seed as u64;
        let gl = (gs & 0xFFFF_FFFF) as u32;
        let gh = (gs >> 32) as u32;
        let nseed = self.node(i).number as i32;
        let mut loops = "nil".to_owned();
        if sc == RandomScope::Element as i32
            && (ctx.highlights != UNWIRED || ctx.loop_node != UNWIRED)
        {
            loops = "{".to_owned();
            if ctx.highlights != UNWIRED {
                loops.push_str(&format!("{},hk_hl(basesyl,syl)", ctx.highlights));
            }
            if ctx.loop_node != UNWIRED {
                if loops.len() > 1 {
                    loops.push(',');
                }
                loops.push_str(&format!("{},j", ctx.loop_node));
            }
            loops.push('}');
        }
        format!(
            "{sc},{gl},{gh},{nseed},{},{},orgline,basesyl,syl,syll,{loops}",
            lua_string(&self.node(i).graph.id),
            ctx.unit_kind as i32
        )
    }

    fn build_seed_args(&mut self, i: usize, scope_name: &str, ctx: &Context) -> String {
        self.needs_runtime = true;
        let ns = random::scope_named(scope_name).unwrap_or(RandomScope::Element);
        let eff = random::effective_scope(ns, ctx.build_scope, &ctx.build_per);
        let gs = effective_graph_seed(
            self.c.flat.seed,
            &SeedContext {
                seed_offset: ctx.build_seed_offset,
                scope: ctx.build_scope,
                per: &ctx.build_per,
            },
        );
        format!(
            "{},{},{},{},{}",
            eff as i32,
            (gs & 0xFFFF_FFFF) as u32,
            (gs >> 32) as u32,
            self.node(i).number as i32,
            lua_string(&self.node(i).graph.id)
        )
    }

    fn texture_def(&mut self, prefix: &str, i: usize, body: impl FnOnce() -> String) -> String {
        let name = format!("{prefix}{}", template_id(self.name, &self.node(i).graph.id));
        if self.texture_names.insert(name.clone()) {
            self.texture_defs.push(format!("{name} = {{{}}}", body()));
        }
        name
    }

    fn texture_expr(&mut self, user: usize, ctx: &Context) -> Option<String> {
        self.texture_from(user, "texture", ctx)
    }

    fn texture_from(&mut self, user: usize, port: &str, ctx: &Context) -> Option<String> {
        let src = self.wire(user, port).node;
        if src == UNWIRED {
            return self.refuse(user, "needs a texture wired in");
        }
        let Some(recipe) = self.node(src).texture.clone() else {
            return self.refuse(src, "gives a texture the template can't write");
        };
        self.needs_runtime = true;
        self.needs_texture_runtime = true;
        let fields = match recipe {
            TextureRecipe::Mix(op) => {
                let def = self.texture_def("hk_tx_", src, || {
                    format!(
                        "mix={}",
                        match op {
                            MixOp::Mix => 1,
                            MixOp::Add => 2,
                            MixOp::Multiply => 3,
                            MixOp::Minimum => 4,
                            MixOp::Maximum => 5,
                        }
                    )
                });
                let amount = operand(&self.get_scalar(src, "amount", ctx)?);
                let a = self.texture_from(src, "a", ctx)?;
                let b = self.texture_from(src, "b", ctx)?;
                return Some(format!("hk_tx_mix({def},{amount},{a},{b})"));
            }
            TextureRecipe::Adjust { low, high, invert } => {
                let def = self.texture_def("hk_tx_", src, || {
                    format!(
                        "adjust=true,low={},high={},inv={invert}",
                        lua_number(low),
                        lua_number(high)
                    )
                });
                let input = self.texture_expr(src, ctx)?;
                return Some(format!("hk_tx_adjust({def},{input})"));
            }
            TextureRecipe::Source(fields) => fields,
        };
        if matches!(fields, TextureFields::Image { .. }) {
            return self.refuse(src, "reads an image file, which the templater can't");
        }
        let recipe = self.texture_def("hk_tx_", src, || match fields {
            TextureFields::Noise {
                kind,
                size,
                octaves,
                roughness,
                detail,
                period,
                ..
            } => format!(
                "noise=true,value={},size={},oct={octaves},rough={},det={},period={}",
                kind == NoiseKind::Value,
                lua_number(size),
                lua_number(roughness),
                lua_number(detail),
                lua_number(period)
            ),
            TextureFields::Pattern {
                shape,
                size,
                ratio,
                cos,
                sin,
                from,
                to,
                ..
            } => format!(
                "shape={},size={},ratio={},c={},s={},fx={},fy={},tx={},ty={}",
                match shape {
                    PatternShape::Stripes => 0,
                    PatternShape::Checkers => 1,
                    PatternShape::Rings => 2,
                    PatternShape::Linear => 3,
                    PatternShape::Radial => 4,
                },
                lua_number(size),
                lua_number(ratio),
                lua_number(cos),
                lua_number(sin),
                lua_number(from.x),
                lua_number(from.y),
                lua_number(to.x),
                lua_number(to.y)
            ),
            TextureFields::Cells {
                size,
                jitter,
                output,
                ..
            } => format!(
                "cells=true,size={},jit={},out={}",
                lua_number(size),
                lua_number(jitter),
                match output {
                    CellsOutput::Distance => 0,
                    CellsOutput::Edge => 1,
                    CellsOutput::Cell => 2,
                }
            ),
            TextureFields::Image { .. } => String::new(),
        });
        let offset = self.get_point(src, "offset", ctx)?;
        let (mut ox, mut oy) = (operand(&offset.x), operand(&offset.y));
        if fields.unit_space() {
            let left = self.info_scalar(src, "left", ctx)?;
            let top = self.info_scalar(src, "top", ctx)?;
            ox = format!("({ox} + {left})");
            oy = format!("({oy} + {top})");
        }
        if !fields.seeded() {
            return Some(format!("hk_tx_pattern({recipe},{ox},{oy})"));
        }
        let time = if matches!(fields, TextureFields::Noise { .. }) {
            operand(&self.get_scalar(src, "time", ctx)?)
        } else {
            "0".to_owned()
        };
        let scope = self.node(src).text.clone();
        Some(if ctx.in_build {
            let args = self.build_seed_args(src, &scope, ctx);
            format!("hk_tx_noise_e({recipe},{ox},{oy},{time},{args},e)")
        } else {
            let args = self.seed_args(src, &scope, ctx);
            format!("hk_tx_noise({recipe},{ox},{oy},{time},{args})")
        })
    }

    fn info_scalar(&mut self, i: usize, port: &str, ctx: &Context) -> Option<String> {
        match self.info(i, port, ctx)? {
            Sym::Scalar(s) => Some(operand(&s)),
            _ => self.refuse(
                i,
                format!("reads {port} of a type the template can't write"),
            ),
        }
    }

    fn levels_call(&mut self, lv: usize, ctx: &Context) -> Option<String> {
        let mut tctx = ctx.clone();
        if tctx.loop_node == lv {
            tctx.loop_node = UNWIRED;
        }
        let texture = self.texture_expr(lv, &tctx)?;
        let trace = self.node(lv).trace?;
        let options = self.texture_def("hk_lo_", lv, || {
            format!(
                "n={},cell={},tol={},blocky={},banded={},scale={}",
                trace.levels,
                lua_number(trace.cell),
                lua_number(trace.tolerance),
                trace.blocky,
                trace.banded,
                trace.scale
            )
        });
        let region = self.texture_region(lv, &tctx, |w| {
            Some(operand(&w.get_scalar(lv, "padding", &tctx)?))
        })?;
        let ol = if ctx.in_build { "e.ol" } else { "orgline" };
        Some(format!("hk_tx_levels({texture},{options},{ol},{region})"))
    }

    fn texture_region(
        &mut self,
        i: usize,
        ctx: &Context,
        pad: impl FnOnce(&mut Self) -> Option<String>,
    ) -> Option<String> {
        let mode = self.node(i).mode.clone();
        if mode == "frame" {
            return Some("0,0,meta.res_x,meta.res_y".to_owned());
        }
        let pad = pad(self)?;
        let ports = if mode == "unit" {
            ["left", "top", "right", "bottom"]
        } else {
            ["line_left", "line_top", "line_right", "line_bottom"]
        };
        let mut edges = Vec::with_capacity(4);
        for port in ports {
            edges.push(self.info_scalar(i, port, ctx)?);
        }
        Some(format!("hk_tx_region({},{pad})", edges.join(",")))
    }

    fn trace_call(&mut self, i: usize, ctx: &Context) -> Option<Sym> {
        let texture = self.texture_expr(i, ctx)?;
        let trace = self.node(i).trace?;
        let options = self.texture_def("hk_lo_", i, || {
            format!(
                "cell={},tol={},blocky={},scale={}",
                lua_number(trace.cell),
                lua_number(trace.tolerance),
                trace.blocky,
                trace.scale
            )
        });
        let thr = operand(&self.get_scalar(i, "threshold", ctx)?);
        let pad = lua_number(self.node(i).number);
        let region = self.texture_region(i, ctx, |_| Some(pad))?;
        let ol = if ctx.in_build { "e.ol" } else { "orgline" };
        Some(Sym::Traced {
            rec: format!("hk_tx_trace({texture},{options},{ol},{thr},{region})"),
            scale: trace.scale,
        })
    }

    fn level_output(&mut self, i: usize, name: &str, ctx: &Context) -> Option<Sym> {
        let (k, rec) = if ctx.in_build {
            if !ctx.active_loops.contains(&i) {
                return self.refuse(i, "is read outside its units");
            }
            (format!("e.lm[{i}].idx"), format!("e.lm[{i}].rec"))
        } else {
            if i != ctx.loop_node {
                return self.refuse(i, "is read outside its units");
            }
            ("j".to_owned(), "hk_tx_rec(j)".to_owned())
        };
        let n = self.node(i);
        let trace = n.trace?;
        let last = trace.levels.max(2) - 1;
        match name {
            "index" => Some(Sym::Scalar(Scalar::lua_with_decimals(k, Some(0)))),
            "count" => Some(Sym::Scalar(Scalar::constant(NodeValue::Number(
                trace.levels as f64,
            )))),
            "progress" => Some(Sym::Scalar(Scalar::lua(format!("(({k} - 1) / {last})")))),
            "colour" => {
                let colours: Vec<String> = (0..trace.levels)
                    .map(|level| {
                        let at = level as f64 / last as f64;
                        lua_string(&format_tag_colour(gradient_at(&n.list, at)))
                    })
                    .collect();
                Some(Sym::Scalar(Scalar::lua(format!(
                    "({{{}}})[{k}]",
                    colours.join(",")
                ))))
            }
            "drawing" => Some(Sym::Traced {
                rec,
                scale: trace.scale,
            }),
            "clip" => Some(Sym::Tags(NodeTags {
                text: format!("!hk_tx_clip(\"clip\",{rec},{})!", trace.scale),
            })),
            _ => self.refuse(i, "gives its units only to an Emit"),
        }
    }

    fn drawing_sym(&mut self, i: usize, port: &str, ctx: &Context) -> Option<Sym> {
        match self.input(i, port, ctx)? {
            d @ (Sym::Drawing(_) | Sym::Traced { .. }) => Some(d),
            _ => self.refuse(
                i,
                format!("reads {port} of a type the template can't write"),
            ),
        }
    }

    fn clip_from(&mut self, i: usize, port: &str, tag: &str, ctx: &Context) -> Option<String> {
        Some(match self.drawing_sym(i, port, ctx)? {
            Sym::Traced { rec, scale } => {
                format!("!hk_tx_clip({},{rec},{scale})!", lua_string(tag))
            }
            Sym::Drawing(d) => clip_tag_of(tag, &d),
            _ => String::new(),
        })
    }

    fn lua_clip_from(&mut self, i: usize, port: &str, tag: &str, ctx: &Context) -> Option<String> {
        Some(match self.drawing_sym(i, port, ctx)? {
            Sym::Traced { rec, scale } => format!("hk_tx_clip({},{rec},{scale})", lua_string(tag)),
            Sym::Drawing(d) => lua_string(&clip_tag_of(tag, &d)),
            _ => String::new(),
        })
    }

    fn texture_gate(&mut self, units: &Units) -> Option<Option<String>> {
        let lv = units.loop_node;
        let mode = self.node(lv).mode.clone();
        if mode == "frame" {
            return Some(None);
        }
        let pad = match &self.wire(lv, "padding").constant {
            NodeValue::Number(v) if !self.wired(lv, "padding") => Some(*v),
            _ => None,
        };
        if pad.is_some_and(|p| p > 0.0) {
            return Some(None);
        }
        let kind = match units.unit.as_str() {
            "line" => Some(0),
            "syl" if units.highlights == UNWIRED => Some(1),
            "furi" if units.highlights == UNWIRED => Some(3),
            _ => None,
        };
        let Some(kind) = kind else {
            if mode == "line" && pad.is_some_and(|p| p >= 0.0) {
                return Some(None);
            }
            return self.refuse(
                lv,
                "can leave a character or highlight with no level, which a stock template can't leave out: add padding, or export for karaOK",
            );
        };
        let Some(pad) = pad else {
            return self.refuse(
                lv,
                "takes a padding that is not a constant, which a stock template needs to leave out a unit with no area",
            );
        };
        Some(Some(format!(
            "hk_tx_open({},{kind},orgline,{},{})",
            i32::from(mode == "unit"),
            if kind == 0 { "nil" } else { "syl" },
            lua_number(pad)
        )))
    }

    fn particle_call(
        &mut self,
        i: usize,
        parent: &Context,
        part: i32,
        w: &str,
        ht: &str,
    ) -> String {
        let area = i32::from(self.node(i).mode == "ellipse");
        let scope_name = self.node(i).text.clone();
        let args = self.seed_args(i, &scope_name, parent);
        format!("hk_particle({args},j,{area},{w},{ht},{part})")
    }

    fn input(&mut self, i: usize, port: &str, ctx: &Context) -> Option<Sym> {
        let inp = self.wire(i, port);
        if inp.node != UNWIRED {
            return self.output(inp.node, inp.port, ctx);
        }
        match &inp.constant {
            NodeValue::Point(p) => Some(Sym::Point(PointSym {
                x: Scalar::constant(NodeValue::Number(p.x)),
                y: Scalar::constant(NodeValue::Number(p.y)),
            })),
            NodeValue::Tags(t) => Some(Sym::Tags(t.clone())),
            NodeValue::Drawing(d) => Some(Sym::Drawing(d.clone())),
            other => Some(Sym::Scalar(Scalar::constant(other.clone()))),
        }
    }

    fn get_scalar(&mut self, i: usize, port: &str, ctx: &Context) -> Option<Scalar> {
        match self.input(i, port, ctx)? {
            Sym::Scalar(s) => Some(s),
            _ => self.refuse(
                i,
                format!("reads {port} of a type the template can't write"),
            ),
        }
    }

    fn get_point(&mut self, i: usize, port: &str, ctx: &Context) -> Option<PointSym> {
        match self.input(i, port, ctx)? {
            Sym::Point(p) => Some(p),
            _ => self.refuse(
                i,
                format!("reads {port} of a type the template can't write"),
            ),
        }
    }

    fn get_tags(&mut self, i: usize, port: &str, ctx: &Context) -> Option<NodeTags> {
        match self.input(i, port, ctx)? {
            Sym::Tags(t) => Some(t),
            _ => self.refuse(
                i,
                format!("reads {port} of a type the template can't write"),
            ),
        }
    }

    fn text(
        &mut self,
        i: usize,
        s: &Scalar,
        port_type: PortType,
        tag_name: Option<&str>,
        precision: TagPrecision,
    ) -> Option<String> {
        if let Some(c) = &s.constant {
            return match c {
                NodeValue::Number(v) => {
                    if port_type == PortType::Alpha {
                        Some(format_tag_alpha(*v))
                    } else if let Some(tag) = tag_name {
                        Some(format_tag_value(tag, *v, precision))
                    } else if port_type == PortType::Time {
                        Some(format_tag_int(*v))
                    } else {
                        Some(number_text(*v))
                    }
                }
                NodeValue::Colour(col) => Some(format_tag_colour(*col)),
                NodeValue::Text(t) => {
                    if !template_safe(t) {
                        self.refuse(i, "writes a ! or $, which the templater reads as code")
                    } else {
                        Some(t.clone())
                    }
                }
                _ => self.refuse(i, "writes a value the template can't hold"),
            };
        }
        let target_decimals = if port_type == PortType::Time {
            Some(0)
        } else if port_type == PortType::Number {
            tag_name.map(|tag| resolve_tag_decimals(tag, precision))
        } else {
            None
        };
        if s.var && port_type != PortType::Alpha {
            if let Some(d) = target_decimals
                && !s.max_decimals.is_some_and(|md| md <= d)
            {
                return Some(format_lua_tag_expr(&s.lua, d));
            }
            return Some(s.lua.clone());
        }
        if port_type == PortType::Alpha {
            return Some(format!(
                "!string.format(\"&H%02X&\", math.max(0, math.min(255, math.floor({} + 0.5))))!",
                operand(s)
            ));
        }
        if let Some(d) = target_decimals
            && !s.max_decimals.is_some_and(|md| md <= d)
        {
            return Some(format_lua_tag_expr(&s.lua, d));
        }
        Some(format!("!{}!", s.lua))
    }

    fn text_of(
        &mut self,
        i: usize,
        port: &str,
        port_type: PortType,
        ctx: &Context,
        tag_name: Option<&str>,
        precision: TagPrecision,
    ) -> Option<String> {
        let s = self.get_scalar(i, port, ctx)?;
        self.text(i, &s, port_type, tag_name, precision)
    }

    fn point_text(
        &mut self,
        i: usize,
        port: &str,
        ctx: &Context,
        tag_name: Option<&str>,
        precision: TagPrecision,
    ) -> Option<String> {
        let p = self.get_point(i, port, ctx)?;
        let x = self.text(i, &p.x, PortType::Number, tag_name, precision)?;
        let y = self.text(i, &p.y, PortType::Number, tag_name, precision)?;
        Some(format!("{x},{y}"))
    }

    fn output(&mut self, i: usize, port: usize, ctx: &Context) -> Option<Sym> {
        let n = self.node(i);
        let name = n.ports.outputs[port].name.as_str();
        match n.kind {
            Kind::Repeat => {
                if ctx.in_build {
                    if !ctx.active_loops.contains(&i) {
                        return self.refuse(i, "is read outside its units");
                    }
                    return match name {
                        "j" => Some(Sym::Scalar(Scalar::lua(format!("e.lm[{i}].idx")))),
                        "count" => Some(Sym::Scalar(Scalar::lua(format!("e.lm[{i}].cnt")))),
                        _ => self.refuse(i, "gives its units only to an Emit"),
                    };
                }
                if i != ctx.loop_node {
                    return self.refuse(i, "is read outside its units");
                }
                match name {
                    "j" => Some(Sym::Scalar(Scalar::lua_with_decimals(
                        "j".to_owned(),
                        Some(0),
                    ))),
                    "count" => Some(Sym::Scalar(Scalar::lua_with_decimals(
                        "maxj".to_owned(),
                        Some(0),
                    ))),
                    _ => self.refuse(i, "gives its units only to an Emit"),
                }
            }
            Kind::Particles => {
                if ctx.in_build {
                    if !ctx.active_loops.contains(&i) {
                        return self.refuse(i, "is read outside its units");
                    }
                    let lm = format!("e.lm[{i}]");
                    return match name {
                        "index" => Some(Sym::Scalar(Scalar::lua(format!("{lm}.idx")))),
                        "count" => Some(Sym::Scalar(Scalar::lua(format!("{lm}.cnt")))),
                        "random" => Some(Sym::Scalar(Scalar::lua(format!("{lm}.rnd")))),
                        "offset" => Some(Sym::Point(PointSym {
                            x: Scalar::lua(format!("{lm}.ox")),
                            y: Scalar::lua(format!("{lm}.oy")),
                        })),
                        "position" => Some(Sym::Point(PointSym {
                            x: Scalar::lua(format!("(e.u.x + {lm}.ox)")),
                            y: Scalar::lua(format!("(e.u.y + {lm}.oy)")),
                        })),
                        _ => self.refuse(i, "gives its units only to an Emit"),
                    };
                }
                if i != ctx.loop_node {
                    return self.refuse(i, "is read outside its units");
                }
                if name == "index" {
                    return Some(Sym::Scalar(Scalar::lua("j".to_owned())));
                }
                if name == "count" {
                    return Some(Sym::Scalar(Scalar::lua("maxj".to_owned())));
                }
                let parent = Context {
                    scope: ctx.scope,
                    unit_kind: ctx.unit_kind,
                    highlights: ctx.highlights,
                    loop_node: UNWIRED,
                    ..Context::default()
                };
                if name == "random" {
                    let call = self.particle_call(i, &parent, 3, "0", "0");
                    return Some(Sym::Scalar(Scalar::lua(call)));
                }
                if name == "offset" || name == "position" {
                    let w = self.get_scalar(i, "width", &parent)?;
                    let ht = self.get_scalar(i, "height", &parent)?;
                    let ws = operand(&w);
                    let hs = operand(&ht);
                    let ox = Scalar::lua(self.particle_call(i, &parent, 1, &ws, &hs));
                    let oy = Scalar::lua(self.particle_call(i, &parent, 2, &ws, &hs));
                    if name == "position" {
                        return Some(Sym::Point(PointSym {
                            x: Scalar::lua(format!(
                                "({} + {})",
                                operand(&Scalar::variable("x", self.kara_ok)),
                                ox.lua
                            )),
                            y: Scalar::lua(format!(
                                "({} + {})",
                                operand(&Scalar::variable("y", self.kara_ok)),
                                oy.lua
                            )),
                        }));
                    }
                    return Some(Sym::Point(PointSym { x: ox, y: oy }));
                }
                self.refuse(i, "gives its units only to an Emit")
            }
            Kind::Info => self.info(i, name, ctx),
            Kind::SourceTags => self.refuse(
                i,
                "Keeping the source Line's tags has no template form: the templater doesn't read them back.",
            ),
            Kind::Number | Kind::Text | Kind::Colour => Some(Sym::Scalar(Scalar::constant(
                constant_of(
                    &node_field(&n.graph, "value"),
                    n.ports.outputs[0].port_type,
                ),
            ))),
            Kind::Point => {
                let x = self.get_scalar(i, "x", ctx)?;
                let y = self.get_scalar(i, "y", ctx)?;
                Some(Sym::Point(PointSym { x, y }))
            }
            Kind::Choose => self.choose(i, ctx),
            Kind::Calculate => self.calculate(i, ctx),
            Kind::Compare => {
                if ctx.in_build {
                    let a = self.get_scalar(i, "a", ctx)?;
                    let b = self.get_scalar(i, "b", ctx)?;
                    let sym = match n.mode.as_str() {
                        "less" => "<",
                        "less_or_equal" => "<=",
                        "equal" => "==",
                        "not_equal" => "~=",
                        "greater_or_equal" => ">=",
                        _ => ">",
                    };
                    return Some(Sym::Scalar(Scalar::lua(format!(
                        "({} {sym} {})",
                        operand(&a),
                        operand(&b)
                    ))));
                }
                self.refuse(i, "has no template form")
            }
            Kind::Stagger => self.stagger(i, ctx),
            Kind::Progress => self.progress(i, ctx),
            Kind::Random => {
                let lo = self.get_scalar(i, "min", ctx)?;
                let hi = self.get_scalar(i, "max", ctx)?;
                let step = self.get_scalar(i, "step", ctx)?;
                if ctx.in_build {
                    let mode = n.mode.clone();
                    let args = self.build_seed_args(i, &mode, ctx);
                    return Some(Sym::Scalar(Scalar::lua(format!(
                        "hk_rand_e({args},e,{},{},{})",
                        operand(&lo),
                        operand(&hi),
                        operand(&step)
                    ))));
                }
                let mode = n.mode.clone();
                let args = self.seed_args(i, &mode, ctx);
                Some(Sym::Scalar(Scalar::lua(format!(
                    "hk_rand({args},{},{},{})",
                    operand(&lo),
                    operand(&hi),
                    operand(&step)
                ))))
            }
            Kind::Tag => self.tag(i, ctx),
            Kind::Tags => self.tags(i, ctx),
            Kind::Move => self.move_tag(i, ctx),
            Kind::Fade => {
                let prec = n.precision;
                let fade_in = self.text_of(i, "fade_in", PortType::Time, ctx, Some("fad"), prec)?;
                let fade_out =
                    self.text_of(i, "fade_out", PortType::Time, ctx, Some("fad"), prec)?;
                let before = self.get_tags(i, "before", ctx)?;
                Some(Sym::Tags(NodeTags {
                    text: format!("{}\\fad({fade_in},{fade_out})", before.text),
                }))
            }
            Kind::Transform => self.transform(i, ctx),
            Kind::Shape => {
                if !ctx.in_build && !template_safe(&n.text) {
                    return self.refuse(i, "writes a ! or $, which the templater reads as code");
                }
                Some(Sym::Drawing(NodeDrawing {
                    commands: n.text.clone(),
                    scale: n.number as i32,
                }))
            }
            Kind::ForEach => {
                if ctx.in_build && (port == 1 || port == 2) {
                    return Some(Sym::Scalar(Scalar::lua(
                        if port == 1 { "e.idx" } else { "e.cnt" }.to_owned(),
                    )));
                }
                self.refuse(
                    i,
                    "gives a unit's place among the units, which has no templater variable",
                )
            }
            Kind::ClipGradient | Kind::Array => self.refuse(i, units_refusal(n.kind)),
            Kind::TextureLevels => self.level_output(i, name, ctx),
            Kind::TextureSample => {
                let texture = self.texture_expr(i, ctx)?;
                let at = self.get_point(i, "point", ctx)?;
                Some(Sym::Scalar(Scalar::lua(format!(
                    "hk_tx_sample({texture},{},{})",
                    operand(&at.x),
                    operand(&at.y)
                ))))
            }
            Kind::Trace => self.trace_call(i, ctx),
            Kind::TextureNoise
            | Kind::TexturePattern
            | Kind::TextureCells
            | Kind::TextureMix
            | Kind::TextureAdjust => self.refuse(
                i,
                "gives a texture only to Texture levels, Sample texture, Mix, Adjust or Trace",
            ),
            Kind::Build => {
                if ctx.in_build && (name == "piece_start" || name == "piece_end") {
                    if i != ctx.build_node {
                        return self.refuse(i, "was read outside its units");
                    }
                    return Some(Sym::Scalar(Scalar::lua(
                        if name == "piece_start" { "e.ps" } else { "e.pe" }.to_owned(),
                    )));
                }
                self.refuse(i, units_refusal(n.kind))
            }
            Kind::Highlights => {
                if ctx.in_build {
                    if !ctx.active_loops.contains(&i) {
                        return self.refuse(i, "is read outside its units");
                    }
                    let lm = format!("e.lm[{i}]");
                    return match name {
                        "index" => Some(Sym::Scalar(Scalar::lua(format!("{lm}.idx")))),
                        "count" => Some(Sym::Scalar(Scalar::lua(format!("{lm}.cnt")))),
                        "start" => Some(Sym::Scalar(Scalar::lua(format!("{lm}.s")))),
                        "end" => Some(Sym::Scalar(Scalar::lua(format!("{lm}.e")))),
                        "progress" => Some(Sym::Scalar(Scalar::lua(format!("{lm}.p")))),
                        _ => self.refuse(
                            i,
                            "gives a highlight's place among the highlights, which has no templater variable",
                        ),
                    };
                }
                self.refuse(
                    i,
                    "gives a highlight's place among the highlights, which has no templater variable",
                )
            }
            Kind::Retime => {
                if ctx.in_build {
                    let a = self.get_scalar(i, "start_offset", ctx)?;
                    let b = self.get_scalar(i, "end_offset", ctx)?;
                    return Some(Sym::Scalar(Scalar::lua(format!(
                        "hk_ret({},ol,e.u,{},{},{})",
                        lua_string(&n.mode),
                        operand(&a),
                        operand(&b),
                        if port == 0 { 1 } else { 2 }
                    ))));
                }
                self.refuse(i, "gives times only to an Emit's start and end")
            }
            Kind::Join => self.refuse(i, "gives text only to the Emit of its Line"),
            Kind::Lua => self.refuse(i, "runs in HikariSub's Lua helper, not in the templater"),
            Kind::AudioPeaks => self.refuse(i, "reads the audio, which the templater can't"),
            Kind::TextShape => {
                self.refuse(i, "draws text with HikariSub's fonts, which the templater can't")
            }
            Kind::CombineShapes => {
                self.refuse(i, "combines drawings, which the templater can't")
            }
            _ => self.refuse(i, "has no template form"),
        }
    }

    fn info(&mut self, i: usize, port: &str, ctx: &Context) -> Option<Sym> {
        if ctx.in_build {
            if port == "position" {
                return Some(Sym::Point(PointSym {
                    x: Scalar::lua("e.u.x".to_owned()),
                    y: Scalar::lua("e.u.y".to_owned()),
                }));
            }
            if port == "end" {
                return Some(Sym::Scalar(Scalar::lua("e.u[\"end\"]".to_owned())));
            }
            return Some(Sym::Scalar(Scalar::lua(format!("e.u.{port}"))));
        }
        if self.kara_ok && self.unit == "char" && port == "i" {
            return Some(Sym::Scalar(Scalar::lua("syll.i".to_owned())));
        }
        let var = match port {
            "i" => Some("i"),
            "n" => Some("syln"),
            "start" => Some("start"),
            "end" => Some("end"),
            "duration" => Some("dur"),
            "kdur" => Some("kdur"),
            "mid" => Some("mid"),
            "left" => Some("left"),
            "center" => Some("center"),
            "right" => Some("right"),
            "width" => Some("width"),
            "top" => Some("top"),
            "middle" => Some("middle"),
            "bottom" => Some("bottom"),
            "height" => Some("height"),
            "x" => Some("x"),
            "y" => Some("y"),
            "layer" => Some("layer"),
            "line_index" => Some("li"),
            "line_start" => Some("lstart"),
            "line_end" => Some("lend"),
            "line_duration" => Some("ldur"),
            "line_left" => Some("lleft"),
            "line_center" => Some("lcenter"),
            "line_right" => Some("lright"),
            "line_width" => Some("lwidth"),
            "line_top" => Some("ltop"),
            "line_middle" => Some("lmiddle"),
            "line_bottom" => Some("lbottom"),
            "line_height" => Some("lheight"),
            _ => None,
        };
        if let Some(v) = var {
            return Some(Sym::Scalar(Scalar::variable(v, self.kara_ok)));
        }
        let style = match port {
            "style_fontsize" => Some(("fontsize", Some(2))),
            "style_scale_x" => Some(("scale_x", Some(2))),
            "style_scale_y" => Some(("scale_y", Some(2))),
            "style_spacing" => Some(("spacing", Some(2))),
            "style_angle" => Some(("angle", Some(2))),
            "style_outline" => Some(("outline", Some(2))),
            "style_shadow" => Some(("shadow", Some(2))),
            "style_alignment" => Some(("align", Some(0))),
            _ => None,
        };
        if let Some((s, md)) = style {
            return Some(Sym::Scalar(Scalar::lua_with_decimals(
                format!("orgline.styleref.{s}"),
                md,
            )));
        }
        if port == "text" {
            return Some(Sym::Scalar(Scalar::lua(
                if ctx.scope == Scope::Line {
                    "orgline.text_stripped"
                } else {
                    "syl.text_stripped"
                }
                .to_owned(),
            )));
        }
        if port == "position" {
            return Some(Sym::Point(PointSym {
                x: Scalar::variable("x", self.kara_ok),
                y: Scalar::variable("y", self.kara_ok),
            }));
        }
        self.refuse(i, format!("gives {port}, which has no templater variable"))
    }

    fn choose(&mut self, i: usize, ctx: &Context) -> Option<Sym> {
        let n = self.node(i);
        let index = self.get_scalar(i, "index", ctx)?;
        if n.list.is_empty() {
            return self.refuse(i, "has no values");
        }
        let count = n.list.len() as i64;
        if let Some(k) = index.constant_number() {
            if !k.is_finite() {
                return self.refuse(i, "has no value at that place");
            }
            let at = (k.floor() as i64) - 1;
            let idx = at.rem_euclid(count) as usize;
            return Some(Sym::Scalar(Scalar::constant(n.list[idx].clone())));
        }
        let mut table = "({".to_owned();
        for (k, v) in n.list.iter().enumerate() {
            if k > 0 {
                table.push_str(", ");
            }
            table.push_str(&operand(&Scalar::constant(v.clone())));
        }
        Some(Sym::Scalar(Scalar::lua(format!(
            "{table}}})[(math.floor({}) - 1) % {count} + 1]",
            operand(&index)
        ))))
    }

    fn calculate(&mut self, i: usize, ctx: &Context) -> Option<Sym> {
        let n = self.node(i);
        let op = math_ops::operation(&n.mode)?;
        let mut constants = Operands {
            ease: &n.text,
            ..Default::default()
        };
        let mut lua = LuaOperands {
            ease: &n.text,
            ..Default::default()
        };
        let mut all_const = true;
        let mut a_dec = None;
        let mut b_dec = None;
        let mut take = |s: &Scalar, value: &mut f64, text: &mut String| {
            let c = s.constant_number();
            all_const = all_const && c.is_some();
            *value = c.unwrap_or(0.0);
            *text = operand(s);
        };
        for inp in op.inputs {
            if math_ops::is_point_input(inp.port) {
                let p = self.get_point(i, inp.port, ctx)?;
                let (pt_val, pt_lua): (&mut MathPoint, &mut LuaPoint) = if inp.port == "p" {
                    (&mut constants.p, &mut lua.p)
                } else {
                    (&mut constants.q, &mut lua.q)
                };
                take(&p.x, &mut pt_val.x, &mut pt_lua.x);
                take(&p.y, &mut pt_val.y, &mut pt_lua.y);
            } else {
                let s = self.get_scalar(i, inp.port, ctx)?;
                if inp.port == "a" {
                    a_dec = s.max_decimals;
                } else if inp.port == "b" {
                    b_dec = s.max_decimals;
                }
                let (num_val, num_lua): (&mut f64, &mut String) = match inp.port {
                    "a" => (&mut constants.a, &mut lua.a),
                    "b" => (&mut constants.b, &mut lua.b),
                    "c" => (&mut constants.c, &mut lua.c),
                    "d" => (&mut constants.d, &mut lua.d),
                    _ => (&mut constants.e, &mut lua.e),
                };
                take(&s, num_val, num_lua);
            }
        }
        if all_const {
            return Some(Sym::Scalar(Scalar::constant(NodeValue::Number(
                math_ops::calculated(&n.mode, &constants).value,
            ))));
        }
        let max_decimals = match n.mode.as_str() {
            "floor" | "ceil" | "round" | "sign" => Some(0),
            "add" | "subtract" | "modulo" | "min" | "max" => {
                a_dec.zip(b_dec).map(|(x, y)| x.max(y))
            }
            "multiply" => a_dec.zip(b_dec).map(|(x, y)| x.saturating_add(y)),
            "abs" | "negate" => a_dec,
            _ => None,
        };
        Some(Sym::Scalar(Scalar::lua_with_decimals(
            math_ops::lua_of(&n.mode, &lua),
            max_decimals,
        )))
    }

    fn stagger(&mut self, i: usize, ctx: &Context) -> Option<Sym> {
        let index = self.get_scalar(i, "index", ctx)?;
        let count = self.get_scalar(i, "count", ctx)?;
        let step = self.get_scalar(i, "step", ctx)?;
        let x = operand(&index);
        let n = operand(&count);
        let s = operand(&step);
        let code = match self.node(i).mode.as_str() {
            "end" => format!("(({n} - {x}) * {s})"),
            "centre" => format!("(math.abs({x} - ({n} + 1) / 2) * {s})"),
            _ => format!("(({x} - 1) * {s})"),
        };
        Some(Sym::Scalar(Scalar::lua(code)))
    }

    fn progress(&mut self, i: usize, ctx: &Context) -> Option<Sym> {
        let index = self.get_scalar(i, "index", ctx)?;
        let count = self.get_scalar(i, "count", ctx)?;
        let ease = self.node(i).mode.as_str();
        if let (Some(x), Some(n)) = (index.constant_number(), count.constant_number()) {
            let t = if n > 1.0 { (x - 1.0) / (n - 1.0) } else { 0.0 };
            return Some(Sym::Scalar(Scalar::constant(NodeValue::Number(
                math_ops::eased(t, ease),
            ))));
        }
        let curve = match ease {
            "in" => "t * t",
            "out" => "1 - (1 - t) * (1 - t)",
            "in_out" => "(t < 0.5 and 2 * t * t or 1 - 2 * (1 - t) * (1 - t))",
            _ => "t",
        };
        Some(Sym::Scalar(Scalar::lua(format!(
            "(function(i, n) local t = n > 1 and (i - 1) / (n - 1) or 0; t = math.max(0, math.min(1, t)); return {curve} end)({}, {})",
            operand(&index),
            operand(&count)
        ))))
    }

    fn tag(&mut self, i: usize, ctx: &Context) -> Option<Sym> {
        let n = self.node(i);
        let tag = n.mode.as_str();
        let prec = n.precision;
        let before = self.get_tags(i, "before", ctx)?;
        let arg = if tag == "raw" {
            self.text_of(i, "text", PortType::Text, ctx, None, prec)?
        } else if tag == "fn" || tag == "r" {
            let t = self.text_of(i, "text", PortType::Text, ctx, None, prec)?;
            format!("\\{tag}{t}")
        } else if tag == "pos" || tag == "org" {
            let p = self.point_text(i, "point", ctx, Some(tag), prec)?;
            format!("\\{tag}({p})")
        } else if (tag == "clip" || tag == "iclip")
            && (self.wired(i, "drawing") || !n.text.is_empty())
        {
            if self.wired(i, "drawing") {
                self.clip_from(i, "drawing", tag, ctx)?
            } else if !template_safe(&n.text) {
                return self.refuse(i, "writes a ! or $, which the templater reads as code");
            } else {
                clip_tag_of(
                    tag,
                    &NodeDrawing {
                        commands: n.text.clone(),
                        scale: 1,
                    },
                )
            }
        } else if tag == "clip" || tag == "iclip" {
            let a = self.point_text(i, "point", ctx, Some(tag), prec)?;
            let b = self.point_text(i, "point2", ctx, Some(tag), prec)?;
            format!("\\{tag}({a},{b})")
        } else if tag == "fade" {
            let mut args = String::new();
            for (k, v) in n.list.iter().enumerate() {
                if k > 0 {
                    args.push(',');
                }
                if let NodeValue::Number(num) = v {
                    args.push_str(&format_tag_int(*num));
                }
            }
            format!("\\fade({args})")
        } else if tag == "c" || (tag.len() == 2 && tag.ends_with('c')) {
            let c = self.text_of(i, "colour", PortType::Colour, ctx, Some(tag), prec)?;
            format!("\\{tag}{c}")
        } else if tag == "alpha" || (tag.len() == 2 && tag.ends_with('a')) {
            let a = self.text_of(i, "alpha", PortType::Alpha, ctx, Some(tag), prec)?;
            format!("\\{tag}{a}")
        } else {
            let v = self.text_of(i, "value", PortType::Number, ctx, Some(tag), prec)?;
            format!("\\{tag}{v}")
        };
        Some(Sym::Tags(NodeTags {
            text: format!("{}{arg}", before.text),
        }))
    }

    fn tags(&mut self, i: usize, ctx: &Context) -> Option<Sym> {
        let n = self.node(i);
        let prec = n.precision;
        let before = self.get_tags(i, "before", ctx)?;
        let mut out = before.text;
        for row in &n.tag_rows {
            let Some(spec) = node_tag_spec(&row.tag) else {
                return self.refuse(i, "holds an unknown tag");
            };
            let from_port = row.input && self.wired(i, &row.tag);
            let part = match spec.kind {
                TagValueKind::Raw => {
                    if from_port {
                        self.text_of(i, &row.tag, PortType::Text, ctx, None, prec)?
                    } else {
                        let s = row.value.as_str().unwrap_or("");
                        if !template_safe(s) {
                            return self
                                .refuse(i, "writes a ! or $, which the templater reads as code");
                        }
                        s.to_owned()
                    }
                }
                TagValueKind::Font | TagValueKind::Style => {
                    if from_port {
                        let t = self.text_of(i, &row.tag, PortType::Text, ctx, None, prec)?;
                        format!("\\{}{t}", row.tag)
                    } else {
                        let s = row.value.as_str().unwrap_or("");
                        if !template_safe(s) {
                            return self
                                .refuse(i, "writes a ! or $, which the templater reads as code");
                        }
                        format!("\\{}{s}", row.tag)
                    }
                }
                TagValueKind::Point => {
                    if from_port {
                        let p = self.point_text(i, &row.tag, ctx, Some(&row.tag), prec)?;
                        format!("\\{}({p})", row.tag)
                    } else {
                        let a = row.value.as_array().map(Vec::as_slice).unwrap_or(&[]);
                        let x = a.first().and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let y = a.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0);
                        format!(
                            "\\{}({},{})",
                            row.tag,
                            format_tag_value(&row.tag, x, prec),
                            format_tag_value(&row.tag, y, prec)
                        )
                    }
                }
                TagValueKind::Clip => {
                    if from_port {
                        self.clip_from(i, &row.tag, &row.tag, ctx)?
                    } else if let Some(s) = row.value.as_str() {
                        if !template_safe(s) {
                            return self
                                .refuse(i, "writes a ! or $, which the templater reads as code");
                        }
                        clip_tag_of(
                            &row.tag,
                            &NodeDrawing {
                                commands: s.to_owned(),
                                scale: 1,
                            },
                        )
                    } else {
                        let a = row.value.as_array().map(Vec::as_slice).unwrap_or(&[]);
                        let n0 = a.first().and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let n1 = a.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let n2 = a.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let n3 = a.get(3).and_then(|v| v.as_f64()).unwrap_or(0.0);
                        format!(
                            "\\{}({},{},{},{})",
                            row.tag,
                            format_tag_value(&row.tag, n0, prec),
                            format_tag_value(&row.tag, n1, prec),
                            format_tag_value(&row.tag, n2, prec),
                            format_tag_value(&row.tag, n3, prec)
                        )
                    }
                }
                TagValueKind::Fade7 => {
                    if from_port {
                        let t = self.text_of(i, &row.tag, PortType::Text, ctx, None, prec)?;
                        format!("\\fade({t})")
                    } else {
                        let a = row.value.as_array().map(Vec::as_slice).unwrap_or(&[]);
                        let mut args = String::new();
                        for (k, v) in a.iter().enumerate() {
                            if k > 0 {
                                args.push(',');
                            }
                            args.push_str(&format_tag_int(v.as_f64().unwrap_or(0.0)));
                        }
                        format!("\\fade({args})")
                    }
                }
                TagValueKind::Colour => {
                    if from_port {
                        let c =
                            self.text_of(i, &row.tag, PortType::Colour, ctx, Some(&row.tag), prec)?;
                        format!("\\{}{c}", row.tag)
                    } else {
                        format!("\\{}{}", row.tag, format_tag_colour(colour_of(&row.value)))
                    }
                }
                TagValueKind::Alpha => {
                    if from_port {
                        let a =
                            self.text_of(i, &row.tag, PortType::Alpha, ctx, Some(&row.tag), prec)?;
                        format!("\\{}{a}", row.tag)
                    } else {
                        format!(
                            "\\{}{}",
                            row.tag,
                            format_tag_alpha(row.value.as_f64().unwrap_or(0.0))
                        )
                    }
                }
                TagValueKind::Number | TagValueKind::Integer => {
                    if from_port {
                        let v =
                            self.text_of(i, &row.tag, PortType::Number, ctx, Some(&row.tag), prec)?;
                        format!("\\{}{v}", row.tag)
                    } else {
                        format!(
                            "\\{}{}",
                            row.tag,
                            format_tag_value(&row.tag, row.value.as_f64().unwrap_or(0.0), prec)
                        )
                    }
                }
            };
            out.push_str(&part);
        }
        Some(Sym::Tags(NodeTags { text: out }))
    }

    fn move_tag(&mut self, i: usize, ctx: &Context) -> Option<Sym> {
        let n = self.node(i);
        let prec = n.precision;
        if n.mode == "pieces" {
            return self.refuse(i, "moves pieces only inside a Build");
        }
        let before = self.get_tags(i, "before", ctx)?;
        let (from, to) = if n.relative {
            let a = self.get_point(i, "from", ctx)?;
            let b = self.get_point(i, "to", ctx)?;
            let rot = self.get_scalar(i, "rotation", ctx)?;
            let sc = self.get_scalar(i, "scale", ctx)?;
            let place = |p: &PointSym| -> String {
                if let (Some(ox), Some(oy), Some(r), Some(s)) = (
                    p.x.constant_number(),
                    p.y.constant_number(),
                    rot.constant_number(),
                    sc.constant_number(),
                ) {
                    let rad = r * PI / 180.0;
                    let c = rad.exact_cos();
                    let sn = rad.exact_sin();
                    let k = s / 100.0;
                    let dx = to_thousandths((ox * c + oy * sn) * k);
                    let dy = to_thousandths((-ox * sn + oy * c) * k);
                    let axis = |var: &str, d: f64| -> String {
                        if d == 0.0 {
                            var.to_owned()
                        } else if d < 0.0 {
                            format!("!{var} - {}!", format_tag_value("move", -d, prec))
                        } else {
                            format!("!{var} + {}!", format_tag_value("move", d, prec))
                        }
                    };
                    return format!("{},{}", axis("$x", dx), axis("$y", dy));
                }
                let px = operand(&p.x);
                let py = operand(&p.y);
                let pr = operand(&rot);
                let ps = operand(&sc);
                let expr = |var: &str, formula: &str| {
                    format!(
                        "!{var} + (function(ox, oy, r, s) local rad = r * math.pi / 180; return math.floor((({formula}) * (s / 100)) * 1000 + 0.5) / 1000 end)({px}, {py}, {pr}, {ps})!"
                    )
                };
                format!(
                    "{},{}",
                    expr("$x", "ox * math.cos(rad) + oy * math.sin(rad)"),
                    expr("$y", "-ox * math.sin(rad) + oy * math.cos(rad)")
                )
            };
            (place(&a), place(&b))
        } else {
            let from = self.point_text(i, "from", ctx, Some("move"), prec)?;
            let to = self.point_text(i, "to", ctx, Some("move"), prec)?;
            (from, to)
        };
        let mut out = format!("{}\\move({from},{to}", before.text);
        if n.flag {
            let t1 = self.text_of(i, "t1", PortType::Time, ctx, None, prec)?;
            let t2 = self.text_of(i, "t2", PortType::Time, ctx, None, prec)?;
            out.push_str(&format!(",{t1},{t2}"));
        }
        out.push(')');
        Some(Sym::Tags(NodeTags { text: out }))
    }

    fn transform(&mut self, i: usize, ctx: &Context) -> Option<Sym> {
        let n = self.node(i);
        let prec = n.precision;
        let before = self.get_tags(i, "before", ctx)?;
        let tags = self.get_tags(i, "tags", ctx)?;
        let accel = self.get_scalar(i, "accel", ctx)?;
        let mut out = format!("{}\\t(", before.text);
        if n.flag {
            let t1 = self.text_of(i, "t1", PortType::Time, ctx, None, prec)?;
            let t2 = self.text_of(i, "t2", PortType::Time, ctx, None, prec)?;
            out.push_str(&format!("{t1},{t2},"));
        }
        let Some(a) = accel.constant_number() else {
            return self.refuse(i, "takes an acceleration that is not a constant");
        };
        if a != 1.0 {
            out.push_str(&format_tag_number(a, resolve_tag_decimals("t", prec)));
            out.push(',');
        }
        out.push_str(&tags.text);
        out.push(')');
        Some(Sym::Tags(NodeTags { text: out }))
    }

    fn units_of(&mut self, emit: usize) -> Option<Units> {
        let mut at = self.wire(emit, "units").node;
        if at == UNWIRED {
            return self.refuse(emit, "has no units");
        }
        let mut loop_node = UNWIRED;
        let mut count = 1i32;
        if self.node(at).kind == Kind::TextureLevels {
            loop_node = at;
            count = self.node(at).trace.map_or(1, |t| t.levels as i32);
            at = self.wire(at, "units").node;
            if at == UNWIRED {
                return self.refuse(loop_node, "has no units");
            }
        } else if matches!(self.node(at).kind, Kind::Repeat | Kind::Particles) {
            let is_particles = self.node(at).kind == Kind::Particles;
            let cnt = self
                .get_scalar(at, "count", &Context::default())
                .and_then(|s| s.constant_number());
            let Some(c) = cnt else {
                return self.refuse(
                    at,
                    if is_particles {
                        "places a number of particles that is not a constant whole number above 0"
                    } else {
                        "repeats a number of times that is not a constant whole number above 0"
                    },
                );
            };
            if c < 1.0 || c != c.floor() || c > f64::from(i32::MAX) {
                return self.refuse(
                    at,
                    if is_particles {
                        "places a number of particles that is not a constant whole number above 0"
                    } else {
                        "repeats a number of times that is not a constant whole number above 0"
                    },
                );
            }
            loop_node = at;
            count = c as i32;
            at = self.wire(at, "units").node;
            if at == UNWIRED {
                return self.refuse(loop_node, "has no units");
            }
        }
        let mut highlights = UNWIRED;
        let mut inline_fx = UNWIRED;
        while matches!(self.node(at).kind, Kind::Highlights | Kind::InlineFx) {
            let is_hl = self.node(at).kind == Kind::Highlights;
            let seen = if is_hl {
                &mut highlights
            } else {
                &mut inline_fx
            };
            if *seen != UNWIRED {
                return self.refuse(
                    at,
                    if is_hl {
                        "gives highlights of highlights, which a template can't"
                    } else {
                        "keeps units by a second inline-fx, which a template can't"
                    },
                );
            }
            *seen = at;
            let prev = at;
            at = self.wire(at, "units").node;
            if at == UNWIRED {
                return self.refuse(prev, "has no units");
            }
        }
        if matches!(
            self.node(at).kind,
            Kind::Repeat | Kind::Particles | Kind::TextureLevels
        ) && (highlights != UNWIRED || inline_fx != UNWIRED)
        {
            return self.refuse(
                at,
                match self.node(at).kind {
                    Kind::Particles => {
                        "places particles before the highlights or inline-fx after it, which a template can't"
                    }
                    Kind::TextureLevels => {
                        "traces a texture before the highlights or inline-fx after it, which a template can't"
                    }
                    _ => "repeats before the highlights or inline-fx after it, which a template can't",
                },
            );
        }
        if self.node(at).kind != Kind::ForEach {
            return self.refuse(at, units_refusal(self.node(at).kind));
        }
        let for_each = at;
        let unit = self.node(at).mode.clone();
        let skip_blank = self.node(at).flag;
        if self.node(at).keep_tags {
            return self.refuse(
                at,
                "Keeping the source Line's tags has no template form: the templater doesn't read them back.",
            );
        }
        if unit == "line" && highlights != UNWIRED {
            return self.refuse(
                highlights,
                "gives a Line's highlights, which a line template can't",
            );
        }
        if unit == "line" && inline_fx != UNWIRED {
            return self.refuse(
                inline_fx,
                "keeps Lines by inline-fx, which a line template can't",
            );
        }
        let mut multi = false;
        if highlights != UNWIRED {
            if self.node(highlights).flag != skip_blank {
                return self.refuse(
                    highlights,
                    "leaves out blank highlights only when its For each leaves out blank units, as a template's noblank does both",
                );
            }
            multi = true;
        }
        let mut fx = None;
        if inline_fx != UNWIRED {
            let name = self.node(inline_fx).text.as_str();
            if name.bytes().any(|b| b.is_ascii_whitespace()) {
                return self.refuse(
                    inline_fx,
                    "keeps an inline-fx with a space in its name, which a template can't name",
                );
            }
            fx = Some(name.to_owned());
        }
        Some(Units {
            for_each,
            unit,
            skip_blank,
            highlights,
            loop_node,
            count,
            multi,
            fx,
        })
    }

    fn retime(&mut self, emit: usize, ctx: &Context) -> Option<String> {
        let start = self.wire(emit, "start");
        let end = self.wire(emit, "end");
        if start.node == UNWIRED && end.node == UNWIRED {
            return Some(String::new());
        }
        if start.node == UNWIRED
            || start.node != end.node
            || self.node(start.node).kind != Kind::Retime
            || start.port != 0
            || end.port != 1
        {
            return self.refuse(
                emit,
                "takes its start and end from something other than one Retime node",
            );
        }
        let r = start.node;
        let mode = self.node(r).mode.clone();
        if ctx.scope == Scope::Line
            && !matches!(mode.as_str(), "line" | "preline" | "postline" | "set")
        {
            return self.refuse(r, "times a Line by a syllable");
        }
        let a = self.get_scalar(r, "start_offset", ctx)?;
        let b = self.get_scalar(r, "end_offset", ctx)?;
        Some(format!(
            "!retime({}, {}, {})!",
            lua_string(&mode),
            operand(&a),
            operand(&b)
        ))
    }

    fn lua_str(
        s: &Scalar,
        port_type: PortType,
        tag_name: Option<&str>,
        precision: TagPrecision,
    ) -> String {
        if let Some(c) = &s.constant {
            return match c {
                NodeValue::Number(v) => {
                    if port_type == PortType::Alpha {
                        lua_string(&format_tag_alpha(*v))
                    } else if let Some(tag) = tag_name {
                        lua_string(&format_tag_value(tag, *v, precision))
                    } else if port_type == PortType::Time {
                        lua_string(&format_tag_int(*v))
                    } else {
                        lua_string(&number_text(*v))
                    }
                }
                NodeValue::Colour(col) => lua_string(&format_tag_colour(*col)),
                NodeValue::Text(t) => lua_string(t),
                NodeValue::Bool(b) => lua_string(if *b { "1" } else { "0" }),
                _ => "\"\"".to_owned(),
            };
        }
        match port_type {
            PortType::Alpha => format!("hk_alpha({})", s.lua),
            PortType::Colour => format!("hk_col_ass({})", s.lua),
            PortType::Text => format!("_G.tostring({})", s.lua),
            PortType::Time => format!("hk_tag_num({}, 0)", s.lua),
            PortType::Number => {
                if let Some(tag) = tag_name {
                    let d = resolve_tag_decimals(tag, precision);
                    format!("hk_tag_num({}, {d})", s.lua)
                } else {
                    format!("hk_num({})", s.lua)
                }
            }
            _ => format!("hk_num({})", s.lua),
        }
    }

    fn lua_text_of(
        &mut self,
        i: usize,
        port: &str,
        port_type: PortType,
        ctx: &Context,
        tag_name: Option<&str>,
        precision: TagPrecision,
    ) -> Option<String> {
        let s = self.get_scalar(i, port, ctx)?;
        Some(Self::lua_str(&s, port_type, tag_name, precision))
    }

    fn lua_point_str(
        &mut self,
        i: usize,
        port: &str,
        ctx: &Context,
        tag_name: Option<&str>,
        precision: TagPrecision,
    ) -> Option<String> {
        let p = self.get_point(i, port, ctx)?;
        Some(format!(
            "{} .. \",\" .. {}",
            Self::lua_str(&p.x, PortType::Number, tag_name, precision),
            Self::lua_str(&p.y, PortType::Number, tag_name, precision)
        ))
    }

    fn lua_tags_of(&mut self, i: usize, port: &str, ctx: &Context) -> Option<String> {
        let inp = self.wire(i, port);
        if inp.node == UNWIRED {
            return match &inp.constant {
                NodeValue::Tags(t) => Some(lua_string(&t.text)),
                _ => Some("\"\"".to_owned()),
            };
        }
        self.lua_tags_node(inp.node, ctx)
    }

    fn lua_tags_node(&mut self, i: usize, ctx: &Context) -> Option<String> {
        let n = self.node(i);
        let prec = n.precision;
        match n.kind {
            Kind::Tag => {
                let t = n.mode.as_str();
                let before = self.lua_tags_of(i, "before", ctx)?;
                let arg = if t == "raw" {
                    self.lua_text_of(i, "text", PortType::Text, ctx, None, prec)?
                } else if t == "fn" || t == "r" {
                    let s = self.lua_text_of(i, "text", PortType::Text, ctx, None, prec)?;
                    lua_cat(lua_string(&format!("\\{t}")), s)
                } else if t == "pos" || t == "org" {
                    let p = self.lua_point_str(i, "point", ctx, Some(t), prec)?;
                    format!("{} .. {p} .. \")\"", lua_string(&format!("\\{t}(")))
                } else if (t == "clip" || t == "iclip")
                    && (self.wired(i, "drawing") || !n.text.is_empty())
                {
                    if self.wired(i, "drawing") {
                        self.lua_clip_from(i, "drawing", t, ctx)?
                    } else {
                        lua_string(&clip_tag_of(
                            t,
                            &NodeDrawing {
                                commands: n.text.clone(),
                                scale: 1,
                            },
                        ))
                    }
                } else if t == "clip" || t == "iclip" {
                    let a = self.lua_point_str(i, "point", ctx, Some(t), prec)?;
                    let b = self.lua_point_str(i, "point2", ctx, Some(t), prec)?;
                    format!(
                        "{} .. {a} .. \",\" .. {b} .. \")\"",
                        lua_string(&format!("\\{t}("))
                    )
                } else if t == "fade" {
                    let mut args = String::new();
                    for (k, v) in n.list.iter().enumerate() {
                        if k > 0 {
                            args.push(',');
                        }
                        if let NodeValue::Number(num) = v {
                            args.push_str(&format_tag_int(*num));
                        }
                    }
                    lua_string(&format!("\\fade({args})"))
                } else if t == "c" || (t.len() == 2 && t.ends_with('c')) {
                    let c = self.lua_text_of(i, "colour", PortType::Colour, ctx, Some(t), prec)?;
                    lua_cat(lua_string(&format!("\\{t}")), c)
                } else if t == "alpha" || (t.len() == 2 && t.ends_with('a')) {
                    let a = self.lua_text_of(i, "alpha", PortType::Alpha, ctx, Some(t), prec)?;
                    lua_cat(lua_string(&format!("\\{t}")), a)
                } else {
                    let v = self.lua_text_of(i, "value", PortType::Number, ctx, Some(t), prec)?;
                    lua_cat(lua_string(&format!("\\{t}")), v)
                };
                Some(lua_cat(before, arg))
            }
            Kind::Tags => {
                let mut out = self.lua_tags_of(i, "before", ctx)?;
                for row in &n.tag_rows {
                    let Some(spec) = node_tag_spec(&row.tag) else {
                        return self.refuse(i, "holds an unknown tag");
                    };
                    let from_port = row.input && self.wired(i, &row.tag);
                    let part = match spec.kind {
                        TagValueKind::Raw => {
                            if from_port {
                                self.lua_text_of(i, &row.tag, PortType::Text, ctx, None, prec)?
                            } else {
                                lua_string(row.value.as_str().unwrap_or(""))
                            }
                        }
                        TagValueKind::Font | TagValueKind::Style => {
                            if from_port {
                                let s =
                                    self.lua_text_of(i, &row.tag, PortType::Text, ctx, None, prec)?;
                                lua_cat(lua_string(&format!("\\{}", row.tag)), s)
                            } else {
                                lua_string(&format!(
                                    "\\{}{}",
                                    row.tag,
                                    row.value.as_str().unwrap_or("")
                                ))
                            }
                        }
                        TagValueKind::Point => {
                            if from_port {
                                let p =
                                    self.lua_point_str(i, &row.tag, ctx, Some(&row.tag), prec)?;
                                format!(
                                    "{} .. {p} .. \")\"",
                                    lua_string(&format!("\\{}(", row.tag))
                                )
                            } else {
                                let a = row.value.as_array().map(Vec::as_slice).unwrap_or(&[]);
                                let x = a.first().and_then(|v| v.as_f64()).unwrap_or(0.0);
                                let y = a.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0);
                                lua_string(&format!(
                                    "\\{}({},{})",
                                    row.tag,
                                    format_tag_value(&row.tag, x, prec),
                                    format_tag_value(&row.tag, y, prec)
                                ))
                            }
                        }
                        TagValueKind::Clip => {
                            if from_port {
                                self.lua_clip_from(i, &row.tag, &row.tag, ctx)?
                            } else if let Some(s) = row.value.as_str() {
                                lua_string(&clip_tag_of(
                                    &row.tag,
                                    &NodeDrawing {
                                        commands: s.to_owned(),
                                        scale: 1,
                                    },
                                ))
                            } else {
                                let a = row.value.as_array().map(Vec::as_slice).unwrap_or(&[]);
                                let n0 = a.first().and_then(|v| v.as_f64()).unwrap_or(0.0);
                                let n1 = a.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0);
                                let n2 = a.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0);
                                let n3 = a.get(3).and_then(|v| v.as_f64()).unwrap_or(0.0);
                                lua_string(&format!(
                                    "\\{}({},{},{},{})",
                                    row.tag,
                                    format_tag_value(&row.tag, n0, prec),
                                    format_tag_value(&row.tag, n1, prec),
                                    format_tag_value(&row.tag, n2, prec),
                                    format_tag_value(&row.tag, n3, prec)
                                ))
                            }
                        }
                        TagValueKind::Fade7 => {
                            if from_port {
                                let s =
                                    self.lua_text_of(i, &row.tag, PortType::Text, ctx, None, prec)?;
                                format!("\"\\\\fade(\" .. {s} .. \")\"")
                            } else {
                                let a = row.value.as_array().map(Vec::as_slice).unwrap_or(&[]);
                                let mut args = String::new();
                                for (k, v) in a.iter().enumerate() {
                                    if k > 0 {
                                        args.push(',');
                                    }
                                    args.push_str(&format_tag_int(v.as_f64().unwrap_or(0.0)));
                                }
                                lua_string(&format!("\\fade({args})"))
                            }
                        }
                        TagValueKind::Colour => {
                            if from_port {
                                let c = self.lua_text_of(
                                    i,
                                    &row.tag,
                                    PortType::Colour,
                                    ctx,
                                    Some(&row.tag),
                                    prec,
                                )?;
                                lua_cat(lua_string(&format!("\\{}", row.tag)), c)
                            } else {
                                lua_string(&format!(
                                    "\\{}{}",
                                    row.tag,
                                    format_tag_colour(colour_of(&row.value))
                                ))
                            }
                        }
                        TagValueKind::Alpha => {
                            if from_port {
                                let a = self.lua_text_of(
                                    i,
                                    &row.tag,
                                    PortType::Alpha,
                                    ctx,
                                    Some(&row.tag),
                                    prec,
                                )?;
                                lua_cat(lua_string(&format!("\\{}", row.tag)), a)
                            } else {
                                lua_string(&format!(
                                    "\\{}{}",
                                    row.tag,
                                    format_tag_alpha(row.value.as_f64().unwrap_or(0.0))
                                ))
                            }
                        }
                        TagValueKind::Number | TagValueKind::Integer => {
                            if from_port {
                                let v = self.lua_text_of(
                                    i,
                                    &row.tag,
                                    PortType::Number,
                                    ctx,
                                    Some(&row.tag),
                                    prec,
                                )?;
                                lua_cat(lua_string(&format!("\\{}", row.tag)), v)
                            } else {
                                lua_string(&format!(
                                    "\\{}{}",
                                    row.tag,
                                    format_tag_value(
                                        &row.tag,
                                        row.value.as_f64().unwrap_or(0.0),
                                        prec
                                    )
                                ))
                            }
                        }
                    };
                    out = lua_cat(out, part);
                }
                Some(out)
            }
            Kind::Fade => {
                let before = self.lua_tags_of(i, "before", ctx)?;
                let fade_in =
                    self.lua_text_of(i, "fade_in", PortType::Time, ctx, Some("fad"), prec)?;
                let fade_out =
                    self.lua_text_of(i, "fade_out", PortType::Time, ctx, Some("fad"), prec)?;
                Some(lua_cat(
                    before,
                    format!("\"\\\\fad(\" .. {fade_in} .. \",\" .. {fade_out} .. \")\""),
                ))
            }
            Kind::Transform => {
                let before = self.lua_tags_of(i, "before", ctx)?;
                let inner = self.lua_tags_of(i, "tags", ctx)?;
                let accel = self.get_scalar(i, "accel", ctx)?;
                let mut body = "\"\\\\t(\"".to_owned();
                if n.flag {
                    let t1 = self.lua_text_of(i, "t1", PortType::Time, ctx, None, prec)?;
                    let t2 = self.lua_text_of(i, "t2", PortType::Time, ctx, None, prec)?;
                    body.push_str(&format!(" .. {t1} .. \",\" .. {t2} .. \",\""));
                }
                if let Some(a) = accel.constant_number() {
                    if a != 1.0 {
                        body.push_str(&format!(
                            " .. {}",
                            lua_string(&format!(
                                "{},",
                                format_tag_number(a, resolve_tag_decimals("t", prec))
                            ))
                        ));
                    }
                } else {
                    let av = operand(&accel);
                    let t_d = resolve_tag_decimals("t", prec);
                    body.push_str(&format!(
                        " .. ((function(_a) return _a ~= 1 and (hk_tag_num(_a, {t_d}) .. \",\") or \"\" end)({av}))"
                    ));
                }
                body.push_str(&format!(" .. {inner} .. \")\""));
                Some(lua_cat(before, body))
            }
            Kind::Move => {
                let before = self.lua_tags_of(i, "before", ctx)?;
                if n.mode == "pieces" {
                    if ctx.build_node == UNWIRED {
                        return self.refuse(i, "moves pieces only inside a Build");
                    }
                    let (t1_expr, t2_expr) = if n.flag {
                        let t1 = self.get_scalar(i, "t1", ctx)?;
                        let t2 = self.get_scalar(i, "t2", ctx)?;
                        (operand(&t1), operand(&t2))
                    } else {
                        ("e.ps".to_owned(), "e.pe".to_owned())
                    };
                    let shad_d = resolve_tag_decimals("xshad", prec);
                    if is_lua_node(&n.graph) {
                        if !self.trust_lua {
                            return self.refuse(i, "runs only once you trust this Document's Lua");
                        }
                        let fn_name = format!("hk_p_{}_{i}", template_id(self.name, &n.graph.id));
                        if self.emitted_path_fns.insert(fn_name.clone()) {
                            self.build_helpers.push(format!(
                                "local {fn_name} = hk_compile_path({})",
                                lua_string(&n.text)
                            ));
                        }
                        let call = format!(
                            "(function() local _t1,_t2={t1_expr},{t2_expr}; return hk_set_move(_mref,{},hk_eval_path({fn_name},e.u,_k,#_items,_t1,_t2),{},_t1,_t2,{shad_d}) end)()",
                            lua_string(&n.graph.id),
                            lua_string(&n.move_timing)
                        );
                        return Some(lua_cat(before, call));
                    }
                    let parsed = match parse_move_path(&n.move_path) {
                        Ok(pts) => pts,
                        Err(err) => return self.refuse(i, err),
                    };
                    let mut pts = "{".to_owned();
                    for (k, (px, py)) in parsed.iter().enumerate() {
                        if k > 0 {
                            pts.push(',');
                        }
                        pts.push_str(&format!("{{{},{}}}", number_text(*px), number_text(*py)));
                    }
                    pts.push('}');
                    if n.relative {
                        let rot = self.get_scalar(i, "rotation", ctx)?;
                        let sc = self.get_scalar(i, "scale", ctx)?;
                        pts = format!(
                            "hk_rel_pts({pts},e.u.x,e.u.y,{},{})",
                            operand(&rot),
                            operand(&sc)
                        );
                    }
                    return Some(lua_cat(
                        before,
                        format!(
                            "hk_set_move(_mref,{},{pts},{},{t1_expr},{t2_expr},{shad_d})",
                            lua_string(&n.graph.id),
                            lua_string(&n.move_timing)
                        ),
                    ));
                }
                let a = self.get_point(i, "from", ctx)?;
                let b = self.get_point(i, "to", ctx)?;
                let move_d = resolve_tag_decimals("move", prec);
                let mut body = if n.relative {
                    let rot = self.get_scalar(i, "rotation", ctx)?;
                    let sc = self.get_scalar(i, "scale", ctx)?;
                    let mut s = format!(
                        "(function() local _ax,_ay=hk_rel_pt(e.u.x,e.u.y,{},{},{},{}); local _bx,_by=hk_rel_pt(e.u.x,e.u.y,{},{},{},{}); return \"\\\\move(\" .. hk_tag_num(_ax, {move_d}) .. \",\" .. hk_tag_num(_ay, {move_d}) .. \",\" .. hk_tag_num(_bx, {move_d}) .. \",\" .. hk_tag_num(_by, {move_d})",
                        operand(&a.x),
                        operand(&a.y),
                        operand(&rot),
                        operand(&sc),
                        operand(&b.x),
                        operand(&b.y),
                        operand(&rot),
                        operand(&sc)
                    );
                    if n.flag {
                        let t1 = self.lua_text_of(i, "t1", PortType::Time, ctx, None, prec)?;
                        let t2 = self.lua_text_of(i, "t2", PortType::Time, ctx, None, prec)?;
                        s.push_str(&format!(" .. \",\" .. {t1} .. \",\" .. {t2}"));
                    }
                    s.push_str(" .. \")\" end)()");
                    s
                } else {
                    let mut s = format!(
                        "\"\\\\move(\" .. {} .. \",\" .. {} .. \",\" .. {} .. \",\" .. {}",
                        Self::lua_str(&a.x, PortType::Number, Some("move"), prec),
                        Self::lua_str(&a.y, PortType::Number, Some("move"), prec),
                        Self::lua_str(&b.x, PortType::Number, Some("move"), prec),
                        Self::lua_str(&b.y, PortType::Number, Some("move"), prec)
                    );
                    if n.flag {
                        let t1 = self.lua_text_of(i, "t1", PortType::Time, ctx, None, prec)?;
                        let t2 = self.lua_text_of(i, "t2", PortType::Time, ctx, None, prec)?;
                        s.push_str(&format!(" .. \",\" .. {t1} .. \",\" .. {t2}"));
                    }
                    s.push_str(" .. \")\"");
                    s
                };
                let _ = &mut body;
                Some(lua_cat(before, body))
            }
            Kind::TextureLevels => {
                if !ctx.active_loops.contains(&i) {
                    return self.refuse(i, "is read outside its units");
                }
                Some(format!(
                    "hk_tx_clip(\"clip\",e.lm[{i}].rec,{})",
                    n.trace?.scale
                ))
            }
            _ => self.refuse(i, "writes tags the templater can't build"),
        }
    }

    fn emit_build_helper(
        &mut self,
        emit: usize,
        build_node: usize,
        emit_rank: usize,
    ) -> Option<String> {
        self.has_build = true;
        self.needs_runtime = true;
        self.needs_build_runtime = true;
        let en = self.node(emit);
        let bn = self.node(build_node);

        let mut chain = Vec::new();
        let mut at = self.wire(build_node, "units").node;
        if at == UNWIRED {
            return self.refuse(build_node, "has no units");
        }
        while matches!(
            self.node(at).kind,
            Kind::Repeat
                | Kind::Particles
                | Kind::Highlights
                | Kind::InlineFx
                | Kind::TextureLevels
        ) {
            chain.push(at);
            let prev = at;
            at = self.wire(at, "units").node;
            if at == UNWIRED {
                return self.refuse(prev, "has no units");
            }
        }
        if self.node(at).kind != Kind::ForEach {
            return self.refuse(at, units_refusal(self.node(at).kind));
        }
        if self.node(at).keep_tags {
            return self.refuse(
                at,
                "Keeping the source Line's tags has no template form: the templater doesn't read them back.",
            );
        }
        let for_each = at;
        chain.reverse();

        let build_scope = random::scope_named(&bn.text).unwrap_or(RandomScope::Element);
        let build_per = bn.mode.clone();
        let build_seed_offset = (bn.number as i64) as u64;
        let karaok_flag = i32::from(self.kara_ok);

        let mut step_ctx = Context {
            scope: if self.node(for_each).mode == "line" {
                Scope::Line
            } else {
                Scope::Unit
            },
            unit_kind: unit_kind_of(&self.node(for_each).mode),
            in_build: true,
            build_scope: Some(build_scope),
            build_per: build_per.clone(),
            build_seed_offset,
            ..Context::default()
        };

        let mut expand_code = format!(
            "local _p = hk_for_each(ol,{},{},{karaok_flag})",
            step_ctx.unit_kind as i32,
            if self.node(for_each).flag {
                "true"
            } else {
                "false"
            }
        );
        for step in chain {
            let sn = self.node(step);
            match sn.kind {
                Kind::Highlights => {
                    expand_code.push_str(&format!(
                        "; _p = hk_highlights(_p,{step},{},{karaok_flag})",
                        if sn.flag { "true" } else { "false" }
                    ));
                }
                Kind::InlineFx => {
                    expand_code
                        .push_str(&format!("; _p = hk_inline_fx(_p,{})", lua_string(&sn.text)));
                }
                Kind::Repeat => {
                    let cnt = self.get_scalar(step, "count", &step_ctx)?;
                    expand_code.push_str(&format!(
                        "; _p = hk_repeat(_p,{step},function(e) return {} end)",
                        operand(&cnt)
                    ));
                }
                Kind::TextureLevels => {
                    let levels = self.levels_call(step, &step_ctx)?;
                    let n = self.node(step).trace.map_or(0, |t| t.levels);
                    expand_code.push_str(&format!(
                        "; _p = hk_texture_levels(_p,{step},{n},function(e) return {levels} end)"
                    ));
                }
                Kind::Particles => {
                    let cnt = self.get_scalar(step, "count", &step_ctx)?;
                    let w = self.get_scalar(step, "width", &step_ctx)?;
                    let ht = self.get_scalar(step, "height", &step_ctx)?;
                    let ps = random::scope_named(&sn.text).unwrap_or(RandomScope::Element);
                    let eff = random::effective_scope(ps, Some(build_scope), &build_per);
                    let gs = effective_graph_seed(
                        self.c.flat.seed,
                        &SeedContext {
                            seed_offset: build_seed_offset,
                            scope: Some(build_scope),
                            per: &build_per,
                        },
                    );
                    let gl = (gs & 0xFFFF_FFFF) as u32;
                    let gh = (gs >> 32) as u32;
                    let nseed = sn.number as i32;
                    let area = i32::from(sn.mode == "ellipse");
                    expand_code.push_str(&format!(
                        "; _p = hk_particles(_p,{step},function(e) return {} end,function(e) return {} end,function(e) return {} end,{},{gl},{gh},{nseed},{},{area})",
                        operand(&cnt),
                        operand(&w),
                        operand(&ht),
                        eff as i32,
                        lua_string(&sn.graph.id)
                    ));
                }
                _ => {}
            }
            step_ctx.active_loops.insert(step);
        }

        let mut piece_ctx = step_ctx.clone();
        piece_ctx.build_node = build_node;

        let build_tags = self.lua_tags_of(build_node, "tags", &piece_ctx)?;
        let piece_content = if self.wired(build_node, "text") {
            let txt = self.lua_text_of(
                build_node,
                "text",
                PortType::Text,
                &piece_ctx,
                None,
                TagPrecision::Auto,
            )?;
            format!("has_text=true,text={txt}")
        } else if self.wired(build_node, "drawing") {
            match self.drawing_sym(build_node, "drawing", &piece_ctx)? {
                Sym::Traced { rec, scale } => format!("draw={rec}.d,scale={scale}"),
                Sym::Drawing(dr) => format!("draw={},scale={}", lua_string(&dr.commands), dr.scale),
                _ => return None,
            }
        } else {
            "utext=e.u.text,uraw=e.u.raw".to_owned()
        };

        let emit_ctx = Context {
            scope: if build_per == "unit" {
                step_ctx.scope
            } else {
                Scope::Line
            },
            unit_kind: if build_per == "unit" {
                step_ctx.unit_kind
            } else {
                UnitKind::Line
            },
            in_build: true,
            ..Context::default()
        };

        let when = self.get_scalar(emit, "when", &emit_ctx)?;
        let layer = self.get_scalar(emit, "layer", &emit_ctx)?;
        let emit_tags = self.lua_tags_of(emit, "tags", &emit_ctx)?;
        if matches!(when.constant, Some(NodeValue::Bool(false))) {
            return None;
        }

        let start_expr = if self.wired(emit, "start") {
            let s = self.get_scalar(emit, "start", &emit_ctx)?;
            format!("hk_round_cs((function(e) return {} end)(_ge))", operand(&s))
        } else {
            "_g.s".to_owned()
        };
        let end_expr = if self.wired(emit, "end") {
            let e = self.get_scalar(emit, "end", &emit_ctx)?;
            format!("hk_round_cs((function(e) return {} end)(_ge))", operand(&e))
        } else {
            "_g.e".to_owned()
        };

        let layer_field = if let Some(cl) = layer.constant_number() {
            format!(",layer={}", cl as i32)
        } else {
            format!(
                ",layer=hk_trunc((function(e) return {} end)(_ge))",
                operand(&layer)
            )
        };

        let emit_text_code = if self.wired(emit, "text") {
            let t = self.lua_text_of(
                emit,
                "text",
                PortType::Text,
                &emit_ctx,
                None,
                TagPrecision::Auto,
            )?;
            format!(
                "local _txt = (_et ~= \"\" and (\"{{\" .. _et .. \"}}\") or \"\") .. (function(e) return {t} end)(_ge)"
            )
        } else if self.wired(emit, "drawing") {
            let (scale, commands) = match self.drawing_sym(emit, "drawing", &emit_ctx)? {
                Sym::Traced { rec, scale } => (scale, format!("{rec}.d")),
                Sym::Drawing(d) => (d.scale, lua_string(&d.commands)),
                _ => return None,
            };
            format!("local _txt = \"{{\" .. _et .. \"\\\\p{scale}}}\" .. {commands}")
        } else {
            format!(
                "local _bps,_hm={{}},false for _k=1,#_items do local e=_items[_k] local _mref={{}} local _pt={build_tags} if _mref.m then _hm=true end _bps[_k]={{tags=_pt,move=_mref.m,{piece_content}}} end local _txt = hk_format_built(_bps,_et,{},_hm,ol,meta)",
                lua_string(&en.mode)
            )
        };

        let id = template_id(self.name, &en.graph.id);
        let fn_name = format!("hk_b_{id}");
        let group_elem = if build_per == "unit" {
            "_items[1]".to_owned()
        } else {
            format!("hk_line_elem(ol,{karaok_flag})")
        };
        let when_check = if when.constant.is_some() {
            "true".to_owned()
        } else {
            format!("(function(e) return {} end)(_ge)", operand(&when))
        };
        let key_expr = format!(
            "{{_ge.kind==0 and 0 or (_ge.kind==3 and 2 or 1),_ge.kind==3 and _ge.furi or _ge.syl,{emit_rank},_ge.ch}}"
        );

        let fn_code = format!(
            "function {fn_name}(ol,meta) {expand_code}; local _gs=hk_group_pieces(_p,{}); local _out={{}} for _gi=1,#_gs do local _g=_gs[_gi] local _items=_g.items local _ge={group_elem} if {when_check} then local _et=(function(e) return {emit_tags} end)(_ge) {emit_text_code} _out[#_out+1]={{k={key_expr},s={start_expr},e={end_expr},text=_txt,style=_ge.style{layer_field}}} end end return _out end",
            lua_string(&build_per)
        );
        self.build_helpers.push(fn_code);
        Some(fn_name)
    }

    fn emit_lines(&mut self, emit: usize) -> Option<Vec<TemplateLine>> {
        let n = self.node(emit);
        let units = self.units_of(emit)?;
        self.unit = units.unit.clone();
        let ctx = Context {
            scope: if units.unit == "line" {
                Scope::Line
            } else {
                Scope::Unit
            },
            unit_kind: unit_kind_of(&units.unit),
            highlights: units.highlights,
            loop_node: units.loop_node,
            ..Context::default()
        };
        let when = self.get_scalar(emit, "when", &ctx);
        let layer = self
            .get_scalar(emit, "layer", &ctx)
            .and_then(|s| s.constant_number());
        let times = self.retime(emit, &ctx);
        let tags = self.get_tags(emit, "tags", &ctx);
        if let Some(ref w) = when
            && w.constant.is_none()
        {
            self.refuse::<()>(emit, "writes Lines on a condition, which a template can't");
        }
        if layer.is_none() {
            self.refuse::<()>(emit, "takes a Layer that is not a constant");
        }
        let (Some(when), Some(layer), Some(times), Some(mut tags)) = (when, layer, times, tags)
        else {
            return None;
        };
        when.constant.as_ref()?;
        if matches!(when.constant, Some(NodeValue::Bool(false))) {
            return Some(Vec::new());
        }

        let mut modifiers = Vec::new();
        let mut add_modifier = |m: String| {
            if !m.is_empty() {
                modifiers.push(m);
            }
        };
        let mut body = String::new();
        let mut join_text = String::new();
        let mut joined = false;
        if ctx.scope == Scope::Line {
            if units.skip_blank {
                return self.refuse(
                    units.for_each,
                    "leaves out blank Lines, which a line template can't",
                );
            }
            if self.wired(emit, "drawing") {
                return self.refuse(
                    emit,
                    "draws in place of a Line's text, which a line template can't",
                );
            }
            if self.wired(emit, "text") {
                let j = self.wire(emit, "text").node;
                if self.node(j).kind != Kind::Join {
                    return self.refuse(
                        emit,
                        "writes a Line's text from something other than a Join of its syllables",
                    );
                }
                let syls = self.wire(j, "units").node;
                if syls == UNWIRED
                    || self.node(syls).kind != Kind::ForEach
                    || self.node(syls).mode != "syl"
                    || self.node(syls).flag
                {
                    return self.refuse(j, "joins something other than every syllable of the Line");
                }
                if self.node(syls).keep_tags {
                    return self.refuse(
                        syls,
                        "Keeping the source Line's tags has no template form: the templater doesn't read them back.",
                    );
                }
                if self.wired(j, "text") {
                    return self.refuse(j, "joins text of its own, which a line template can't");
                }
                let jctx = Context {
                    scope: Scope::Unit,
                    unit_kind: UnitKind::Syl,
                    loop_node: units.loop_node,
                    ..Context::default()
                };
                let jtags = self.get_tags(j, "tags", &jctx)?;
                add_modifier(text_modifier(&self.node(j).mode).to_owned());
                if !jtags.text.is_empty() {
                    join_text = format!("{{{}}}", jtags.text);
                }
                joined = true;
            } else if n.mode == "none" {
                return self.refuse(
                    emit,
                    "writes a Line without text, which a line template can't",
                );
            } else {
                add_modifier(text_modifier(&n.mode).to_owned());
            }
        } else if self.wired(emit, "text") {
            let t = self.text_of(emit, "text", PortType::Text, &ctx, None, TagPrecision::Auto)?;
            body = t;
            add_modifier("notext".to_owned());
        } else if self.wired(emit, "drawing") {
            let (scale, commands) = match self.drawing_sym(emit, "drawing", &ctx)? {
                Sym::Traced { rec, scale } => (scale, format!("!{rec}.d!")),
                Sym::Drawing(d) => (d.scale, d.commands),
                _ => return None,
            };
            tags.text.push_str(&format!("\\p{scale}"));
            body = commands;
            add_modifier("notext".to_owned());
        } else {
            add_modifier(text_modifier(&n.mode).to_owned());
        }

        let textured =
            units.loop_node != UNWIRED && self.node(units.loop_node).kind == Kind::TextureLevels;
        let mut level_jump = String::new();
        let mut gate = None;
        if textured {
            let levels = self.levels_call(units.loop_node, &ctx)?;
            level_jump = format!("!loopctl(hk_tx_go({levels}, j))!");
            if !self.kara_ok {
                gate = self.texture_gate(&units)?;
            }
        }
        if units.count != 1 {
            add_modifier(format!("loop {}", units.count));
        }
        if units.multi {
            add_modifier("multi".to_owned());
        }
        let group = template_id(self.name, &n.graph.id);
        let inline_fx_group = units.fx.as_deref() == Some("");
        if let Some(ref fx) = units.fx
            && !fx.is_empty()
        {
            add_modifier(format!("fx {fx}"));
        }
        if inline_fx_group || gate.is_some() {
            add_modifier(format!("fxgroup {group}"));
        }
        if self.all_styles {
            add_modifier("all".to_owned());
        }

        let pre_line = if self.kara_ok { "line" } else { "pre-line" };
        let mut head = if ctx.scope == Scope::Line {
            if joined {
                format!("{pre_line} {}", template_id(self.name, &n.graph.id))
            } else {
                pre_line.to_owned()
            }
        } else if units.unit == "furi" {
            if units.skip_blank {
                "furi noblank".to_owned()
            } else {
                "furi".to_owned()
            }
        } else if self.kara_ok && units.unit == "char" {
            if units.skip_blank {
                "char noblank".to_owned()
            } else {
                "char".to_owned()
            }
        } else {
            format!(
                "{}{}",
                if units.skip_blank {
                    "syl noblank"
                } else {
                    "syl"
                },
                if units.unit == "char" { " char" } else { "" }
            )
        };
        for m in modifiers {
            head.push(' ');
            head.push_str(&m);
        }
        let layer_value = layer as i32;
        let text = format!(
            "{level_jump}{times}{}{body}",
            if tags.text.is_empty() {
                String::new()
            } else {
                format!("{{{}}}", tags.text)
            }
        );
        let mut out = Vec::new();
        if inline_fx_group || gate.is_some() {
            let code_kind = if units.unit == "furi" {
                "code furi"
            } else if units.unit == "line" {
                "code line"
            } else if self.kara_ok && units.unit == "char" {
                "code char"
            } else {
                "code syl"
            };
            let mut conditions = Vec::new();
            if inline_fx_group {
                conditions.push("(syl.inline_fx == \"\")".to_owned());
            }
            conditions.extend(gate);
            out.push(TemplateLine {
                layer: 0,
                effect: format!("{code_kind}{}", if self.all_styles { " all" } else { "" }),
                text: format!(
                    "fxgroup[{}] = {}",
                    lua_string(&group),
                    conditions.join(" and ")
                ),
            });
        }
        out.push(TemplateLine {
            layer: layer_value,
            effect: format!("template {head}"),
            text,
        });
        if joined {
            out.push(TemplateLine {
                layer: layer_value,
                effect: format!(
                    "{}{}",
                    if self.kara_ok {
                        "template lsyl "
                    } else {
                        "template line "
                    },
                    template_id(self.name, &n.graph.id)
                ),
                text: join_text,
            });
        }
        Some(out)
    }
}

struct ExportedTemplate {
    lines: Vec<TemplateLine>,
    has_build: bool,
}

fn export_template_internal(
    graph: &NodeGraph,
    name: &str,
    format: TemplateFormat,
    trust_lua: bool,
) -> Result<ExportedTemplate, Vec<NodeEffectProblem>> {
    let _plugins = PluginNodesHeld::new();
    let problems: Vec<NodeEffectProblem> = validate_graph(graph)
        .into_iter()
        .map(|p| NodeEffectProblem {
            node: p.node,
            line: None,
            message: if p.port.is_empty() {
                p.message
            } else {
                format!("{} {}", p.port, p.message)
            },
            severity: ProblemSeverity::Error,
        })
        .collect();
    if !problems.is_empty() {
        return Err(problems);
    }
    let flat = flatten_graph(graph).map_err(|p| {
        vec![NodeEffectProblem {
            node: p.node,
            line: None,
            message: p.message,
            severity: ProblemSeverity::Error,
        }]
    })?;
    let compiled = compile(flat, ImageLoading::Skip);
    if !compiled.problems.is_empty() {
        return Err(compiled.problems);
    }
    let mut writer = TemplateWriter::new(&compiled, name, graph.all_styles, format, trust_lua);
    let lines = writer.lines();
    if !writer.problems.is_empty() {
        return Err(writer.problems);
    }
    Ok(ExportedTemplate {
        lines,
        has_build: writer.has_build,
    })
}

/// Compiles `graph` into karaoke template lines for `format`, or returns each blocking node problem.
pub fn export_template_lines(
    graph: &NodeGraph,
    name: &str,
    format: TemplateFormat,
    trust_lua: bool,
) -> Result<Vec<TemplateLine>, Vec<NodeEffectProblem>> {
    export_template_internal(graph, name, format, trust_lua).map(|r| r.lines)
}

/// Inserts exported template lines for `graph_line` after it in one undoable step (`"Export as template lines"`).
pub fn export_template_lines_session(
    session: &mut DocumentSession,
    graph_line: LineId,
    format: TemplateFormat,
    trust_lua: bool,
) -> Result<TemplateExportResult, Vec<NodeEffectProblem>> {
    let refused = |msg: &str| {
        Err(vec![NodeEffectProblem {
            node: String::new(),
            line: None,
            message: msg.to_owned(),
            severity: ProblemSeverity::Error,
        }])
    };
    let doc = session.document().clone();
    for g in document_graphs(&doc) {
        if g.line != graph_line {
            continue;
        }
        let graph = g.graph.map_err(|e| {
            vec![NodeEffectProblem {
                node: e.node,
                line: None,
                message: e.message,
                severity: ProblemSeverity::Error,
            }]
        })?;
        let res = export_template_internal(&graph, &g.name, format, trust_lua)?;
        let lines = res.lines;
        let count = lines.len();
        let has_build = res.has_build;
        let cmd = Command::new(
            b"Export as template lines",
            session.revision(),
            BTreeSet::new(),
            false,
            move |document| {
                let Some(source) = document.line(graph_line).cloned() else {
                    return false;
                };
                let mut after = graph_line;
                for t in &lines {
                    let mut next = (*source).clone();
                    next.layer = IntField {
                        lexeme: t.layer.to_string().into_bytes(),
                        value: i64::from(t.layer),
                    };
                    next.effect = t.effect.as_bytes().to_vec();
                    next.text = t.text.as_bytes().to_vec();
                    next.edited = true;
                    let Some(added) = document.insert_line_after(after, &SharedLine::new(next))
                    else {
                        return false;
                    };
                    after = added;
                }
                if format == TemplateFormat::KaraOK {
                    document.set_script_info(b"Karaoke Templater", b"karaOK".to_vec());
                }
                true
            },
        );
        if session.run(cmd).is_err() {
            return refused("the file did not take the template Lines");
        }
        return Ok(TemplateExportResult {
            lines: count,
            has_build,
        });
    }
    refused("the Line is not a graph Line")
}
