#![forbid(unsafe_code)]

use hikari_helper_messages::{Reader, Writer};

pub const PROTOCOL_VERSION: u32 = 2;
pub const HELPER_NAME: &str = "hikari-lua-helper";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum Command {
    Load = 1,
    Run = 2,
    RunValidated = 3,
    Validate = 4,
    RunNodes = 5,
    RunFilter = 6,
    FilterConfig = 7,
    Check = 8,
}

impl Command {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::Load),
            2 => Some(Self::Run),
            3 => Some(Self::RunValidated),
            4 => Some(Self::Validate),
            5 => Some(Self::RunNodes),
            6 => Some(Self::RunFilter),
            7 => Some(Self::FilterConfig),
            8 => Some(Self::Check),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ProgressEvent {
    Log = 1,
    Set = 2,
    Task = 3,
    Title = 4,
    Started = 5,
    /// A file the guard kept from running: its path, then the hex SHA-256 of its content.
    Refused = 6,
}

impl ProgressEvent {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::Log),
            2 => Some(Self::Set),
            3 => Some(Self::Task),
            4 => Some(Self::Title),
            5 => Some(Self::Started),
            6 => Some(Self::Refused),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum Service {
    Dialog = 1,
    Host = 2,
}

impl Service {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::Dialog),
            2 => Some(Self::Host),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptMacro {
    pub name: String,
    pub description: String,
    pub has_validate: bool,
    pub has_is_active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptFilter {
    pub name: String,
    pub description: String,
    pub priority: i32,
    pub has_config: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptInfo {
    pub name: String,
    pub description: String,
    pub author: String,
    pub version: String,
    pub macros: Vec<ScriptMacro>,
    pub filters: Vec<ScriptFilter>,
    pub loaded_files: Vec<String>,
    pub moon_compiled: i32,
    pub moon_cache_hits: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScriptState {
    #[default]
    Loading,
    Ready,
    Running,
    LoadFailed,
    Unavailable,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptStatus {
    pub path: String,
    pub state: ScriptState,
    pub info: ScriptInfo,
    pub error: String,
    pub generation: u64,
    pub force_stop_offered: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DialogControl {
    pub kind: String,
    pub name: String,
    pub hint: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub label: String,
    pub text: String,
    pub int_value: i32,
    pub int_min: i32,
    pub int_max: i32,
    pub number: f64,
    pub number_min: f64,
    pub number_max: f64,
    pub step: f64,
    pub checked: bool,
    pub items: Vec<String>,
}

impl Default for DialogControl {
    fn default() -> Self {
        Self {
            kind: String::new(),
            name: String::new(),
            hint: String::new(),
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            label: String::new(),
            text: String::new(),
            int_value: 0,
            int_min: i32::MIN,
            int_max: i32::MAX,
            number: 0.0,
            number_min: -f64::MAX,
            number_max: f64::MAX,
            step: 0.0,
            checked: false,
            items: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DialogRequest {
    pub controls: Vec<DialogControl>,
    pub buttons: Vec<String>,
    pub button_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogValueType {
    None,
    Text,
    Integer,
    Number,
    Boolean,
}

pub fn dialog_value_type(kind: &str) -> DialogValueType {
    match kind {
        "label" => DialogValueType::None,
        "intedit" => DialogValueType::Integer,
        "floatedit" => DialogValueType::Number,
        "checkbox" => DialogValueType::Boolean,
        _ => DialogValueType::Text,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DialogValue {
    None,
    Text(String),
    Integer(i32),
    Number(f64),
    Boolean(bool),
}

impl DialogValue {
    pub fn value_type(&self) -> DialogValueType {
        match self {
            Self::None => DialogValueType::None,
            Self::Text(_) => DialogValueType::Text,
            Self::Integer(_) => DialogValueType::Integer,
            Self::Number(_) => DialogValueType::Number,
            Self::Boolean(_) => DialogValueType::Boolean,
        }
    }

    fn wire_tag(&self) -> u8 {
        match self {
            Self::None => 0,
            Self::Text(_) => 1,
            Self::Integer(_) => 2,
            Self::Number(_) => 3,
            Self::Boolean(_) => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DialogResult {
    pub pressed: i32,
    pub values: Vec<DialogValue>,
}

impl Default for DialogResult {
    fn default() -> Self {
        Self {
            pressed: -1,
            values: Vec::new(),
        }
    }
}

pub fn initial_dialog_result(request: &DialogRequest) -> DialogResult {
    let values = request
        .controls
        .iter()
        .map(|c| match dialog_value_type(&c.kind) {
            DialogValueType::None => DialogValue::None,
            DialogValueType::Text => DialogValue::Text(c.text.clone()),
            DialogValueType::Integer => DialogValue::Integer(c.int_value),
            DialogValueType::Number => DialogValue::Number(c.number),
            DialogValueType::Boolean => DialogValue::Boolean(c.checked),
        })
        .collect();
    DialogResult {
        pressed: -1,
        values,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroInfoLine {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroStyleLine {
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroDialogueLine {
    pub id: u64,
    pub generated_from: u64,
    pub comment: bool,
    pub layer: i32,
    pub start_ms: i64,
    pub end_ms: i64,
    pub style: String,
    pub actor: String,
    pub margin_l: i32,
    pub margin_r: i32,
    pub margin_v: i32,
    pub effect: String,
    pub text: String,
    pub translation: String,
    pub raw: String,
    pub extra: Vec<(String, String)>,
    /// Where in a template's output the Line is, for a run with [`MacroSnapshot::random_seeds`].
    pub made_at: Option<MadeAt>,
}

/// The template and the unit that a generated Line was made for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MadeAt {
    /// The number of the template's Line among the dialogue Lines, from 1.
    pub template: i32,
    /// `syl`, `word`, `furi`, `highlight`, `char` and `loop` with their numbers, the outer one first.
    pub parts: Vec<(String, i32)>,
    /// The text of the first unit.
    pub unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroSnapshot {
    pub revision: u64,
    pub info: Vec<MacroInfoLine>,
    pub styles: Vec<MacroStyleLine>,
    pub dialogues: Vec<MacroDialogueLine>,
    pub selected: Vec<i32>,
    pub active: i32,
    pub can_modify: bool,
    /// For each dialogue, what the templater seeds `math.random` with: a template's seed and id
    /// joined by NUL, a karaoke Line's id. Empty when it keeps Lua's own.
    pub random_seeds: Vec<String>,
}

impl Default for MacroSnapshot {
    fn default() -> Self {
        Self {
            revision: 0,
            info: Vec::new(),
            styles: Vec::new(),
            dialogues: Vec::new(),
            selected: Vec::new(),
            active: 0,
            can_modify: true,
            random_seeds: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroUndoStep {
    pub description: String,
    pub info: Vec<MacroInfoLine>,
    pub styles: Vec<MacroStyleLine>,
    pub dialogues: Vec<MacroDialogueLine>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum MacroCheckVerdict {
    #[default]
    Valid = 0,
    Invalid = 1,
    Failed = 2,
    TooSlow = 3,
}

impl MacroCheckVerdict {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Valid),
            1 => Some(Self::Invalid),
            2 => Some(Self::Failed),
            3 => Some(Self::TooSlow),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroCheck {
    pub index: i32,
    pub verdict: MacroCheckVerdict,
    pub help: String,
    pub active: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroResult {
    pub info: Vec<MacroInfoLine>,
    pub styles: Vec<MacroStyleLine>,
    pub dialogues: Vec<MacroDialogueLine>,
    pub selected: Option<Vec<i32>>,
    pub active: Option<i32>,
    pub valid: bool,
    pub validation_error: String,
    pub report: String,
    pub undo_steps: Vec<MacroUndoStep>,
    pub undo_description: String,
}

impl Default for MacroResult {
    fn default() -> Self {
        Self {
            info: Vec::new(),
            styles: Vec::new(),
            dialogues: Vec::new(),
            selected: None,
            active: None,
            valid: true,
            validation_error: String::new(),
            report: String::new(),
            undo_steps: Vec::new(),
            undo_description: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum HostService {
    #[default]
    FrameFromMs = 1,
    MsFromFrame = 2,
    VideoSize = 3,
    Keyframes = 4,
    Frame = 5,
    AudioSelection = 6,
    ProjectProperties = 7,
    TextExtents = 8,
    ClipboardGet = 9,
    ClipboardSet = 10,
    OpenFiles = 11,
    SaveFile = 12,
    StatusText = 13,
    DecodePath = 14,
    FileName = 15,
    EditorCursor = 16,
    SetEditorCursor = 17,
    EditorSelection = 18,
    SetEditorSelection = 19,
    EditorModified = 20,
    FrequencyPeaks = 21,
    Gettext = 22,
    ScriptResolution = 23,
    FrameTimes = 24,
    TextExtentsMany = 25,
    FrameSize = 26,
    FramePixel = 27,
    TextOutline = 28,
}

pub const LAST_HOST_SERVICE: i32 = HostService::TextOutline as i32;

impl HostService {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::FrameFromMs),
            2 => Some(Self::MsFromFrame),
            3 => Some(Self::VideoSize),
            4 => Some(Self::Keyframes),
            5 => Some(Self::Frame),
            6 => Some(Self::AudioSelection),
            7 => Some(Self::ProjectProperties),
            8 => Some(Self::TextExtents),
            9 => Some(Self::ClipboardGet),
            10 => Some(Self::ClipboardSet),
            11 => Some(Self::OpenFiles),
            12 => Some(Self::SaveFile),
            13 => Some(Self::StatusText),
            14 => Some(Self::DecodePath),
            15 => Some(Self::FileName),
            16 => Some(Self::EditorCursor),
            17 => Some(Self::SetEditorCursor),
            18 => Some(Self::EditorSelection),
            19 => Some(Self::SetEditorSelection),
            20 => Some(Self::EditorModified),
            21 => Some(Self::FrequencyPeaks),
            22 => Some(Self::Gettext),
            23 => Some(Self::ScriptResolution),
            24 => Some(Self::FrameTimes),
            25 => Some(Self::TextExtentsMany),
            26 => Some(Self::FrameSize),
            27 => Some(Self::FramePixel),
            28 => Some(Self::TextOutline),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostServiceRequest {
    pub service: HostService,
    pub script: String,
    pub run: u64,
    pub integers: Vec<i64>,
    pub strings: Vec<String>,
    pub style: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum HostServiceStatus {
    #[default]
    Ok = 0,
    Unavailable = 1,
}

impl HostServiceStatus {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Ok),
            1 => Some(Self::Unavailable),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostServiceReply {
    pub status: HostServiceStatus,
    pub integers: Vec<i64>,
    pub numbers: Vec<f64>,
    pub strings: Vec<String>,
    pub pixels: Vec<u8>,
}

impl HostServiceReply {
    pub fn ok() -> Self {
        Self::default()
    }

    pub fn unavailable() -> Self {
        Self {
            status: HostServiceStatus::Unavailable,
            ..Self::default()
        }
    }
}

pub use hikari_seams::{
    NodeCall, NodeColour, NodeDrawing, NodeFailure, NodePoint, NodePortSpec, NodePortType,
    NodeRows, NodeTags, NodeValue, is_lua_node_type,
};

/// Runs a Lua node batch in the automation helper, once per Line for all its rows.
pub trait LuaNodePort {
    fn run(&mut self, call: &NodeCall) -> Result<NodeRows, NodeFailure>;
}

const MAX_PREALLOC: usize = 4096;
const MAX_ZERO_PORT_ROWS: usize = 65_536;

fn read_count(
    reader: &mut Reader<'_>,
    payload_size: usize,
    min_entry_bytes: usize,
) -> Option<usize> {
    let n = reader.i32();
    if !reader.ok() || n < 0 {
        return None;
    }
    let n = n as usize;
    let remaining = payload_size.saturating_sub(reader.position());
    if n > remaining / min_entry_bytes.max(1) {
        return None;
    }
    Some(n)
}

fn read_string(reader: &mut Reader<'_>) -> String {
    String::from_utf8_lossy(reader.str()).into_owned()
}

/// Which files a guarded script may run: any in `free_folders`, others only with approved content.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptGuard {
    pub free_folders: Vec<String>,
    /// Lower-case hex SHA-256 of each approved file's bytes.
    pub approved: Vec<String>,
}

pub fn encode_guard_into(writer: &mut Writer, guard: Option<&ScriptGuard>) {
    writer.u8(u8::from(guard.is_some()));
    let Some(guard) = guard else {
        return;
    };
    for list in [&guard.free_folders, &guard.approved] {
        writer.i32(list.len() as i32);
        for item in list {
            writer.str(item.as_bytes());
        }
    }
}

/// `None` when malformed; `Some(None)` for a script that isn't guarded.
pub fn decode_guard(reader: &mut Reader<'_>, payload_len: usize) -> Option<Option<ScriptGuard>> {
    let guarded = reader.u8();
    if !reader.ok() || guarded > 1 {
        return None;
    }
    if guarded == 0 {
        return Some(None);
    }
    let mut lists = [Vec::new(), Vec::new()];
    for list in &mut lists {
        let count = read_count(reader, payload_len, 4)?;
        for _ in 0..count {
            list.push(read_string(reader));
        }
    }
    let [free_folders, approved] = lists;
    reader.ok().then_some(Some(ScriptGuard {
        free_folders,
        approved,
    }))
}

pub fn encode_info_into(writer: &mut Writer, info: &ScriptInfo) {
    writer
        .str(info.name.as_bytes())
        .str(info.description.as_bytes())
        .str(info.author.as_bytes())
        .str(info.version.as_bytes());
    writer.i32(info.macros.len() as i32);
    for m in &info.macros {
        writer
            .str(m.name.as_bytes())
            .str(m.description.as_bytes())
            .u8(u8::from(m.has_validate))
            .u8(u8::from(m.has_is_active));
    }
    writer.i32(info.loaded_files.len() as i32);
    for f in &info.loaded_files {
        writer.str(f.as_bytes());
    }
    writer.i32(info.filters.len() as i32);
    for f in &info.filters {
        writer
            .str(f.name.as_bytes())
            .str(f.description.as_bytes())
            .i32(f.priority)
            .u8(u8::from(f.has_config));
    }
    writer.i32(info.moon_compiled).i32(info.moon_cache_hits);
}

pub fn encode_info(info: &ScriptInfo) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_info_into(&mut writer, info);
    writer.into_vec()
}

pub fn decode_info(payload: &[u8]) -> Option<ScriptInfo> {
    let mut reader = Reader::new(payload);
    let mut info = ScriptInfo {
        name: read_string(&mut reader),
        description: read_string(&mut reader),
        author: read_string(&mut reader),
        version: read_string(&mut reader),
        ..ScriptInfo::default()
    };
    let n_macros = read_count(&mut reader, payload.len(), 10)?;
    info.macros.reserve(n_macros.min(MAX_PREALLOC));
    for _ in 0..n_macros {
        if !reader.ok() {
            return None;
        }
        info.macros.push(ScriptMacro {
            name: read_string(&mut reader),
            description: read_string(&mut reader),
            has_validate: reader.u8() != 0,
            has_is_active: reader.u8() != 0,
        });
    }
    let n_files = read_count(&mut reader, payload.len(), 4)?;
    info.loaded_files.reserve(n_files.min(MAX_PREALLOC));
    for _ in 0..n_files {
        if !reader.ok() {
            return None;
        }
        info.loaded_files.push(read_string(&mut reader));
    }
    let n_filters = read_count(&mut reader, payload.len(), 13)?;
    info.filters.reserve(n_filters.min(MAX_PREALLOC));
    for _ in 0..n_filters {
        if !reader.ok() {
            return None;
        }
        info.filters.push(ScriptFilter {
            name: read_string(&mut reader),
            description: read_string(&mut reader),
            priority: reader.i32(),
            has_config: reader.u8() != 0,
        });
    }
    info.moon_compiled = reader.i32();
    info.moon_cache_hits = reader.i32();
    (reader.ok() && reader.at_end()).then_some(info)
}

pub fn encode_dialog_request_into(writer: &mut Writer, request: &DialogRequest) {
    writer.i32(request.controls.len() as i32);
    for c in &request.controls {
        writer
            .str(c.kind.as_bytes())
            .str(c.name.as_bytes())
            .str(c.hint.as_bytes())
            .i32(c.x)
            .i32(c.y)
            .i32(c.width)
            .i32(c.height)
            .str(c.label.as_bytes())
            .str(c.text.as_bytes())
            .i32(c.int_value)
            .i32(c.int_min)
            .i32(c.int_max)
            .f64(c.number)
            .f64(c.number_min)
            .f64(c.number_max)
            .f64(c.step)
            .u8(u8::from(c.checked))
            .i32(c.items.len() as i32);
        for item in &c.items {
            writer.str(item.as_bytes());
        }
    }
    writer.i32(request.buttons.len() as i32);
    for (i, button) in request.buttons.iter().enumerate() {
        let id = request.button_ids.get(i).map_or("", String::as_str);
        writer.str(button.as_bytes()).str(id.as_bytes());
    }
}

pub fn encode_dialog_request(request: &DialogRequest) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_dialog_request_into(&mut writer, request);
    writer.into_vec()
}

pub fn decode_dialog_request(payload: &[u8]) -> Option<DialogRequest> {
    let mut reader = Reader::new(payload);
    let n_controls = read_count(&mut reader, payload.len(), 85)?;
    let mut request = DialogRequest::default();
    request.controls.reserve(n_controls.min(MAX_PREALLOC));
    for _ in 0..n_controls {
        if !reader.ok() {
            return None;
        }
        let mut control = DialogControl {
            kind: read_string(&mut reader),
            name: read_string(&mut reader),
            hint: read_string(&mut reader),
            x: reader.i32(),
            y: reader.i32(),
            width: reader.i32(),
            height: reader.i32(),
            label: read_string(&mut reader),
            text: read_string(&mut reader),
            int_value: reader.i32(),
            int_min: reader.i32(),
            int_max: reader.i32(),
            number: reader.f64(),
            number_min: reader.f64(),
            number_max: reader.f64(),
            step: reader.f64(),
            checked: reader.u8() != 0,
            items: Vec::new(),
        };
        let n_items = read_count(&mut reader, payload.len(), 4)?;
        control.items.reserve(n_items.min(MAX_PREALLOC));
        for _ in 0..n_items {
            if !reader.ok() {
                return None;
            }
            control.items.push(read_string(&mut reader));
        }
        request.controls.push(control);
    }
    let n_buttons = read_count(&mut reader, payload.len(), 8)?;
    request.buttons.reserve(n_buttons.min(MAX_PREALLOC));
    request.button_ids.reserve(n_buttons.min(MAX_PREALLOC));
    for _ in 0..n_buttons {
        if !reader.ok() {
            return None;
        }
        request.buttons.push(read_string(&mut reader));
        request.button_ids.push(read_string(&mut reader));
    }
    (reader.ok() && reader.at_end()).then_some(request)
}

pub fn encode_dialog_result_into(writer: &mut Writer, result: &DialogResult) {
    writer.i32(result.pressed).i32(result.values.len() as i32);
    for value in &result.values {
        writer.u8(value.wire_tag());
        match value {
            DialogValue::None => {}
            DialogValue::Text(s) => {
                writer.str(s.as_bytes());
            }
            DialogValue::Integer(i) => {
                writer.i32(*i);
            }
            DialogValue::Number(d) => {
                writer.f64(*d);
            }
            DialogValue::Boolean(b) => {
                writer.u8(u8::from(*b));
            }
        }
    }
}

pub fn encode_dialog_result(result: &DialogResult) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_dialog_result_into(&mut writer, result);
    writer.into_vec()
}

pub fn decode_dialog_result(payload: &[u8], request: &DialogRequest) -> Option<DialogResult> {
    let mut reader = Reader::new(payload);
    let pressed = reader.i32();
    let n = read_count(&mut reader, payload.len(), 1)?;
    let buttons = if request.buttons.is_empty() {
        2
    } else {
        request.buttons.len() as i32
    };
    if n != request.controls.len() || pressed < -1 || pressed >= buttons {
        return None;
    }
    let mut values = Vec::with_capacity(n.min(MAX_PREALLOC));
    for control in &request.controls {
        let value = match reader.u8() {
            0 => DialogValue::None,
            1 => DialogValue::Text(read_string(&mut reader)),
            2 => DialogValue::Integer(reader.i32()),
            3 => DialogValue::Number(reader.f64()),
            4 => DialogValue::Boolean(reader.u8() != 0),
            _ => return None,
        };
        if value.value_type() != dialog_value_type(&control.kind) {
            return None;
        }
        values.push(value);
    }
    (reader.ok() && reader.at_end()).then_some(DialogResult { pressed, values })
}

fn push_u64_ascii(out: &mut String, mut v: u64) {
    let mut buf = [0u8; 20];
    let mut pos = buf.len();
    loop {
        pos -= 1;
        buf[pos] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    out.push_str(std::str::from_utf8(&buf[pos..]).unwrap_or("0"));
}

fn push_i32_ascii(out: &mut String, v: i32) {
    if v < 0 {
        out.push('-');
        push_u64_ascii(out, v.unsigned_abs() as u64);
    } else {
        push_u64_ascii(out, v as u64);
    }
}

fn push_two_digits(out: &mut String, v: u64) {
    let d = v as u8;
    let buf = [b'0' + (d / 10), b'0' + (d % 10)];
    out.push_str(std::str::from_utf8(&buf).unwrap_or("00"));
}

fn write_ass_time(milliseconds: i64, out: &mut String) {
    let milliseconds = milliseconds.max(0) as u64;
    let csec = milliseconds / 10;
    let sec = milliseconds / 1000;
    let min = milliseconds / 60_000;
    let hours = milliseconds / 3_600_000;
    push_u64_ascii(out, hours);
    out.push(':');
    push_two_digits(out, min % 60);
    out.push(':');
    push_two_digits(out, sec % 60);
    out.push('.');
    push_two_digits(out, csec % 100);
}

pub fn write_rebuilt_raw(line: &MacroDialogueLine, out: &mut String) {
    out.push_str(if line.comment {
        "Comment: "
    } else {
        "Dialogue: "
    });
    push_i32_ascii(out, line.layer);
    out.push(',');
    write_ass_time(line.start_ms, out);
    out.push(',');
    write_ass_time(line.end_ms, out);
    out.push(',');
    out.push_str(&line.style);
    out.push(',');
    out.push_str(&line.actor);
    out.push(',');
    push_i32_ascii(out, line.margin_l);
    out.push(',');
    push_i32_ascii(out, line.margin_r);
    out.push(',');
    push_i32_ascii(out, line.margin_v);
    out.push(',');
    out.push_str(&line.effect);
    out.push(',');
    out.push_str(if line.translation.is_empty() {
        line.text.as_str()
    } else {
        line.translation.as_str()
    });
}

fn write_lists(
    writer: &mut Writer,
    info: &[MacroInfoLine],
    styles: &[MacroStyleLine],
    dialogues: &[MacroDialogueLine],
    lazy_raw: bool,
) {
    writer.i32(info.len() as i32);
    for entry in info {
        writer.str(entry.key.as_bytes()).str(entry.value.as_bytes());
    }
    writer.i32(styles.len() as i32);
    for style in styles {
        writer.i32(style.fields.len() as i32);
        for field in &style.fields {
            writer.str(field.as_bytes());
        }
    }
    writer.i32(dialogues.len() as i32);
    let mut raw_buf = String::with_capacity(128);
    for line in dialogues {
        let rebuilt = if lazy_raw && line.raw.is_empty() {
            true
        } else {
            raw_buf.clear();
            write_rebuilt_raw(line, &mut raw_buf);
            line.raw == raw_buf
        };
        writer
            .i64(line.id as i64)
            .i64(line.generated_from as i64)
            .u8(u8::from(line.comment))
            .i32(line.layer)
            .i64(line.start_ms)
            .i64(line.end_ms)
            .str(line.style.as_bytes())
            .str(line.actor.as_bytes())
            .i32(line.margin_l)
            .i32(line.margin_r)
            .i32(line.margin_v)
            .str(line.effect.as_bytes())
            .str(line.text.as_bytes())
            .str(line.translation.as_bytes())
            .u8(u8::from(rebuilt));
        if !rebuilt {
            writer.str(line.raw.as_bytes());
        }
        writer.i32(line.extra.len() as i32);
        for (key, value) in &line.extra {
            writer.str(key.as_bytes()).str(value.as_bytes());
        }
        writer.u8(u8::from(line.made_at.is_some()));
        if let Some(made_at) = &line.made_at {
            writer.i32(made_at.template).i32(made_at.parts.len() as i32);
            for (word, number) in &made_at.parts {
                writer.str(word.as_bytes()).i32(*number);
            }
            writer.u8(u8::from(made_at.unit.is_some()));
            if let Some(unit) = &made_at.unit {
                writer.str(unit.as_bytes());
            }
        }
    }
}

fn read_made_at(reader: &mut Reader<'_>, payload_size: usize) -> Option<MadeAt> {
    let template = reader.i32();
    let count = read_count(reader, payload_size, 8)?;
    let mut parts = Vec::with_capacity(count.min(MAX_PREALLOC));
    for _ in 0..count {
        if !reader.ok() {
            return None;
        }
        parts.push((read_string(reader), reader.i32()));
    }
    let unit = (reader.u8() != 0).then(|| read_string(reader));
    Some(MadeAt {
        template,
        parts,
        unit,
    })
}

fn read_lists(
    reader: &mut Reader<'_>,
    payload_size: usize,
    lazy_raw: bool,
) -> Option<(
    Vec<MacroInfoLine>,
    Vec<MacroStyleLine>,
    Vec<MacroDialogueLine>,
)> {
    let n_info = read_count(reader, payload_size, 8)?;
    let mut info = Vec::with_capacity(n_info.min(MAX_PREALLOC));
    for _ in 0..n_info {
        if !reader.ok() {
            return None;
        }
        info.push(MacroInfoLine {
            key: read_string(reader),
            value: read_string(reader),
        });
    }
    let n_styles = read_count(reader, payload_size, 4)?;
    let mut styles = Vec::with_capacity(n_styles.min(MAX_PREALLOC));
    for _ in 0..n_styles {
        if !reader.ok() {
            return None;
        }
        let n_fields = read_count(reader, payload_size, 4)?;
        let mut fields = Vec::with_capacity(n_fields.min(MAX_PREALLOC));
        for _ in 0..n_fields {
            if !reader.ok() {
                return None;
            }
            fields.push(read_string(reader));
        }
        styles.push(MacroStyleLine { fields });
    }
    let n_dialogues = read_count(reader, payload_size, 75)?;
    let mut dialogues = Vec::with_capacity(n_dialogues.min(MAX_PREALLOC));
    for _ in 0..n_dialogues {
        if !reader.ok() {
            return None;
        }
        let mut line = MacroDialogueLine {
            id: reader.i64() as u64,
            generated_from: reader.i64() as u64,
            comment: reader.u8() != 0,
            layer: reader.i32(),
            start_ms: reader.i64(),
            end_ms: reader.i64(),
            style: read_string(reader),
            actor: read_string(reader),
            margin_l: reader.i32(),
            margin_r: reader.i32(),
            margin_v: reader.i32(),
            effect: read_string(reader),
            text: read_string(reader),
            translation: read_string(reader),
            raw: String::new(),
            extra: Vec::new(),
            made_at: None,
        };
        if reader.u8() != 0 {
            if !lazy_raw {
                let mut raw = String::with_capacity(64 + line.text.len());
                write_rebuilt_raw(&line, &mut raw);
                line.raw = raw;
            }
        } else {
            line.raw = read_string(reader);
        }
        let n_extra = read_count(reader, payload_size, 8)?;
        line.extra.reserve(n_extra.min(MAX_PREALLOC));
        for _ in 0..n_extra {
            if !reader.ok() {
                return None;
            }
            let key = read_string(reader);
            let value = read_string(reader);
            line.extra.push((key, value));
        }
        if reader.u8() != 0 {
            line.made_at = Some(read_made_at(reader, payload_size)?);
        }
        dialogues.push(line);
    }
    reader.ok().then_some((info, styles, dialogues))
}

pub fn encode_snapshot_into(writer: &mut Writer, snapshot: &MacroSnapshot) {
    writer.i64(snapshot.revision as i64);
    write_lists(
        writer,
        &snapshot.info,
        &snapshot.styles,
        &snapshot.dialogues,
        false,
    );
    writer.i32(snapshot.selected.len() as i32);
    for &idx in &snapshot.selected {
        writer.i32(idx);
    }
    writer
        .i32(snapshot.active)
        .u8(u8::from(snapshot.can_modify))
        .i32(snapshot.random_seeds.len() as i32);
    for seed in &snapshot.random_seeds {
        writer.str(seed.as_bytes());
    }
}

pub fn encode_snapshot(snapshot: &MacroSnapshot) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_snapshot_into(&mut writer, snapshot);
    writer.into_vec()
}

fn decode_snapshot_inner(
    reader: &mut Reader<'_>,
    payload_size: usize,
    lazy_raw: bool,
) -> Option<MacroSnapshot> {
    let revision = reader.i64() as u64;
    let (info, styles, dialogues) = read_lists(reader, payload_size, lazy_raw)?;
    let n_selected = read_count(reader, payload_size, 4)?;
    let mut selected = Vec::with_capacity(n_selected.min(MAX_PREALLOC));
    for _ in 0..n_selected {
        if !reader.ok() {
            return None;
        }
        selected.push(reader.i32());
    }
    let active = reader.i32();
    let can_modify = reader.u8() != 0;
    let n_seeds = read_count(reader, payload_size, 4)?;
    let mut random_seeds = Vec::with_capacity(n_seeds.min(MAX_PREALLOC));
    for _ in 0..n_seeds {
        if !reader.ok() {
            return None;
        }
        random_seeds.push(String::from_utf8_lossy(reader.str()).into_owned());
    }
    reader.ok().then_some(MacroSnapshot {
        revision,
        info,
        styles,
        dialogues,
        selected,
        active,
        can_modify,
        random_seeds,
    })
}

pub fn decode_snapshot(reader: &mut Reader<'_>, payload_size: usize) -> Option<MacroSnapshot> {
    decode_snapshot_inner(reader, payload_size, false)
}

/// Decodes a macro snapshot leaving `raw` empty for dialogues whose wire flag marks them as rebuilt.
pub fn decode_snapshot_lazy(reader: &mut Reader<'_>, payload_size: usize) -> Option<MacroSnapshot> {
    decode_snapshot_inner(reader, payload_size, true)
}

fn encode_macro_result_inner(writer: &mut Writer, result: &MacroResult, lazy_raw: bool) {
    write_lists(
        writer,
        &result.info,
        &result.styles,
        &result.dialogues,
        lazy_raw,
    );
    writer.u8(u8::from(result.selected.is_some()));
    if let Some(selected) = &result.selected {
        writer.i32(selected.len() as i32);
        for &idx in selected {
            writer.i32(idx);
        }
    }
    writer
        .u8(u8::from(result.active.is_some()))
        .i32(result.active.unwrap_or(0))
        .u8(u8::from(result.valid))
        .str(result.validation_error.as_bytes())
        .str(result.report.as_bytes())
        .i32(result.undo_steps.len() as i32);
    for step in &result.undo_steps {
        writer.str(step.description.as_bytes());
        write_lists(writer, &step.info, &step.styles, &step.dialogues, lazy_raw);
    }
    writer.str(result.undo_description.as_bytes());
}

pub fn encode_macro_result_into(writer: &mut Writer, result: &MacroResult) {
    encode_macro_result_inner(writer, result, false);
}

pub fn encode_macro_result(result: &MacroResult) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_macro_result_inner(&mut writer, result, false);
    writer.into_vec()
}

/// Encodes a macro result treating an empty dialogue `raw` field as matching the rebuilt ASS text.
pub fn encode_macro_result_lazy(result: &MacroResult) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_macro_result_inner(&mut writer, result, true);
    writer.into_vec()
}

fn decode_macro_result_inner(payload: &[u8], lazy_raw: bool) -> Option<MacroResult> {
    let mut reader = Reader::new(payload);
    let (info, styles, dialogues) = read_lists(&mut reader, payload.len(), lazy_raw)?;
    let selected = if reader.u8() != 0 {
        let n = read_count(&mut reader, payload.len(), 4)?;
        let mut rows = Vec::with_capacity(n.min(MAX_PREALLOC));
        for _ in 0..n {
            if !reader.ok() {
                return None;
            }
            rows.push(reader.i32());
        }
        Some(rows)
    } else {
        None
    };
    let has_active = reader.u8() != 0;
    let active_value = reader.i32();
    let active = has_active.then_some(active_value);
    let valid = reader.u8() != 0;
    let validation_error = read_string(&mut reader);
    let report = read_string(&mut reader);
    let n_steps = read_count(&mut reader, payload.len(), 16)?;
    let mut undo_steps = Vec::with_capacity(n_steps.min(MAX_PREALLOC));
    for _ in 0..n_steps {
        if !reader.ok() {
            return None;
        }
        let description = read_string(&mut reader);
        let (step_info, step_styles, step_dialogues) =
            read_lists(&mut reader, payload.len(), lazy_raw)?;
        undo_steps.push(MacroUndoStep {
            description,
            info: step_info,
            styles: step_styles,
            dialogues: step_dialogues,
        });
    }
    let undo_description = read_string(&mut reader);
    (reader.ok() && reader.at_end()).then_some(MacroResult {
        info,
        styles,
        dialogues,
        selected,
        active,
        valid,
        validation_error,
        report,
        undo_steps,
        undo_description,
    })
}

pub fn decode_macro_result(payload: &[u8]) -> Option<MacroResult> {
    decode_macro_result_inner(payload, false)
}

/// Decodes a macro result leaving `raw` empty for dialogues whose wire flag marks them as rebuilt.
pub fn decode_macro_result_lazy(payload: &[u8]) -> Option<MacroResult> {
    decode_macro_result_inner(payload, true)
}

pub fn encode_macro_checks_into(writer: &mut Writer, checks: &[MacroCheck]) {
    writer.i32(checks.len() as i32);
    for check in checks {
        writer
            .i32(check.index)
            .i32(check.verdict as i32)
            .str(check.help.as_bytes())
            .u8(u8::from(check.active.is_some()))
            .u8(u8::from(check.active.unwrap_or(false)));
    }
}

pub fn encode_macro_checks(checks: &[MacroCheck]) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_macro_checks_into(&mut writer, checks);
    writer.into_vec()
}

pub fn decode_macro_checks(payload: &[u8]) -> Option<Vec<MacroCheck>> {
    let mut reader = Reader::new(payload);
    let n = read_count(&mut reader, payload.len(), 14)?;
    let mut checks = Vec::with_capacity(n.min(MAX_PREALLOC));
    for _ in 0..n {
        if !reader.ok() {
            return None;
        }
        let index = reader.i32();
        let verdict = MacroCheckVerdict::from_i32(reader.i32())?;
        let help = read_string(&mut reader);
        let has_active = reader.u8() != 0;
        let active_value = reader.u8() != 0;
        checks.push(MacroCheck {
            index,
            verdict,
            help,
            active: has_active.then_some(active_value),
        });
    }
    (reader.ok() && reader.at_end()).then_some(checks)
}

fn write_integers(writer: &mut Writer, values: &[i64]) {
    writer.i32(values.len() as i32);
    for &value in values {
        writer.i64(value);
    }
}

fn write_strings(writer: &mut Writer, values: &[String]) {
    writer.i32(values.len() as i32);
    for value in values {
        writer.str(value.as_bytes());
    }
}

fn read_integers(reader: &mut Reader<'_>, payload_size: usize) -> Option<Vec<i64>> {
    let n = read_count(reader, payload_size, 8)?;
    let mut out = Vec::with_capacity(n.min(MAX_PREALLOC));
    for _ in 0..n {
        if !reader.ok() {
            return None;
        }
        out.push(reader.i64());
    }
    reader.ok().then_some(out)
}

fn read_strings(reader: &mut Reader<'_>, payload_size: usize) -> Option<Vec<String>> {
    let n = read_count(reader, payload_size, 4)?;
    let mut out = Vec::with_capacity(n.min(MAX_PREALLOC));
    for _ in 0..n {
        if !reader.ok() {
            return None;
        }
        out.push(read_string(reader));
    }
    reader.ok().then_some(out)
}

pub fn encode_host_request_into(writer: &mut Writer, request: &HostServiceRequest) {
    writer.i32(request.service as i32);
    write_integers(writer, &request.integers);
    write_strings(writer, &request.strings);
    write_strings(writer, &request.style);
}

pub fn encode_host_request(request: &HostServiceRequest) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_host_request_into(&mut writer, request);
    writer.into_vec()
}

pub fn decode_host_request(payload: &[u8]) -> Option<HostServiceRequest> {
    let mut reader = Reader::new(payload);
    let service = HostService::from_i32(reader.i32())?;
    if !reader.ok() {
        return None;
    }
    let integers = read_integers(&mut reader, payload.len())?;
    let strings = read_strings(&mut reader, payload.len())?;
    let style = read_strings(&mut reader, payload.len())?;
    (reader.ok() && reader.at_end()).then_some(HostServiceRequest {
        service,
        script: String::new(),
        run: 0,
        integers,
        strings,
        style,
    })
}

pub fn encode_host_reply_into(writer: &mut Writer, reply: &HostServiceReply) {
    writer.i32(reply.status as i32);
    write_integers(writer, &reply.integers);
    writer.i32(reply.numbers.len() as i32);
    for &number in &reply.numbers {
        writer.f64(number);
    }
    write_strings(writer, &reply.strings);
    writer.bytes(&reply.pixels);
}

pub fn encode_host_reply(reply: &HostServiceReply) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_host_reply_into(&mut writer, reply);
    writer.into_vec()
}

pub fn decode_host_reply(payload: &[u8]) -> Option<HostServiceReply> {
    let mut reader = Reader::new(payload);
    let status = HostServiceStatus::from_i32(reader.i32())?;
    if !reader.ok() {
        return None;
    }
    let integers = read_integers(&mut reader, payload.len())?;
    let n_numbers = read_count(&mut reader, payload.len(), 8)?;
    let mut numbers = Vec::with_capacity(n_numbers.min(MAX_PREALLOC));
    for _ in 0..n_numbers {
        if !reader.ok() {
            return None;
        }
        numbers.push(reader.f64());
    }
    let strings = read_strings(&mut reader, payload.len())?;
    let pixels = reader.bytes().to_vec();
    (reader.ok() && reader.at_end()).then_some(HostServiceReply {
        status,
        integers,
        numbers,
        strings,
        pixels,
    })
}

fn write_node_value(writer: &mut Writer, port_type: NodePortType, value: &NodeValue) {
    match port_type {
        NodePortType::Text => {
            let text = match value {
                NodeValue::Text(s) => s.as_str(),
                _ => "",
            };
            writer.str(text.as_bytes());
        }
        NodePortType::Tags => {
            let text = match value {
                NodeValue::Tags(t) => t.text.as_str(),
                _ => "",
            };
            writer.str(text.as_bytes());
        }
        NodePortType::Bool => {
            let b = matches!(value, NodeValue::Bool(true));
            writer.u8(u8::from(b));
        }
        NodePortType::Colour => {
            let c = match value {
                NodeValue::Colour(c) => *c,
                _ => NodeColour::default(),
            };
            writer.i32(c.r).i32(c.g).i32(c.b);
        }
        NodePortType::Point => {
            let p = match value {
                NodeValue::Point(p) => *p,
                _ => NodePoint::default(),
            };
            writer.f64(p.x).f64(p.y);
        }
        _ => {
            let n = match value {
                NodeValue::Number(n) => *n,
                _ => 0.0,
            };
            writer.f64(n);
        }
    }
}

fn read_node_value(reader: &mut Reader<'_>, port_type: NodePortType) -> NodeValue {
    match port_type {
        NodePortType::Text => NodeValue::Text(read_string(reader)),
        NodePortType::Tags => NodeValue::Tags(NodeTags {
            text: read_string(reader),
        }),
        NodePortType::Bool => NodeValue::Bool(reader.u8() != 0),
        NodePortType::Colour => NodeValue::Colour(NodeColour {
            r: reader.i32(),
            g: reader.i32(),
            b: reader.i32(),
        }),
        NodePortType::Point => NodeValue::Point(NodePoint {
            x: reader.f64(),
            y: reader.f64(),
        }),
        _ => NodeValue::Number(reader.f64()),
    }
}

fn write_ports(writer: &mut Writer, ports: &[NodePortSpec]) {
    writer.i32(ports.len() as i32);
    for port in ports {
        writer.str(port.name.as_bytes()).i32(port.port_type as i32);
    }
}

fn min_node_value_bytes(port_type: NodePortType) -> usize {
    match port_type {
        NodePortType::Text | NodePortType::Tags => 4,
        NodePortType::Bool => 1,
        NodePortType::Colour => 12,
        NodePortType::Point => 16,
        _ => 8,
    }
}

fn read_ports(reader: &mut Reader<'_>, payload_size: usize) -> Option<Vec<NodePortSpec>> {
    let n = read_count(reader, payload_size, 8)?;
    let mut ports = Vec::with_capacity(n.min(MAX_PREALLOC));
    for _ in 0..n {
        if !reader.ok() {
            return None;
        }
        let name = read_string(reader);
        let port_type = NodePortType::from_i32(reader.i32())?;
        if !is_lua_node_type(port_type) {
            return None;
        }
        ports.push(NodePortSpec { name, port_type });
    }
    reader.ok().then_some(ports)
}

fn write_rows(writer: &mut Writer, rows: &[Vec<NodeValue>], ports: &[NodePortSpec]) {
    let fallback = NodeValue::default();
    writer.i32(rows.len() as i32);
    for row in rows {
        for (i, port) in ports.iter().enumerate() {
            let value = row.get(i).unwrap_or(&fallback);
            write_node_value(writer, port.port_type, value);
        }
    }
}

fn read_rows(
    reader: &mut Reader<'_>,
    payload_size: usize,
    ports: &[NodePortSpec],
) -> Option<NodeRows> {
    let min_row_bytes: usize = ports
        .iter()
        .map(|p| min_node_value_bytes(p.port_type))
        .sum();
    let n = if min_row_bytes == 0 {
        let count = reader.i32();
        if !reader.ok() || count < 0 || (count as usize) > MAX_ZERO_PORT_ROWS {
            return None;
        }
        count as usize
    } else {
        read_count(reader, payload_size, min_row_bytes)?
    };
    let mut rows = Vec::with_capacity(n.min(MAX_PREALLOC));
    for _ in 0..n {
        if !reader.ok() {
            return None;
        }
        let mut row = Vec::with_capacity(ports.len());
        for port in ports {
            row.push(read_node_value(reader, port.port_type));
        }
        rows.push(row);
    }
    reader.ok().then_some(rows)
}

pub fn encode_node_call_into(writer: &mut Writer, call: &NodeCall) {
    writer.str(call.node.as_bytes()).str(call.code.as_bytes());
    write_ports(writer, &call.inputs);
    write_ports(writer, &call.outputs);
    write_rows(writer, &call.rows, &call.inputs);
}

pub fn encode_node_call(call: &NodeCall) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_node_call_into(&mut writer, call);
    writer.into_vec()
}

pub fn decode_node_call(reader: &mut Reader<'_>, payload_size: usize) -> Option<NodeCall> {
    let node = read_string(reader);
    let code = read_string(reader);
    let inputs = read_ports(reader, payload_size)?;
    let outputs = read_ports(reader, payload_size)?;
    let rows = read_rows(reader, payload_size, &inputs)?;
    (reader.ok() && reader.at_end()).then_some(NodeCall {
        node,
        code,
        inputs,
        outputs,
        rows,
    })
}

pub fn encode_node_rows_into(
    writer: &mut Writer,
    rows: &[Vec<NodeValue>],
    outputs: &[NodePortSpec],
) {
    write_rows(writer, rows, outputs);
}

pub fn encode_node_rows(rows: &[Vec<NodeValue>], outputs: &[NodePortSpec]) -> Vec<u8> {
    let mut writer = Writer::new();
    encode_node_rows_into(&mut writer, rows, outputs);
    writer.into_vec()
}

pub fn decode_node_rows(payload: &[u8], outputs: &[NodePortSpec]) -> Option<NodeRows> {
    let mut reader = Reader::new(payload);
    let rows = read_rows(&mut reader, payload.len(), outputs)?;
    (reader.ok() && reader.at_end()).then_some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_service_frames_round_trip_and_reject_malformed_ones() {
        let request = HostServiceRequest {
            service: HostService::OpenFiles,
            integers: vec![1, 0],
            strings: vec!["t".into(), "/d".into(), "f".into(), "w".into()],
            style: vec!["Default".into()],
            ..HostServiceRequest::default()
        };
        let bytes = encode_host_request(&request);
        let decoded = decode_host_request(&bytes).expect("valid host request");
        assert_eq!(decoded.service, HostService::OpenFiles);
        assert_eq!(decoded.integers, request.integers);
        assert_eq!(decoded.strings, request.strings);
        assert_eq!(decoded.style, request.style);
        assert!(decode_host_request(&bytes[..bytes.len() - 1]).is_none());
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(decode_host_request(&longer).is_none());

        let mut unknown = Writer::new();
        unknown.i32(LAST_HOST_SERVICE + 1).i32(0).i32(0).i32(0);
        assert!(decode_host_request(unknown.as_slice()).is_none());

        let mut huge = Writer::new();
        huge.i32(HostService::Keyframes as i32).i32(i32::MAX);
        assert!(decode_host_request(huge.as_slice()).is_none());

        let reply = HostServiceReply {
            status: HostServiceStatus::Ok,
            integers: vec![2, 1],
            numbers: vec![1.5],
            strings: vec!["x".into()],
            pixels: vec![1, 2],
        };
        let reply_bytes = encode_host_reply(&reply);
        let back = decode_host_reply(&reply_bytes).expect("valid host reply");
        assert_eq!(back, reply);
        assert!(decode_host_reply(&reply_bytes[..reply_bytes.len() - 1]).is_none());

        let mut bad_status = Writer::new();
        bad_status.i32(7).i32(0).i32(0).i32(0).bytes(&[]);
        assert!(decode_host_reply(bad_status.as_slice()).is_none());
    }

    #[test]
    fn lua_node_call_and_rows_round_trip_every_lua_type() {
        let ports = vec![
            NodePortSpec {
                name: "n".into(),
                port_type: NodePortType::Number,
            },
            NodePortSpec {
                name: "s".into(),
                port_type: NodePortType::Text,
            },
            NodePortSpec {
                name: "c".into(),
                port_type: NodePortType::Colour,
            },
            NodePortSpec {
                name: "a".into(),
                port_type: NodePortType::Alpha,
            },
            NodePortSpec {
                name: "t".into(),
                port_type: NodePortType::Time,
            },
            NodePortSpec {
                name: "p".into(),
                port_type: NodePortType::Point,
            },
            NodePortSpec {
                name: "b".into(),
                port_type: NodePortType::Bool,
            },
            NodePortSpec {
                name: "g".into(),
                port_type: NodePortType::Tags,
            },
        ];
        let row = vec![
            NodeValue::Number(1.5),
            NodeValue::Text("syl".into()),
            NodeValue::Colour(NodeColour { r: 1, g: 2, b: 3 }),
            NodeValue::Number(128.0),
            NodeValue::Number(250.0),
            NodeValue::Point(NodePoint { x: 4.0, y: 5.0 }),
            NodeValue::Bool(true),
            NodeValue::Tags(NodeTags {
                text: "\\an5".into(),
            }),
        ];
        let call = NodeCall {
            node: "node".into(),
            code: "return".into(),
            inputs: ports.clone(),
            outputs: ports.clone(),
            rows: vec![row.clone(), row],
        };
        let payload = encode_node_call(&call);
        let mut reader = Reader::new(&payload);
        let decoded = decode_node_call(&mut reader, payload.len()).expect("valid node call");
        assert_eq!(decoded, call);
        let encoded_rows = encode_node_rows(&call.rows, &ports);
        let decoded_rows = decode_node_rows(&encoded_rows, &ports).expect("valid node rows");
        assert_eq!(decoded_rows, call.rows);
    }

    #[test]
    fn lua_node_port_without_lua_form_is_refused() {
        let call = NodeCall {
            node: "node".into(),
            code: String::new(),
            inputs: vec![NodePortSpec {
                name: "d".into(),
                port_type: NodePortType::Drawing,
            }],
            outputs: Vec::new(),
            rows: Vec::new(),
        };
        let payload = encode_node_call(&call);
        let mut reader = Reader::new(&payload);
        assert!(decode_node_call(&mut reader, payload.len()).is_none());
    }

    #[test]
    fn info_dialog_snapshot_result_and_checks_round_trip() {
        let info = ScriptInfo {
            name: "Demo".into(),
            description: "Desc".into(),
            author: "Author".into(),
            version: "1.0".into(),
            macros: vec![ScriptMacro {
                name: "M".into(),
                description: "D".into(),
                has_validate: true,
                has_is_active: false,
            }],
            filters: vec![ScriptFilter {
                name: "F".into(),
                description: "FD".into(),
                priority: -5,
                has_config: true,
            }],
            loaded_files: vec!["/a/b.lua".into()],
            moon_compiled: 2,
            moon_cache_hits: 3,
        };
        assert_eq!(decode_info(&encode_info(&info)), Some(info));

        let dialog = DialogRequest {
            controls: vec![
                DialogControl {
                    kind: "label".into(),
                    label: "Hi".into(),
                    ..DialogControl::default()
                },
                DialogControl {
                    kind: "intedit".into(),
                    name: "n".into(),
                    int_value: 7,
                    ..DialogControl::default()
                },
                DialogControl {
                    kind: "dropdown".into(),
                    name: "d".into(),
                    text: "b".into(),
                    items: vec!["a".into(), "b".into()],
                    ..DialogControl::default()
                },
            ],
            buttons: vec!["Go".into(), "Stop".into()],
            button_ids: vec!["ok".into(), "cancel".into()],
        };
        assert_eq!(
            decode_dialog_request(&encode_dialog_request(&dialog)),
            Some(dialog.clone())
        );

        let mut dresult = initial_dialog_result(&dialog);
        dresult.pressed = 0;
        assert_eq!(
            decode_dialog_result(&encode_dialog_result(&dresult), &dialog),
            Some(dresult.clone())
        );
        let mut wrong_type = dresult.clone();
        wrong_type.values[1] = DialogValue::Boolean(true);
        assert!(decode_dialog_result(&encode_dialog_result(&wrong_type), &dialog).is_none());
        let mut bad_button = dresult;
        bad_button.pressed = 2;
        assert!(decode_dialog_result(&encode_dialog_result(&bad_button), &dialog).is_none());

        let dialogue = MacroDialogueLine {
            id: 4,
            generated_from: 1,
            comment: false,
            layer: 2,
            start_ms: 1000,
            end_ms: 2500,
            style: "Default".into(),
            actor: "A".into(),
            margin_l: 1,
            margin_r: 2,
            margin_v: 3,
            effect: "fx".into(),
            text: "hi".into(),
            translation: String::new(),
            raw: "Dialogue: 2,0:00:01.00,0:00:02.50,Default,A,1,2,3,fx,hi".into(),
            extra: vec![("k".into(), "v".into())],
            made_at: Some(MadeAt {
                template: 2,
                parts: vec![("syl".into(), 3), ("loop".into(), 2)],
                unit: Some("ka".into()),
            }),
        };
        let snapshot = MacroSnapshot {
            revision: 9,
            info: vec![MacroInfoLine {
                key: "Title".into(),
                value: "T".into(),
            }],
            styles: vec![MacroStyleLine {
                fields: vec!["Default".into(), "Arial".into()],
            }],
            dialogues: vec![dialogue.clone()],
            selected: vec![3],
            active: 3,
            can_modify: true,
            random_seeds: vec!["a2b3c4d5\0t2b3c4d5".into()],
        };
        let snap_bytes = encode_snapshot(&snapshot);
        let mut snap_reader = Reader::new(&snap_bytes);
        assert_eq!(
            decode_snapshot(&mut snap_reader, snap_bytes.len()),
            Some(snapshot)
        );
        assert!(snap_reader.at_end());

        let mresult = MacroResult {
            info: vec![MacroInfoLine {
                key: "Title".into(),
                value: "T2".into(),
            }],
            styles: vec![],
            dialogues: vec![dialogue],
            selected: Some(vec![2]),
            active: Some(2),
            valid: true,
            validation_error: String::new(),
            report: "ok".into(),
            undo_steps: vec![MacroUndoStep {
                description: "step1".into(),
                info: vec![],
                styles: vec![],
                dialogues: vec![],
            }],
            undo_description: "final".into(),
        };
        assert_eq!(
            decode_macro_result(&encode_macro_result(&mresult)),
            Some(mresult)
        );

        let checks = vec![MacroCheck {
            index: 0,
            verdict: MacroCheckVerdict::Valid,
            help: "hint".into(),
            active: Some(true),
        }];
        assert_eq!(
            decode_macro_checks(&encode_macro_checks(&checks)),
            Some(checks)
        );
    }

    #[test]
    fn malformed_oversized_counts_and_zero_port_rows_are_rejected() {
        let mut huge_controls = Writer::new();
        huge_controls.i32(100_000);
        huge_controls.bytes(&vec![0u8; 256]);
        assert!(decode_dialog_request(huge_controls.as_slice()).is_none());

        let mut huge_dialogues = Writer::new();
        huge_dialogues.i64(1).i32(0).i32(0).i32(100_000);
        huge_dialogues.bytes(&vec![0u8; 256]);
        let mut snap_reader = Reader::new(huge_dialogues.as_slice());
        assert!(decode_snapshot(&mut snap_reader, huge_dialogues.as_slice().len()).is_none());

        let mut huge_result = Writer::new();
        huge_result.i32(0).i32(0).i32(100_000);
        huge_result.bytes(&vec![0u8; 256]);
        assert!(decode_macro_result(huge_result.as_slice()).is_none());

        let mut huge_numbers = Writer::new();
        huge_numbers.i32(0).i32(0).i32(100_000);
        huge_numbers.bytes(&vec![0u8; 256]);
        assert!(decode_host_reply(huge_numbers.as_slice()).is_none());

        let mut huge_zero_port_call = Writer::new();
        huge_zero_port_call
            .str(b"node")
            .str(b"return")
            .i32(0)
            .i32(0)
            .i32((MAX_ZERO_PORT_ROWS as i32) + 1);
        let mut call_reader = Reader::new(huge_zero_port_call.as_slice());
        assert!(decode_node_call(&mut call_reader, huge_zero_port_call.as_slice().len()).is_none());

        let mut huge_zero_port_rows = Writer::new();
        huge_zero_port_rows.i32((MAX_ZERO_PORT_ROWS as i32) + 1);
        assert!(decode_node_rows(huge_zero_port_rows.as_slice(), &[]).is_none());

        let small_zero_port = encode_node_rows(&[vec![], vec![]], &[]);
        assert_eq!(
            decode_node_rows(&small_zero_port, &[]),
            Some(vec![vec![], vec![]])
        );
    }
}
