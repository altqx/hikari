use mlua::ffi::{self, lua_Integer, lua_State};
use mlua::{Function, Lua, Result, Table, Value};
use std::ffi::{c_char, c_int};

const KEYS_REG_NAME: &std::ffi::CStr = c"__hikari_subs_keys";
const FAST_SUBS_MT_NAME: &std::ffi::CStr = c"__hikari_fast_subs_mt";

const SUBS_KEYS: &[&[u8]] = &[
    b"section",          // 1
    b"raw",              // 2
    b"key",              // 3
    b"value",            // 4
    b"class",            // 5
    b"[Script Info]",    // 6
    b"info",             // 7
    b"[V4+ Styles]",     // 8
    b"style",            // 9
    b"name",             // 10
    b"fontname",         // 11
    b"fontsize",         // 12
    b"color1",           // 13
    b"color2",           // 14
    b"color3",           // 15
    b"color4",           // 16
    b"bold",             // 17
    b"italic",           // 18
    b"underline",        // 19
    b"strikeout",        // 20
    b"scale_x",          // 21
    b"scale_y",          // 22
    b"spacing",          // 23
    b"angle",            // 24
    b"borderstyle",      // 25
    b"outline",          // 26
    b"shadow",           // 27
    b"align",            // 28
    b"margin_l",         // 29
    b"margin_r",         // 30
    b"margin_t",         // 31
    b"margin_b",         // 32
    b"encoding",         // 33
    b"relative_to",      // 34
    b"[Events]",         // 35
    b"comment",          // 36
    b"layer",            // 37
    b"start_time",       // 38
    b"end_time",         // 39
    b"actor",            // 40
    b"effect",           // 41
    b"text",             // 42
    b"text_translation", // 43
    b"extra",            // 44
    b"dialogue",         // 45
];

const K_SECTION: lua_Integer = 1;
const K_RAW: lua_Integer = 2;
const K_KEY: lua_Integer = 3;
const K_VALUE: lua_Integer = 4;
const K_CLASS: lua_Integer = 5;
const K_SEC_INFO: lua_Integer = 6;
const K_CLS_INFO: lua_Integer = 7;
const K_SEC_STYLES: lua_Integer = 8;
const K_STYLE: lua_Integer = 9;
const K_NAME: lua_Integer = 10;
const K_FONTNAME: lua_Integer = 11;
const K_FONTSIZE: lua_Integer = 12;
const K_COLOR1: lua_Integer = 13;
const K_COLOR2: lua_Integer = 14;
const K_COLOR3: lua_Integer = 15;
const K_COLOR4: lua_Integer = 16;
const K_BOLD: lua_Integer = 17;
const K_ITALIC: lua_Integer = 18;
const K_UNDERLINE: lua_Integer = 19;
const K_STRIKEOUT: lua_Integer = 20;
const K_SCALE_X: lua_Integer = 21;
const K_SCALE_Y: lua_Integer = 22;
const K_SPACING: lua_Integer = 23;
const K_ANGLE: lua_Integer = 24;
const K_BORDERSTYLE: lua_Integer = 25;
const K_OUTLINE: lua_Integer = 26;
const K_SHADOW: lua_Integer = 27;
const K_ALIGN: lua_Integer = 28;
const K_MARGIN_L: lua_Integer = 29;
const K_MARGIN_R: lua_Integer = 30;
const K_MARGIN_T: lua_Integer = 31;
const K_MARGIN_B: lua_Integer = 32;
const K_ENCODING: lua_Integer = 33;
const K_RELATIVE_TO: lua_Integer = 34;
const K_SEC_EVENTS: lua_Integer = 35;
const K_COMMENT: lua_Integer = 36;
const K_LAYER: lua_Integer = 37;
const K_START_TIME: lua_Integer = 38;
const K_END_TIME: lua_Integer = 39;
const K_ACTOR: lua_Integer = 40;
const K_EFFECT: lua_Integer = 41;
const K_TEXT: lua_Integer = 42;
const K_TEXT_TRANSLATION: lua_Integer = 43;
const K_EXTRA: lua_Integer = 44;
const K_CLS_DIALOGUE: lua_Integer = 45;

/// Borrowed dialogue fields passed across the Lua C boundary without per-field `protect_lua` calls.
#[derive(Clone, Copy)]
pub struct DialogueLuaView<'a> {
    pub raw: &'a [u8],
    pub comment: bool,
    pub layer: i32,
    pub start_ms: i64,
    pub end_ms: i64,
    pub style: &'a [u8],
    pub actor: &'a [u8],
    pub margin_l: i32,
    pub margin_r: i32,
    pub margin_v: i32,
    pub effect: &'a [u8],
    pub text: &'a [u8],
    pub translation: &'a [u8],
    pub extra: &'a [(String, String)],
}

/// Borrowed style fields passed across the Lua C boundary without per-field `protect_lua` calls.
#[derive(Clone, Copy)]
pub struct StyleLuaView<'a> {
    pub raw: &'a [u8],
    pub name: &'a [u8],
    pub fontname: &'a [u8],
    pub fontsize: f64,
    pub color1: &'a [u8],
    pub color2: &'a [u8],
    pub color3: &'a [u8],
    pub color4: &'a [u8],
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub scale_x: f64,
    pub scale_y: f64,
    pub spacing: f64,
    pub angle: f64,
    pub borderstyle: f64,
    pub outline: f64,
    pub shadow: f64,
    pub align: f64,
    pub margin_l: f64,
    pub margin_r: f64,
    pub margin_v: f64,
    pub encoding: f64,
}

#[inline]
unsafe fn push_keys_table(state: *mut lua_State) -> c_int {
    // SAFETY: Caller guarantees stack space for at least 3 slots.
    unsafe {
        ffi::lua_getfield(state, ffi::LUA_REGISTRYINDEX, KEYS_REG_NAME.as_ptr());
        if ffi::lua_type(state, -1) != ffi::LUA_TTABLE {
            ffi::lua_pop(state, 1);
            ffi::lua_createtable(state, SUBS_KEYS.len() as c_int, 0);
            for (i, key) in SUBS_KEYS.iter().enumerate() {
                ffi::lua_pushlstring(state, key.as_ptr() as *const c_char, key.len());
                ffi::lua_rawseti(state, -2, (i + 1) as lua_Integer);
            }
            ffi::lua_pushvalue(state, -1);
            ffi::lua_setfield(state, ffi::LUA_REGISTRYINDEX, KEYS_REG_NAME.as_ptr());
        }
        ffi::lua_gettop(state)
    }
}

#[inline]
unsafe fn set_k_k(state: *mut lua_State, keys: c_int, key: lua_Integer, val: lua_Integer) {
    // SAFETY: Caller guarantees `keys` is the interned keys table and target table is at `-1`.
    unsafe {
        ffi::lua_rawgeti(state, keys, key);
        ffi::lua_rawgeti(state, keys, val);
        ffi::lua_rawset(state, -3);
    }
}

#[inline]
unsafe fn set_k_str(state: *mut lua_State, keys: c_int, key: lua_Integer, val: &[u8]) {
    // SAFETY: Caller guarantees `keys` is the interned keys table and target table is at `-1`.
    unsafe {
        ffi::lua_rawgeti(state, keys, key);
        ffi::lua_pushlstring(state, val.as_ptr() as *const c_char, val.len());
        ffi::lua_rawset(state, -3);
    }
}

#[inline]
unsafe fn set_k_num(state: *mut lua_State, keys: c_int, key: lua_Integer, val: f64) {
    // SAFETY: Caller guarantees `keys` is the interned keys table and target table is at `-1`.
    unsafe {
        ffi::lua_rawgeti(state, keys, key);
        ffi::lua_pushnumber(state, val);
        ffi::lua_rawset(state, -3);
    }
}

#[inline]
unsafe fn set_k_bool(state: *mut lua_State, keys: c_int, key: lua_Integer, val: bool) {
    // SAFETY: Caller guarantees `keys` is the interned keys table and target table is at `-1`.
    unsafe {
        ffi::lua_rawgeti(state, keys, key);
        ffi::lua_pushboolean(state, c_int::from(val));
        ffi::lua_rawset(state, -3);
    }
}

#[inline]
unsafe fn set_raw_str(state: *mut lua_State, key: &[u8], val: &[u8]) {
    // SAFETY: Caller guarantees `state` has at least 2 free stack slots and table is at `-1`.
    unsafe {
        ffi::lua_pushlstring(state, key.as_ptr() as *const c_char, key.len());
        ffi::lua_pushlstring(state, val.as_ptr() as *const c_char, val.len());
        ffi::lua_rawset(state, -3);
    }
}

/// Constructs an Aegisub `[Script Info]` Lua table in a single protected Lua call.
pub fn push_info_table(lua: &Lua, key: &[u8], value: &[u8], raw: &[u8]) -> Result<Table> {
    // SAFETY: Only Copy references live inside `exec_raw`; leaves 1 table on the Lua stack.
    unsafe {
        lua.exec_raw((), move |state| {
            ffi::lua_checkstack(state, 6);
            let keys = push_keys_table(state);
            ffi::lua_createtable(state, 0, 5);
            set_k_k(state, keys, K_SECTION, K_SEC_INFO);
            set_k_str(state, keys, K_RAW, raw);
            set_k_str(state, keys, K_KEY, key);
            set_k_str(state, keys, K_VALUE, value);
            set_k_k(state, keys, K_CLASS, K_CLS_INFO);
            ffi::lua_remove(state, keys);
        })
    }
}

/// Constructs an Aegisub `[V4+ Styles]` Lua table in a single protected Lua call.
pub fn push_style_table(lua: &Lua, s: StyleLuaView<'_>) -> Result<Table> {
    // SAFETY: Only Copy fields live inside `exec_raw`; leaves 1 table on the Lua stack.
    unsafe {
        lua.exec_raw((), move |state| {
            ffi::lua_checkstack(state, 6);
            let keys = push_keys_table(state);
            ffi::lua_createtable(state, 0, 27);
            set_k_k(state, keys, K_SECTION, K_SEC_STYLES);
            set_k_str(state, keys, K_RAW, s.raw);
            set_k_str(state, keys, K_NAME, s.name);
            set_k_str(state, keys, K_FONTNAME, s.fontname);
            set_k_num(state, keys, K_FONTSIZE, s.fontsize);
            set_k_str(state, keys, K_COLOR1, s.color1);
            set_k_str(state, keys, K_COLOR2, s.color2);
            set_k_str(state, keys, K_COLOR3, s.color3);
            set_k_str(state, keys, K_COLOR4, s.color4);
            set_k_bool(state, keys, K_BOLD, s.bold);
            set_k_bool(state, keys, K_ITALIC, s.italic);
            set_k_bool(state, keys, K_UNDERLINE, s.underline);
            set_k_bool(state, keys, K_STRIKEOUT, s.strikeout);
            set_k_num(state, keys, K_SCALE_X, s.scale_x);
            set_k_num(state, keys, K_SCALE_Y, s.scale_y);
            set_k_num(state, keys, K_SPACING, s.spacing);
            set_k_num(state, keys, K_ANGLE, s.angle);
            set_k_num(state, keys, K_BORDERSTYLE, s.borderstyle);
            set_k_num(state, keys, K_OUTLINE, s.outline);
            set_k_num(state, keys, K_SHADOW, s.shadow);
            set_k_num(state, keys, K_ALIGN, s.align);
            set_k_num(state, keys, K_MARGIN_L, s.margin_l);
            set_k_num(state, keys, K_MARGIN_R, s.margin_r);
            set_k_num(state, keys, K_MARGIN_T, s.margin_v);
            set_k_num(state, keys, K_MARGIN_B, s.margin_v);
            set_k_num(state, keys, K_ENCODING, s.encoding);
            set_k_num(state, keys, K_RELATIVE_TO, 2.0);
            set_k_k(state, keys, K_CLASS, K_STYLE);
            ffi::lua_remove(state, keys);
        })
    }
}

/// Constructs an Aegisub `[Events]` dialogue Lua table in a single protected Lua call.
pub fn push_dialogue_table(lua: &Lua, d: DialogueLuaView<'_>) -> Result<Table> {
    // SAFETY: Only Copy fields live inside `exec_raw`; leaves 1 table on the Lua stack.
    unsafe {
        lua.exec_raw((), move |state| {
            ffi::lua_checkstack(state, 8);
            let keys = push_keys_table(state);
            ffi::lua_createtable(state, 0, 18);
            set_k_k(state, keys, K_SECTION, K_SEC_EVENTS);
            set_k_str(state, keys, K_RAW, d.raw);
            set_k_bool(state, keys, K_COMMENT, d.comment);
            set_k_num(state, keys, K_LAYER, f64::from(d.layer));
            set_k_num(state, keys, K_START_TIME, d.start_ms as f64);
            set_k_num(state, keys, K_END_TIME, d.end_ms as f64);
            set_k_str(state, keys, K_STYLE, d.style);
            set_k_str(state, keys, K_ACTOR, d.actor);
            set_k_num(state, keys, K_MARGIN_L, f64::from(d.margin_l));
            set_k_num(state, keys, K_MARGIN_R, f64::from(d.margin_r));
            set_k_num(state, keys, K_MARGIN_T, f64::from(d.margin_v));
            set_k_num(state, keys, K_MARGIN_B, f64::from(d.margin_v));
            set_k_str(state, keys, K_EFFECT, d.effect);
            set_k_str(state, keys, K_TEXT, d.text);
            if !d.translation.is_empty() {
                set_k_str(state, keys, K_TEXT_TRANSLATION, d.translation);
            }
            ffi::lua_rawgeti(state, keys, K_EXTRA);
            ffi::lua_createtable(state, 0, d.extra.len() as c_int);
            for (k, v) in d.extra {
                set_raw_str(state, k.as_bytes(), v.as_bytes());
            }
            ffi::lua_rawset(state, -3);
            set_k_k(state, keys, K_CLASS, K_CLS_DIALOGUE);
            ffi::lua_remove(state, keys);
        })
    }
}

/// Byte range inside a `FastSubsScratch` buffer.
#[derive(Clone, Copy, Default)]
pub struct ByteRange {
    pub start: usize,
    pub len: usize,
}

impl ByteRange {
    #[inline]
    pub fn slice(self, buf: &[u8]) -> &[u8] {
        &buf[self.start..self.start + self.len]
    }
}

/// Result of loading a 1-based line from a `FastSubsBackend`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FastSubsItem {
    None,
    Info,
    Style,
    Dialogue,
    Err,
}

#[derive(Clone, Copy, Default)]
pub struct FastInfoSlots {
    pub raw: ByteRange,
    pub key: ByteRange,
    pub value: ByteRange,
}

#[derive(Clone, Copy, Default)]
pub struct FastStyleSlots {
    pub raw: ByteRange,
    pub name: ByteRange,
    pub fontname: ByteRange,
    pub fontsize: f64,
    pub color1: ByteRange,
    pub color2: ByteRange,
    pub color3: ByteRange,
    pub color4: ByteRange,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub scale_x: f64,
    pub scale_y: f64,
    pub spacing: f64,
    pub angle: f64,
    pub borderstyle: f64,
    pub outline: f64,
    pub shadow: f64,
    pub align: f64,
    pub margin_l: f64,
    pub margin_r: f64,
    pub margin_v: f64,
    pub encoding: f64,
}

#[derive(Clone, Copy, Default)]
pub struct FastDialogueSlots {
    pub raw: ByteRange,
    pub comment: bool,
    pub layer: i32,
    pub start_ms: i64,
    pub end_ms: i64,
    pub style: ByteRange,
    pub actor: ByteRange,
    pub margin_l: i32,
    pub margin_r: i32,
    pub margin_v: i32,
    pub effect: ByteRange,
    pub text: ByteRange,
    pub translation: ByteRange,
}

/// Reusable buffer owned by a fast subtitles userdata so `__index` pushes Lua tables with zero `mlua` registry churn.
#[derive(Default)]
pub struct FastSubsScratch {
    pub bytes: Vec<u8>,
    pub extra: Vec<(ByteRange, ByteRange)>,
    pub err: String,
    pub info: FastInfoSlots,
    pub style: FastStyleSlots,
    pub dialogue: FastDialogueSlots,
}

impl FastSubsScratch {
    #[inline]
    pub fn reset(&mut self) {
        self.bytes.clear();
        self.extra.clear();
        self.err.clear();
    }

    #[inline]
    pub fn push_bytes(&mut self, data: &[u8]) -> ByteRange {
        let start = self.bytes.len();
        self.bytes.extend_from_slice(data);
        ByteRange {
            start,
            len: data.len(),
        }
    }
}

/// Backend invoked by the raw Lua C `__len` and `__index` metamethods on the subtitles userdata.
pub trait FastSubsBackend: 'static {
    fn len(&self, err: &mut String) -> Option<usize>;
    fn load_one_based(&self, index: i64, scratch: &mut FastSubsScratch) -> FastSubsItem;
}

struct FastSubsUd {
    backend: Box<dyn FastSubsBackend>,
    scratch: FastSubsScratch,
}

unsafe fn push_err_and_raise(state: *mut lua_State, msg: &[u8]) -> ! {
    // SAFETY: Caller guarantees zero Rust values with `Drop` live on the stack; `lua_error` longjmps to Lua.
    unsafe {
        ffi::lua_pushlstring(state, msg.as_ptr() as *const c_char, msg.len());
        ffi::lua_error(state);
    }
}

unsafe extern "C-unwind" fn fast_subs_gc(state: *mut lua_State) -> c_int {
    // SAFETY: Metatable is private to `FastSubsUd` userdata allocated in `create_fast_subs_userdata`.
    unsafe {
        let slot = ffi::lua_touserdata(state, 1).cast::<Option<FastSubsUd>>();
        if !slot.is_null() {
            std::ptr::drop_in_place(slot);
        }
    }
    0
}

unsafe extern "C-unwind" fn fast_subs_len(state: *mut lua_State) -> c_int {
    // SAFETY: Metatable is private to `FastSubsUd` userdata; no `Drop` locals live across Lua C API calls.
    unsafe {
        let slot = ffi::lua_touserdata(state, 1).cast::<Option<FastSubsUd>>();
        let Some(ud) = slot.as_mut().and_then(Option::as_mut) else {
            push_err_and_raise(state, b"the subtitles object is no longer valid");
        };
        ud.scratch.err.clear();
        if let Some(len) = ud.backend.len(&mut ud.scratch.err) {
            ffi::lua_pushnumber(state, len as f64);
            return 1;
        }
        let ptr = ud.scratch.err.as_ptr();
        let len = ud.scratch.err.len();
        ffi::lua_pushlstring(state, ptr as *const c_char, len);
        ffi::lua_error(state);
    }
}

unsafe extern "C-unwind" fn fast_subs_index(state: *mut lua_State) -> c_int {
    // SAFETY: Metatable is private to `FastSubsUd`; upvalue 1 is the interned keys table,
    // fenv is the cached methods table, and no Rust `Drop` locals exist during Lua C API calls.
    unsafe {
        let slot = ffi::lua_touserdata(state, 1).cast::<Option<FastSubsUd>>();
        let Some(ud) = slot.as_mut().and_then(Option::as_mut) else {
            push_err_and_raise(state, b"the subtitles object is no longer valid");
        };
        let key_ty = ffi::lua_type(state, 2);
        if key_ty == ffi::LUA_TNUMBER {
            let n = ffi::lua_tointeger(state, 2) as i64;
            let item = ud.backend.load_one_based(n, &mut ud.scratch);
            let keys = ffi::lua_upvalueindex(1);
            match item {
                FastSubsItem::None => {
                    ffi::lua_pushnil(state);
                    return 1;
                }
                FastSubsItem::Err => {
                    let ptr = ud.scratch.err.as_ptr();
                    let len = ud.scratch.err.len();
                    ffi::lua_pushlstring(state, ptr as *const c_char, len);
                    ffi::lua_error(state);
                }
                FastSubsItem::Info => {
                    let b = ud.scratch.bytes.as_slice();
                    let info = ud.scratch.info;
                    ffi::lua_checkstack(state, 6);
                    ffi::lua_createtable(state, 0, 5);
                    set_k_k(state, keys, K_SECTION, K_SEC_INFO);
                    set_k_str(state, keys, K_RAW, info.raw.slice(b));
                    set_k_str(state, keys, K_KEY, info.key.slice(b));
                    set_k_str(state, keys, K_VALUE, info.value.slice(b));
                    set_k_k(state, keys, K_CLASS, K_CLS_INFO);
                    return 1;
                }
                FastSubsItem::Style => {
                    let b = ud.scratch.bytes.as_slice();
                    let s = ud.scratch.style;
                    ffi::lua_checkstack(state, 6);
                    ffi::lua_createtable(state, 0, 27);
                    set_k_k(state, keys, K_SECTION, K_SEC_STYLES);
                    set_k_str(state, keys, K_RAW, s.raw.slice(b));
                    set_k_str(state, keys, K_NAME, s.name.slice(b));
                    set_k_str(state, keys, K_FONTNAME, s.fontname.slice(b));
                    set_k_num(state, keys, K_FONTSIZE, s.fontsize);
                    set_k_str(state, keys, K_COLOR1, s.color1.slice(b));
                    set_k_str(state, keys, K_COLOR2, s.color2.slice(b));
                    set_k_str(state, keys, K_COLOR3, s.color3.slice(b));
                    set_k_str(state, keys, K_COLOR4, s.color4.slice(b));
                    set_k_bool(state, keys, K_BOLD, s.bold);
                    set_k_bool(state, keys, K_ITALIC, s.italic);
                    set_k_bool(state, keys, K_UNDERLINE, s.underline);
                    set_k_bool(state, keys, K_STRIKEOUT, s.strikeout);
                    set_k_num(state, keys, K_SCALE_X, s.scale_x);
                    set_k_num(state, keys, K_SCALE_Y, s.scale_y);
                    set_k_num(state, keys, K_SPACING, s.spacing);
                    set_k_num(state, keys, K_ANGLE, s.angle);
                    set_k_num(state, keys, K_BORDERSTYLE, s.borderstyle);
                    set_k_num(state, keys, K_OUTLINE, s.outline);
                    set_k_num(state, keys, K_SHADOW, s.shadow);
                    set_k_num(state, keys, K_ALIGN, s.align);
                    set_k_num(state, keys, K_MARGIN_L, s.margin_l);
                    set_k_num(state, keys, K_MARGIN_R, s.margin_r);
                    set_k_num(state, keys, K_MARGIN_T, s.margin_v);
                    set_k_num(state, keys, K_MARGIN_B, s.margin_v);
                    set_k_num(state, keys, K_ENCODING, s.encoding);
                    set_k_num(state, keys, K_RELATIVE_TO, 2.0);
                    set_k_k(state, keys, K_CLASS, K_STYLE);
                    return 1;
                }
                FastSubsItem::Dialogue => {
                    let b = ud.scratch.bytes.as_slice();
                    let d = ud.scratch.dialogue;
                    ffi::lua_checkstack(state, 8);
                    ffi::lua_createtable(state, 0, 18);
                    set_k_k(state, keys, K_SECTION, K_SEC_EVENTS);
                    set_k_str(state, keys, K_RAW, d.raw.slice(b));
                    set_k_bool(state, keys, K_COMMENT, d.comment);
                    set_k_num(state, keys, K_LAYER, f64::from(d.layer));
                    set_k_num(state, keys, K_START_TIME, d.start_ms as f64);
                    set_k_num(state, keys, K_END_TIME, d.end_ms as f64);
                    set_k_str(state, keys, K_STYLE, d.style.slice(b));
                    set_k_str(state, keys, K_ACTOR, d.actor.slice(b));
                    set_k_num(state, keys, K_MARGIN_L, f64::from(d.margin_l));
                    set_k_num(state, keys, K_MARGIN_R, f64::from(d.margin_r));
                    set_k_num(state, keys, K_MARGIN_T, f64::from(d.margin_v));
                    set_k_num(state, keys, K_MARGIN_B, f64::from(d.margin_v));
                    set_k_str(state, keys, K_EFFECT, d.effect.slice(b));
                    set_k_str(state, keys, K_TEXT, d.text.slice(b));
                    if d.translation.len > 0 {
                        set_k_str(state, keys, K_TEXT_TRANSLATION, d.translation.slice(b));
                    }
                    ffi::lua_rawgeti(state, keys, K_EXTRA);
                    ffi::lua_createtable(state, 0, ud.scratch.extra.len() as c_int);
                    for &(kr, vr) in &ud.scratch.extra {
                        set_raw_str(state, kr.slice(b), vr.slice(b));
                    }
                    ffi::lua_rawset(state, -3);
                    set_k_k(state, keys, K_CLASS, K_CLS_DIALOGUE);
                    return 1;
                }
            }
        }

        ud.scratch.err.clear();
        let Some(total) = ud.backend.len(&mut ud.scratch.err) else {
            let ptr = ud.scratch.err.as_ptr();
            let len = ud.scratch.err.len();
            ffi::lua_pushlstring(state, ptr as *const c_char, len);
            ffi::lua_error(state);
        };
        if key_ty == ffi::LUA_TSTRING {
            let mut key_len = 0usize;
            let key_ptr = ffi::lua_tolstring(state, 2, &mut key_len);
            if !key_ptr.is_null() && key_len == 1 && *key_ptr.cast::<u8>() == b'n' {
                ffi::lua_pushnumber(state, total as f64);
                return 1;
            }
            ffi::lua_getfenv(state, 1);
            ffi::lua_pushvalue(state, 2);
            ffi::lua_rawget(state, -2);
            if ffi::lua_type(state, -1) != ffi::LUA_TNIL {
                ffi::lua_remove(state, -2);
                return 1;
            }
            ffi::lua_pop(state, 2);
            ud.scratch.err.clear();
            ud.scratch
                .err
                .push_str("Subtitles object do not have index: '");
            if !key_ptr.is_null() {
                let slice = std::slice::from_raw_parts(key_ptr.cast::<u8>(), key_len);
                ud.scratch.err.push_str(&String::from_utf8_lossy(slice));
            }
            ud.scratch.err.push('\'');
            let ptr = ud.scratch.err.as_ptr();
            let len = ud.scratch.err.len();
            ffi::lua_pushlstring(state, ptr as *const c_char, len);
            ffi::lua_error(state);
        }

        let tname = ffi::lua_typename(state, key_ty);
        ud.scratch.err.clear();
        ud.scratch
            .err
            .push_str("Subtitles object do not have index type: '");
        if !tname.is_null() {
            ud.scratch
                .err
                .push_str(&std::ffi::CStr::from_ptr(tname).to_string_lossy());
        }
        ud.scratch.err.push_str("'.");
        let ptr = ud.scratch.err.as_ptr();
        let len = ud.scratch.err.len();
        ffi::lua_pushlstring(state, ptr as *const c_char, len);
        ffi::lua_error(state);
    }
}

/// Creates a Lua subtitles userdata whose `__len` and `__index` run directly on the Lua C stack without
/// per-read `mlua` registry references or `protect_lua` wrappers.
pub fn create_fast_subs_userdata(
    lua: &Lua,
    backend: Box<dyn FastSubsBackend>,
    methods: Table,
    newindex: Function,
    ipairs: Function,
) -> Result<Value> {
    let ud_box = Box::into_raw(Box::new(FastSubsUd {
        backend,
        scratch: FastSubsScratch::default(),
    }));
    // SAFETY: `ud_box` is moved into the Lua userdata's `Option<FastSubsUd>` slot immediately after
    // `lua_newuserdata`, and its metatable installs `fast_subs_gc` before returning.
    unsafe {
        lua.exec_raw((methods, newindex, ipairs), move |state| {
            ffi::lua_checkstack(state, 8);
            let ipairs_idx = ffi::lua_gettop(state);
            let newindex_idx = ipairs_idx - 1;
            let methods_idx = ipairs_idx - 2;

            let raw_ud = ffi::lua_newuserdata(state, std::mem::size_of::<Option<FastSubsUd>>())
                .cast::<Option<FastSubsUd>>();
            let val = *Box::from_raw(ud_box);
            std::ptr::write(raw_ud, Some(val));
            let ud_idx = ffi::lua_gettop(state);

            ffi::lua_pushvalue(state, methods_idx);
            ffi::lua_setfenv(state, ud_idx);

            ffi::lua_getfield(state, ffi::LUA_REGISTRYINDEX, FAST_SUBS_MT_NAME.as_ptr());
            if ffi::lua_type(state, -1) != ffi::LUA_TTABLE {
                ffi::lua_pop(state, 1);
                ffi::lua_createtable(state, 0, 5);
                let mt_idx = ffi::lua_gettop(state);

                ffi::lua_pushcclosure(state, fast_subs_gc, 0);
                ffi::lua_setfield(state, mt_idx, c"__gc".as_ptr());

                ffi::lua_pushcclosure(state, fast_subs_len, 0);
                ffi::lua_setfield(state, mt_idx, c"__len".as_ptr());

                let _ = push_keys_table(state);
                ffi::lua_pushcclosure(state, fast_subs_index, 1);
                ffi::lua_setfield(state, mt_idx, c"__index".as_ptr());

                ffi::lua_pushvalue(state, newindex_idx);
                ffi::lua_setfield(state, mt_idx, c"__newindex".as_ptr());

                ffi::lua_pushvalue(state, ipairs_idx);
                ffi::lua_setfield(state, mt_idx, c"__ipairs".as_ptr());

                ffi::lua_pushvalue(state, mt_idx);
                ffi::lua_setfield(state, ffi::LUA_REGISTRYINDEX, FAST_SUBS_MT_NAME.as_ptr());
            }
            ffi::lua_setmetatable(state, ud_idx);
            // Leave only the userdata on top of the stack.
            ffi::lua_replace(state, methods_idx);
            ffi::lua_pop(state, 2);
        })
    }
}

/// Decoded scalar field read from a plain Lua style table without per-field `protect_lua` overhead.
#[derive(Clone, Copy, Default)]
pub enum RawStyleField {
    #[default]
    Empty,
    Str {
        start: usize,
        len: usize,
    },
    Num(f64),
    Bool(bool),
}

/// Reusable scratch buffer holding raw style fields read in one C-API pass.
#[derive(Default)]
pub struct RawStyleScratch {
    pub bytes: Vec<u8>,
    pub name: RawStyleField,
    pub fontname: RawStyleField,
    pub fontsize: f64,
    pub color1: RawStyleField,
    pub color2: RawStyleField,
    pub color3: RawStyleField,
    pub color4: RawStyleField,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub scale_x: f64,
    pub scale_y: f64,
    pub spacing: f64,
    pub angle: f64,
    pub borderstyle: f64,
    pub outline: f64,
    pub shadow: f64,
    pub align: f64,
    pub margin_l: f64,
    pub margin_r: f64,
    pub margin_t: f64,
    pub margin_b: f64,
    pub encoding: f64,
}

impl RawStyleScratch {
    pub fn slice(&self, f: RawStyleField) -> Option<&[u8]> {
        match f {
            RawStyleField::Str { start, len } => Some(&self.bytes[start..start + len]),
            _ => None,
        }
    }
}

/// Reusable scratch buffer holding plain dialogue fields read in one C-API pass.
#[derive(Default)]
pub struct RawDialogueScratch {
    pub bytes: Vec<u8>,
    pub comment: bool,
    pub layer: i32,
    pub start_ms: i64,
    pub end_ms: i64,
    pub style: RawStyleField,
    pub actor: RawStyleField,
    pub margin_l: i32,
    pub margin_r: i32,
    pub margin_v: i32,
    pub effect: RawStyleField,
    pub text: RawStyleField,
    pub translation: RawStyleField,
}

unsafe fn raw_str_field(
    state: *mut lua_State,
    tbl: c_int,
    keys: c_int,
    key: lua_Integer,
    bytes: &mut Vec<u8>,
) -> Option<RawStyleField> {
    // SAFETY: `tbl` is a plain Lua table without metatable; `lua_rawget` cannot raise.
    unsafe {
        ffi::lua_rawgeti(state, keys, key);
        ffi::lua_rawget(state, tbl);
        let ty = ffi::lua_type(state, -1);
        let out = match ty {
            ffi::LUA_TSTRING => {
                let mut len = 0usize;
                let ptr = ffi::lua_tolstring(state, -1, &mut len);
                let start = bytes.len();
                if !ptr.is_null() && len > 0 {
                    bytes.extend_from_slice(std::slice::from_raw_parts(ptr.cast::<u8>(), len));
                }
                Some(RawStyleField::Str { start, len })
            }
            ffi::LUA_TNUMBER => Some(RawStyleField::Num(ffi::lua_tonumber(state, -1))),
            _ => None,
        };
        ffi::lua_pop(state, 1);
        out
    }
}

unsafe fn raw_num_field(
    state: *mut lua_State,
    tbl: c_int,
    keys: c_int,
    key: lua_Integer,
) -> Option<f64> {
    // SAFETY: `tbl` is a plain Lua table without metatable; `lua_rawget` cannot raise.
    unsafe {
        ffi::lua_rawgeti(state, keys, key);
        ffi::lua_rawget(state, tbl);
        let ty = ffi::lua_type(state, -1);
        let out = match ty {
            ffi::LUA_TNUMBER => Some(ffi::lua_tonumber(state, -1)),
            ffi::LUA_TSTRING => {
                let mut len = 0usize;
                let ptr = ffi::lua_tolstring(state, -1, &mut len);
                if ptr.is_null() {
                    None
                } else {
                    std::str::from_utf8(std::slice::from_raw_parts(ptr.cast::<u8>(), len))
                        .ok()
                        .and_then(|s| s.trim().parse::<f64>().ok())
                }
            }
            _ => None,
        };
        ffi::lua_pop(state, 1);
        out
    }
}

unsafe fn raw_bool_field(
    state: *mut lua_State,
    tbl: c_int,
    keys: c_int,
    key: lua_Integer,
) -> Option<bool> {
    // SAFETY: `tbl` is a plain Lua table without metatable; `lua_rawget` cannot raise.
    unsafe {
        ffi::lua_rawgeti(state, keys, key);
        ffi::lua_rawget(state, tbl);
        let out = if ffi::lua_type(state, -1) == ffi::LUA_TBOOLEAN {
            Some(ffi::lua_toboolean(state, -1) != 0)
        } else {
            None
        };
        ffi::lua_pop(state, 1);
        out
    }
}

/// Fast-path reader for a plain (no-metatable) Lua `class = "style"` table into `out`.
pub fn try_read_plain_style_table(
    lua: &Lua,
    table: &Table,
    out: &mut RawStyleScratch,
) -> Result<Option<bool>> {
    out.bytes.clear();
    let out_ptr: *mut RawStyleScratch = out;
    // SAFETY: `out_ptr` is uniquely borrowed for the duration of `exec_raw`; only `Copy` values live
    // inside `exec_raw`, and `lua_rawget` on a metatable-free table cannot raise Lua errors.
    unsafe {
        let code: i32 = lua.exec_raw(table.clone(), move |state| {
            ffi::lua_checkstack(state, 6);
            let tbl = ffi::lua_gettop(state);
            if ffi::lua_type(state, tbl) != ffi::LUA_TTABLE {
                ffi::lua_pop(state, 1);
                ffi::lua_pushinteger(state, -1);
                return;
            }
            if ffi::lua_getmetatable(state, tbl) != 0 {
                ffi::lua_pop(state, 2);
                ffi::lua_pushinteger(state, -1);
                return;
            }
            let keys = push_keys_table(state);
            ffi::lua_rawgeti(state, keys, K_CLASS);
            ffi::lua_rawget(state, tbl);
            let cls_ok = if ffi::lua_type(state, -1) == ffi::LUA_TSTRING {
                let mut len = 0usize;
                let ptr = ffi::lua_tolstring(state, -1, &mut len);
                if ptr.is_null() {
                    -1
                } else {
                    let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), len);
                    if slice.eq_ignore_ascii_case(b"style") {
                        1
                    } else {
                        0
                    }
                }
            } else {
                -1
            };
            ffi::lua_pop(state, 1);
            if cls_ok != 1 {
                ffi::lua_pop(state, 2);
                ffi::lua_pushinteger(state, cls_ok as lua_Integer);
                return;
            }

            let dst = &mut *out_ptr;
            let mut ok = true;
            macro_rules! read_s {
                ($field:ident, $key:expr) => {
                    if ok {
                        match raw_str_field(state, tbl, keys, $key, &mut dst.bytes) {
                            Some(v) => dst.$field = v,
                            None => ok = false,
                        }
                    }
                };
            }
            macro_rules! read_n {
                ($field:ident, $key:expr) => {
                    if ok {
                        match raw_num_field(state, tbl, keys, $key) {
                            Some(v) => dst.$field = v,
                            None => ok = false,
                        }
                    }
                };
            }
            macro_rules! read_b {
                ($field:ident, $key:expr) => {
                    if ok {
                        match raw_bool_field(state, tbl, keys, $key) {
                            Some(v) => dst.$field = v,
                            None => ok = false,
                        }
                    }
                };
            }
            read_s!(name, K_NAME);
            read_s!(fontname, K_FONTNAME);
            read_n!(fontsize, K_FONTSIZE);
            read_s!(color1, K_COLOR1);
            read_s!(color2, K_COLOR2);
            read_s!(color3, K_COLOR3);
            read_s!(color4, K_COLOR4);
            read_b!(bold, K_BOLD);
            read_b!(italic, K_ITALIC);
            read_b!(underline, K_UNDERLINE);
            read_b!(strikeout, K_STRIKEOUT);
            read_n!(scale_x, K_SCALE_X);
            read_n!(scale_y, K_SCALE_Y);
            read_n!(spacing, K_SPACING);
            read_n!(angle, K_ANGLE);
            read_n!(borderstyle, K_BORDERSTYLE);
            read_n!(outline, K_OUTLINE);
            read_n!(shadow, K_SHADOW);
            read_n!(align, K_ALIGN);
            read_n!(margin_l, K_MARGIN_L);
            read_n!(margin_r, K_MARGIN_R);
            read_n!(margin_t, K_MARGIN_T);
            read_n!(margin_b, K_MARGIN_B);
            read_n!(encoding, K_ENCODING);

            ffi::lua_pop(state, 2);
            ffi::lua_pushinteger(state, if ok { 1 } else { -1 });
        })?;
        Ok(match code {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        })
    }
}

/// Fast-path reader for a plain (no-metatable) Lua `class = "dialogue"` table with empty or nil `extra`.
pub fn try_read_plain_dialogue_table(
    lua: &Lua,
    table: &Table,
    out: &mut RawDialogueScratch,
) -> Result<bool> {
    out.bytes.clear();
    let out_ptr: *mut RawDialogueScratch = out;
    // SAFETY: `out_ptr` is uniquely borrowed for the duration of `exec_raw`; only `Copy` values live
    // inside `exec_raw`, and `lua_rawget` on a metatable-free table cannot raise Lua errors.
    unsafe {
        let ok: i32 = lua.exec_raw(table.clone(), move |state| {
            ffi::lua_checkstack(state, 8);
            let tbl = ffi::lua_gettop(state);
            if ffi::lua_type(state, tbl) != ffi::LUA_TTABLE
                || ffi::lua_getmetatable(state, tbl) != 0
            {
                if ffi::lua_gettop(state) > tbl {
                    ffi::lua_pop(state, 1);
                }
                ffi::lua_pop(state, 1);
                ffi::lua_pushinteger(state, 0);
                return;
            }
            let keys = push_keys_table(state);
            ffi::lua_rawgeti(state, keys, K_CLASS);
            ffi::lua_rawget(state, tbl);
            let is_dialogue = if ffi::lua_type(state, -1) == ffi::LUA_TSTRING {
                let mut len = 0usize;
                let ptr = ffi::lua_tolstring(state, -1, &mut len);
                !ptr.is_null()
                    && std::slice::from_raw_parts(ptr.cast::<u8>(), len)
                        .eq_ignore_ascii_case(b"dialogue")
            } else {
                false
            };
            ffi::lua_pop(state, 1);
            if !is_dialogue {
                ffi::lua_pop(state, 2);
                ffi::lua_pushinteger(state, 0);
                return;
            }

            // Require `extra` to be nil or an empty table so the fast path skips `BTreeMap`.
            ffi::lua_rawgeti(state, keys, K_EXTRA);
            ffi::lua_rawget(state, tbl);
            let extra_ty = ffi::lua_type(state, -1);
            let extra_empty = if extra_ty == ffi::LUA_TNIL {
                ffi::lua_pop(state, 1);
                true
            } else if extra_ty == ffi::LUA_TTABLE {
                ffi::lua_pushnil(state);
                let has_entry = ffi::lua_next(state, -2) != 0;
                if has_entry {
                    ffi::lua_pop(state, 3);
                    false
                } else {
                    ffi::lua_pop(state, 1);
                    true
                }
            } else {
                ffi::lua_pop(state, 1);
                false
            };
            if !extra_empty {
                ffi::lua_pop(state, 2);
                ffi::lua_pushinteger(state, 0);
                return;
            }

            let dst = &mut *out_ptr;
            let mut ok = true;
            if let Some(b) = raw_bool_field(state, tbl, keys, K_COMMENT) {
                dst.comment = b;
            } else {
                ok = false;
            }
            if ok {
                if let Some(n) = raw_num_field(state, tbl, keys, K_LAYER) {
                    dst.layer = n as i32;
                } else {
                    ok = false;
                }
            }
            if ok {
                if let Some(n) = raw_num_field(state, tbl, keys, K_START_TIME) {
                    dst.start_ms = n as i64;
                } else {
                    ok = false;
                }
            }
            if ok {
                if let Some(n) = raw_num_field(state, tbl, keys, K_END_TIME) {
                    dst.end_ms = n as i64;
                } else {
                    ok = false;
                }
            }
            if ok {
                if let Some(v) = raw_str_field(state, tbl, keys, K_STYLE, &mut dst.bytes) {
                    dst.style = v;
                } else {
                    ok = false;
                }
            }
            if ok {
                if let Some(v) = raw_str_field(state, tbl, keys, K_ACTOR, &mut dst.bytes) {
                    dst.actor = v;
                } else {
                    ok = false;
                }
            }
            if ok {
                if let Some(n) = raw_num_field(state, tbl, keys, K_MARGIN_L) {
                    dst.margin_l = n as i32;
                } else {
                    ok = false;
                }
            }
            if ok {
                if let Some(n) = raw_num_field(state, tbl, keys, K_MARGIN_R) {
                    dst.margin_r = n as i32;
                } else {
                    ok = false;
                }
            }
            if ok {
                if let Some(n) = raw_num_field(state, tbl, keys, K_MARGIN_T) {
                    dst.margin_v = n as i32;
                } else {
                    ok = false;
                }
            }
            if ok {
                if let Some(v) = raw_str_field(state, tbl, keys, K_EFFECT, &mut dst.bytes) {
                    dst.effect = v;
                } else {
                    ok = false;
                }
            }
            if ok {
                if let Some(v) = raw_str_field(state, tbl, keys, K_TEXT, &mut dst.bytes) {
                    dst.text = v;
                } else {
                    ok = false;
                }
            }
            if ok {
                dst.translation =
                    raw_str_field(state, tbl, keys, K_TEXT_TRANSLATION, &mut dst.bytes)
                        .unwrap_or(RawStyleField::Empty);
            }

            ffi::lua_pop(state, 2);
            ffi::lua_pushinteger(state, if ok { 1 } else { 0 });
        })?;
        Ok(ok == 1)
    }
}
