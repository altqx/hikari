use crate::dialog::{
    ass_color, dialog_of, format_lua_number, is_button_id, push_dialog_values, value_as_string,
};
use crate::host_cache::RunCacheState;
use crate::host_proxy::{HostOp, HostProxy, ProxyClipboard, run_direct_endpoint};
use crate::kara_templater;
use crate::karaskel_tables::{
    self, REG_HOST_DEBUG_OUT, REG_HOST_PARSE_KARAOKE, REG_HOST_TEXT_EXTENTS,
};
use crate::lua_nodes;
use crate::shape_tables;
use crate::subs::{
    Entry, Staged, SubsHandle, cancel_error, create_subtitles_userdata, fill_karaoke_data,
    is_cancel_error, is_slow_error, lua_to_line, slow_error,
};
use crate::util_impl;
use hikari_automation::compile_cache::{CompileCache, CompiledSource};
use hikari_automation::registry::is_builtin_script;
use hikari_automation::script_approval::{content_sha256, guard_allows, guard_allows_native};
use hikari_helper_endpoint::{Handler, Request, Responder};
use hikari_helper_framing::{MAX_PAYLOAD, Outcome};
use hikari_helper_messages::{Reader, Writer};
use hikari_lua_protocol::{
    Command, DialogRequest, HostService, HostServiceReply, HostServiceRequest, MacroCheck,
    MacroCheckVerdict, MacroResult, ProgressEvent, ScriptFilter, ScriptGuard, ScriptInfo,
    ScriptMacro, Service, decode_dialog_request, decode_dialog_result, decode_guard,
    decode_snapshot_lazy, encode_dialog_request, encode_dialog_request_into, encode_info,
    encode_macro_checks, encode_macro_result_lazy, initial_dialog_result,
};
use hikari_luajit::mlua::{
    Error, Function, HookTriggers, LightUserData, Lua, MultiValue, RegistryKey, Result, Table,
    UserData, UserDataMethods, Value, VmState,
};
use hikari_luajit::{
    RawStyleField, RawStyleScratch, RegexBackend, RegexCompiled, create_clipboard_table,
    install_clipboard_backend, install_regex_backend, new_lua, re_flags, traceback_string,
    try_read_plain_style_table,
};
use hikari_pcre2::{Pcre2ExtraOptions, Pcre2Pattern};
use hikari_seams::{RegexFlags, RegexSyntax};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Once};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(5);
static ZERO_CLOCK: AtomicU32 = AtomicU32::new(0);
static REGEX_INIT: Once = Once::new();

struct Pcre2Compiled(Pcre2Pattern);

impl RegexCompiled for Pcre2Compiled {
    fn search(&self, subject: &[u8], start: usize) -> Option<Vec<Option<(usize, usize)>>> {
        let mut out = Vec::with_capacity(self.0.group_count());
        if self.0.search_into(subject, start, &mut out).ok()? {
            Some(out)
        } else {
            None
        }
    }

    fn search_into(
        &self,
        subject: &[u8],
        start: usize,
        out: &mut Vec<Option<(usize, usize)>>,
    ) -> bool {
        self.0
            .search_into(subject, start, out)
            .ok()
            .unwrap_or(false)
    }
}

struct Pcre2RegexBackend;

impl RegexBackend for Pcre2RegexBackend {
    fn compile(
        &self,
        pattern: &str,
        flags: i32,
    ) -> std::result::Result<Box<dyn RegexCompiled>, String> {
        let regex_flags = RegexFlags {
            syntax: RegexSyntax::Pcre,
            case_insensitive: (flags & re_flags::ICASE) != 0,
            multiline: (flags & re_flags::NO_MOD_M) == 0,
            dot_all: (flags & re_flags::MOD_S) != 0 && (flags & re_flags::NO_MOD_S) == 0,
            unicode: true,
        };
        let extra = Pcre2ExtraOptions {
            extended: (flags & re_flags::MOD_X) != 0,
            no_auto_capture: (flags & re_flags::NOSUB) != 0,
        };
        Pcre2Pattern::compile_with_options(pattern, regex_flags, extra)
            .map(|pat| Box::new(Pcre2Compiled(pat)) as Box<dyn RegexCompiled>)
            .map_err(|err| err.message)
    }
}

pub fn ensure_regex_backend() {
    REGEX_INIT.call_once(|| {
        install_regex_backend(Arc::new(Pcre2RegexBackend));
    });
}

fn push_raw_field_str(scratch: &RawStyleScratch, field: RawStyleField, out: &mut String) {
    match field {
        RawStyleField::Str { start, len } => {
            let slice = &scratch.bytes[start..start + len];
            match std::str::from_utf8(slice) {
                Ok(s) => out.push_str(s),
                Err(_) => out.push_str(&String::from_utf8_lossy(slice)),
            }
        }
        RawStyleField::Num(n) => out.push_str(&format_lua_number(n)),
        RawStyleField::Bool(_) | RawStyleField::Empty => {}
    }
}

fn push_raw_color_hex(scratch: &RawStyleScratch, field: RawStyleField, out: &mut String) {
    let owned;
    let text: &str = match field {
        RawStyleField::Str { start, len } => {
            let slice = &scratch.bytes[start..start + len];
            match std::str::from_utf8(slice) {
                Ok(s) => s,
                Err(_) => {
                    owned = String::from_utf8_lossy(slice).into_owned();
                    &owned
                }
            }
        }
        RawStyleField::Num(n) => {
            owned = format_lua_number(n);
            &owned
        }
        RawStyleField::Bool(_) | RawStyleField::Empty => "",
    };
    let c = ass_color(text);
    let _ = write!(out, "&H{:02X}{:02X}{:02X}{:02X}", c.a, c.b, c.g, c.r);
}

fn format_raw_style_key(s: &RawStyleScratch, out: &mut String) {
    push_raw_field_str(s, s.name, out);
    out.push('\x1f');
    push_raw_field_str(s, s.fontname, out);
    out.push('\x1f');
    out.push_str(&format_lua_number(s.fontsize));
    out.push('\x1f');
    push_raw_color_hex(s, s.color1, out);
    out.push('\x1f');
    push_raw_color_hex(s, s.color2, out);
    out.push('\x1f');
    push_raw_color_hex(s, s.color3, out);
    out.push('\x1f');
    push_raw_color_hex(s, s.color4, out);
    let _ = write!(
        out,
        "\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}",
        if s.bold { "-1" } else { "0" },
        if s.italic { "-1" } else { "0" },
        if s.underline { "-1" } else { "0" },
        if s.strikeout { "-1" } else { "0" },
        format_lua_number(s.scale_x),
        format_lua_number(s.scale_y),
        format_lua_number(s.spacing),
        format_lua_number(s.angle),
        s.borderstyle as i32,
        format_lua_number(s.outline),
        format_lua_number(s.shadow),
        s.align as i32,
        s.margin_l as i32,
        s.margin_r as i32,
        (s.margin_t as i32).max(s.margin_b as i32),
        s.encoding as i32,
    );
}

fn populate_raw_style_fields(s: &RawStyleScratch, out: &mut Vec<String>) {
    out.reserve(23);
    let make_s = |field: RawStyleField| {
        let mut buf = String::new();
        push_raw_field_str(s, field, &mut buf);
        buf
    };
    let make_c = |field: RawStyleField| {
        let mut buf = String::with_capacity(10);
        push_raw_color_hex(s, field, &mut buf);
        buf
    };
    let flag = |b: bool| if b { "-1".to_owned() } else { "0".to_owned() };
    out.push(make_s(s.name));
    out.push(make_s(s.fontname));
    out.push(format_lua_number(s.fontsize));
    out.push(make_c(s.color1));
    out.push(make_c(s.color2));
    out.push(make_c(s.color3));
    out.push(make_c(s.color4));
    out.push(flag(s.bold));
    out.push(flag(s.italic));
    out.push(flag(s.underline));
    out.push(flag(s.strikeout));
    out.push(format_lua_number(s.scale_x));
    out.push(format_lua_number(s.scale_y));
    out.push(format_lua_number(s.spacing));
    out.push(format_lua_number(s.angle));
    out.push((s.borderstyle as i32).to_string());
    out.push(format_lua_number(s.outline));
    out.push(format_lua_number(s.shadow));
    out.push((s.align as i32).to_string());
    out.push((s.margin_l as i32).to_string());
    out.push((s.margin_r as i32).to_string());
    out.push((s.margin_t as i32).max(s.margin_b as i32).to_string());
    out.push((s.encoding as i32).to_string());
}

fn send_progress_event(proxy: &Option<HostProxy>, event: ProgressEvent, text: &str) {
    if let Some(p) = proxy {
        let mut w = Writer::new();
        w.i32(event as i32).str(text.as_bytes());
        p.progress(w.into_vec());
    }
}

fn flush_lua_task(lua: &Lua) {
    if let Ok(flush_fn) = lua.named_registry_value::<Function>("__hikari_flush_task") {
        let _ = flush_fn.call::<()>(());
    }
}

struct FeatureEntry {
    run: RegistryKey,
    validate: Option<RegistryKey>,
    isactive: Option<RegistryKey>,
}

struct FilterEntry {
    run: RegistryKey,
    config: Option<RegistryKey>,
}

pub(crate) struct ScriptState {
    path: PathBuf,
    include_path: Vec<String>,
    shipped_include: String,
    compile_cache: Option<CompileCache>,
    guard: Option<ScriptGuard>,
    pub(crate) trace_level: i32,
    top_level: bool,
    checking: bool,
    info: ScriptInfo,
    features: Vec<FeatureEntry>,
    filters: Vec<FilterEntry>,
    raw_moonscript: HashMap<String, String>,
    pub(crate) caches: RunCacheState,
    style_scratch: RawStyleScratch,
    start_instant: Instant,
}

impl Default for ScriptState {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            include_path: Vec::new(),
            shipped_include: String::new(),
            compile_cache: None,
            guard: None,
            trace_level: 3,
            top_level: false,
            checking: false,
            info: ScriptInfo::default(),
            features: Vec::new(),
            filters: Vec::new(),
            raw_moonscript: HashMap::new(),
            caches: RunCacheState::default(),
            style_scratch: RawStyleScratch::default(),
            start_instant: Instant::now(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct SharedState {
    pub(crate) script: Rc<RefCell<ScriptState>>,
    pub(crate) subs: SubsHandle,
    sink_proxy: Rc<RefCell<Option<HostProxy>>>,
}

impl SharedState {
    fn new() -> Self {
        Self {
            script: Rc::new(RefCell::new(ScriptState::default())),
            subs: SubsHandle {
                staged: Rc::new(RefCell::new(Staged::default())),
                proxy: Rc::new(RefCell::new(None)),
            },
            sink_proxy: Rc::new(RefCell::new(None)),
        }
    }

    pub(crate) fn current_service_proxy(&self) -> Option<HostProxy> {
        self.subs.proxy.borrow().clone()
    }

    pub(crate) fn register_builtin_macro(
        &self,
        lua: &Lua,
        name: String,
        description: String,
        run_fn: Function,
        validate_fn: Option<Function>,
    ) -> Result<()> {
        let has_validate = validate_fn.is_some();
        let entry = FeatureEntry {
            run: lua.create_registry_value(run_fn)?,
            validate: match validate_fn {
                Some(f) => Some(lua.create_registry_value(f)?),
                None => None,
            },
            isactive: None,
        };
        let mut st = self.script.borrow_mut();
        st.features.push(entry);
        st.info.macros.push(ScriptMacro {
            name,
            description,
            has_validate,
            has_is_active: false,
        });
        Ok(())
    }

    pub(crate) fn register_builtin_filter(
        &self,
        lua: &Lua,
        name: String,
        description: String,
        priority: i32,
        run_fn: Function,
    ) -> Result<()> {
        let entry = FilterEntry {
            run: lua.create_registry_value(run_fn)?,
            config: None,
        };
        let mut st = self.script.borrow_mut();
        st.filters.push(entry);
        st.info.filters.push(ScriptFilter {
            name,
            description,
            priority,
            has_config: false,
        });
        Ok(())
    }

    fn current_sink_proxy(&self) -> Option<HostProxy> {
        self.sink_proxy.borrow().clone()
    }

    fn check_cancelled(&self) -> Result<()> {
        if let Some(p) = self.current_sink_proxy()
            && p.cancelled()
        {
            return Err(cancel_error());
        }
        Ok(())
    }

    fn ask_host(
        &self,
        name: &str,
        request: HostServiceRequest,
    ) -> Result<Option<HostServiceReply>> {
        self.check_cancelled()?;
        let Some(p) = self.current_service_proxy() else {
            return Ok(None);
        };
        match p.ask_host(request) {
            Ok(reply) => Ok(reply),
            Err(Outcome::Cancelled) => Err(cancel_error()),
            Err(_) => Err(Error::runtime(format!(
                "aegisub.{name}: host service failed"
            ))),
        }
    }
}

struct VideoFrame {
    number: i64,
    with_subtitles: bool,
    width: usize,
    height: usize,
    pixel_reads: i32,
    data: Vec<u8>,
    shared: SharedState,
}

const PIXEL_READS_BEFORE_COPY: i32 = 64;

impl VideoFrame {
    fn copy_frame(&mut self) -> Result<bool> {
        if !self.data.is_empty() || self.width * self.height == 0 {
            return Ok(true);
        }
        let reply = self.shared.ask_host(
            "get_frame",
            HostServiceRequest {
                service: HostService::Frame,
                integers: vec![self.number, i64::from(self.with_subtitles)],
                ..HostServiceRequest::default()
            },
        )?;
        let Some(reply) = reply else {
            return Ok(false);
        };
        if reply.pixels.len() != self.width * self.height * 4 {
            return Ok(false);
        }
        self.data = reply.pixels;
        Ok(true)
    }

    fn read_pixel(&mut self, x: i64, y: i64) -> Result<Option<[u8; 3]>> {
        if x < 0 || y < 0 {
            return Ok(None);
        }
        let (x, y) = (x as usize, y as usize);
        if x >= self.width || y >= self.height {
            return Ok(None);
        }
        if self.data.is_empty() {
            self.pixel_reads += 1;
            if self.pixel_reads > PIXEL_READS_BEFORE_COPY {
                let _ = self.copy_frame()?;
            }
        }
        if !self.data.is_empty() {
            let offset = (y * self.width + x) * 4;
            return Ok(Some([
                self.data[offset],
                self.data[offset + 1],
                self.data[offset + 2],
            ]));
        }
        let reply = self.shared.ask_host(
            "get_frame",
            HostServiceRequest {
                service: HostService::FramePixel,
                integers: vec![
                    self.number,
                    i64::from(self.with_subtitles),
                    x as i64,
                    y as i64,
                ],
                ..HostServiceRequest::default()
            },
        )?;
        let Some(reply) = reply else {
            return Ok(None);
        };
        if reply.integers.len() != 3 {
            return Ok(None);
        }
        Ok(Some([
            reply.integers[0] as u8,
            reply.integers[1] as u8,
            reply.integers[2] as u8,
        ]))
    }
}

impl UserData for VideoFrame {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("width", |_, this, ()| Ok(this.width as f64));
        methods.add_method("height", |_, this, ()| Ok(this.height as f64));
        methods.add_method_mut("getPixel", |_, this, (x, y): (i64, i64)| {
            let Some(bgr) = this.read_pixel(x, y)? else {
                let mut mv = MultiValue::with_capacity(1);
                mv.push_back(Value::Nil);
                return Ok(mv);
            };
            let mut mv = MultiValue::with_capacity(3);
            mv.push_back(Value::Integer(i64::from(bgr[2])));
            mv.push_back(Value::Integer(i64::from(bgr[1])));
            mv.push_back(Value::Integer(i64::from(bgr[0])));
            Ok(mv)
        });
        methods.add_method_mut("getPixelFormatted", |lua, this, (x, y): (i64, i64)| {
            let Some(bgr) = this.read_pixel(x, y)? else {
                return Ok(Value::Nil);
            };
            let text = format!("&H{:02X}{:02X}{:02X}&", bgr[0], bgr[1], bgr[2]);
            Ok(Value::String(lua.create_string(text.as_bytes())?))
        });
        methods.add_method_mut("data", |_, this, ()| {
            if !this.copy_frame()? {
                return Ok(MultiValue::new());
            }
            let ptr = this.data.as_ptr() as *mut c_void;
            let mut mv = MultiValue::with_capacity(3);
            mv.push_back(Value::LightUserData(LightUserData(ptr)));
            mv.push_back(Value::Integer((this.width * 4) as i64));
            mv.push_back(Value::Boolean(false));
            Ok(mv)
        });
    }
}

fn check_string_arg(v: &Value) -> Result<String> {
    value_as_string(v).ok_or_else(|| {
        Error::runtime(format!(
            "bad argument (string expected, got {})",
            v.type_name()
        ))
    })
}

fn text_to_measure(v: &Value) -> Result<String> {
    value_as_string(v).ok_or_else(|| {
        Error::runtime(format!(
            "Second argument of text_extents must be a string but is of type {}",
            v.type_name()
        ))
    })
}

fn pretty_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn user_may_replace(name: &str) -> bool {
    const PACKAGES: &[&str] = &[
        "l0",
        "a-mo",
        "BM",
        "DM",
        "PT",
        "requireffi",
        "SubInspector",
        "json",
        "Yutils",
        "lyger",
    ];
    let top = name.split(['.', '/', '\\']).next().unwrap_or("");
    PACKAGES.iter().any(|p| p.eq_ignore_ascii_case(top))
}

fn shipped_file(script: &ScriptState, name: &str) -> Option<PathBuf> {
    if script.shipped_include.is_empty() || user_may_replace(name) {
        return None;
    }
    Some(PathBuf::from(&script.shipped_include).join(name))
}

fn note_loaded(script: &mut ScriptState, file: &Path) {
    if !script.top_level {
        return;
    }
    let abs = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let self_path = std::fs::canonicalize(&script.path).unwrap_or_else(|_| script.path.clone());
    if abs == self_path {
        return;
    }
    let utf8 = abs.to_string_lossy().into_owned();
    if !script.info.loaded_files.contains(&utf8) {
        script.info.loaded_files.push(utf8);
    }
}

fn set_line_table(lua: &Lua, name: &str, lines: Table) -> Result<()> {
    if let Ok(tables) = lua.named_registry_value::<Table>("moonscript line tables") {
        tables.raw_set(name, lines)?;
    }
    Ok(())
}

fn load_moon(
    lua: &Lua,
    script: &Rc<RefCell<ScriptState>>,
    source: &str,
    name: &str,
) -> Result<Function> {
    let cached = {
        let st = script.borrow();
        st.compile_cache.as_ref().and_then(|c| c.find(name, source))
    };
    if let Some(compiled) = cached {
        let line_tbl = lua.create_table_with_capacity(0, compiled.lines.len())?;
        for (line, pos) in &compiled.lines {
            line_tbl.raw_set(*line, *pos)?;
        }
        set_line_table(lua, name, line_tbl)?;
        let func = lua
            .load(compiled.code.as_bytes())
            .set_name(name)
            .into_function()?;
        script.borrow_mut().info.moon_cache_hits += 1;
        return Ok(func);
    }

    let to_lua: Function = lua.named_registry_value("moonscript")?;
    let (code_val, line_val): (Value, Value) = to_lua.call(source)?;
    let Value::String(code_str) = code_val else {
        let msg =
            value_as_string(&line_val).unwrap_or_else(|| "MoonScript compile error".to_owned());
        return Err(Error::runtime(msg));
    };
    let code = code_str.to_string_lossy();
    let mut lines = Vec::new();
    let mut cacheable = false;
    if let Value::Table(line_tbl) = line_val {
        let mut ok = true;
        for pair in line_tbl.pairs::<Value, Value>() {
            let (k, v) = pair?;
            let (Some(kn), Some(vn)) = (as_f64(&k), as_f64(&v)) else {
                ok = false;
                break;
            };
            lines.push((kn, vn));
        }
        cacheable = ok;
        set_line_table(lua, name, line_tbl)?;
    }
    let func = lua.load(code.as_bytes()).set_name(name).into_function()?;
    {
        let mut st = script.borrow_mut();
        st.info.moon_compiled += 1;
        if cacheable && let Some(cache) = &st.compile_cache {
            cache.store(name, source, &CompiledSource { code, lines });
        }
    }
    Ok(func)
}

fn automation_native_dir() -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("HIKARI_AUTOMATION_NATIVE_DIR") {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("automation-native");
        if sibling.is_dir() {
            return Some(sibling);
        }
    }
    if let Some(compiled) = option_env!("HIKARI_AUTOMATION_NATIVE_DIR") {
        let p = PathBuf::from(compiled);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => Some(*n),
        Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

fn as_lua_number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => Some(*n),
        Value::Integer(i) => Some(*i as f64),
        Value::String(s) => s.to_str().ok().and_then(|t| t.trim().parse::<f64>().ok()),
        _ => None,
    }
}

pub(crate) fn lift_plain(lua: &Lua, res: Result<MultiValue>) -> Result<MultiValue> {
    match res {
        Ok(mut vals) => {
            vals.push_front(Value::Boolean(true));
            Ok(vals)
        }
        Err(err) if is_cancel_error(&err) || is_slow_error(&err) => Err(err),
        Err(Error::RuntimeError(msg)) => {
            let mut mv = MultiValue::with_capacity(2);
            mv.push_back(Value::Boolean(false));
            mv.push_back(Value::String(lua.create_string(msg.as_bytes())?));
            Ok(mv)
        }
        Err(err) => Err(err),
    }
}

pub(crate) fn wrap_plain(lua: &Lua, raw: Function) -> Result<Function> {
    let wrapper: Function = match lua.named_registry_value::<Function>("__hikari_plain_wrap") {
        Ok(f) => f,
        Err(_) => {
            let f: Function = lua
                .load(
                    "local function _c(ok, ...) if not ok then error((...), 0) end return ... end\n\
                     return function(raw) return function(...) return _c(raw(...)) end end",
                )
                .eval()?;
            lua.set_named_registry_value("__hikari_plain_wrap", f.clone())?;
            f
        }
    };
    wrapper.call(raw)
}

/// Reads a file whose code is about to run, refusing content the guard doesn't let in.
fn read_code(shared: &SharedState, path: &Path) -> Result<Vec<u8>> {
    let name = path.to_string_lossy();
    let bytes = std::fs::read(path).map_err(|_| Error::runtime(format!("cannot read {name}")))?;
    let script = shared.script.borrow();
    if script
        .guard
        .as_ref()
        .is_none_or(|guard| guard_allows(guard, &name, &bytes))
    {
        return Ok(bytes);
    }
    let loading = || shared.subs.proxy.borrow().clone();
    if let Some(proxy) = shared.current_sink_proxy().or_else(loading) {
        let file = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let mut w = Writer::new();
        w.i32(ProgressEvent::Refused as i32)
            .str(file.to_string_lossy().as_bytes())
            .str(content_sha256(&bytes).as_bytes());
        proxy.progress(w.into_vec());
    }
    Err(Error::runtime(format!(
        "{name} is new or has changed, and hasn't been allowed to run"
    )))
}

fn load_file(lua: &Lua, shared: &SharedState, path: &Path) -> Result<Function> {
    let script = &shared.script;
    let bytes = read_code(shared, path)?;
    let raw = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let name = path.to_string_lossy().into_owned();
    if !name.ends_with("moon") {
        return lua.load(raw).set_name(&name).into_function();
    }
    let source = String::from_utf8_lossy(raw).into_owned();
    script
        .borrow_mut()
        .raw_moonscript
        .insert(name.clone(), source.clone());
    load_moon(lua, script, &source, &name)
}

fn module_file(lua: &Lua, script: &ScriptState, name: &str) -> Result<Option<PathBuf>> {
    let sep = std::path::MAIN_SEPARATOR;
    let module = name.replace('.', &sep.to_string());
    let package: Table = lua.globals().get("package")?;
    let mut paths: String = package.get("path")?;
    if shipped_file(script, name).is_some() {
        let shipped = format!("{}{sep}", script.shipped_include);
        for pattern in ["/?.lua", "/?/init.lua"] {
            let candidate = format!("{shipped}{pattern}").replacen("/?", &module, 1);
            let moon = format!(
                "{}.moon",
                candidate
                    .rsplit_once('.')
                    .map(|(stem, _)| stem)
                    .unwrap_or(&candidate)
            );
            if Path::new(&candidate).exists() || Path::new(&moon).exists() {
                paths = format!("{shipped}{pattern}");
                break;
            }
        }
    }
    for entry in paths.split(';').filter(|s| !s.is_empty()) {
        let mut filename = entry.replace("/?", &module);
        if filename.ends_with("lua") {
            let moon = format!(
                "{}.moon",
                filename
                    .rsplit_once('.')
                    .map(|(stem, _)| stem)
                    .unwrap_or(&filename)
            );
            if Path::new(&moon).exists() {
                filename = moon;
            }
        }
        let path = PathBuf::from(&filename);
        if path.exists() {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

fn install_sink(lua: &Lua, shared: &SharedState) -> Result<()> {
    let aegisub: Table = lua.globals().get("aegisub")?;
    let sink_proxy = shared.current_sink_proxy();
    let clock_ptr = sink_proxy
        .as_ref()
        .map(HostProxy::clock_ptr)
        .unwrap_or_else(|| ZERO_CLOCK.as_ptr().cast::<c_void>());

    let bundle: Table = match lua.named_registry_value::<Table>("__hikari_sink_bundle") {
        Ok(tbl) => tbl,
        Err(_) => {
            let send_prog_fn = {
                let shared = shared.clone();
                lua.create_function(move |_, progress: i32| {
                    if let Some(p) = shared.current_sink_proxy() {
                        let mut w = Writer::new();
                        w.i32(ProgressEvent::Set as i32).f64(f64::from(progress));
                        p.progress(w.into_vec());
                    }
                    Ok(())
                })?
            };
            let send_task_fn = {
                let shared = shared.clone();
                lua.create_function(move |_, val: Value| {
                    let text = value_as_string(&val).unwrap_or_default();
                    send_progress_event(&shared.current_sink_proxy(), ProgressEvent::Task, &text);
                    Ok(())
                })?
            };
            let send_title_fn = {
                let shared = shared.clone();
                lua.create_function(move |_, val: Value| {
                    let text = value_as_string(&val).unwrap_or_default();
                    send_progress_event(&shared.current_sink_proxy(), ProgressEvent::Title, &text);
                    Ok(())
                })?
            };
            let read_cancelled_fn = {
                let shared = shared.clone();
                lua.create_function(move |_, ()| {
                    Ok(shared.current_sink_proxy().is_none_or(|p| p.cancelled()))
                })?
            };
            let make_progress: Function = lua
                .load(
                    "local ffi = require('ffi')\n\
                     local floor, ceil, tostring, type = math.floor, math.ceil, tostring, type\n\
                     return function(send_prog, send_task, send_title, read_cancelled, load_u32_addr)\n\
                       local load_u32 = ffi.cast('uint32_t (*)(const void *)', load_u32_addr)\n\
                       local clock_ptr = nil\n\
                       local last_progress = -2147483648\n\
                       local has_sent_task = false\n\
                       local last_task_ms = 0\n\
                       local last_task_text = ''\n\
                       local pending_task = nil\n\
                       local function reset(clock_addr)\n\
                         clock_ptr = ffi.cast('const void *', clock_addr)\n\
                         last_progress = -2147483648\n\
                         has_sent_task = false\n\
                         last_task_ms = 0\n\
                         last_task_text = ''\n\
                         pending_task = nil\n\
                       end\n\
                       local function set_progress(val)\n\
                         local p = val >= 0 and floor(val) or ceil(val)\n\
                         if last_progress < p then send_prog(p) end\n\
                         last_progress = p\n\
                       end\n\
                       local function task(val)\n\
                         local text = (type(val) == 'string') and val or ((val == nil) and '' or tostring(val))\n\
                         local now = load_u32(clock_ptr)\n\
                         if not has_sent_task or (now - last_task_ms) >= 50 then\n\
                           if not has_sent_task or text ~= last_task_text then\n\
                             send_task(text)\n\
                             has_sent_task = true\n\
                             last_task_ms = now\n\
                             last_task_text = text\n\
                           end\n\
                           pending_task = nil\n\
                         elseif text == last_task_text then\n\
                           pending_task = nil\n\
                         else\n\
                           pending_task = text\n\
                         end\n\
                       end\n\
                       local function flush()\n\
                         if pending_task ~= nil then\n\
                           send_task(pending_task)\n\
                           has_sent_task = true\n\
                           last_task_ms = load_u32(clock_ptr)\n\
                           last_task_text = pending_task\n\
                           pending_task = nil\n\
                         end\n\
                       end\n\
                       local function is_cancelled()\n\
                         if pending_task ~= nil and (load_u32(clock_ptr) - last_task_ms) >= 50 then\n\
                           flush()\n\
                         end\n\
                         return read_cancelled()\n\
                       end\n\
                       return { set = set_progress, task = task, title = send_title, is_cancelled = is_cancelled }, flush, reset\n\
                     end",
                )
                .eval()?;
            let (progress, flush_fn, reset_fn): (Table, Function, Function) =
                make_progress.call((
                    send_prog_fn,
                    send_task_fn,
                    send_title_fn,
                    read_cancelled_fn,
                    LightUserData(hikari_luajit::atomic_load_u32_ptr()),
                ))?;

            let debug_out = {
                let shared = shared.clone();
                lua.create_function(move |lua, mut args: MultiValue| {
                    let mut level = -1i32;
                    if let Some(first) = args.front()
                        && let Some(given) = as_f64(first)
                    {
                        let given_i = given as i64;
                        if given_i > i64::from(shared.script.borrow().trace_level) {
                            return Ok(());
                        }
                        level = given_i.max(0) as i32;
                        args.pop_front();
                    }
                    let message = if args.len() > 1 {
                        let string_lib: Table = lua.globals().get("string")?;
                        let format_fn: Function = string_lib.get("format")?;
                        value_as_string(&format_fn.call::<Value>(args)?).unwrap_or_default()
                    } else {
                        args.front().and_then(value_as_string).unwrap_or_default()
                    };
                    if let Some(p) = shared.current_sink_proxy() {
                        let mut w = Writer::new();
                        w.i32(ProgressEvent::Log as i32)
                            .i32(level)
                            .str(message.as_bytes());
                        p.progress(w.into_vec());
                    }
                    Ok(())
                })?
            };
            let debug_tbl = lua.create_table_with_capacity(0, 1)?;
            debug_tbl.set("out", debug_out.clone())?;

            let dialog = lua.create_table_with_capacity(0, 3)?;
            {
                let shared = shared.clone();
                let raw_display =
                    lua.create_function(move |lua, (cfg, btns, ids): (Value, Value, Value)| {
                        lift_plain(
                            lua,
                            (|| -> Result<MultiValue> {
                                let sink = shared.current_sink_proxy();
                                if sink.is_none() {
                                    return Err(Error::runtime("no macro is running"));
                                }
                                if shared.script.borrow().checking {
                                    return Err(Error::runtime(
                                        "a dialog can't be shown while the menu checks the macro",
                                    ));
                                }
                                let mut request = dialog_of(cfg)?;
                                if let Value::Table(buttons) = btns {
                                    for pair in buttons.pairs::<Value, Value>() {
                                        let (_, v) = pair?;
                                        if let Some(s) = value_as_string(&v) {
                                            request.buttons.push(s);
                                        }
                                    }
                                }
                                request
                                    .button_ids
                                    .resize(request.buttons.len(), String::new());
                                if let Value::Table(id_tbl) = ids {
                                    for pair in id_tbl.pairs::<Value, Value>() {
                                        let (k, v) = pair?;
                                        let id = check_string_arg(&k)?;
                                        let label = check_string_arg(&v)?;
                                        let Some(pos) =
                                            request.buttons.iter().position(|b| b == &label)
                                        else {
                                            return Err(Error::runtime(format!(
                                                "Invalid button for id {id}"
                                            )));
                                        };
                                        request.button_ids[pos] =
                                            if is_button_id(&id) { id } else { String::new() };
                                    }
                                }
                                flush_lua_task(lua);
                                let mut w = Writer::new();
                                w.i32(Service::Dialog as i32);
                                encode_dialog_request_into(&mut w, &request);
                                let reply_raw =
                                    match sink.expect("checked above").call_raw(w.into_vec()) {
                                        Ok(bytes) => bytes,
                                        Err(Outcome::Cancelled) => return Err(cancel_error()),
                                        Err(_) => {
                                            return Err(Error::runtime(
                                                "the dialog could not be shown",
                                            ));
                                        }
                                    };
                                let Some(result) = decode_dialog_result(&reply_raw, &request)
                                else {
                                    return Err(Error::runtime(
                                        "the host returned a malformed dialog result",
                                    ));
                                };
                                let pressed = usize::try_from(result.pressed).ok();
                                let button_val = if result.pressed < 0
                                    || (request.buttons.is_empty() && result.pressed == 1)
                                    || pressed
                                        .and_then(|p| request.button_ids.get(p))
                                        .is_some_and(|id| id == "cancel")
                                {
                                    Value::Boolean(false)
                                } else if request.buttons.is_empty() {
                                    Value::String(lua.create_string(b"")?)
                                } else {
                                    let label = pressed
                                        .and_then(|p| request.buttons.get(p))
                                        .map(String::as_str)
                                        .unwrap_or("");
                                    Value::String(lua.create_string(label.as_bytes())?)
                                };
                                let values_tbl = push_dialog_values(lua, &request, result.values)?;
                                let mut mv = MultiValue::with_capacity(2);
                                mv.push_back(button_val);
                                mv.push_back(Value::Table(values_tbl));
                                Ok(mv)
                            })(),
                        )
                    })?;
                dialog.set("display", wrap_plain(lua, raw_display)?)?;
            }
            {
                let shared = shared.clone();
                dialog.set(
                    "open",
                    lua.create_function(move |lua, args: MultiValue| {
                        let get = |idx: usize| args.get(idx).cloned().unwrap_or(Value::Nil);
                        let title = check_string_arg(&get(0))?;
                        let dir = check_string_arg(&get(1))?;
                        let file = check_string_arg(&get(2))?;
                        let wildcard = check_string_arg(&get(3))?;
                        let multiple = matches!(get(4), Value::Boolean(true));
                        let must_exist = match args.get(5) {
                            None => false,
                            Some(Value::Nil) => true,
                            Some(Value::Boolean(b)) => *b,
                            Some(_) => true,
                        };
                        let reply = shared.ask_host(
                            "dialog.open",
                            HostServiceRequest {
                                service: HostService::OpenFiles,
                                integers: vec![i64::from(multiple), i64::from(must_exist)],
                                strings: vec![title, dir, file, wildcard],
                                ..HostServiceRequest::default()
                            },
                        )?;
                        let Some(reply) = reply else {
                            return Ok(Value::Nil);
                        };
                        if reply.strings.is_empty() {
                            return Ok(Value::Nil);
                        }
                        if !multiple {
                            return Ok(Value::String(
                                lua.create_string(reply.strings[0].as_bytes())?,
                            ));
                        }
                        let tbl = lua.create_table_with_capacity(reply.strings.len(), 0)?;
                        for (i, s) in reply.strings.iter().enumerate() {
                            tbl.raw_set((i + 1) as i64, s.as_str())?;
                        }
                        Ok(Value::Table(tbl))
                    })?,
                )?;
            }
            {
                let shared = shared.clone();
                dialog.set(
                    "save",
                    lua.create_function(move |lua, args: MultiValue| {
                        let get = |idx: usize| args.get(idx).cloned().unwrap_or(Value::Nil);
                        let title = check_string_arg(&get(0))?;
                        let dir = check_string_arg(&get(1))?;
                        let file = check_string_arg(&get(2))?;
                        let wildcard = check_string_arg(&get(3))?;
                        let prompt_overwrite = !matches!(get(4), Value::Boolean(true));
                        let reply = shared.ask_host(
                            "dialog.save",
                            HostServiceRequest {
                                service: HostService::SaveFile,
                                integers: vec![i64::from(prompt_overwrite)],
                                strings: vec![title, dir, file, wildcard],
                                ..HostServiceRequest::default()
                            },
                        )?;
                        let Some(reply) = reply else {
                            return Ok(Value::Nil);
                        };
                        if reply.strings.is_empty() {
                            return Ok(Value::Nil);
                        }
                        Ok(Value::String(
                            lua.create_string(reply.strings[0].as_bytes())?,
                        ))
                    })?,
                )?;
            }

            let set_undo_fn = {
                let subs = shared.subs.clone();
                lua.create_function(move |_, desc: Value| {
                    let text = check_string_arg(&desc)?;
                    subs.set_undo_point(text)
                })?
            };
            let karaoke_fn = {
                let shared = shared.clone();
                let raw_karaoke = lua.create_function(move |lua, line: Value| {
                    lift_plain(
                        lua,
                        (|| -> Result<MultiValue> {
                            shared.check_cancelled()?;
                            let Some(Entry::Dialogue(dialogue)) = lua_to_line(&line)? else {
                                return Err(Error::runtime(
                                    "You try to parse karaoke from non dialogue line",
                                ));
                            };
                            let Value::Table(tbl) = &line else {
                                unreachable!("lua_to_line already checked table");
                            };
                            fill_karaoke_data(lua, tbl, &dialogue)?;
                            let mut mv = MultiValue::with_capacity(1);
                            mv.push_back(line);
                            Ok(mv)
                        })(),
                    )
                })?;
                wrap_plain(lua, raw_karaoke)?
            };
            let peaks_fn = {
                let shared = shared.clone();
                let raw_peaks = lua.create_function(move |lua, args: MultiValue| {
                    lift_plain(
                        lua,
                        (|| -> Result<MultiValue> {
                            shared.check_cancelled()?;
                            let mut nums = [0i64; 5];
                            for (idx, slot) in nums.iter_mut().enumerate() {
                                let Some(n) = args.get(idx).and_then(as_lua_number) else {
                                    return Err(Error::runtime(
                                        "Non number argument of function get_frequency_peaks",
                                    ));
                                };
                                *slot = n as i64;
                            }
                            let [start, end, freq_start, freq_end, asked] = nums;
                            let peek = asked.clamp(0, 1000);
                            let reply = shared.ask_host(
                                "get_frequency_peaks",
                                HostServiceRequest {
                                    service: HostService::FrequencyPeaks,
                                    integers: vec![start, end, freq_start, freq_end, peek],
                                    ..HostServiceRequest::default()
                                },
                            )?;
                            let Some(reply) = reply else {
                                return Err(Error::runtime(
                                    "get_frequency_peaks needs loaded audio by FFMS2",
                                ));
                            };
                            if reply.integers.first().copied().unwrap_or(0) != 0 {
                                return Err(Error::runtime(
                                    "get_frequency_peaks cannot get audio provider",
                                ));
                            }
                            if start < 0 || end < 0 {
                                return Err(Error::runtime(
                                    "get_frequency_peaks start or end time less than zero",
                                ));
                            }
                            let mut mv = MultiValue::with_capacity(2);
                            if start >= end {
                                mv.push_back(Value::Table(lua.create_table()?));
                                return Ok(mv);
                            }
                            let peaks_slice = reply.integers.get(1..).unwrap_or(&[]);
                            let t1 = lua.create_table_with_capacity(peaks_slice.len(), 0)?;
                            for (i, &v) in peaks_slice.iter().enumerate() {
                                t1.raw_set((i + 1) as i64, v)?;
                            }
                            mv.push_back(Value::Table(t1));
                            if peek > 0 {
                                return Ok(mv);
                            }
                            let t2 = lua.create_table_with_capacity(reply.numbers.len(), 0)?;
                            for (i, &v) in reply.numbers.iter().enumerate() {
                                t2.raw_set((i + 1) as i64, v as i64)?;
                            }
                            mv.push_back(Value::Table(t2));
                            Ok(mv)
                        })(),
                    )
                })?;
                wrap_plain(lua, raw_peaks)?
            };

            let tbl = lua.create_table_with_capacity(0, 9)?;
            tbl.raw_set("reset", reset_fn)?;
            tbl.raw_set("flush", flush_fn)?;
            tbl.raw_set("progress", progress)?;
            tbl.raw_set("debug", debug_tbl)?;
            tbl.raw_set("log", debug_out.clone())?;
            tbl.raw_set("dialog", dialog)?;
            tbl.raw_set("set_undo_point", set_undo_fn)?;
            tbl.raw_set("parse_karaoke_data", karaoke_fn.clone())?;
            tbl.raw_set("get_frequency_peaks", peaks_fn)?;
            lua.set_named_registry_value(REG_HOST_DEBUG_OUT, debug_out)?;
            lua.set_named_registry_value(REG_HOST_PARSE_KARAOKE, karaoke_fn)?;
            lua.set_named_registry_value("__hikari_sink_bundle", tbl.clone())?;
            tbl
        }
    };

    let reset_fn: Function = bundle.raw_get("reset")?;
    reset_fn.call::<()>(LightUserData(clock_ptr))?;
    lua.set_named_registry_value("__hikari_flush_task", bundle.raw_get::<Value>("flush")?)?;
    aegisub.raw_set("progress", bundle.raw_get::<Value>("progress")?)?;
    aegisub.raw_set("debug", bundle.raw_get::<Value>("debug")?)?;
    aegisub.raw_set("log", bundle.raw_get::<Value>("log")?)?;
    aegisub.raw_set("dialog", bundle.raw_get::<Value>("dialog")?)?;
    aegisub.raw_set("set_undo_point", bundle.raw_get::<Value>("set_undo_point")?)?;
    aegisub.raw_set(
        "parse_karaoke_data",
        bundle.raw_get::<Value>("parse_karaoke_data")?,
    )?;
    aegisub.raw_set(
        "get_frequency_peaks",
        bundle.raw_get::<Value>("get_frequency_peaks")?,
    )?;
    Ok(())
}

fn remove_sink(lua: &Lua) -> Result<()> {
    if let Ok(bundle) = lua.named_registry_value::<Table>("__hikari_sink_bundle")
        && let Ok(reset_fn) = bundle.raw_get::<Function>("reset")
    {
        let _ = reset_fn.call::<()>(LightUserData(ZERO_CLOCK.as_ptr().cast::<c_void>()));
    }
    let aegisub: Table = lua.globals().get("aegisub")?;
    aegisub.set("progress", Value::Nil)?;
    aegisub.set("debug", Value::Nil)?;
    aegisub.set("log", Value::Nil)?;
    aegisub.set("dialog", Value::Nil)?;
    aegisub.set("set_undo_point", Value::Nil)?;
    aegisub.set("parse_karaoke_data", Value::Nil)?;
    aegisub.set("get_frequency_peaks", Value::Nil)?;
    Ok(())
}

fn install_aegisub(lua: &Lua, shared: &SharedState) -> Result<()> {
    let aegisub = lua.create_table_with_capacity(0, 28)?;

    {
        let shared = shared.clone();
        aegisub.set(
            "register_macro",
            lua.create_function(move |lua, args: MultiValue| {
                let name = check_string_arg(args.front().unwrap_or(&Value::Nil))?;
                // MUST KILL: the description is read from the stack top, not argument 2
                let desc = args.back().and_then(value_as_string).unwrap_or_default();
                let Some(Value::Function(run_fn)) = args.get(2).cloned() else {
                    return Err(Error::runtime(
                        "The macro processing function must be a function",
                    ));
                };
                let validate_fn = match args.get(3).cloned() {
                    Some(Value::Function(f)) => Some(f),
                    _ => None,
                };
                let isactive_fn = match args.get(4).cloned() {
                    Some(Value::Function(f)) => Some(f),
                    _ => None,
                };
                let mut st = shared.script.borrow_mut();
                if st.info.macros.iter().any(|m| m.name == name) {
                    return Err(Error::runtime(format!(
                        "Macro named '{}' is already defined in the script '{}'",
                        name,
                        pretty_name(&st.path)
                    )));
                }
                let has_validate = validate_fn.is_some();
                let has_is_active = isactive_fn.is_some();
                let entry = FeatureEntry {
                    run: lua.create_registry_value(run_fn)?,
                    validate: match validate_fn {
                        Some(f) => Some(lua.create_registry_value(f)?),
                        None => None,
                    },
                    isactive: match isactive_fn {
                        Some(f) => Some(lua.create_registry_value(f)?),
                        None => None,
                    },
                };
                st.features.push(entry);
                st.info.macros.push(ScriptMacro {
                    name,
                    description: desc,
                    has_validate,
                    has_is_active,
                });
                Ok(())
            })?,
        )?;
    }

    {
        let shared = shared.clone();
        aegisub.set(
            "register_filter",
            lua.create_function(move |lua, args: MultiValue| {
                let name = check_string_arg(args.front().unwrap_or(&Value::Nil))?;
                let description = args.get(1).and_then(value_as_string).unwrap_or_default();
                let priority = args.get(2).and_then(as_f64).unwrap_or(0.0) as i32;
                let Some(Value::Function(run_fn)) = args.get(3).cloned() else {
                    return Err(Error::runtime(
                        "The filter processing function must be a function",
                    ));
                };
                let config_fn = match args.get(4).cloned() {
                    Some(Value::Function(f)) => Some(f),
                    _ => None,
                };
                let has_config = config_fn.is_some();
                let entry = FilterEntry {
                    run: lua.create_registry_value(run_fn)?,
                    config: match config_fn {
                        Some(f) => Some(lua.create_registry_value(f)?),
                        None => None,
                    },
                };
                let mut st = shared.script.borrow_mut();
                st.filters.push(entry);
                st.info.filters.push(ScriptFilter {
                    name,
                    description,
                    priority,
                    has_config,
                });
                Ok(())
            })?,
        )?;
    }

    aegisub.set(
        "cancel",
        lua.create_function(|_, ()| -> Result<()> { Err(cancel_error()) })?,
    )?;
    aegisub.set("lua_automation_version", 4i64)?;

    let version = lua.create_table_with_capacity(0, 5)?;
    version.set("string", "3.5.1")?;
    version.set("major", 3i64)?;
    version.set("minor", 5i64)?;
    version.set("patch", 1i64)?;
    version.set("build", 9914i64)?;
    aegisub.set("version", version)?;

    {
        let shared = shared.clone();
        aegisub.set(
            "gettext",
            lua.create_function(move |lua, args: MultiValue| {
                let Some(first) = args.front() else {
                    return Err(Error::runtime(
                        "bad argument #1 (string expected, got no value)",
                    ));
                };
                let source = match first {
                    Value::String(s) => s.as_bytes().to_vec(),
                    other => value_as_string(other)
                        .ok_or_else(|| {
                            Error::runtime(format!(
                                "bad argument #1 (string expected, got {})",
                                other.type_name()
                            ))
                        })?
                        .into_bytes(),
                };
                let source_is_utf8 = std::str::from_utf8(&source).is_ok();
                let source_str = String::from_utf8_lossy(&source).into_owned();
                let reply = shared.ask_host(
                    "gettext",
                    HostServiceRequest {
                        service: HostService::Gettext,
                        strings: vec![source_str.clone()],
                        ..HostServiceRequest::default()
                    },
                )?;
                let bytes = match reply.and_then(|r| r.strings.into_iter().next()) {
                    Some(answer) => {
                        if source_is_utf8 {
                            answer.into_bytes()
                        } else {
                            Vec::new()
                        }
                    }
                    None => source,
                };
                let nul_end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                lua.create_string(&bytes[..nul_end])
            })?,
        )?;
    }

    {
        let shared = shared.clone();
        let raw_extents =
            lua.create_function(move |lua, (style_val, text_val): (Value, Value)| {
                lift_plain(
                    lua,
                    (|| -> Result<MultiValue> {
                        let Value::Table(style_tbl) = &style_val else {
                            return Err(Error::runtime(
                                "First argument of text_extents must be a table",
                            ));
                        };
                        let text = text_to_measure(&text_val)?;
                        let text = text.as_str();
                        let proxy = shared.current_service_proxy();
                        let mut st = shared.script.borrow_mut();
                        let fast =
                            try_read_plain_style_table(lua, style_tbl, &mut st.style_scratch)?;
                        let extents = match fast {
                            Some(false) => return Ok(MultiValue::new()),
                            Some(true) => {
                                shared.check_cancelled()?;
                                let mut ask_single = |style: &[String], t: &str| match &proxy {
                                    Some(p) => p.ask_host_text_extents(style, t),
                                    None => Ok(None),
                                };
                                let ScriptState {
                                    style_scratch,
                                    caches,
                                    ..
                                } = &mut *st;
                                match caches.measure_with_scratch(
                                    |key_out| format_raw_style_key(style_scratch, key_out),
                                    |fields_out| {
                                        populate_raw_style_fields(style_scratch, fields_out)
                                    },
                                    text,
                                    &mut ask_single,
                                ) {
                                    Ok(ext) => ext,
                                    Err(Outcome::Cancelled) => return Err(cancel_error()),
                                    Err(_) => {
                                        return Err(Error::runtime(
                                            "aegisub.text_extents: host service failed",
                                        ));
                                    }
                                }
                            }
                            None => {
                                drop(st);
                                let Some(Entry::Style(style)) = lua_to_line(&style_val)? else {
                                    return Ok(MultiValue::new());
                                };
                                shared.check_cancelled()?;
                                let mut ask = |req: HostServiceRequest| match &proxy {
                                    Some(p) => p.ask_host(req),
                                    None => Ok(None),
                                };
                                match shared.script.borrow_mut().caches.measure(
                                    &style.fields,
                                    text,
                                    &mut ask,
                                ) {
                                    Ok(ext) => ext,
                                    Err(Outcome::Cancelled) => return Err(cancel_error()),
                                    Err(_) => {
                                        return Err(Error::runtime(
                                            "aegisub.text_extents: host service failed",
                                        ));
                                    }
                                }
                            }
                        };
                        let Some(e) = extents else {
                            return Ok(MultiValue::new());
                        };
                        let mut mv = MultiValue::with_capacity(4);
                        mv.push_back(Value::Number(e.width));
                        mv.push_back(Value::Number(e.height));
                        mv.push_back(Value::Number(e.descent));
                        mv.push_back(Value::Number(e.ext_lead));
                        Ok(mv)
                    })(),
                )
            })?;
        let wrapped = wrap_plain(lua, raw_extents)?;
        let make_cached: Function = lua
            .load(
                r#"
                local raw = ...
                local type = type
                local getmetatable = getmetatable
                local tostring = tostring
                local cache = {}
                local size = 0
                local hits = 0
                local function clear()
                    cache = {}
                    size = 0
                    hits = 0
                end
                local function cached(style, text)
                    if type(style) == "table" and type(text) == "string"
                        and getmetatable(style) == nil and style.class == "style" then
                        local fn = style.fontname
                        local fs = style.fontsize
                        local b = style.bold
                        local it = style.italic
                        local u = style.underline
                        local st = style.strikeout
                        local sx = style.scale_x
                        local sy = style.scale_y
                        local sp = style.spacing
                        local enc = style.encoding
                        if (fn == nil or type(fn) == "string")
                            and (fs == nil or type(fs) == "number")
                            and (sx == nil or type(sx) == "number")
                            and (sy == nil or type(sy) == "number")
                            and (sp == nil or type(sp) == "number")
                            and (enc == nil or type(enc) == "number") then
                            local key = (fn or "") .. "\0" .. tostring(fs) .. "\0"
                                .. tostring(b) .. "\0" .. tostring(it) .. "\0"
                                .. tostring(u) .. "\0" .. tostring(st) .. "\0"
                                .. tostring(sx) .. "\0" .. tostring(sy) .. "\0"
                                .. tostring(sp) .. "\0" .. tostring(enc)
                            local bucket = cache[key]
                            if bucket ~= nil then
                                local entry = bucket[text]
                                if entry ~= nil then
                                    hits = hits + 1
                                    if hits < 512 then
                                        if entry == false then
                                            return
                                        end
                                        return entry[1], entry[2], entry[3], entry[4]
                                    end
                                    hits = 0
                                end
                            end
                            local w, h, d, e = raw(style, text)
                            if size < 4096 then
                                if bucket == nil then
                                    bucket = {}
                                    cache[key] = bucket
                                end
                                if bucket[text] == nil then
                                    size = size + 1
                                end
                                if w ~= nil then
                                    bucket[text] = { w, h, d, e }
                                else
                                    bucket[text] = false
                                end
                            end
                            return w, h, d, e
                        end
                    end
                    return raw(style, text)
                end
                return cached, clear
                "#,
            )
            .into_function()?;
        let (cached_extents, clear_extents): (Function, Function) = make_cached.call(wrapped)?;
        lua.set_named_registry_value("__hikari_clear_extents_cache", clear_extents)?;
        lua.set_named_registry_value(REG_HOST_TEXT_EXTENTS, cached_extents.clone())?;
        aegisub.set("text_extents", cached_extents)?;
    }

    {
        let shared_many = shared.clone();
        let karaskel_impl = lua.create_table_with_capacity(0, 3)?;
        let raw_many = lua.create_function(
            move |lua, (style_val, texts_val, count_val): (Value, Value, Value)| {
                lift_plain(lua, (|| -> Result<MultiValue> {
                    if !matches!(style_val, Value::Table(_)) {
                        return Err(Error::runtime(
                            "First argument of text_extents must be a table",
                        ));
                    }
                    let Value::Table(texts_tbl) = texts_val else {
                        return Err(Error::runtime("bad argument #2 (table expected)"));
                    };
                    let count = match count_val {
                        Value::Nil => texts_tbl.raw_len(),
                        v => as_f64(&v)
                            .ok_or_else(|| Error::runtime("bad argument #3 (number expected)"))?
                            .max(0.0) as usize,
                    };
                    let mut texts = Vec::with_capacity(count.min(4096));
                    for i in 1..=count {
                        let v: Value = texts_tbl.raw_get(i as i64)?;
                        let Some(s) = value_as_string(&v) else {
                            return Err(Error::runtime(format!(
                                "Second argument of text_extents must be a string but is of type {}",
                                v.type_name()
                            )));
                        };
                        texts.push(s);
                    }
                    let out = lua.create_table_with_capacity(
                        texts.len().saturating_mul(4).min(16_384),
                        0,
                    )?;
                    let Some(Entry::Style(style)) = lua_to_line(&style_val)? else {
                        let mut mv = MultiValue::with_capacity(1);
                        mv.push_back(Value::Table(out));
                        return Ok(mv);
                    };
                    shared_many.check_cancelled()?;
                    let proxy = shared_many.current_service_proxy();
                    let mut ask = |req: HostServiceRequest| match &proxy {
                        Some(p) => p.ask_host(req),
                        None => Ok(None),
                    };
                    let measured = match shared_many.script.borrow_mut().caches.measure_many(
                        &style.fields,
                        &texts,
                        &mut ask,
                    ) {
                        Ok(ext) => ext,
                        Err(Outcome::Cancelled) => return Err(cancel_error()),
                        Err(_) => {
                            return Err(Error::runtime(
                                "aegisub.text_extents: host service failed",
                            ));
                        }
                    };
                    for (i, item) in measured.into_iter().enumerate() {
                        if let Some(e) = item {
                            let base = (i * 4) as i64;
                            out.raw_set(base + 1, e.width)?;
                            out.raw_set(base + 2, e.height)?;
                            out.raw_set(base + 3, e.descent)?;
                            out.raw_set(base + 4, e.ext_lead)?;
                        }
                    }
                    let mut mv = MultiValue::with_capacity(1);
                    mv.push_back(Value::Table(out));
                    Ok(mv)
                })())
            },
        )?;
        karaskel_impl.set("measure_many", wrap_plain(lua, raw_many)?)?;
        karaskel_tables::install(lua, shared, &karaskel_impl)?;
        aegisub.set("__karaskel_impl", karaskel_impl)?;
    }

    {
        let shared = shared.clone();
        aegisub.set(
            "frame_from_ms",
            lua.create_function(move |_, val: Value| {
                shared.check_cancelled()?;
                let ms = as_f64(&val).unwrap_or(0.0) as i64;
                let proxy = shared.current_service_proxy();
                let mut ask = |req: HostServiceRequest| match &proxy {
                    Some(p) => p.ask_host(req),
                    None => Ok(None),
                };
                let mut st = shared.script.borrow_mut();
                match st.caches.frame_times(&mut ask) {
                    Ok(Some(times)) => Ok(Value::Number(times.frame_from_ms(ms) as f64)),
                    Ok(None) => Ok(Value::Nil),
                    Err(Outcome::Cancelled) => Err(cancel_error()),
                    Err(_) => Err(Error::runtime("aegisub.frame_from_ms: host service failed")),
                }
            })?,
        )?;
    }

    {
        let shared = shared.clone();
        aegisub.set(
            "ms_from_frame",
            lua.create_function(move |_, val: Value| {
                shared.check_cancelled()?;
                let frame = as_f64(&val).unwrap_or(0.0) as i64;
                let proxy = shared.current_service_proxy();
                let mut ask = |req: HostServiceRequest| match &proxy {
                    Some(p) => p.ask_host(req),
                    None => Ok(None),
                };
                let mut st = shared.script.borrow_mut();
                match st.caches.frame_times(&mut ask) {
                    Ok(Some(times)) => Ok(Value::Number(times.ms_from_frame(frame) as f64)),
                    Ok(None) => Ok(Value::Nil),
                    Err(Outcome::Cancelled) => Err(cancel_error()),
                    Err(_) => Err(Error::runtime("aegisub.ms_from_frame: host service failed")),
                }
            })?,
        )?;
    }

    {
        let shared = shared.clone();
        aegisub.set(
            "video_size",
            lua.create_function(move |_, ()| {
                let reply = shared.ask_host(
                    "video_size",
                    HostServiceRequest {
                        service: HostService::VideoSize,
                        ..HostServiceRequest::default()
                    },
                )?;
                let Some(reply) = reply else {
                    return Ok(MultiValue::new());
                };
                let i = |idx: usize| reply.integers.get(idx).copied().unwrap_or(0);
                let ar = (i(2) as f32) / (i(3) as f32);
                let ar_type = if ar == 1.0 {
                    0.0
                } else if ar > 1.33 && ar < 1.34 {
                    1.0
                } else if ar > 1.77 && ar < 1.78 {
                    2.0
                } else {
                    4.0
                };
                let mut mv = MultiValue::with_capacity(4);
                mv.push_back(Value::Number(i(0) as f64));
                mv.push_back(Value::Number(i(1) as f64));
                mv.push_back(Value::Number(f64::from(ar)));
                mv.push_back(Value::Number(ar_type));
                Ok(mv)
            })?,
        )?;
    }

    {
        let shared = shared.clone();
        aegisub.set(
            "keyframes",
            lua.create_function(move |lua, ()| {
                let reply = shared.ask_host(
                    "keyframes",
                    HostServiceRequest {
                        service: HostService::Keyframes,
                        ..HostServiceRequest::default()
                    },
                )?;
                let Some(reply) = reply else {
                    return Ok(Value::Nil);
                };
                let tbl = lua.create_table_with_capacity(reply.integers.len(), 0)?;
                for (i, &kf) in reply.integers.iter().enumerate() {
                    tbl.raw_set((i + 1) as i64, kf as f64)?;
                }
                Ok(Value::Table(tbl))
            })?,
        )?;
    }

    {
        let shared = shared.clone();
        aegisub.set(
            "decode_path",
            lua.create_function(move |_, path_val: Value| {
                let path = check_string_arg(&path_val)?;
                let reply = shared.ask_host(
                    "decode_path",
                    HostServiceRequest {
                        service: HostService::DecodePath,
                        strings: vec![path.clone()],
                        ..HostServiceRequest::default()
                    },
                )?;
                Ok(reply
                    .and_then(|r| r.strings.into_iter().next())
                    .unwrap_or(path))
            })?,
        )?;
    }

    aegisub.set(
        "__init_clipboard",
        lua.create_function(|lua, ()| create_clipboard_table(lua))?,
    )?;

    {
        let shared = shared.clone();
        aegisub.set(
            "file_name",
            lua.create_function(move |lua, ()| {
                let reply = shared.ask_host(
                    "file_name",
                    HostServiceRequest {
                        service: HostService::FileName,
                        ..HostServiceRequest::default()
                    },
                )?;
                let Some(reply) = reply else {
                    return Ok(Value::Nil);
                };
                let s = reply.strings.first().map(String::as_str).unwrap_or("");
                Ok(Value::String(lua.create_string(s.as_bytes())?))
            })?,
        )?;
    }

    {
        let shared = shared.clone();
        aegisub.set(
            "project_properties",
            lua.create_function(move |lua, ()| {
                let reply = shared.ask_host(
                    "project_properties",
                    HostServiceRequest {
                        service: HostService::ProjectProperties,
                        ..HostServiceRequest::default()
                    },
                )?;
                let Some(reply) = reply else {
                    return Ok(Value::Nil);
                };
                let info_val = |key: &str| {
                    let st = shared.subs.staged.borrow();
                    if !st.live {
                        return String::new();
                    }
                    st.lists
                        .info
                        .iter()
                        .find(|line| line.key == key)
                        .map(|line| line.value.clone())
                        .unwrap_or_default()
                };
                let tbl = lua.create_table_with_capacity(0, 14)?;
                for key in [
                    "automation_scripts",
                    "export_filters",
                    "export_encoding",
                    "style_storage",
                ] {
                    tbl.set(key, info_val(key))?;
                }
                tbl.set("video_zoom", reply.numbers.first().copied())?;
                for key in ["ar_value", "scroll_position", "active_row", "ar_mode"] {
                    tbl.set(key, info_val(key))?;
                }
                tbl.set(
                    "video_position",
                    reply.integers.first().copied().unwrap_or(0) as f64,
                )?;
                let str_at = |idx: usize| reply.strings.get(idx).map(String::as_str);
                tbl.set("audio_file", str_at(0))?;
                tbl.set("video_file", str_at(1))?;
                tbl.set("keyframes_file", str_at(2))?;
                tbl.set("timecodes_file", str_at(3))?;
                Ok(Value::Table(tbl))
            })?,
        )?;
    }

    {
        let shared = shared.clone();
        aegisub.set(
            "get_audio_selection",
            lua.create_function(move |_, ()| {
                let reply = shared.ask_host(
                    "get_audio_selection",
                    HostServiceRequest {
                        service: HostService::AudioSelection,
                        ..HostServiceRequest::default()
                    },
                )?;
                let Some(reply) = reply else {
                    return Ok(MultiValue::new());
                };
                let mut mv = MultiValue::with_capacity(2);
                mv.push_back(Value::Number(
                    reply.integers.first().copied().unwrap_or(0) as f64
                ));
                mv.push_back(Value::Number(
                    reply.integers.get(1).copied().unwrap_or(0) as f64
                ));
                Ok(mv)
            })?,
        )?;
    }

    {
        let shared = shared.clone();
        aegisub.set(
            "set_status_text",
            lua.create_function(move |_, val: Value| {
                let text = check_string_arg(&val)?;
                let reply = shared.ask_host(
                    "set_status_text",
                    HostServiceRequest {
                        service: HostService::StatusText,
                        strings: vec![text],
                        ..HostServiceRequest::default()
                    },
                )?;
                if reply.is_none() {
                    let mut mv = MultiValue::with_capacity(1);
                    mv.push_back(Value::Nil);
                    return Ok(mv);
                }
                Ok(MultiValue::new())
            })?,
        )?;
    }

    {
        let shared = shared.clone();
        aegisub.set(
            "get_frame",
            lua.create_function(move |lua, (num, with_subs): (i64, Value)| {
                let with_subtitles = matches!(with_subs, Value::Boolean(true));
                let reply = shared.ask_host(
                    "get_frame",
                    HostServiceRequest {
                        service: HostService::FrameSize,
                        integers: vec![num, i64::from(with_subtitles)],
                        ..HostServiceRequest::default()
                    },
                )?;
                let Some(reply) = reply else {
                    return Ok(Value::Nil);
                };
                let width = reply.integers.first().copied().unwrap_or(0).max(0) as usize;
                let height = reply.integers.get(1).copied().unwrap_or(0).max(0) as usize;
                let frame = VideoFrame {
                    number: num,
                    with_subtitles,
                    width,
                    height,
                    pixel_reads: 0,
                    data: Vec::new(),
                    shared: shared.clone(),
                };
                Ok(Value::UserData(lua.create_userdata(frame)?))
            })?,
        )?;
    }

    let gui = lua.create_table_with_capacity(0, 5)?;
    {
        let shared = shared.clone();
        gui.set(
            "get_cursor",
            lua.create_function(move |_, ()| {
                let reply = shared.ask_host(
                    "gui.get_cursor",
                    HostServiceRequest {
                        service: HostService::EditorCursor,
                        ..HostServiceRequest::default()
                    },
                )?;
                Ok(reply
                    .map(|r| Value::Number((r.integers.first().copied().unwrap_or(0) + 1) as f64))
                    .unwrap_or(Value::Nil))
            })?,
        )?;
    }
    {
        let shared = shared.clone();
        gui.set(
            "set_cursor",
            lua.create_function(move |_, pos: i64| {
                let _ = shared.ask_host(
                    "gui.set_cursor",
                    HostServiceRequest {
                        service: HostService::SetEditorCursor,
                        integers: vec![pos - 1],
                        ..HostServiceRequest::default()
                    },
                )?;
                Ok(())
            })?,
        )?;
    }
    {
        let shared = shared.clone();
        gui.set(
            "get_selection",
            lua.create_function(move |_, ()| {
                let reply = shared.ask_host(
                    "gui.get_selection",
                    HostServiceRequest {
                        service: HostService::EditorSelection,
                        ..HostServiceRequest::default()
                    },
                )?;
                let Some(reply) = reply else {
                    return Ok(MultiValue::new());
                };
                let a = reply.integers.first().copied().unwrap_or(0) + 1;
                let b = reply.integers.get(1).copied().unwrap_or(0) + 1;
                let mut mv = MultiValue::with_capacity(2);
                mv.push_back(Value::Number(a.min(b) as f64));
                mv.push_back(Value::Number(a.max(b) as f64));
                Ok(mv)
            })?,
        )?;
    }
    {
        let shared = shared.clone();
        gui.set(
            "set_selection",
            lua.create_function(move |_, (start, end): (i64, i64)| {
                let _ = shared.ask_host(
                    "gui.set_selection",
                    HostServiceRequest {
                        service: HostService::SetEditorSelection,
                        integers: vec![start - 1, end - 1],
                        ..HostServiceRequest::default()
                    },
                )?;
                Ok(())
            })?,
        )?;
    }
    {
        let shared = shared.clone();
        gui.set(
            "is_modified",
            lua.create_function(move |_, ()| {
                let reply = shared.ask_host(
                    "gui.is_modified",
                    HostServiceRequest {
                        service: HostService::EditorModified,
                        ..HostServiceRequest::default()
                    },
                )?;
                Ok(reply
                    .map(|r| Value::Boolean(r.integers.first().copied().unwrap_or(0) != 0))
                    .unwrap_or(Value::Nil))
            })?,
        )?;
    }
    aegisub.set("gui", gui)?;

    let hikari = lua.create_table_with_capacity(0, 4)?;
    {
        let subs = shared.subs.clone();
        hikari.set(
            "sources",
            lua.create_function(move |lua, ()| subs.hikari_sources(lua))?,
        )?;
    }
    {
        let subs = shared.subs.clone();
        hikari.set(
            "set_source",
            lua.create_function(move |_, (line, src): (i64, i64)| {
                subs.hikari_set_source(line, src)
            })?,
        )?;
    }
    {
        let subs = shared.subs.clone();
        hikari.set(
            "report",
            lua.create_function(move |_, val: Value| subs.hikari_report(check_string_arg(&val)?))?,
        )?;
    }
    {
        let start = shared.script.borrow().start_instant;
        hikari.set(
            "clock",
            lua.create_function(move |_, ()| Ok(start.elapsed().as_secs_f64()))?,
        )?;
    }
    aegisub.set("hikari", hikari)?;

    let text_outline = {
        let shared = shared.clone();
        lua.create_function(move |lua, args: MultiValue| {
            let no = || {
                let mut mv = MultiValue::with_capacity(1);
                mv.push_back(Value::Boolean(false));
                mv
            };
            let Some(Value::String(family)) = args.front() else {
                return Ok(no());
            };
            let Some(Value::String(text)) = args.get(9) else {
                return Ok(no());
            };
            let mut flags = Vec::with_capacity(4);
            for i in 1..=4 {
                let Some(Value::Boolean(b)) = args.get(i) else {
                    return Ok(no());
                };
                flags.push(i64::from(*b));
            }
            let mut style = vec![family.to_string_lossy()];
            for i in 5..=8 {
                let Some(n) = args.get(i).and_then(as_f64) else {
                    return Ok(no());
                };
                style.push(format!("{n}"));
            }
            let reply = shared.ask_host(
                "text_to_shape",
                HostServiceRequest {
                    service: HostService::TextOutline,
                    integers: flags,
                    strings: vec![text.to_string_lossy()],
                    style,
                    ..HostServiceRequest::default()
                },
            )?;
            let Some(reply) = reply else {
                return Ok(no());
            };
            if reply.strings.is_empty() || reply.numbers.len() != 4 {
                return Ok(no());
            }
            let mut mv = MultiValue::with_capacity(6);
            mv.push_back(Value::Boolean(true));
            mv.push_back(Value::String(
                lua.create_string(reply.strings[0].as_bytes())?,
            ));
            for n in reply.numbers {
                mv.push_back(Value::Number(n));
            }
            Ok(mv)
        })?
    };

    shape_tables::install(lua, &aegisub, text_outline)?;
    util_impl::install(lua, &aegisub)?;

    lua.globals().set("aegisub", aegisub)?;
    Ok(())
}

fn install_loaders(lua: &Lua, shared: &SharedState) -> Result<()> {
    let globals = lua.globals();
    globals.set("dofile", Value::Nil)?;
    globals.set("loadfile", Value::Nil)?;

    {
        let shared = shared.clone();
        globals.set(
            "include",
            lua.create_function(move |lua, arg: Value| {
                let script = &shared.script;
                let filename = check_string_arg(&arg)?;
                let mut filepath = PathBuf::new();
                if filename.contains('/') || filename.contains('\\') {
                    filepath = PathBuf::from(&filename);
                }
                if !filepath.exists()
                    && let Some(shipped) = shipped_file(&script.borrow(), &filename)
                {
                    filepath = shipped;
                }
                if !filepath.exists() {
                    let dirs = script.borrow().include_path.clone();
                    for dir in dirs {
                        let cand = PathBuf::from(&dir).join(&filename);
                        if cand.exists() {
                            filepath = cand;
                            break;
                        }
                    }
                }
                if !filepath.exists() {
                    return Err(Error::runtime(format!(
                        "Lua include not found: {}",
                        filepath.to_string_lossy()
                    )));
                }
                note_loaded(&mut script.borrow_mut(), &filepath);
                let func = load_file(lua, &shared, &filepath).map_err(|err| {
                    Error::runtime(format!("Error loading Lua include \"{filename}\":\n{err}"))
                })?;
                func.call::<MultiValue>(()).map_err(|err| {
                    if is_cancel_error(&err) || is_slow_error(&err) {
                        err
                    } else {
                        Error::runtime(format!("Error running Lua include \"{filename}\":\n{err}"))
                    }
                })
            })?,
        )?;
    }

    let package: Table = globals.get("package")?;
    let mut package_path = String::new();
    for dir in &shared.script.borrow().include_path {
        let norm = dir.replace('\\', "/");
        package_path.push_str(&norm);
        package_path.push_str("/?.lua;");
        package_path.push_str(&norm);
        package_path.push_str("/?/init.lua;");
    }
    if let Some(native_dir) = automation_native_dir() {
        let norm = native_dir.to_string_lossy().replace('\\', "/");
        package_path.push_str(&norm);
        package_path.push_str("/?.lua;");
    }
    package.set("path", package_path)?;

    let loaders: Table = package.get("loaders")?;
    let loader_shared = shared.clone();
    loaders.raw_set(
        2i64,
        lua.create_function(move |lua, name_val: Value| {
            let shared = &loader_shared;
            let script = &shared.script;
            let name = check_string_arg(&name_val)?;
            let found = module_file(lua, &script.borrow(), &name)?;
            let Some(filepath) = found else {
                return Ok(Value::Nil);
            };
            note_loaded(&mut script.borrow_mut(), &filepath);
            let func = load_file(lua, shared, &filepath).map_err(|err| {
                Error::runtime(format!(
                    "Error loading Lua module \"{}\":\n{err}",
                    filepath.to_string_lossy()
                ))
            })?;
            Ok(Value::Function(func))
        })?,
    )?;

    let (to_lua, line_tables): (Function, Table) = lua
        .load("return require('moonscript').to_lua, require('moonscript.line_tables')")
        .eval()?;
    lua.set_named_registry_value("moonscript", to_lua)?;
    lua.set_named_registry_value("moonscript line tables", line_tables)?;
    let guard = shared.script.borrow().guard.clone();
    if let Some(guard) = guard {
        guard_other_loaders(lua, shared, guard)?;
    }
    Ok(())
}

fn check_native(guard: &ScriptGuard, name: &str) -> Result<()> {
    if guard_allows_native(guard, name) {
        return Ok(());
    }
    Err(Error::runtime(format!(
        "{name} can't be loaded: native libraries run only from your own script folders"
    )))
}

/// Puts the guard in front of what loads code without `include` or `require`'s own file loader.
fn guard_other_loaders(lua: &Lua, shared: &SharedState, mut guard: ScriptGuard) -> Result<()> {
    let package: Table = lua.globals().get("package")?;
    let system_modules: String = package.get("cpath")?;
    guard.free_folders.extend(
        system_modules
            .split(';')
            .map(Path::new)
            .filter(|entry| entry.is_absolute())
            .filter_map(|entry| Some(entry.parent()?.to_string_lossy().into_owned())),
    );
    let guard = Rc::new(guard);
    let for_library = Rc::clone(&guard);
    let check_library = lua.create_function(move |_, name: Value| {
        value_as_string(&name).map_or(Ok(()), |name| check_native(&for_library, &name))
    })?;
    let check_module = lua.create_function(move |lua, name: Value| {
        let name = check_string_arg(&name)?;
        let cpath: String = lua.globals().get::<Table>("package")?.get("cpath")?;
        let root = name.split('.').next().unwrap_or(&name).to_owned();
        for module in [name, root] {
            let file = module.replace('.', std::path::MAIN_SEPARATOR_STR);
            let found = cpath
                .split(';')
                .map(|entry| entry.replace('?', &file))
                .find(|candidate| Path::new(candidate).is_file());
            if let Some(found) = found {
                check_native(&guard, &found)?;
            }
        }
        Ok(())
    })?;
    let for_moon = shared.clone();
    let read_moon = lua.create_function(move |_, path: String| {
        read_code(&for_moon, Path::new(&path))
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    })?;
    lua.load(
        r#"
local check_library, check_module, read_moon = ...
local function checked(check, load)
    return function(name, ...)
        check(name)
        return load(name, ...)
    end
end
for i = 3, #package.loaders do
    package.loaders[i] = checked(check_module, package.loaders[i])
end
package.loadlib = checked(check_library, package.loadlib)
local ffi = require("ffi")
ffi.load = checked(check_library, ffi.load)
for _, name in ipairs { "moonscript", "moonscript.base" } do
    local found, moon = pcall(require, name)
    if found and type(moon) == "table" and moon.loadfile then
        local loadstring = moon.loadstring
        moon.loadfile = function(path, ...)
            local read, text = pcall(read_moon, path)
            if not read then
                return nil, tostring(text)
            end
            return loadstring(text, "@" .. tostring(path), ...)
        end
        moon.dofile = function(...)
            return assert(moon.loadfile(...))()
        end
    end
end
"#,
    )
    .set_name("=guard")
    .call::<()>((check_library, check_module, read_moon))
}

fn strip_string_location(msg: &str) -> &str {
    if let Some(rest) = msg.strip_prefix("[string ")
        && let Some(close) = rest.find("]:")
    {
        let after_bracket = &rest[close + 2..];
        let digits = after_bracket.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && let Some(tail) = after_bracket[digits..].strip_prefix(": ")
        {
            return tail;
        }
    }
    msg
}

fn moon_line(lua: &Lua, script: &Rc<RefCell<ScriptState>>, lua_line: i64, file: &str) -> i64 {
    if lua_line <= 0 {
        return lua_line;
    }
    let Ok(tables) = lua.named_registry_value::<Table>("moonscript line tables") else {
        return lua_line;
    };
    let Ok(Value::Table(file_tbl)) = tables.raw_get::<Value>(file) else {
        return lua_line;
    };
    let Ok(pos_val) = file_tbl.raw_get::<Value>(lua_line) else {
        return lua_line;
    };
    let Some(char_pos) = as_f64(&pos_val).map(|n| n.max(0.0) as usize) else {
        return lua_line;
    };
    let st = script.borrow();
    let Some(raw) = st.raw_moonscript.get(file) else {
        return lua_line;
    };
    let prefix_len = char_pos.min(raw.len());
    raw.as_bytes()[..prefix_len]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as i64
        + 1
}

fn value_to_lua_string(lua: &Lua, val: &Value) -> Option<String> {
    if let Some(s) = value_as_string(val) {
        return Some(s);
    }
    let tostring: Function = lua.globals().get("tostring").ok()?;
    value_as_string(&tostring.call::<Value>(val.clone()).ok()?)
}

fn install_trace_handler(lua: &Lua, script: &Rc<RefCell<ScriptState>>) -> Result<()> {
    let script_ref = Rc::clone(script);
    let handler = lua.create_function(move |lua, err_val: Value| -> Result<Value> {
        let Some(raw_msg) = value_to_lua_string(lua, &err_val) else {
            return Ok(err_val);
        };
        if raw_msg.contains(crate::subs::CANCEL_MARKER)
            || raw_msg.contains(crate::subs::SLOW_MARKER)
        {
            return Ok(Value::String(lua.create_string(raw_msg.as_bytes())?));
        }
        let message = strip_string_location(&raw_msg).to_owned();
        let debug_tbl: Table = lua.globals().get("debug")?;
        let getinfo: Function = debug_tbl.get("getinfo")?;
        let mut frames = String::new();
        let mut level = 2i64;
        loop {
            let info_val: Value = getinfo.call((level, "Snl"))?;
            let Value::Table(ar) = info_val else {
                break;
            };
            level += 1;
            let what = ar
                .get::<Value>("what")
                .ok()
                .and_then(|v| value_as_string(&v))
                .unwrap_or_default();
            if what.starts_with('t') {
                frames.push_str("(tail call)");
                continue;
            }
            let raw_source = ar
                .get::<Value>("source")
                .ok()
                .and_then(|v| value_as_string(&v))
                .unwrap_or_default();
            let is_c = raw_source == "=[C]";
            let file = if is_c {
                "<C function>".to_owned()
            } else {
                raw_source.clone()
            };
            let is_moon = !is_c && file.ends_with(".moon");
            let real_line = |line: i64| {
                if is_moon {
                    moon_line(lua, &script_ref, line, &file)
                } else {
                    line
                }
            };
            let currentline = ar
                .get::<Value>("currentline")
                .ok()
                .and_then(|v| as_f64(&v))
                .unwrap_or(-1.0) as i64;
            let linedefined = ar
                .get::<Value>("linedefined")
                .ok()
                .and_then(|v| as_f64(&v))
                .unwrap_or(0.0) as i64;
            let lastlinedefined = ar
                .get::<Value>("lastlinedefined")
                .ok()
                .and_then(|v| as_f64(&v))
                .unwrap_or(0.0) as i64;
            let namewhat = ar
                .get::<Value>("namewhat")
                .ok()
                .and_then(|v| value_as_string(&v))
                .unwrap_or_default();
            let mut function = ar
                .get::<Value>("name")
                .ok()
                .and_then(|v| value_as_string(&v))
                .unwrap_or_default();
            if what.starts_with('m') {
                function.push_str(" <main>");
            } else if what.starts_with('C') {
                function.push('?');
            } else if namewhat.is_empty() {
                function.push_str(&format!(
                    " <anonymous function at lines {}-{}>",
                    real_line(linedefined),
                    real_line(lastlinedefined - 1)
                ));
            }
            frames.push_str(&format!(
                "File \"{file}\", line {} {function}\n{message}\n\n",
                real_line(currentline)
            ));
        }
        if frames.is_empty() {
            frames = message;
        }
        Ok(Value::String(lua.create_string(frames.as_bytes())?))
    })?;
    lua.set_named_registry_value("__hikari_trace_handler", handler)?;
    let runner: Function = lua
        .load(
            r#"
            local handler = ...
            return function(fn, ...)
                local args = { ... }
                local n = select('#', ...)
                return xpcall(function() return fn(unpack(args, 1, n)) end, handler)
            end
            "#,
        )
        .call(lua.named_registry_value::<Function>("__hikari_trace_handler")?)?;
    lua.set_named_registry_value("__hikari_xpcall", runner)?;
    Ok(())
}

fn call_traced(lua: &Lua, func: &Function, mut args: MultiValue) -> Result<MultiValue> {
    let runner: Function = lua.named_registry_value("__hikari_xpcall")?;
    args.push_front(Value::Function(func.clone()));
    let mut results: MultiValue = runner.call(args)?;
    let ok = results
        .pop_front()
        .is_some_and(|v| !matches!(v, Value::Nil | Value::Boolean(false)));
    if ok {
        Ok(results)
    } else {
        let err_msg = results
            .pop_front()
            .and_then(|v| value_to_lua_string(lua, &v))
            .unwrap_or_else(|| "Lua error".to_owned());
        Err(Error::runtime(err_msg))
    }
}

fn format_error(lua: &Lua, err: &Error) -> String {
    match err {
        Error::SyntaxError { message, .. } => message.clone(),
        Error::RuntimeError(s)
        | Error::CallbackError {
            cause: _,
            traceback: s,
        } => s.clone(),
        other => traceback_string(lua, &other.to_string(), 1),
    }
}

fn send_macro_result(proxy: &HostProxy, result: &MacroResult) {
    let bytes = encode_macro_result_lazy(result);
    if bytes.len() > MAX_PAYLOAD {
        let msg = format!(
            "the macro's changes are {} MB, too large to send back; the limit is {} MB",
            bytes.len() >> 20,
            MAX_PAYLOAD >> 20
        );
        proxy.finish(Outcome::Failed, msg.into_bytes());
        return;
    }
    proxy.finish(Outcome::Ok, bytes);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunMode {
    Run,
    RunValidated,
    Validate,
}

struct LuaWorker {
    lua: Option<Lua>,
    shared: SharedState,
}

impl LuaWorker {
    fn new() -> Self {
        Self {
            lua: None,
            shared: SharedState::new(),
        }
    }

    fn handle_payload(&mut self, payload: &[u8], proxy: HostProxy) {
        let mut reader = Reader::new(payload);
        let cmd = Command::from_i32(reader.i32());
        if !reader.ok() {
            proxy.finish(Outcome::InvalidInput, b"malformed command".to_vec());
            return;
        }
        match cmd {
            Some(Command::Load) => self.handle_load(&mut reader, payload.len(), &proxy),
            Some(Command::Run) => self.handle_run(&mut reader, payload.len(), &proxy, RunMode::Run),
            Some(Command::RunValidated) => {
                self.handle_run(&mut reader, payload.len(), &proxy, RunMode::RunValidated)
            }
            Some(Command::Validate) => {
                self.handle_run(&mut reader, payload.len(), &proxy, RunMode::Validate)
            }
            Some(Command::Check) => self.handle_check(&mut reader, payload.len(), &proxy),
            Some(Command::RunFilter) => self.handle_run_filter(&mut reader, payload.len(), &proxy),
            Some(Command::FilterConfig) => {
                self.handle_filter_config(&mut reader, payload.len(), &proxy)
            }
            Some(Command::RunNodes) => self.handle_run_nodes(&mut reader, payload.len(), &proxy),
            None => proxy.finish(Outcome::Unsupported, Vec::new()),
        }
    }

    fn handle_run_nodes(&self, reader: &mut Reader<'_>, payload_size: usize, proxy: &HostProxy) {
        let Some(call) = hikari_lua_protocol::decode_node_call(reader, payload_size) else {
            proxy.finish(Outcome::InvalidInput, b"malformed RunNodes".to_vec());
            return;
        };
        match run_nodes_call(&call) {
            Ok(bytes) => proxy.finish(Outcome::Ok, bytes),
            Err(msg) => proxy.finish(Outcome::Failed, msg.into_bytes()),
        }
    }

    fn handle_load(&mut self, reader: &mut Reader<'_>, payload_len: usize, proxy: &HostProxy) {
        let path = String::from_utf8_lossy(reader.str()).into_owned();
        let shared_include = String::from_utf8_lossy(reader.str()).into_owned();
        let trace_level = reader.i32();
        let compile_cache = String::from_utf8_lossy(reader.str()).into_owned();
        let mut guard = match decode_guard(reader, payload_len) {
            Some(guard) if !path.is_empty() => guard,
            _ => {
                proxy.finish(Outcome::InvalidInput, b"malformed Load".to_vec());
                return;
            }
        };
        if let Some(guard) = &mut guard
            && let Some(native) = automation_native_dir()
        {
            let native = native.to_string_lossy().into_owned();
            guard.free_folders.push(native);
        }
        if self.lua.is_some() {
            proxy.finish(
                Outcome::Failed,
                b"a script is already loaded; reload starts a new helper".to_vec(),
            );
            return;
        }

        let builtin = is_builtin_script(&path);
        let path_buf = PathBuf::from(&path);
        let sep = std::path::MAIN_SEPARATOR;
        let mut include_path = Vec::new();
        if !builtin && let Some(parent) = path_buf.parent() {
            include_path.push(format!("{}{sep}", parent.to_string_lossy()));
        }
        let mut shipped_include = String::new();
        for dir in shared_include.split('\n') {
            include_path.push(format!("{dir}{sep}"));
            shipped_include = dir.to_owned();
        }

        let compiler_source = std::fs::read(Path::new(&shipped_include).join("moonscript.lua"))
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_else(|_| "moonscript".to_owned());

        {
            let mut st = self.shared.script.borrow_mut();
            *st = ScriptState {
                path: path_buf.clone(),
                include_path,
                shipped_include,
                compile_cache: (!compile_cache.is_empty())
                    .then(|| CompileCache::new(&compile_cache, &compiler_source)),
                guard,
                trace_level,
                ..ScriptState::default()
            };
        }

        ensure_regex_backend();
        let lua = match new_lua() {
            Ok(lua) => lua,
            Err(_) => {
                proxy.finish(Outcome::Failed, b"Could not initialize Lua state".to_vec());
                return;
            }
        };

        let fail = |this: &mut Self, msg: String| {
            *this.shared.script.borrow_mut() = ScriptState::default();
            *this.shared.subs.proxy.borrow_mut() = None;
            install_clipboard_backend(None);
            this.lua = None;
            proxy.finish(Outcome::Failed, msg.into_bytes());
        };

        if let Err(err) = install_loaders(&lua, &self.shared) {
            return fail(self, format_error(&lua, &err));
        }
        if let Err(err) = install_trace_handler(&lua, &self.shared.script) {
            return fail(self, format_error(&lua, &err));
        }
        if let Err(err) = lua.set_named_registry_value("filename", path.as_str()) {
            return fail(self, format_error(&lua, &err));
        }
        if let Err(err) = install_aegisub(&lua, &self.shared) {
            return fail(self, format_error(&lua, &err));
        }

        *self.shared.subs.proxy.borrow_mut() = Some(proxy.clone());
        install_clipboard_backend(Some(Arc::new(ProxyClipboard::new(proxy.clone()))));
        self.shared.script.borrow_mut().caches.clear();

        let chunk = if builtin {
            let shared_builtin = self.shared.clone();
            match lua.create_function(move |lua, ()| kara_templater::load(lua, &shared_builtin)) {
                Ok(func) => func,
                Err(err) => return fail(self, format_error(&lua, &err)),
            }
        } else {
            match load_file(&lua, &self.shared, &path_buf) {
                Ok(func) => func,
                Err(err) => return fail(self, format_error(&lua, &err)),
            }
        };

        self.shared.script.borrow_mut().top_level = true;
        let run_res = call_traced(&lua, &chunk, MultiValue::new());
        self.shared.script.borrow_mut().top_level = false;
        *self.shared.subs.proxy.borrow_mut() = None;
        install_clipboard_backend(None);

        if let Err(err) = run_res {
            let msg = format!(
                "Error initializing Lua script \"{}\":\n\n{}.",
                pretty_name(&path_buf),
                format_error(&lua, &err)
            );
            return fail(self, msg);
        }

        let is_auto3 = matches!(
            lua.globals().get::<Value>("version").ok(),
            Some(Value::Integer(3)) | Some(Value::Number(3.0))
        );
        if is_auto3 {
            return fail(
                self,
                "You are trying to load an Automation 3 script as an Automation 4 script. Automation 3 is no longer supported."
                    .to_owned(),
            );
        }

        let global_str = |key: &str| {
            lua.globals()
                .get::<Value>(key)
                .ok()
                .and_then(|v| value_as_string(&v))
                .unwrap_or_default()
        };

        let info = {
            let mut st = self.shared.script.borrow_mut();
            st.info.name = global_str("script_name");
            st.info.description = global_str("script_description");
            st.info.author = global_str("script_author");
            st.info.version = global_str("script_version");
            if st.info.name.is_empty() {
                st.info.name = pretty_name(&path_buf);
            }
            st.info.clone()
        };

        let _ = lua.gc_collect();
        self.lua = Some(lua);
        proxy.finish(Outcome::Ok, encode_info(&info));
    }

    fn begin_request(&self, lua: &Lua, staged: Staged, proxy: &HostProxy) -> Result<()> {
        *self.shared.subs.staged.borrow_mut() = staged;
        *self.shared.subs.proxy.borrow_mut() = Some(proxy.clone());
        *self.shared.sink_proxy.borrow_mut() = Some(proxy.clone());
        install_clipboard_backend(Some(Arc::new(ProxyClipboard::new(proxy.clone()))));
        let mut st = self.shared.script.borrow_mut();
        st.caches.clear();
        drop(st);
        if let Ok(clear_fn) = lua.named_registry_value::<Function>("__hikari_clear_extents_cache") {
            let _ = clear_fn.call::<()>(());
        }
        install_sink(lua, &self.shared)
    }

    fn end_request(&self, lua: &Lua) {
        flush_lua_task(lua);
        let _ = lua.set_named_registry_value("__hikari_flush_task", Value::Nil);
        self.shared.subs.staged.borrow_mut().live = false;
        *self.shared.subs.proxy.borrow_mut() = None;
        *self.shared.sink_proxy.borrow_mut() = None;
        if let Ok(clear_fn) = lua.named_registry_value::<Function>("__hikari_clear_extents_cache") {
            let _ = clear_fn.call::<()>(());
        }
        install_clipboard_backend(None);
        let _ = remove_sink(lua);
    }

    fn push_macro_args(&self, lua: &Lua) -> Result<(Value, Table, i64)> {
        let ud = create_subtitles_userdata(lua, self.shared.subs.clone())?;
        let st = self.shared.subs.staged.borrow();
        let selected = lua.create_table_with_capacity(st.lists.selected.len(), 0)?;
        for (i, &row) in st.lists.selected.iter().enumerate() {
            selected.raw_set((i + 1) as i64, row)?;
        }
        let active = i64::from(st.lists.active);
        Ok((ud, selected, active))
    }

    fn handle_run(
        &mut self,
        reader: &mut Reader<'_>,
        payload_size: usize,
        proxy: &HostProxy,
        mode: RunMode,
    ) {
        let index = reader.i32();
        let snapshot = decode_snapshot_lazy(reader, payload_size);
        let (Some(snapshot), true) = (snapshot, reader.ok()) else {
            proxy.finish(Outcome::InvalidInput, b"malformed Run".to_vec());
            return;
        };
        let Some(lua) = self.lua.as_ref() else {
            proxy.finish(Outcome::Failed, b"no script is loaded".to_vec());
            return;
        };
        let feature_count = self.shared.script.borrow().features.len();
        if index < 0 || (index as usize) >= feature_count {
            proxy.finish(Outcome::InvalidInput, b"no such macro".to_vec());
            return;
        }
        let idx = index as usize;

        let can_modify = snapshot.can_modify;
        let staged = Staged::new(snapshot, can_modify);
        if let Err(err) = self.begin_request(lua, staged, proxy) {
            proxy.finish(Outcome::Failed, format_error(lua, &err).into_bytes());
            return;
        }

        if mode != RunMode::Run {
            let old_offset = {
                let st = self.shared.subs.staged.borrow();
                (st.lists.info.len() + st.lists.styles.len()) as i32 + 1
            };
            let validate_fn = {
                let st = self.shared.script.borrow();
                st.features[idx]
                    .validate
                    .as_ref()
                    .and_then(|k| lua.registry_value::<Function>(k).ok())
            };
            if let Some(vfn) = validate_fn {
                let args = match self.push_macro_args(lua) {
                    Ok(args) => args,
                    Err(err) => {
                        self.end_request(lua);
                        proxy.finish(Outcome::Failed, format_error(lua, &err).into_bytes());
                        return;
                    }
                };
                let mut mv = MultiValue::with_capacity(3);
                mv.push_back(args.0);
                mv.push_back(Value::Table(args.1));
                mv.push_back(Value::Integer(args.2));
                match call_traced(lua, &vfn, mv) {
                    Ok(mut res) => {
                        let valid_val = res.pop_front().unwrap_or(Value::Nil);
                        let valid = !matches!(valid_val, Value::Nil | Value::Boolean(false));
                        if !valid {
                            let result = MacroResult {
                                valid: false,
                                ..MacroResult::default()
                            };
                            self.end_request(lua);
                            send_macro_result(proxy, &result);
                            return;
                        }
                    }
                    Err(err) => {
                        let result = MacroResult {
                            valid: false,
                            validation_error: format!(
                                "Runtime error in Lua macro validation function:\n{}",
                                format_error(lua, &err)
                            ),
                            ..MacroResult::default()
                        };
                        self.end_request(lua);
                        send_macro_result(proxy, &result);
                        return;
                    }
                }
            }
            if mode == RunMode::Validate {
                let result = MacroResult::default();
                self.end_request(lua);
                send_macro_result(proxy, &result);
                return;
            }
            let mut st = self.shared.subs.staged.borrow_mut();
            let shift = (st.lists.info.len() + st.lists.styles.len()) as i32 + 1 - old_offset;
            for row in &mut st.lists.selected {
                *row += shift;
            }
            if st.lists.active != 0 {
                st.lists.active += shift;
            }
        }

        {
            let mut w = Writer::new();
            w.i32(ProgressEvent::Started as i32);
            proxy.progress(w.into_vec());
        }

        let run_fn = {
            let st = self.shared.script.borrow();
            lua.registry_value::<Function>(&st.features[idx].run)
        };
        let run_fn = match run_fn {
            Ok(f) => f,
            Err(err) => {
                self.end_request(lua);
                proxy.finish(Outcome::Failed, format_error(lua, &err).into_bytes());
                return;
            }
        };
        let args = match self.push_macro_args(lua) {
            Ok(args) => args,
            Err(err) => {
                self.end_request(lua);
                proxy.finish(Outcome::Failed, format_error(lua, &err).into_bytes());
                return;
            }
        };

        let mut mv = MultiValue::with_capacity(3);
        mv.push_back(args.0);
        mv.push_back(Value::Table(args.1));
        mv.push_back(Value::Integer(args.2));
        self.shared.subs.staged.borrow_mut().can_set_undo = true;
        let call_res = call_traced(lua, &run_fn, mv);
        self.shared.subs.staged.borrow_mut().can_set_undo = false;

        match call_res {
            Ok(mut res) => {
                let sel_val = res.pop_front().unwrap_or(Value::Nil);
                let act_val = res.pop_front().unwrap_or(Value::Nil);
                let mut result = MacroResult::default();
                {
                    let mut st = self.shared.subs.staged.borrow_mut();
                    if !st.modified_since_undo_point
                        && let Some(last) = st.undo_steps.pop()
                    {
                        result.undo_description = last.description;
                    }
                    result.undo_steps = std::mem::take(&mut st.undo_steps);
                    result.info = std::mem::take(&mut st.lists.info);
                    result.styles = std::mem::take(&mut st.lists.styles);
                    result.dialogues = st.take_dialogues();
                    result.report = std::mem::take(&mut st.report);
                }
                if let Some(a) = as_f64(&act_val) {
                    result.active = Some(a as i32);
                }
                if let Value::Table(sel_tbl) = sel_val {
                    let mut selected = Vec::new();
                    for pair in sel_tbl.pairs::<Value, Value>() {
                        if let Ok((_, v)) = pair
                            && let Some(n) = as_f64(&v)
                        {
                            selected.push(n as i32);
                        }
                    }
                    result.selected = Some(selected);
                }
                self.end_request(lua);
                send_macro_result(proxy, &result);
            }
            Err(err) => {
                let cancelled = is_cancel_error(&err) || proxy.cancelled();
                let msg = format_error(lua, &err);
                self.end_request(lua);
                if cancelled {
                    proxy.finish(Outcome::Cancelled, Vec::new());
                } else {
                    proxy.finish(Outcome::Failed, msg.into_bytes());
                }
            }
        }
    }

    fn handle_check(&mut self, reader: &mut Reader<'_>, payload_size: usize, proxy: &HostProxy) {
        let budget_ms = reader.i32();
        let snapshot = decode_snapshot_lazy(reader, payload_size);
        let (Some(snapshot), true) = (snapshot, reader.ok() && budget_ms > 0) else {
            proxy.finish(Outcome::InvalidInput, b"malformed Check".to_vec());
            return;
        };
        let Some(lua) = self.lua.as_ref() else {
            proxy.finish(Outcome::Failed, b"no script is loaded".to_vec());
            return;
        };
        let budget = Duration::from_millis(budget_ms as u64);
        let jit_was_on: bool = lua
            .load("local on = jit and jit.status and jit.status(); if jit then jit.flush(); jit.off() end; return on == true")
            .eval()
            .unwrap_or(false);

        self.shared.script.borrow_mut().checking = true;
        let macro_count = self.shared.script.borrow().info.macros.len();
        let mut checks = Vec::new();
        let mut cancelled = false;

        for i in 0..macro_count {
            if cancelled {
                break;
            }
            let (has_validate, has_is_active) = {
                let st = self.shared.script.borrow();
                let m = &st.info.macros[i];
                (m.has_validate, m.has_is_active)
            };
            if !has_validate && !has_is_active {
                continue;
            }
            let mut c = MacroCheck {
                index: i as i32,
                ..MacroCheck::default()
            };
            let staged = Staged::new(snapshot.clone(), snapshot.can_modify);
            if self.begin_request(lua, staged, proxy).is_err() {
                break;
            }
            *self.shared.subs.proxy.borrow_mut() = None;

            let validate_fn = {
                let st = self.shared.script.borrow();
                st.features[i]
                    .validate
                    .as_ref()
                    .and_then(|k| lua.registry_value::<Function>(k).ok())
            };
            if let Some(vfn) = validate_fn {
                match self.call_within_budget(lua, &vfn, budget, proxy) {
                    Ok((valid_val, help_val)) => {
                        c.verdict = if matches!(valid_val, Value::Nil | Value::Boolean(false)) {
                            MacroCheckVerdict::Invalid
                        } else {
                            MacroCheckVerdict::Valid
                        };
                        if let Value::String(s) = help_val {
                            c.help = s.to_string_lossy();
                        }
                    }
                    Err(BudgetEnd::Cancelled) => cancelled = true,
                    Err(BudgetEnd::Slow) => c.verdict = MacroCheckVerdict::TooSlow,
                    Err(BudgetEnd::Raised(msg)) => {
                        c.verdict = MacroCheckVerdict::Failed;
                        c.help = msg;
                    }
                }
            }

            if !cancelled {
                let active_fn = {
                    let st = self.shared.script.borrow();
                    st.features[i]
                        .isactive
                        .as_ref()
                        .and_then(|k| lua.registry_value::<Function>(k).ok())
                };
                if let Some(afn) = active_fn {
                    match self.call_within_budget(lua, &afn, budget, proxy) {
                        Ok((active_val, _)) => {
                            c.active =
                                Some(!matches!(active_val, Value::Nil | Value::Boolean(false)));
                        }
                        Err(BudgetEnd::Cancelled) => cancelled = true,
                        Err(BudgetEnd::Slow | BudgetEnd::Raised(_)) => {}
                    }
                }
            }

            self.end_request(lua);
            checks.push(c);
        }

        self.shared.script.borrow_mut().checking = false;
        if jit_was_on {
            let _ = lua.load("if jit then jit.on() end").exec();
        }
        if cancelled {
            proxy.finish(Outcome::Cancelled, Vec::new());
            return;
        }
        proxy.finish(Outcome::Ok, encode_macro_checks(&checks));
    }

    fn call_within_budget(
        &self,
        lua: &Lua,
        func: &Function,
        budget: Duration,
        proxy: &HostProxy,
    ) -> std::result::Result<(Value, Value), BudgetEnd> {
        let deadline = Instant::now() + budget;
        let p = proxy.clone();
        let _ = lua.set_hook(
            HookTriggers::new().every_nth_instruction(1024),
            move |_, _| {
                if p.cancelled() {
                    return Err(cancel_error());
                }
                if Instant::now() >= deadline {
                    return Err(slow_error());
                }
                Ok(VmState::Continue)
            },
        );
        let args = self
            .push_macro_args(lua)
            .map_err(|e| BudgetEnd::Raised(format_error(lua, &e)))?;
        let mut mv = MultiValue::with_capacity(3);
        mv.push_back(args.0);
        mv.push_back(Value::Table(args.1));
        mv.push_back(Value::Integer(args.2));
        let res = call_traced(lua, func, mv);
        lua.remove_hook();
        match res {
            Ok(mut vals) => {
                let a = vals.pop_front().unwrap_or(Value::Nil);
                let b = vals.pop_front().unwrap_or(Value::Nil);
                Ok((a, b))
            }
            Err(err) if is_cancel_error(&err) || proxy.cancelled() => Err(BudgetEnd::Cancelled),
            Err(err) if is_slow_error(&err) => Err(BudgetEnd::Slow),
            Err(err) => Err(BudgetEnd::Raised(format_error(lua, &err))),
        }
    }

    fn handle_run_filter(
        &mut self,
        reader: &mut Reader<'_>,
        payload_size: usize,
        proxy: &HostProxy,
    ) {
        let index = reader.i32();
        let Some(lua) = self.lua.as_ref() else {
            proxy.finish(Outcome::Failed, b"no script is loaded".to_vec());
            return;
        };
        let filter_count = self.shared.script.borrow().filters.len();
        if !reader.ok() || index < 0 || (index as usize) >= filter_count {
            proxy.finish(Outcome::InvalidInput, b"no such filter".to_vec());
            return;
        }
        let settings = decode_dialog_request(reader.bytes());
        let snapshot = decode_snapshot_lazy(reader, payload_size);
        let (Some(settings), Some(snapshot), true) = (settings, snapshot, reader.ok()) else {
            proxy.finish(Outcome::InvalidInput, b"malformed RunFilter".to_vec());
            return;
        };
        let can_modify = snapshot.can_modify;
        let staged = Staged::new(snapshot, can_modify);
        if let Err(err) = self.begin_request(lua, staged, proxy) {
            proxy.finish(Outcome::Failed, format_error(lua, &err).into_bytes());
            return;
        }
        {
            let mut w = Writer::new();
            w.i32(ProgressEvent::Started as i32);
            proxy.progress(w.into_vec());
        }
        let run_fn = {
            let st = self.shared.script.borrow();
            lua.registry_value::<Function>(&st.filters[index as usize].run)
        };
        let ud = create_subtitles_userdata(lua, self.shared.subs.clone());
        let vals = push_dialog_values(lua, &settings, initial_dialog_result(&settings).values);
        let call_res = match (run_fn, ud, vals) {
            (Ok(f), Ok(u), Ok(v)) => {
                let mut mv = MultiValue::with_capacity(2);
                mv.push_back(u);
                mv.push_back(Value::Table(v));
                call_traced(lua, &f, mv).map(|_| ())
            }
            (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => Err(e),
        };
        match call_res {
            Ok(()) => {
                let mut result = MacroResult::default();
                {
                    let mut st = self.shared.subs.staged.borrow_mut();
                    result.info = std::mem::take(&mut st.lists.info);
                    result.styles = std::mem::take(&mut st.lists.styles);
                    result.dialogues = st.take_dialogues();
                    result.report = std::mem::take(&mut st.report);
                }
                self.end_request(lua);
                send_macro_result(proxy, &result);
            }
            Err(err) => {
                let cancelled = is_cancel_error(&err) || proxy.cancelled();
                let msg = format_error(lua, &err);
                self.end_request(lua);
                if cancelled {
                    proxy.finish(Outcome::Cancelled, Vec::new());
                } else {
                    proxy.finish(Outcome::Failed, msg.into_bytes());
                }
            }
        }
    }

    fn handle_filter_config(
        &mut self,
        reader: &mut Reader<'_>,
        payload_size: usize,
        proxy: &HostProxy,
    ) {
        let index = reader.i32();
        let Some(lua) = self.lua.as_ref() else {
            proxy.finish(Outcome::Failed, b"no script is loaded".to_vec());
            return;
        };
        let filter_count = self.shared.script.borrow().filters.len();
        if !reader.ok() || index < 0 || (index as usize) >= filter_count {
            proxy.finish(Outcome::InvalidInput, b"no such filter".to_vec());
            return;
        }
        let snapshot = decode_snapshot_lazy(reader, payload_size);
        let (Some(snapshot), true) = (snapshot, reader.ok()) else {
            proxy.finish(Outcome::InvalidInput, b"malformed FilterConfig".to_vec());
            return;
        };
        let config_fn = {
            let st = self.shared.script.borrow();
            st.filters[index as usize]
                .config
                .as_ref()
                .and_then(|k| lua.registry_value::<Function>(k).ok())
        };
        let Some(cfg_fn) = config_fn else {
            proxy.finish(
                Outcome::Ok,
                encode_dialog_request(&DialogRequest::default()),
            );
            return;
        };
        let staged = Staged::new(snapshot, false);
        if let Err(err) = self.begin_request(lua, staged, proxy) {
            proxy.finish(Outcome::Failed, format_error(lua, &err).into_bytes());
            return;
        }
        let _ = remove_sink(lua);
        let ud = create_subtitles_userdata(lua, self.shared.subs.clone());
        let stored = lua.create_table();
        let res = match (ud, stored) {
            (Ok(u), Ok(s)) => {
                let mut mv = MultiValue::with_capacity(2);
                mv.push_back(u);
                mv.push_back(Value::Table(s));
                call_traced(lua, &cfg_fn, mv)
                    .and_then(|mut vals| dialog_of(vals.pop_front().unwrap_or(Value::Nil)))
            }
            (Err(e), _) | (_, Err(e)) => Err(e),
        };
        self.end_request(lua);
        match res {
            Ok(req) => proxy.finish(Outcome::Ok, encode_dialog_request(&req)),
            Err(err) => {
                let msg = format!(
                    "Runtime error in Lua config dialog function:\n{}",
                    format_error(lua, &err)
                );
                proxy.finish(Outcome::Failed, msg.into_bytes());
            }
        }
    }
}

enum BudgetEnd {
    Cancelled,
    Slow,
    Raised(String),
}

fn run_nodes_call(call: &hikari_lua_protocol::NodeCall) -> std::result::Result<Vec<u8>, String> {
    let lua = hikari_luajit::new_sandboxed_lua()
        .map_err(|_| "Could not initialize Lua state".to_owned())?;
    lua_nodes::eval_node_call(&lua, call)
}

struct WorkerRequest {
    payload: Vec<u8>,
    ops_tx: Sender<HostOp>,
    cancelled: Arc<AtomicBool>,
    clock_ms: Arc<AtomicU32>,
}

/// Runs the HKRI helper protocol loop directly on the calling thread with zero worker-thread hop overhead.
pub fn run_helper(
    name: &[u8],
    version: u16,
    input: impl std::io::Read + Send + 'static,
    output: impl std::io::Write + Send + 'static,
) -> hikari_helper_endpoint::Exit {
    let mut state = LuaWorker::new();
    run_direct_endpoint(name, version, input, output, |payload, proxy| {
        state.handle_payload(payload, proxy);
    })
}

/// HKRI helper-endpoint handler executing Lua automation scripts and node batches on a dedicated LuaJIT thread.
pub struct LuaHelperHandler {
    req_tx: Option<Sender<WorkerRequest>>,
    worker: Option<JoinHandle<()>>,
}

impl Default for LuaHelperHandler {
    fn default() -> Self {
        Self::new()
    }
}

impl LuaHelperHandler {
    pub fn new() -> Self {
        let (req_tx, req_rx): (Sender<WorkerRequest>, Receiver<WorkerRequest>) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut state = LuaWorker::new();
            while let Ok(req) = req_rx.recv() {
                let proxy = HostProxy::new(req.ops_tx, req.cancelled, req.clock_ms);
                state.handle_payload(&req.payload, proxy);
            }
        });
        Self {
            req_tx: Some(req_tx),
            worker: Some(worker),
        }
    }
}

impl Drop for LuaHelperHandler {
    fn drop(&mut self) {
        self.req_tx.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Handler for LuaHelperHandler {
    fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
        let Some(tx) = &self.req_tx else {
            responder.finish(Outcome::Failed, b"lua worker stopped");
            return;
        };
        let (ops_tx, ops_rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(responder.cancelled()));
        let started = Instant::now();
        let clock_ms = Arc::new(AtomicU32::new(0));
        if tx
            .send(WorkerRequest {
                payload: request.payload.to_vec(),
                ops_tx,
                cancelled: Arc::clone(&cancelled),
                clock_ms: Arc::clone(&clock_ms),
            })
            .is_err()
        {
            responder.finish(Outcome::Failed, b"lua worker stopped");
            return;
        }
        loop {
            match ops_rx.recv_timeout(CANCEL_POLL_INTERVAL) {
                Ok(HostOp::Progress(bytes)) => {
                    clock_ms.store(started.elapsed().as_millis() as u32, Ordering::Release);
                    responder.progress(&bytes);
                }
                Ok(HostOp::ServiceCall { payload, reply }) => {
                    let result = responder.call(&payload);
                    clock_ms.store(started.elapsed().as_millis() as u32, Ordering::Release);
                    if responder.cancelled() {
                        cancelled.store(true, Ordering::Release);
                    }
                    reply.complete(result);
                }
                Ok(HostOp::Finish { outcome, payload }) => {
                    responder.finish(outcome, &payload);
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {
                    clock_ms.store(started.elapsed().as_millis() as u32, Ordering::Release);
                    if responder.cancelled() {
                        cancelled.store(true, Ordering::Release);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    responder.finish(Outcome::Failed, b"lua worker disconnected");
                    break;
                }
            }
        }
    }
}
