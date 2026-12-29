use std::cell::RefCell;
use std::collections::BTreeMap;

use hikari_document::DocumentSession;
use hikari_subtitle::{Line, LineId};

use crate::all_tags_data::{
    AllTagsSetting, all_tags_change_options, all_tags_kind::*, all_tags_names,
    all_tags_paste_mode::*, all_tags_sections, all_tags_set_text, default_all_tags,
};
use crate::script::{end_ms, start_ms, zeroit};
use crate::style::{decode_colour, style_tag_value};
use crate::tools::{
    Family, Key, LastChange, LineWarning, NamedHandle, Overlay, OverlayLine, OverlayPolygon,
    OverlayText, Pointer, PointerButton, PointerKind, PointerShape, ToolNotice, ToolOption,
    ToolOptionKind, ToolValue, ValueEdit, VisualHost, VisualTool, family_info, line_warning,
    parse_value, unit_of,
};
use crate::transform::{
    Context, FindData, TagFind, TagPattern, atoi, edits_translation, getfloat, line_box,
    line_position, line_style, line_text, several_lines, to_double, utf16_to_byte_index,
};
use crate::view::{IntRect, PointF, VideoView};

const OUTLINE_COLOUR: u32 = 0xFF6FD3FF;

fn is_blank(c: char) -> bool {
    c == ' ' || ('\t'..='\r').contains(&c)
}

fn trim(text: &str) -> &str {
    text.trim_matches(is_blank)
}

fn strtok(text: &str, delimiter: char) -> Vec<&str> {
    text.split(delimiter).filter(|s| !s.is_empty()).collect()
}

fn mid_u16(units: &[u16], first: usize, count: usize) -> String {
    if first >= units.len() {
        return String::new();
    }
    let end = first.saturating_add(count).min(units.len());
    String::from_utf16_lossy(&units[first..end])
}

fn mid3_i32(a: i32, b: i32, c: i32) -> i32 {
    let m = b.min(c);
    a.max(m)
}

fn mid3_f32(a: f32, b: f32, c: f32) -> f32 {
    let m = if b < c { b } else { c };
    if a > m { a } else { m }
}

fn ass_colour(text: &str) -> (i64, i64, i64) {
    let c = decode_colour(text.as_bytes());
    (c.r, c.g, c.b)
}

fn alpha_of(alpha: &str, previous: i64) -> i64 {
    let cleaned: String = alpha.chars().filter(|&c| c != '&' && c != 'H').collect();
    if cleaned.is_empty() || !cleaned.is_ascii() {
        return previous;
    }
    i64::from_str_radix(&cleaned, 16).unwrap_or(previous)
}

fn hex_byte(value: i32) -> String {
    format!("{:02X}", value as u32)
}

fn replace_value_u16(txt: &mut String, what: &str, fdata: &FindData) -> isize {
    let changed = if fdata.in_bracket {
        what.to_owned()
    } else {
        format!("{{{what}}}")
    };
    let start_b = utf16_to_byte_index(txt, fdata.x.max(0) as usize);
    let end_b = utf16_to_byte_index(txt, (fdata.x + fdata.y).max(0) as usize);
    txt.replace_range(start_b..end_b, &changed);
    changed.encode_utf16().count() as isize - fdata.y
}

fn replace_all_by_char(
    find: &mut TagFind,
    tag_name: &str,
    text: &mut String,
    mut func: impl FnMut(&FindData, &mut String, usize),
) {
    let units: Vec<u16> = text.encode_utf16().collect();
    let len = units.len();
    let mut block = false;
    let mut num_of_chars = 0usize;
    let mut i = 0usize;
    while i < len {
        let ch = units[i];
        if ch == b'{' as u16 {
            block = true;
        } else if ch == b'}' as u16 {
            block = false;
        } else if ch == b'\\' as u16 && !block {
            if i + 1 < len {
                let nch = units[i + 1];
                if nch == b'h' as u16 || nch == b'N' as u16 || nch == b'n' as u16 {
                    i += 1;
                } else {
                    num_of_chars += 1;
                }
            }
        } else if !block && ch != b' ' as u16 {
            num_of_chars += 1;
        }
        i += 1;
    }

    let mut cur_units: Vec<u16> = text.encode_utf16().collect();
    i = 0;
    let mut last_tag_block_start = 0usize;
    block = false;
    let mut put = |txt: &mut String, cur: &mut Vec<u16>, res: &FindData| -> isize {
        let mut changed_value = String::new();
        func(res, &mut changed_value, num_of_chars);
        let full = format!("\\{tag_name}{changed_value}");
        let delta = replace_value_u16(txt, &full, res);
        *cur = txt.encode_utf16().collect();
        delta
    };

    while i < cur_units.len() {
        let ch = cur_units[i];
        if ch == b'{' as u16 {
            block = true;
            if i == 0 || cur_units[i - 1] != b'}' as u16 {
                last_tag_block_start = i;
            }
        } else if ch == b'}' as u16 && cur_units.get(i + 1) == Some(&(b'{' as u16)) {
            block = false;
        } else if ch == b'}' as u16 {
            block = false;
            let tags_block = mid_u16(
                &cur_units,
                last_tag_block_start,
                (i - last_tag_block_start) + 1,
            );
            let res = if find.find_tag(TagPattern::AllTag(tag_name), &tags_block, 1) {
                let mut r = find.result().clone();
                r.y -= r.x - 1;
                r.x += last_tag_block_start as isize;
                r
            } else {
                FindData {
                    finding: String::new(),
                    x: i as isize,
                    y: 0,
                    in_bracket: true,
                }
            };
            i = (i as isize + put(text, &mut cur_units, &res)) as usize;
            i += 1;
            if i + 1 < cur_units.len()
                && cur_units[i] == b'\\' as u16
                && (cur_units[i + 1] == b'h' as u16
                    || cur_units[i + 1] == b'N' as u16
                    || cur_units[i + 1] == b'n' as u16)
            {
                i += 1;
                if i + 1 < cur_units.len()
                    && cur_units[i + 1] != b'{' as u16
                    && cur_units[i + 1] != b'\\' as u16
                {
                    i += 1;
                }
            }
        } else if ch == b'\\' as u16 && !block {
            if i + 1 < cur_units.len() {
                let nch = cur_units[i + 1];
                if nch == b'h' as u16 {
                    if i == 0 {
                        let res = FindData {
                            finding: String::new(),
                            x: 0,
                            y: 0,
                            in_bracket: false,
                        };
                        i = (i as isize + put(text, &mut cur_units, &res)) as usize;
                        i += 1;
                    }
                    i += 1;
                } else if nch == b'N' as u16 || nch == b'n' as u16 {
                    i += 1;
                } else {
                    let res = FindData {
                        finding: String::new(),
                        x: i as isize,
                        y: 0,
                        in_bracket: false,
                    };
                    i = (i as isize + put(text, &mut cur_units, &res)) as usize;
                }
            }
        } else if !block && (ch != b' ' as u16 || i == 0) {
            let res = FindData {
                finding: String::new(),
                x: i as isize,
                y: 0,
                in_bracket: false,
            };
            i = (i as isize + put(text, &mut cur_units, &res)) as usize;
            if i == 0 && ch == b' ' as u16 {
                i += 1;
            }
        }
        i += 1;
    }
}

pub fn key_matches_accelerator(key: &Key, accel: &str) -> bool {
    if accel.is_empty() {
        return false;
    }
    let alt = accel.contains("Alt-");
    let ctrl = accel.contains("Ctrl-");
    let shift = accel.contains("Shift-");
    let key_text = if accel.ends_with('-') {
        "-"
    } else if let Some(dash) = accel.rfind('-') {
        &accel[dash + 1..]
    } else {
        accel
    };
    if key_text.len() != 1 {
        return false;
    }
    let c = key_text.as_bytes()[0].to_ascii_uppercase() as i32;
    key.key == c && key.alt == alt && key.control == ctrl && key.shift == shift
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AllTagsSetPreview {
    pub before: String,
    pub tag: String,
    pub after: String,
}

pub fn all_tags_set_preview(tag: &AllTagsSetting, line: &str) -> AllTagsSetPreview {
    let mut out = AllTagsSetPreview {
        before: String::new(),
        tag: all_tags_set_text(tag),
        after: String::new(),
    };
    let mut find = TagFind::default();
    find.find_tag(TagPattern::AllTag(&tag.tag), line, i32::from(tag.mode));
    let found = find.result().clone();
    let u16_len = line.encode_utf16().count() as isize;
    let x = found.x.clamp(0, u16_len) as usize;
    let x_b = utf16_to_byte_index(line, x);
    if line.is_empty() || !found.in_bracket {
        out.before = format!("{}{{", &line[..x_b]);
        out.after = format!("}}{}", &line[x_b..]);
        return out;
    }
    let end = if found.x < found.y {
        ((found.y + 1) as usize).min(u16_len as usize)
    } else {
        x
    };
    let end_b = utf16_to_byte_index(line, end);
    out.before = line[..x_b].to_owned();
    out.after = line[end_b..].to_owned();
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum AllTagsChange {
    Set = 0,
    Add = 1,
    Multiply = 2,
    Gradient = 3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AllTagsSlider {
    pub holding: bool,
    pub thumb_value: f32,
    pub first_thumb_value: f32,
    pub last_thumb_value: f32,
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
    pub top: f32,
    pub x: f32,
    pub y: f32,
    pub thumb_state: i32,
    pub on_thumb: bool,
    pub on_slider: bool,
}

#[derive(Clone, Debug, Default)]
struct Fields {
    set: [Option<f32>; 4],
    start: [Option<f32>; 4],
    to: [Option<f32>; 4],
    by: [f32; 4],
    per_line: [f32; 4],
}

#[derive(Clone, Debug)]
struct Drag {
    x: i32,
    at_x: i32,
    at_y: i32,
    name: String,
    from: f32,
    active: bool,
}

#[derive(Clone, Debug)]
struct Last {
    tag: i32,
    mode: i32,
    fields: Fields,
    base: [f32; 4],
    targets: Vec<LineId>,
    caret: (usize, usize),
    revision: u64,
    active: Option<LineId>,
    session_id: usize,
}

#[derive(Clone, Debug)]
struct Outlines {
    revision: u64,
    time: i64,
    targets: Vec<LineId>,
    draft: Vec<u8>,
    coeff_w: f32,
    coeff_h: f32,
    zoom_move: PointF,
    zoom_scale: PointF,
    overlay: Overlay,
}

fn split_name(name: &str) -> Option<(&str, usize)> {
    let last = *name.as_bytes().last()?;
    if !matches!(last, b'0'..=b'3') {
        return None;
    }
    Some((&name[..name.len() - 1], (last - b'0') as usize))
}

fn roles_of(mode: i32) -> &'static [&'static str] {
    match AllTagsTool::change_of(mode) {
        AllTagsChange::Set => &["value"],
        AllTagsChange::Add => &["by"],
        AllTagsChange::Multiply => {
            if mode == PASTE_MULTIPLY {
                &["start", "perLine"]
            } else {
                &["perLine"]
            }
        }
        AllTagsChange::Gradient => &["from", "to"],
    }
}

fn role_label(role: &str) -> &'static str {
    match role {
        "value" => "Value",
        "by" => "By",
        "start" => "Start",
        "perLine" => "Per line",
        "from" => "From",
        "to" => "To",
        _ => "",
    }
}

fn session_ptr_id(session: &DocumentSession) -> usize {
    session as *const DocumentSession as usize
}

#[derive(Clone, Debug)]
pub struct AllTagsTool {
    list_selection: i32,
    list_mode: i32,
    legacy_sliders: bool,
    fields: Fields,
    sample: Option<Fields>,
    base: [f32; 4],
    marked: String,
    drag: Option<Drag>,
    last: Option<Last>,
    forced_targets: Option<Vec<LineId>>,
    outlines: RefCell<Option<Outlines>>,
    coeff_w: f32,
    coeff_h: f32,
    // MUST KILL: video_width holds the video rectangle's right edge, not a width
    video_width: i32,
    start: i32,
    end: i32,
    replace_tags_in_cursor_position: bool,
    current_line_text: String,
    find: TagFind,
    editor_text: String,
    editor_is_translation: bool,
    editing: Option<LineId>,
    targets: Vec<LineId>,
    own_tags: Vec<AllTagsSetting>,
    actual_tag: AllTagsSetting,
    float_format: String,
    selected_tag: String,
    slider: [AllTagsSlider; 4],
    rholding: bool,
    current_tag: i32,
    slider_position_y: i32,
    slider_position_diff: i32,
    increase: i32,
    mode: i32,
    multiply_counter: f32,
    last_tool: i32,
    tag_mode: i32,
}

impl Default for AllTagsTool {
    fn default() -> Self {
        Self {
            list_selection: 0,
            list_mode: PASTE_INSERT,
            legacy_sliders: false,
            fields: Fields::default(),
            sample: None,
            base: [0.0; 4],
            marked: String::new(),
            drag: None,
            last: None,
            forced_targets: None,
            outlines: RefCell::new(None),
            coeff_w: 1.0,
            coeff_h: 1.0,
            video_width: 0,
            start: 0,
            end: 0,
            replace_tags_in_cursor_position: false,
            current_line_text: String::new(),
            find: TagFind::default(),
            editor_text: String::new(),
            editor_is_translation: false,
            editing: None,
            targets: Vec::new(),
            own_tags: default_all_tags(),
            actual_tag: AllTagsSetting::default(),
            float_format: "5.3f".to_owned(),
            selected_tag: String::new(),
            slider: [AllTagsSlider::default(); 4],
            rholding: false,
            current_tag: 0,
            slider_position_y: -1,
            slider_position_diff: 0,
            increase: 70,
            mode: 0,
            multiply_counter: 0.0,
            last_tool: -1,
            tag_mode: 0,
        }
    }
}

impl AllTagsTool {
    pub fn new() -> Self {
        Self::default()
    }

    pub const fn change_of(paste_mode: i32) -> AllTagsChange {
        match paste_mode {
            PASTE_INSERT => AllTagsChange::Set,
            PASTE_ADD => AllTagsChange::Add,
            PASTE_MULTIPLY | PASTE_MULTIPLY_PLUS => AllTagsChange::Multiply,
            _ => AllTagsChange::Gradient,
        }
    }

    pub fn set_legacy_sliders(&mut self, on: bool) {
        self.legacy_sliders = on;
    }

    pub const fn toggled(&self) -> i32 {
        (self.list_mode << 20) + self.list_selection
    }

    pub fn set_toggled(&mut self, tool: i32, host: Option<&mut dyn VisualHost>) {
        self.list_mode = tool >> 20;
        self.list_selection = (tool << 12) >> 12;
        if let Some(h) = host {
            let tv = self.toggled();
            self.change_tool(tv, false, h);
        }
    }

    pub fn definitions_changed(
        &mut self,
        old_names: &[String],
        host: &mut dyn VisualHost,
        shown: bool,
    ) {
        let names = all_tags_names(self.tags(host));
        let ce = if self.list_selection >= 0 && (self.list_selection as usize) < old_names.len() {
            old_names[self.list_selection as usize].clone()
        } else {
            String::new()
        };
        let mut choice = self.list_selection;
        if names.is_empty() {
            choice = -1;
        } else if !ce.is_empty() {
            if choice as usize >= names.len() {
                choice = 0;
            }
            if ce != names[choice as usize] {
                choice = names.iter().position(|n| n == &ce).map_or(0, |p| p as i32);
            }
        }
        if choice != self.list_selection || choice < 0 || ce != names[choice as usize] {
            self.forget_values();
        }
        self.last = None;
        self.list_selection = choice;
        if shown {
            let tv = self.toggled();
            self.change_tool(tv, false, host);
        }
    }

    pub fn sections_of(&self, host: &dyn VisualHost) -> Vec<i32> {
        all_tags_sections(self.tags(host))
    }

    pub fn list_order(&self, host: &dyn VisualHost) -> Vec<i32> {
        let sections = self.sections_of(host);
        let mut out = Vec::with_capacity(sections.len());
        for section in 0..3 {
            for (i, &s) in sections.iter().enumerate() {
                if s == section {
                    out.push(i as i32);
                }
            }
        }
        out
    }

    pub fn actual_tag(&self) -> &AllTagsSetting {
        &self.actual_tag
    }

    pub const fn current_tag(&self) -> i32 {
        self.current_tag
    }

    pub const fn mode(&self) -> i32 {
        self.mode
    }

    pub const fn tag_kind(&self) -> i32 {
        self.tag_mode
    }

    pub const fn multiply_counter(&self) -> f32 {
        self.multiply_counter
    }

    pub const fn slider_position_y(&self) -> i32 {
        self.slider_position_y
    }

    pub const fn slider_position_diff(&self) -> i32 {
        self.slider_position_diff
    }

    pub const fn right_holding(&self) -> bool {
        self.rholding
    }

    pub fn selected_tag(&self) -> &str {
        &self.selected_tag
    }

    pub fn float_format(&self) -> &str {
        &self.float_format
    }

    pub const fn replace_tags_in_cursor_position(&self) -> bool {
        self.replace_tags_in_cursor_position
    }

    pub const fn sliders(&self) -> &[AllTagsSlider; 4] {
        &self.slider
    }

    pub const fn editor_caret(&self) -> (isize, isize) {
        self.find.selection()
    }

    pub fn editor_text(&self) -> &str {
        &self.editor_text
    }

    fn tags<'a>(&'a self, host: &'a dyn VisualHost) -> &'a [AllTagsSetting] {
        if let Some(t) = host.all_tags_settings()
            && !t.is_empty()
        {
            return t;
        }
        &self.own_tags
    }

    fn take_view(&mut self, view: &VideoView) {
        self.coeff_w = view.coeff_w();
        self.coeff_h = view.coeff_h();
        self.video_width = view.video_rect().right;
    }

    fn change_tool(&mut self, tool: i32, block_set_cur_visual: bool, host: &mut dyn VisualHost) {
        // MUST KILL: last_tool is never assigned
        if self.last_tool == tool {
            return;
        }
        self.mode = tool >> 20;
        self.replace_tags_in_cursor_position = self.mode == PASTE_INSERT;
        let curtag = tool << 12;
        self.current_tag = curtag >> 12;
        if !block_set_cur_visual {
            self.set_cur_visual(host);
        }
    }

    fn check_tag(&mut self) {
        self.tag_mode = match self.actual_tag.tag.as_str() {
            "1a" | "2a" | "3a" | "4a" | "alpha" => IS_HEX_ALPHA,
            "1c" | "2c" | "3c" | "4c" | "c" => IS_HEX_COLOUR,
            "p" | "clip" | "iclip" => IS_VECTOR,
            "t" => IS_T_ANIMATION,
            _ => 0,
        };
    }

    fn setup_sliders_position(&mut self, position: i32) {
        if self.slider_position_y == position && self.slider_position_y != -1 {
            return;
        }
        self.slider_position_y = if self.slider_position_y == -1 {
            40
        } else {
            position
        };
        let left = 30.0_f32;
        let right = (self.video_width - 30) as f32;
        let mut bottom = self.slider_position_y as f32;
        let mut top = (self.slider_position_y - 6) as f32;
        for s in &mut self.slider {
            s.left = left;
            s.top = top;
            s.right = right;
            s.bottom = bottom;
            top += self.increase as f32;
            bottom += self.increase as f32;
        }
    }

    fn set_cur_visual(&mut self, host: &mut dyn VisualHost) {
        let len = self.tags(host).len();
        if self.current_tag < 0 || (self.current_tag as usize) >= len {
            self.current_tag = 0;
        }
        let def = self.tags(host)[self.current_tag as usize].clone();
        self.actual_tag = def.clone();
        self.float_format = format!("5.{}f", self.actual_tag.digits_after_dot);
        let pos_y = self.slider_position_y;
        self.setup_sliders_position(pos_y);
        if self.mode >= PASTE_MULTIPLY && self.mode <= PASTE_MULTIPLY_PLUS {
            let n = usize::from(self.actual_tag.num_of_values).min(4);
            for i in 0..n {
                self.slider[i].first_thumb_value = def.values[i];
                self.slider[i].thumb_value = def.values[i];
            }
        }
        self.check_tag();
        let (sel_from, sel_to) = host.editor_selection();
        if host.gesture().is_none() {
            self.find.set_selection(sel_from as isize, sel_to as isize);
        }
        let mut notices = Vec::new();
        {
            let ctx = Context::from_host(host, true);
            let mut log = |n: ToolNotice| notices.push(n);
            self.find_tag_values(&ctx, &mut log);
        }
        for n in notices {
            host.log(n);
        }
        if self.mode < PASTE_MULTIPLY || self.mode > PASTE_MULTIPLY_PLUS {
            let n = usize::from(self.actual_tag.num_of_values).min(4);
            for i in 0..n {
                self.slider[i].thumb_value = self.actual_tag.values[i];
            }
        }
        self.base = self.actual_tag.values;
        host.tool_changed();
    }

    fn check_range(&mut self, val: f32) {
        if val < self.actual_tag.range_min {
            self.actual_tag.range_min = val;
        }
        if val > self.actual_tag.range_max {
            self.actual_tag.range_max = val;
        }
    }

    fn find_tag_values(&mut self, ctx: &Context<'_>, log: &mut dyn FnMut(ToolNotice)) {
        let Some(ref active) = ctx.active else {
            return;
        };
        let style = line_style(ctx, &active.style);
        let value = style_tag_value(&style, self.actual_tag.tag.as_bytes())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        if (self.tag_mode & IS_HEX_ALPHA) != 0 {
            self.actual_tag.values[0] = alpha_of(&value, 0) as f32;
        } else if (self.tag_mode & IS_HEX_COLOUR) != 0 {
            let (r, g, b) = ass_colour(&value);
            self.actual_tag.values[0] = r as f32;
            self.actual_tag.values[1] = g as f32;
            self.actual_tag.values[2] = b as f32;
        } else if self.actual_tag.tag == "pos" {
            let pos = line_position(ctx, active, log).pos;
            self.actual_tag.values[0] = pos.x;
            self.actual_tag.values[1] = pos.y;
        } else {
            let dv = to_double(&value).unwrap_or_else(|| f64::from(atoi(&value)));
            self.actual_tag.values[0] = dv as f32;
        }
        let search_mode = if self.mode == PASTE_INSERT {
            i32::from(self.actual_tag.mode)
        } else {
            1
        };
        if self.find.find_tag(
            TagPattern::AllTag(&self.actual_tag.tag),
            &ctx.editor_text,
            search_mode,
        ) {
            let finding = self.find.result().finding.clone();
            if let Some(after_open) = finding.strip_prefix('(') {
                let inner = after_open.strip_suffix(')').unwrap_or(after_open);
                let mut i = 0usize;
                for raw in strtok(inner, ',') {
                    let token = trim(raw);
                    if let Some(val) = to_double(token) {
                        if i < 4 {
                            self.actual_tag.values[i] = val as f32;
                        }
                        if self.mode < PASTE_MULTIPLY {
                            self.check_range(val as f32);
                        }
                    }
                    i += 1;
                    if i >= usize::from(self.actual_tag.num_of_values) {
                        break;
                    }
                }
            } else {
                let mut val_for_range = 0.0_f64;
                if (self.tag_mode & IS_HEX_ALPHA) != 0 {
                    self.actual_tag.values[0] = alpha_of(&finding, 0) as f32;
                } else if (self.tag_mode & IS_HEX_COLOUR) != 0 {
                    let (r, g, b) = ass_colour(&finding);
                    self.actual_tag.values[0] = r as f32;
                    self.actual_tag.values[1] = g as f32;
                    self.actual_tag.values[2] = b as f32;
                } else if let Some(val) = to_double(&finding) {
                    val_for_range = val;
                    self.actual_tag.values[0] = val as f32;
                } else {
                    return;
                }
                if self.mode < PASTE_MULTIPLY {
                    self.check_range(val_for_range as f32);
                }
            }
        }
    }

    fn several(&self, host: &dyn VisualHost) -> bool {
        several_lines(&self.targets_for(host), host.active_line())
    }

    fn targets_for(&self, host: &dyn VisualHost) -> Vec<LineId> {
        self.forced_targets
            .clone()
            .unwrap_or_else(|| host.batch_targets())
    }

    fn edited_targets(&self, host: &dyn VisualHost) -> Vec<LineId> {
        let mut targets = self.targets_for(host);
        if self.forced_targets.is_some() || !several_lines(&targets, host.active_line()) {
            return targets;
        }
        if let Some(shown) = host.shown_lines() {
            targets.retain(|&id| shown(id));
        }
        targets
    }

    fn is_blocked(&self, host: &dyn VisualHost) -> bool {
        let Some(session) = host.session() else {
            return false;
        };
        let Some(active) = host.active_line() else {
            return false;
        };
        let draft = session.draft_record();
        if let Some(ref d) = draft
            && d.id == active
        {
            return line_warning(Family::Hydra, d, host.video_time_ms()) != LineWarning::None;
        }
        session.document().line(active).is_some_and(|l| {
            line_warning(Family::Hydra, l, host.video_time_ms()) != LineWarning::None
        })
    }

    fn diff_value(&self, slider: &AllTagsSlider) -> f32 {
        if slider.holding || self.mode == 2 {
            slider.thumb_value - slider.first_thumb_value
        } else {
            0.0
        }
    }

    fn selected_tag_in(&self, result: &mut FindData) -> String {
        let (start, end) = self.find.selection();
        if start == end || start < 0 || end < start {
            return String::new();
        }
        let units: Vec<u16> = self.editor_text.encode_utf16().collect();
        let s = start as usize;
        let e = end as usize;
        let tag = mid_u16(&units, s, e - s);
        if tag.starts_with('\\')
            && e + 1 < units.len()
            && tag.bytes().filter(|&b| b == b'\\').count() == 1
        {
            result.in_bracket = true;
            if units[e] != b'\\' as u16 && units[e] != b'}' as u16 {
                let slash = units[e..]
                    .iter()
                    .position(|&c| c == b'\\' as u16)
                    .map(|p| e + p);
                let end_br = units[e..]
                    .iter()
                    .position(|&c| c == b'}' as u16)
                    .map(|p| e + p);
                if let Some(end_pos) = match (slash, end_br) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (Some(a), None) | (None, Some(a)) => Some(a),
                    (None, None) => None,
                } {
                    let fulltag = mid_u16(&units, s, end_pos - s + 1);
                    result.x = start;
                    result.y = end_pos as isize;
                    return fulltag;
                }
            } else {
                result.x = start;
                result.y = end - 1;
                return tag;
            }
        }
        String::new()
    }

    fn visual_value(&self, cur_value: &str) -> String {
        let value = self.slider[0].thumb_value;
        let value2 = self.slider[1].thumb_value;
        let value3 = self.slider[2].thumb_value;
        let value4 = self.slider[3].thumb_value;
        let valuediff = self.diff_value(&self.slider[0]);
        let valuediff2 = self.diff_value(&self.slider[1]);
        let valuediff3 = self.diff_value(&self.slider[2]);
        let valuediff4 = self.diff_value(&self.slider[3]);
        let values = &self.actual_tag.values;
        if cur_value.is_empty() || self.mode == PASTE_MULTIPLY || self.mode == PASTE_INSERT {
            let val1 = if self.mode >= PASTE_MULTIPLY {
                values[0] + (self.multiply_counter * valuediff)
            } else {
                value
            };
            let val2 = if self.mode >= PASTE_MULTIPLY {
                values[1] + (self.multiply_counter * valuediff2)
            } else {
                value2
            };
            let val3 = if self.mode >= PASTE_MULTIPLY {
                values[2] + (self.multiply_counter * valuediff3)
            } else {
                value3
            };
            if (self.tag_mode & IS_HEX_ALPHA) != 0 {
                format!(
                    "&H{}&",
                    hex_byte(mid3_i32(0, (f64::from(val1) + 0.5) as i32, 255))
                )
            } else if (self.tag_mode & IS_HEX_COLOUR) != 0 {
                format!(
                    "&H{}{}{}&",
                    hex_byte(mid3_i32(0, (f64::from(val3) + 0.5) as i32, 255)),
                    hex_byte(mid3_i32(0, (f64::from(val2) + 0.5) as i32, 255)),
                    hex_byte(mid3_i32(0, (f64::from(val1) + 0.5) as i32, 255)),
                )
            } else if self.actual_tag.num_of_values > 1 {
                let val4 = if self.mode >= PASTE_MULTIPLY {
                    values[3] + (self.multiply_counter * valuediff4)
                } else {
                    value4
                };
                let mut strval = format!(
                    "({},{}",
                    getfloat(val1, &self.float_format),
                    getfloat(val2, &self.float_format)
                );
                if self.actual_tag.num_of_values >= 3 {
                    strval.push(',');
                    strval.push_str(&getfloat(val3, &self.float_format));
                }
                if self.actual_tag.num_of_values == 4 {
                    strval.push(',');
                    strval.push_str(&getfloat(val4, &self.float_format));
                }
                if (self.tag_mode & IS_T_ANIMATION) != 0 {
                    strval.push(',');
                }
                if cur_value.is_empty() || cur_value.ends_with(')') {
                    strval.push(')');
                }
                strval
            } else {
                getfloat(val1, &self.float_format)
            }
        } else if let Some(after_open) = cur_value.strip_prefix('(') {
            let has_last_bracket = after_open.ends_with(')');
            let inner = if has_last_bracket {
                &after_open[..after_open.len() - 1]
            } else {
                after_open
            };
            let mut strval = String::from("(");
            for (counter, raw) in strtok(inner, ',').into_iter().enumerate() {
                let token = trim(raw);
                if let Some(val) = to_double(token) {
                    // MUST KILL: counter % 2 is never 2, so valuediff3 is dead
                    let mut valdiff = if counter % 2 == 0 {
                        valuediff
                    } else if counter % 2 == 1 {
                        valuediff2
                    } else {
                        valuediff3
                    };
                    if self.mode > PASTE_MULTIPLY {
                        valdiff *= self.multiply_counter;
                    }
                    strval.push_str(&getfloat(
                        (val + f64::from(valdiff)) as f32,
                        &self.float_format,
                    ));
                    strval.push(',');
                }
            }
            if strval.ends_with(',') && (self.tag_mode & IS_T_ANIMATION) == 0 {
                strval.pop();
            }
            if has_last_bracket {
                strval.push(')');
            }
            strval
        } else {
            let mut trimed = trim(cur_value);
            let mut has_end_bracket = false;
            if let Some(stripped) = trimed.strip_suffix(')') {
                trimed = stripped;
                has_end_bracket = true;
            }
            let mut strval = if (self.tag_mode & IS_HEX_ALPHA) != 0 {
                let a = alpha_of(trimed, 0) as f32;
                let vala = if self.mode > PASTE_MULTIPLY {
                    a + (valuediff * self.multiply_counter)
                } else {
                    a + valuediff
                };
                format!(
                    "&H{}&",
                    hex_byte(mid3_i32(0, (f64::from(vala) + 0.5) as i32, 255))
                )
            } else if (self.tag_mode & IS_HEX_COLOUR) != 0 {
                let (r, g, b) = ass_colour(trimed);
                let valr = if self.mode > PASTE_MULTIPLY {
                    r as f32 + (valuediff * self.multiply_counter)
                } else {
                    r as f32 + valuediff
                };
                let valg = if self.mode > PASTE_MULTIPLY {
                    g as f32 + (valuediff2 * self.multiply_counter)
                } else {
                    g as f32 + valuediff2
                };
                let valb = if self.mode > PASTE_MULTIPLY {
                    b as f32 + (valuediff3 * self.multiply_counter)
                } else {
                    b as f32 + valuediff3
                };
                format!(
                    "&H{}{}{}&",
                    hex_byte(mid3_i32(0, (f64::from(valb) + 0.5) as i32, 255)),
                    hex_byte(mid3_i32(0, (f64::from(valg) + 0.5) as i32, 255)),
                    hex_byte(mid3_i32(0, (f64::from(valr) + 0.5) as i32, 255)),
                )
            } else if let Some(mut val) = to_double(trimed) {
                val += f64::from(if self.mode > PASTE_MULTIPLY {
                    valuediff * self.multiply_counter
                } else {
                    valuediff
                });
                getfloat(val as f32, &self.float_format)
            } else {
                has_end_bracket = false;
                String::new()
            };
            if has_end_bracket {
                strval.push(')');
            }
            strval
        }
    }

    fn change_visual_editor(&mut self, txt: &mut String) -> isize {
        let tag_name = self.actual_tag.tag.clone();
        if self.mode == PASTE_GRADIENT_TEXT_INCREASE || self.mode == PASTE_GRADIENT_TEXT_DECREASE {
            let mut find = std::mem::take(&mut self.find);
            replace_all_by_char(&mut find, &tag_name, txt, |data, result, n| {
                *result = self.visual_value(&data.finding);
                let step = 1.0_f32 / (n.saturating_sub(1) as f32);
                if self.mode == PASTE_GRADIENT_TEXT_INCREASE {
                    self.multiply_counter += step;
                } else {
                    self.multiply_counter -= step;
                }
            });
            self.find = find;
        } else if self.mode != 0 {
            self.find.find_tag(
                TagPattern::AllTag(&tag_name),
                txt,
                i32::from(self.actual_tag.mode),
            );
            let mut res = self.find.result().clone();
            let mut str_value = self.visual_value(&res.finding);
            if (self.tag_mode & IS_T_ANIMATION) != 0 {
                self.selected_tag = self.selected_tag_in(&mut res);
                if !self.selected_tag.is_empty() {
                    if str_value.ends_with(')') {
                        let at = str_value.len() - 1;
                        str_value.insert_str(at, &self.selected_tag);
                    } else {
                        str_value.push_str(&self.selected_tag);
                    }
                    self.find.set_result(res);
                }
            }
            let repl = format!("\\{tag_name}{str_value}");
            self.find.replace(&repl, txt);
        } else {
            let find = std::mem::take(&mut self.find);
            find.replace_all(
                TagPattern::AllTag(&tag_name),
                &tag_name,
                txt,
                |data, result| *result = self.visual_value(&data.finding),
                true,
            );
            self.find = find;
            self.find.find_tag(TagPattern::AllTag(&tag_name), txt, 0);
        }
        self.find.position_in_text().0
    }

    fn change_visual_line(&mut self, txt: &mut String, num_of_selections: usize) {
        let tag_name = self.actual_tag.tag.clone();
        if self.mode == PASTE_GRADIENT_TEXT_INCREASE || self.mode == PASTE_GRADIENT_TEXT_DECREASE {
            let mut find = std::mem::take(&mut self.find);
            replace_all_by_char(&mut find, &tag_name, txt, |data, result, n| {
                *result = self.visual_value(&data.finding);
                if n > 1 {
                    let step = 1.0_f32 / ((n - 1) as f32);
                    if self.mode == PASTE_GRADIENT_TEXT_INCREASE {
                        self.multiply_counter += step;
                    } else {
                        self.multiply_counter -= step;
                    }
                }
            });
            self.find = find;
        } else if self.mode != 0 {
            self.find.find_tag(TagPattern::AllTag(&tag_name), txt, 1);
            let mut res = self.find.result().clone();
            let mut str_value = self.visual_value(&res.finding);
            if (self.tag_mode & IS_T_ANIMATION) != 0 {
                if self.selected_tag.is_empty() {
                    self.selected_tag = self.selected_tag_in(&mut res);
                }
                if !self.selected_tag.is_empty() {
                    if str_value.ends_with(')') {
                        let at = str_value.len() - 1;
                        str_value.insert_str(at, &self.selected_tag);
                    } else {
                        str_value.push_str(&self.selected_tag);
                    }
                }
            }
            let repl = format!("\\{tag_name}{str_value}");
            self.find.replace(&repl, txt);
            if self.mode == PASTE_GRADIENT_LINE_INCREASE {
                self.multiply_counter += 1.0_f32 / ((num_of_selections.saturating_sub(1)) as f32);
            } else if self.mode == PASTE_GRADIENT_LINE_DECREASE {
                self.multiply_counter -= 1.0_f32 / ((num_of_selections.saturating_sub(1)) as f32);
            } else if self.mode >= PASTE_MULTIPLY {
                self.multiply_counter += 1.0;
            }
        } else {
            let find = std::mem::take(&mut self.find);
            find.replace_all(
                TagPattern::AllTag(&tag_name),
                &tag_name,
                txt,
                |data, result| *result = self.visual_value(&data.finding),
                true,
            );
            self.find = find;
        }
    }

    fn begin_edit(&mut self, host: &mut dyn VisualHost) -> bool {
        if host.gesture().is_some() {
            return true;
        }
        let targets = self.targets_for(host);
        if targets.is_empty() {
            return false;
        }
        let many = several_lines(&targets, host.active_line());
        self.targets = self.edited_targets(host);
        if self.targets.is_empty() {
            return false;
        }
        if host
            .begin_gesture(
                self.targets.clone(),
                family_info(Family::Hydra).history.to_owned(),
            )
            .is_err()
        {
            return false;
        }
        self.find.set_several_lines(many);
        self.editing = None;
        if !many {
            let ctx = Context::from_host(host, false);
            self.editing = Some(targets[0]);
            self.editor_text = ctx.editor_text;
            self.editor_is_translation = ctx.editor_is_translation;
        }
        true
    }

    fn finish_edit(&mut self, host: &mut dyn VisualHost) -> bool {
        if host.gesture().is_some_and(|g| !g.changes_any_line()) {
            host.cancel_gesture();
        }
        let committed = host.gesture().is_none() || host.commit_gesture().is_ok();
        self.editing = None;
        if !committed {
            self.reset(host);
        }
        committed
    }

    fn set_visual(&mut self, dummy: bool, host: &mut dyn VisualHost) -> bool {
        if !self.begin_edit(host) {
            return false;
        }
        let mut done = true;
        if self.editing.is_none() {
            let items: Vec<_> = {
                let Some(g) = host.gesture() else {
                    return false;
                };
                g.targets()
                    .iter()
                    .filter_map(|&id| g.before(id).map(|b| (id, b.clone())))
                    .collect()
            };
            let count = items.len();
            let mut staged = Vec::with_capacity(count);
            let document = host.session().map(DocumentSession::document);
            for (id, line) in items {
                let mut txt = line_text(document, &line);
                self.change_visual_line(&mut txt, count);
                staged.push((id, txt.into_bytes(), edits_translation(document, &line)));
            }
            if let Some(g) = host.gesture_mut() {
                for (id, bytes, is_tl) in staged {
                    g.stage(id, bytes, is_tl);
                }
            }
            if !dummy {
                done = self.finish_edit(host);
            }
        } else if dummy {
            let mut txt = if self.replace_tags_in_cursor_position {
                self.editor_text.clone()
            } else {
                self.current_line_text.clone()
            };
            let pos = self.change_visual_editor(&mut txt);
            self.editor_text = txt.clone();
            self.find.set_selection(pos, pos);
            let editing_id = self.editing.unwrap();
            let tl = self.editor_is_translation;
            if let Some(g) = host.gesture_mut() {
                g.stage(editing_id, txt.into_bytes(), tl);
            }
        } else {
            let written = self.editor_text.clone();
            let (sel_from, sel_to) = self.find.selection();
            done = self.finish_edit(host);
            if done {
                self.current_line_text = written;
                self.find.set_selection(sel_from, sel_to);
                host.set_editor_selection(sel_from.max(0) as usize, sel_to.max(0) as usize);
            }
        }
        host.tool_changed();
        done
    }

    fn legacy_pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        let view = host.view().clone();
        self.take_view(&view);
        if matches!(event.kind, PointerKind::DoubleClick | PointerKind::Enter) {
            return;
        }
        if self.mode >= PASTE_MULTIPLY {
            self.multiply_counter = if self.mode == PASTE_GRADIENT_TEXT_DECREASE
                || self.mode == PASTE_GRADIENT_LINE_DECREASE
            {
                1.0
            } else {
                0.0
            };
        }
        let y = event.y as f32;
        let right_down = event.kind == PointerKind::Press && event.button == PointerButton::Right;
        let right_up = event.kind == PointerKind::Release && event.button == PointerButton::Right;
        if self.rholding {
            self.setup_sliders_position((y + self.slider_position_diff as f32) as i32);
            host.tool_changed();
            let n = usize::from(self.actual_tag.num_of_values).min(4);
            for slider in self.slider.iter_mut().take(n) {
                slider.on_thumb = false;
                slider.on_slider = false;
            }
            if !right_up {
                return;
            }
        }
        if right_down {
            self.slider_position_diff = (self.slider_position_y as f32 - y) as i32;
            self.rholding = true;
        }
        if right_up {
            self.rholding = false;
        }
        // MUST KILL: num_of_values re-read per slider; the first one's Shift+wheel can change the tag
        let mut wheeled = [false; 4];
        let mut i = 0usize;
        while i < usize::from(self.actual_tag.num_of_values) && i < 4 {
            wheeled[i] = self.slider_mouse(i, event, host);
            i += 1;
        }
        if wheeled.iter().any(|&w| w) {
            if self.several(host) {
                self.set_visual(false, host);
            } else {
                self.set_visual(true, host);
                self.set_visual(false, host);
            }
            for (idx, &w) in wheeled.iter().enumerate() {
                if w {
                    self.slider[idx].holding = false;
                }
            }
        }
    }

    fn slider_mouse(&mut self, index: usize, event: &Pointer, host: &mut dyn VisualHost) -> bool {
        let range = self.actual_tag.range_max - self.actual_tag.range_min;
        if range <= 0.0 {
            host.log(ToolNotice::BadRange);
            return false;
        }
        let thumbposdiff = -self.actual_tag.range_min;
        let slider_range = self.slider[index].right - self.slider[index].left;
        let coeff = slider_range / range;
        self.slider[index].x = event.x as f32;
        self.slider[index].y = event.y as f32;
        let shift = event.shift;
        let left_down = event.kind == PointerKind::Press && event.button == PointerButton::Left;
        let left_up = event.kind == PointerKind::Release && event.button == PointerButton::Left;

        if event.kind == PointerKind::Wheel && event.wheel_steps != 0 {
            if shift {
                let step = event.wheel_steps;
                let count = self.tags(host).len() as i32;
                self.current_tag -= step;
                if self.current_tag < 0 {
                    self.current_tag = count - 1;
                } else if self.current_tag >= count {
                    self.current_tag = 0;
                }
                let mut tool = self.mode << 20;
                tool += self.current_tag;
                let mut selection = (tool << 12) >> 12;
                if selection < 0 {
                    selection = count - 1;
                } else if selection >= count {
                    selection = 0;
                }
                self.list_selection = selection;
                self.change_tool(tool, false, host);
                return false;
            }
            let rot = event.wheel_steps;
            if self.mode != 2 {
                self.slider[index].first_thumb_value = self.slider[index].thumb_value;
            }
            let stepped = if rot < 0 {
                self.slider[index].thumb_value - self.actual_tag.step
            } else {
                self.slider[index].thumb_value + self.actual_tag.step
            };
            self.slider[index].thumb_value = mid3_f32(
                self.actual_tag.range_min,
                stepped,
                self.actual_tag.range_max,
            );
            if self.slider[index].first_thumb_value != self.slider[index].thumb_value {
                self.slider[index].on_thumb = true;
                self.slider[index].on_slider = false;
                // MUST KILL: holding doubles as "use this slider's value" in diff_value
                self.slider[index].holding = true;
                return true;
            }
            return false;
        }

        let s_left = self.slider[index].left;
        let s_right = self.slider[index].right;
        let s_top = self.slider[index].top;
        let s_bottom = self.slider[index].bottom;
        let thumbpos = ((self.slider[index].thumb_value + thumbposdiff) * coeff) + s_left;
        let thumbleft = thumbpos - 4.0;
        let thumbright = thumbpos + 4.0;
        let thumbtop = s_top - 10.0;
        let thumbbottom = s_bottom + 10.0;
        let x = self.slider[index].x;
        let y = self.slider[index].y;
        if event.kind == PointerKind::Leave && self.slider[index].thumb_state != 0 {
            self.slider[index].thumb_state = 0;
            host.tool_changed();
        }
        if !self.slider[index].holding {
            if (x < s_left - 5.0 || y < thumbtop || x > s_right + 5.0 || y > thumbbottom)
                && (self.slider[index].thumb_state != 0
                    || self.slider[index].on_slider
                    || self.slider[index].on_thumb)
            {
                self.slider[index].thumb_state = 0;
                self.slider[index].on_slider = false;
                self.slider[index].on_thumb = false;
                host.tool_changed();
            }
            self.slider[index].on_thumb = false;
            self.slider[index].on_slider = false;
            let button_event = left_down || left_up;
            if x >= thumbleft && x <= thumbright && y >= thumbtop && y <= thumbbottom {
                self.slider[index].on_thumb = true;
                if !button_event && self.slider[index].thumb_state != 1 {
                    self.slider[index].thumb_state = 1;
                    host.tool_changed();
                }
            } else {
                if y >= s_top - 5.0 && y <= s_bottom + 5.0 && x >= s_left && x <= s_right {
                    self.slider[index].on_slider = true;
                }
                if !button_event {
                    self.slider[index].thumb_state = 0;
                    host.tool_changed();
                }
            }
        }
        if self.slider[index].holding {
            let v = ((x - s_left) / coeff) - thumbposdiff;
            self.slider[index].thumb_value =
                mid3_f32(self.actual_tag.range_min, v, self.actual_tag.range_max);
            if self.slider[index].last_thumb_value != self.slider[index].thumb_value && !shift {
                self.set_visual(true, host);
            }
            self.slider[index].last_thumb_value = self.slider[index].thumb_value;
        }
        if left_down {
            if self.mode != PASTE_MULTIPLY {
                self.slider[index].first_thumb_value = self.slider[index].thumb_value;
                self.slider[index].last_thumb_value = self.slider[index].thumb_value;
            } else {
                self.slider[index].last_thumb_value = self.slider[index].thumb_value;
            }
            if self.slider[index].on_thumb {
                self.slider[index].thumb_state = 2;
                host.tool_changed();
                self.slider[index].holding = true;
            } else if self.slider[index].on_slider {
                self.slider[index].thumb_state = 1;
                let v = ((x - s_left) / coeff) - thumbposdiff;
                self.slider[index].thumb_value =
                    mid3_f32(self.actual_tag.range_min, v, self.actual_tag.range_max);
                self.slider[index].holding = true;
                if self.several(host) {
                    self.set_visual(false, host);
                } else {
                    self.set_visual(true, host);
                    self.set_visual(false, host);
                }
                self.slider[index].holding = false;
            }
        }
        if left_up && self.slider[index].holding {
            self.slider[index].thumb_state = 0;
            self.set_visual(false, host);
            self.slider[index].holding = false;
        }
        false
    }

    fn legacy_key(&mut self, event: &Key, host: &mut dyn VisualHost) -> bool {
        if event.release {
            return false;
        }
        if !(self.actual_tag.tag == "fad" || (self.tag_mode & IS_T_ANIMATION) != 0) {
            return false;
        }
        // MUST KILL: raw Line editor hotkey ids 3015/3016, no named constants
        let hkeystart = key_matches_accelerator(event, host.editor_hotkey(3015));
        let hkeyend = key_matches_accelerator(event, host.editor_hotkey(3016));
        if !(hkeystart || hkeyend) {
            return false;
        }
        let active = {
            let ctx = Context::from_host(host, false);
            if !host.view().has_video() {
                None
            } else {
                ctx.active
            }
        };
        let Some(active) = active else {
            host.bell();
            return true;
        };
        let vidtime = host.video_time_ms() as i32;
        if vidtime < start_ms(&active) || vidtime > end_ms(&active) {
            host.bell();
            return true;
        }
        let diff = if hkeystart || (self.tag_mode & IS_T_ANIMATION) != 0 {
            vidtime - zeroit(start_ms(&active))
        } else {
            (vidtime - zeroit(end_ms(&active))).abs()
        };
        let idx = usize::from(!hkeystart);
        self.slider[idx].thumb_value = diff as f32;
        self.slider[idx].holding = true;
        if self.several(host) {
            self.set_visual(false, host);
        } else {
            self.set_visual(true, host);
            self.set_visual(false, host);
        }
        self.slider[idx].holding = false;
        true
    }

    fn value_count(&self) -> usize {
        usize::from(self.actual_tag.num_of_values).clamp(1, 4)
    }

    fn value_text(&self, mut value: f32) -> String {
        if value == 0.0 {
            value = 0.0;
        }
        getfloat(value, &self.float_format)
    }

    fn forget_values(&mut self) {
        self.fields = Fields::default();
        self.sample = None;
        self.drag = None;
        self.marked.clear();
    }

    fn remember(
        &mut self,
        f: Fields,
        base: [f32; 4],
        caret: (usize, usize),
        host: &dyn VisualHost,
    ) {
        let Some(session) = host.session() else {
            return;
        };
        self.last = Some(Last {
            tag: self.current_tag,
            mode: self.mode,
            fields: f,
            base,
            targets: self.targets.clone(),
            caret,
            revision: session.revision(),
            active: host.active_line(),
            session_id: session_ptr_id(session),
        });
    }

    fn read_base(&mut self, host: &mut dyn VisualHost) {
        let def = {
            let defs = self.tags(host);
            if self.current_tag < 0 || (self.current_tag as usize) >= defs.len() {
                return;
            }
            defs[self.current_tag as usize].clone()
        };
        self.actual_tag = def;
        self.check_tag();
        let mut notices = Vec::new();
        {
            let ctx = Context::from_host(host, true);
            self.current_line_text = ctx.editor_text.clone();
            let mut log = |n: ToolNotice| notices.push(n);
            self.find_tag_values(&ctx, &mut log);
        }
        for n in notices {
            host.log(n);
        }
        self.base = self.actual_tag.values;
    }

    fn field(&self, f: &Fields, name: &str, _mode: i32) -> f32 {
        let Some((role, at)) = split_name(name) else {
            return 0.0;
        };
        let base = self.base[at];
        match role {
            "value" => f.set[at].unwrap_or(base),
            "by" => f.by[at],
            "perLine" => f.per_line[at],
            "start" | "from" => f.start[at].unwrap_or(base),
            "to" => f.to[at].unwrap_or_else(|| f.start[at].unwrap_or(base)),
            _ => 0.0,
        }
    }

    fn put_field(&self, f: &mut Fields, name: &str, value: f32) -> bool {
        let Some((role, at)) = split_name(name) else {
            return false;
        };
        if at >= self.value_count() || !roles_of(self.mode).contains(&role) {
            return false;
        }
        let lo = self.actual_tag.range_min.min(self.actual_tag.range_max);
        let hi = self.actual_tag.range_min.max(self.actual_tag.range_max);
        let in_range = value.clamp(lo, hi);
        match role {
            "value" => f.set[at] = Some(in_range),
            "by" => f.by[at] = value,
            "perLine" => f.per_line[at] = value,
            "start" | "from" => f.start[at] = Some(in_range),
            "to" => f.to[at] = Some(in_range),
            _ => return false,
        }
        true
    }

    fn is_move(&self, name: &str) -> bool {
        name.starts_with("by") || (name.starts_with("perLine") && self.mode == PASTE_MULTIPLY_PLUS)
    }

    fn marked_name(&self) -> String {
        let roles = roles_of(self.mode);
        if let Some((role, i)) = split_name(&self.marked)
            && i < self.value_count()
            && roles.contains(&role)
        {
            return self.marked.clone();
        }
        format!("{}0", roles.last().copied().unwrap_or("value"))
    }

    fn values_of(
        &self,
        f: &Fields,
        mode: i32,
        base: &[f32; 4],
        marked: &str,
        editable: bool,
    ) -> Vec<ToolValue> {
        let n = self.value_count();
        let (labels, unit): (&[&str], &str) = if (self.tag_mode & IS_HEX_COLOUR) != 0 {
            (&["R", "G", "B"], "")
        } else if self.actual_tag.tag == "pos" {
            (&["X", "Y"], "")
        } else if self.actual_tag.tag == "fad" {
            (&["In", "Out"], "ms")
        } else if (self.tag_mode & IS_T_ANIMATION) != 0 {
            (&["Start", "End"], "ms")
        } else {
            (&["1", "2", "3", "4"], "")
        };
        let mut out = Vec::new();
        for &role in roles_of(mode) {
            let mut group = [0.0_f32; 4];
            for i in 0..n {
                group[i] = match role {
                    "value" => f.set[i].unwrap_or(base[i]),
                    "by" => f.by[i],
                    "perLine" => f.per_line[i],
                    "to" => f.to[i].unwrap_or_else(|| f.start[i].unwrap_or(base[i])),
                    _ => f.start[i].unwrap_or(base[i]),
                };
            }
            for (i, &gval) in group.iter().enumerate().take(n) {
                let name = format!("{role}{i}");
                let swatch = if (self.tag_mode & IS_HEX_COLOUR) != 0
                    && i == 0
                    && role != "by"
                    && role != "perLine"
                {
                    let byte =
                        |c: usize| -> u32 { mid3_i32(0, (group[c] + 0.5) as i32, 255) as u32 };
                    0xFF00_0000 | (byte(0) << 16) | (byte(1) << 8) | byte(2)
                } else {
                    0
                };
                out.push(ToolValue {
                    label: if n == 1 {
                        role_label(role).to_owned()
                    } else {
                        labels[i.min(labels.len() - 1)].to_owned()
                    },
                    group: if n == 1 || role == "value" {
                        String::new()
                    } else {
                        role_label(role).to_owned()
                    },
                    text: self.value_text(gval),
                    editable,
                    unit: unit.to_owned(),
                    step: if self.actual_tag.step > 0.0 {
                        f64::from(self.actual_tag.step)
                    } else {
                        1.0
                    },
                    marked: name == marked,
                    swatch,
                    name,
                    icon_role: String::new(),
                });
            }
        }
        out
    }

    fn load(&mut self, f: &Fields) {
        let n = self.value_count();
        for i in 0..n {
            let base = self.base[i];
            let s = &mut self.slider[i];
            s.holding = true;
            match self.mode {
                PASTE_INSERT => {
                    let v = f.set[i].unwrap_or(base);
                    self.actual_tag.values[i] = v;
                    s.first_thumb_value = v;
                    s.thumb_value = v;
                }
                PASTE_ADD => {
                    self.actual_tag.values[i] = base;
                    s.first_thumb_value = base;
                    s.thumb_value = base + f.by[i];
                }
                PASTE_MULTIPLY => {
                    self.actual_tag.values[i] = f.start[i].unwrap_or(base);
                    s.first_thumb_value = 0.0;
                    s.thumb_value = f.per_line[i];
                }
                PASTE_MULTIPLY_PLUS => {
                    self.actual_tag.values[i] = base;
                    s.first_thumb_value = 0.0;
                    s.thumb_value = f.per_line[i];
                }
                _ => {
                    let from = f.start[i].unwrap_or(base);
                    self.actual_tag.values[i] = from;
                    s.first_thumb_value = 0.0;
                    s.thumb_value = f.to[i].unwrap_or(from) - from;
                }
            }
        }
    }

    fn run(&mut self, f: &Fields, commit: bool, host: &mut dyn VisualHost) -> bool {
        let before = host.session().map_or(0, DocumentSession::revision);
        self.load(f);
        let reset_counter = |this: &mut Self| {
            if this.mode >= PASTE_MULTIPLY {
                this.multiply_counter = if this.mode == PASTE_GRADIENT_TEXT_DECREASE
                    || this.mode == PASTE_GRADIENT_LINE_DECREASE
                {
                    1.0
                } else {
                    0.0
                };
            }
        };
        reset_counter(self);
        let done = if !commit {
            self.set_visual(true, host)
        } else if self.several(host) {
            self.set_visual(false, host)
        } else {
            let first = self.set_visual(true, host);
            reset_counter(self);
            self.set_visual(false, host) && first
        };
        for s in &mut self.slider {
            s.holding = false;
        }
        self.actual_tag.values = self.base;
        if !commit {
            return done;
        }
        done && host
            .session()
            .is_some_and(|session| session.revision() != before)
    }

    fn drop_drag(&mut self, host: &mut dyn VisualHost) {
        self.drag = None;
        self.sample = None;
        if host.gesture().is_some() {
            host.cancel_gesture();
        }
    }

    fn draw_slider(&self, out: &mut Overlay, host: &dyn VisualHost, s: &AllTagsSlider) {
        let range = self.actual_tag.range_max - self.actual_tag.range_min;
        let slider_range = s.right - s.left;
        if range <= 0.0 || slider_range <= 0.0 || self.actual_tag.step <= 0.0 {
            return;
        }
        let coeff = slider_range / range;
        let step = self.actual_tag.step * coeff;
        if step <= 0.0 {
            return;
        }
        let thumbposdiff = -self.actual_tag.range_min;
        let thumbtop = s.top - 7.0;
        let thumbbottom = s.bottom + 7.0;
        let fill: u32 = 0xAA12_1150;
        let border: u32 = 0xFFBB_0000;
        out.polygons.push(OverlayPolygon {
            points: vec![
                PointF::new(s.left, s.top),
                PointF::new(s.right, s.top),
                PointF::new(s.right, s.bottom),
                PointF::new(s.left, s.bottom),
            ],
            fill,
            border,
            more: Vec::new(),
            above: false,
        });
        out.named.push(NamedHandle {
            path: vec![
                PointF::new(s.left, s.top - 5.0),
                PointF::new(s.right, s.top - 5.0),
                PointF::new(s.right, s.bottom + 5.0),
                PointF::new(s.left, s.bottom + 5.0),
            ],
            reach: 0.0,
            name: 2,
            closed: true,
            filled: true,
        });
        let mut push_text =
            |label: String, left: i32, top: i32, right: i32, bottom: i32, at_bottom: bool| {
                let (w, h) = host.measure_label(&label);
                let x = left + ((right - left) - w) / 2;
                let y = if at_bottom { bottom - h } else { top };
                out.texts.push(OverlayText {
                    rect: IntRect::new(x, y, x + w, y + h),
                    text: label,
                    argb: 0xFFFF_FFFF,
                    outline: true,
                    pixel_size: 0,
                });
            };
        let mut last_pos = 0.0_f32;
        let mut j = 0i32;
        let rightend = s.right + (step / 2.0);
        let distance =
            if self.actual_tag.range_max.abs() > 999.0 || self.actual_tag.range_min.abs() > 999.0 {
                15.0
            } else {
                10.0
            };
        let mut i = s.left;
        while i <= rightend {
            if i - last_pos > distance {
                out.lines.push(OverlayLine {
                    from: PointF::new(i, s.top - 5.0),
                    to: PointF::new(i, s.top + 10.0),
                    width: 2.0,
                    argb: 0xFFBB_0000,
                });
                last_pos = i;
                let thumb_on_slider_value = ((i - s.left) / coeff) - thumbposdiff;
                let ismod0 = j % 4 == 0;
                if j % 4 == 2 || ismod0 {
                    let left = i as i32 - 50;
                    let right = i as i32 + 50;
                    let top = if ismod0 {
                        thumbbottom as i32 + 2
                    } else {
                        thumbtop as i32 - 54
                    };
                    let bottom = if ismod0 {
                        thumbbottom as i32 + 54
                    } else {
                        thumbtop as i32 - 2
                    };
                    let fmt = if self.actual_tag.digits_after_dot > 0 {
                        "5.1f"
                    } else {
                        "5.0f"
                    };
                    push_text(
                        getfloat(thumb_on_slider_value, fmt),
                        left,
                        top,
                        right,
                        bottom,
                        !ismod0,
                    );
                }
                j += 1;
            }
            i += step;
        }
        let thumbpos = ((s.thumb_value + thumbposdiff) * coeff) + s.left;
        let thumbleft = thumbpos - 4.0;
        let thumbright = thumbpos + 4.0;
        let refill: u32 = match s.thumb_state {
            1 => 0xAACC_8748,
            2 => 0xAAFC_E6B1,
            _ => 0xAA12_1150,
        };
        out.polygons.push(OverlayPolygon {
            points: vec![
                PointF::new(thumbleft, thumbtop),
                PointF::new(thumbright, thumbtop),
                PointF::new(thumbright, thumbbottom),
                PointF::new(thumbleft, thumbbottom),
            ],
            fill: refill,
            border,
            more: Vec::new(),
            above: true,
        });
        out.named.push(NamedHandle {
            path: vec![
                PointF::new(thumbleft, s.top - 10.0),
                PointF::new(thumbright, s.top - 10.0),
                PointF::new(thumbright, s.bottom + 10.0),
                PointF::new(thumbleft, s.bottom + 10.0),
            ],
            reach: 0.0,
            name: 1,
            closed: true,
            filled: true,
        });
        if s.on_thumb {
            push_text(
                getfloat(s.thumb_value, &self.float_format),
                thumbleft as i32 - 50,
                thumbbottom as i32 + 10,
                thumbright as i32 + 50,
                thumbbottom as i32 + 50,
                false,
            );
        }
        if s.on_slider {
            let v = mid3_f32(
                self.actual_tag.range_min,
                ((s.x - s.left) / coeff) - thumbposdiff,
                self.actual_tag.range_max,
            );
            push_text(
                getfloat(v, &self.float_format),
                s.x as i32 - 50,
                s.y as i32 + 20,
                s.x as i32 + 50,
                s.y as i32 + 70,
                false,
            );
        }
    }
}

impl VisualTool for AllTagsTool {
    fn family(&self) -> Family {
        Family::Hydra
    }

    fn definitions_changed(
        &mut self,
        old_names: &[String],
        host: &mut dyn VisualHost,
        shown: bool,
    ) {
        Self::definitions_changed(self, old_names, host, shown);
    }

    fn placing_tag(&self) -> Option<usize> {
        (self.mode == PASTE_INSERT)
            .then(|| usize::try_from(self.current_tag).ok())
            .flatten()
    }

    fn keeps_state_after_commit(&self) -> bool {
        true
    }

    fn takes_wheel(&self, _shift: bool, control: bool) -> bool {
        !control
    }

    fn selected(&mut self, _host: &mut dyn VisualHost) {
        let selection = self.list_selection;
        let mode = self.list_mode;
        let legacy = self.legacy_sliders;
        let fields = self.fields.clone();
        let marked = self.marked.clone();
        *self = Self::default();
        self.list_selection = selection;
        self.list_mode = mode;
        self.legacy_sliders = legacy;
        self.fields = fields;
        self.marked = marked;
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        let (has_video, width, height, editor_text) = {
            let ctx = Context::from_host(host, false);
            if let Some(ref active) = ctx.active {
                self.start = start_ms(active);
                self.end = end_ms(active);
            }
            (
                host.view().has_video(),
                ctx.width,
                ctx.height,
                ctx.editor_text,
            )
        };
        let view = host.view().clone();
        self.take_view(&view);
        if !has_video || width <= 0 || height <= 0 {
            self.coeff_w = 1.0;
            self.coeff_h = 1.0;
            host.tool_changed();
            return;
        }
        self.current_line_text = editor_text;
        self.drag = None;
        self.sample = None;
        if let Some(ref last) = self.last {
            let keep = host.session().is_some_and(|session| {
                session_ptr_id(session) == last.session_id
                    && session.revision() == last.revision
                    && session.draft_line().is_none()
                    && host.active_line() == last.active
            });
            if !keep {
                self.last = None;
            }
        }
        for slider in &mut self.slider {
            if slider.holding {
                slider.holding = false;
                slider.thumb_state = 0;
            }
        }
        self.find.set_several_lines(self.several(host));
        let (sel_from, sel_to) = host.editor_selection();
        self.find.set_selection(sel_from as isize, sel_to as isize);
        let tv = self.toggled();
        self.change_tool(tv, true, host);
        self.set_cur_visual(host);
        host.tool_changed();
    }

    fn options(&self, host: &dyn VisualHost) -> Vec<ToolOption> {
        let definitions = self.tags(host);
        let list = ToolOption {
            name: "tag".to_owned(),
            kind: ToolOptionKind::Choice,
            icon_role: "tag-list".to_owned(),
            tooltip_key: "visual-hydra-tag-list".to_owned(),
            choices: all_tags_names(definitions),
            notes: definitions.iter().map(|t| format!("\\{}", t.tag)).collect(),
            sections: self.sections_of(host),
            section_names: vec![
                "Common".to_owned(),
                "More".to_owned(),
                "Your tags".to_owned(),
            ],
            searchable: true,
            index: self.list_selection,
            group: "Tag".to_owned(),
            ..ToolOption::default()
        };
        let change = ToolOption {
            name: "change".to_owned(),
            kind: ToolOptionKind::Switch,
            icon_role: "tag-change-option".to_owned(),
            tooltip_key: "visual-hydra-change".to_owned(),
            choices: vec![
                "Set".to_owned(),
                "Add".to_owned(),
                "Multiply".to_owned(),
                "Gradient".to_owned(),
            ],
            index: Self::change_of(self.list_mode) as i32,
            group: "Change".to_owned(),
            after_values: true,
            ..ToolOption::default()
        };
        let mut out = vec![list, change];
        let mut variant = ToolOption {
            name: "variant".to_owned(),
            kind: ToolOptionKind::Choice,
            icon_role: "tag-change-option".to_owned(),
            group: "Change".to_owned(),
            after_values: true,
            ..ToolOption::default()
        };
        match Self::change_of(self.list_mode) {
            AllTagsChange::Set => {
                variant.tooltip_key = "visual-hydra-variant-set".to_owned();
                variant.choices = vec![
                    "At the cursor".to_owned(),
                    "At the start of the text".to_owned(),
                    "Clip rectangle with \\t animation".to_owned(),
                ];
                variant.index = i32::from(self.actual_tag.mode);
                variant.enabled = !self.several(host);
            }
            AllTagsChange::Add => {}
            AllTagsChange::Multiply => {
                variant.tooltip_key = "visual-hydra-variant-multiply".to_owned();
                variant.choices = vec![
                    "Set by line number".to_owned(),
                    "Add by line number".to_owned(),
                ];
                variant.index = self.list_mode - PASTE_MULTIPLY;
            }
            AllTagsChange::Gradient => {
                variant.tooltip_key = "visual-hydra-variant-gradient".to_owned();
                variant.choices = vec![
                    "Across characters, increasing".to_owned(),
                    "Across characters, decreasing".to_owned(),
                    "Across lines, increasing".to_owned(),
                    "Across lines, decreasing".to_owned(),
                ];
                variant.index = self.list_mode - PASTE_GRADIENT_TEXT_INCREASE;
            }
        }
        if !variant.choices.is_empty() {
            out.push(variant);
        }
        out
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        let count = self.tags(host).len() as i32;
        let before = self.list_mode;
        let before_tag = self.list_selection;
        if name == "tag" {
            if value < 0 || value >= count {
                return false;
            }
            self.list_selection = value;
            self.list_mode = self.tags(host)[value as usize].tag_mode;
        } else if name == "changeOption" {
            if value < 0 || value >= all_tags_change_options().len() as i32 {
                return false;
            }
            self.list_mode = value;
        } else if name == "change" {
            if !(0..=AllTagsChange::Gradient as i32).contains(&value) {
                return false;
            }
            let to = match value {
                0 => AllTagsChange::Set,
                1 => AllTagsChange::Add,
                2 => AllTagsChange::Multiply,
                _ => AllTagsChange::Gradient,
            };
            if to != Self::change_of(self.list_mode) {
                self.list_mode = match to {
                    AllTagsChange::Set => PASTE_INSERT,
                    AllTagsChange::Add => PASTE_ADD,
                    AllTagsChange::Multiply => PASTE_MULTIPLY,
                    AllTagsChange::Gradient => PASTE_GRADIENT_TEXT_INCREASE,
                };
            }
        } else if name == "variant" {
            match Self::change_of(self.list_mode) {
                AllTagsChange::Set => {
                    if !(0..=2).contains(&value) {
                        return false;
                    }
                    let has_host_tags = host.all_tags_settings().is_some_and(|t| !t.is_empty());
                    if !has_host_tags
                        && before_tag >= 0
                        && (before_tag as usize) < self.own_tags.len()
                    {
                        self.own_tags[before_tag as usize].mode = value as u8;
                    }
                    self.last = None;
                }
                AllTagsChange::Multiply => {
                    if !(0..=1).contains(&value) {
                        return false;
                    }
                    self.list_mode = PASTE_MULTIPLY + value;
                }
                AllTagsChange::Gradient => {
                    if !(0..=3).contains(&value) {
                        return false;
                    }
                    self.list_mode = PASTE_GRADIENT_TEXT_INCREASE + value;
                }
                AllTagsChange::Add => return false,
            }
        } else {
            return false;
        }
        if self.list_selection != before_tag || self.list_mode != before {
            self.forget_values();
            self.last = None;
        }
        let tv = self.toggled();
        self.change_tool(tv, false, host);
        true
    }

    fn values(&self, _host: &dyn VisualHost) -> Vec<ToolValue> {
        if self.legacy_sliders {
            return Vec::new();
        }
        let f = self.sample.as_ref().unwrap_or(&self.fields);
        self.values_of(f, self.mode, &self.base, &self.marked_name(), true)
    }

    fn set_value(
        &mut self,
        name: &str,
        text: &str,
        host: &mut dyn VisualHost,
        edit: ValueEdit,
    ) -> bool {
        if self.legacy_sliders
            || (host.gesture().is_some() && self.sample.is_none())
            || !host.view().has_video()
            || self.is_blocked(host)
        {
            return false;
        }
        let Some(parsed) = parse_value(text) else {
            return false;
        };
        let mut f = self.sample.clone().unwrap_or_else(|| self.fields.clone());
        if !self.put_field(&mut f, name, parsed as f32) {
            return false;
        }
        if edit == ValueEdit::Sample {
            self.sample = Some(f.clone());
            if !self.run(&f, false, host) {
                self.sample = None;
                return false;
            }
            return true;
        }
        self.sample = None;
        let base = self.base;
        let caret = host.editor_selection();
        let done = self.run(&f, true, host);
        if host.gesture().is_some() {
            host.cancel_gesture();
        }
        if done {
            self.fields = f.clone();
            self.fields.set.fill(None);
            self.read_base(host);
            self.remember(f, base, caret, host);
        }
        host.tool_changed();
        done
    }

    fn mark_value(&mut self, name: &str, host: &mut dyn VisualHost) -> bool {
        let Some((role, i)) = split_name(name) else {
            return false;
        };
        if i >= self.value_count() || !roles_of(self.mode).contains(&role) {
            return false;
        }
        self.marked = name.to_owned();
        host.tool_changed();
        true
    }

    fn targets_changed(&mut self, host: &mut dyn VisualHost) {
        *self.outlines.borrow_mut() = None;
        host.tool_changed();
    }

    fn last_change(&self, host: &dyn VisualHost) -> Option<LastChange> {
        let last = self.last.as_ref()?;
        if self.legacy_sliders {
            return None;
        }
        let definitions = self.tags(host);
        let tag = if last.tag >= 0 && (last.tag as usize) < definitions.len() {
            definitions[last.tag as usize].name.clone()
        } else {
            String::new()
        };
        Some(LastChange {
            tag,
            change: Self::change_of(last.mode) as i32,
            lines: last.targets.len() as i32,
            values: self.values_of(&last.fields, last.mode, &last.base, "", true),
        })
    }

    fn edit_last_change(&mut self, name: &str, text: &str, host: &mut dyn VisualHost) -> bool {
        let Some(ref last_ref) = self.last else {
            return false;
        };
        if last_ref.tag != self.current_tag
            || last_ref.mode != self.mode
            || !host.view().has_video()
            || self.is_blocked(host)
        {
            return false;
        }
        let same_session = host
            .session()
            .is_some_and(|s| session_ptr_id(s) == last_ref.session_id);
        if !same_session {
            self.last = None;
            host.tool_changed();
            return false;
        }
        let Some(parsed) = parse_value(text) else {
            return false;
        };
        let mut last = last_ref.clone();
        if !self.put_field(&mut last.fields, name, parsed as f32) {
            return false;
        }
        if !host.undo_step(last.revision) {
            self.last = None;
            host.tool_changed();
            return false;
        }
        self.forced_targets = Some(last.targets.clone());
        self.find.set_several_lines(self.several(host));
        self.find
            .set_selection(last.caret.0 as isize, last.caret.1 as isize);
        self.read_base(host);
        last.base = self.base;
        let done = self.run(&last.fields, true, host);
        if host.gesture().is_some() {
            host.cancel_gesture();
        }
        self.forced_targets = None;
        self.read_base(host);
        if done {
            last.revision = host.session().map_or(0, DocumentSession::revision);
            self.fields = last.fields.clone();
            self.fields.set.fill(None);
            self.last = Some(last);
        } else {
            self.last = None;
        }
        host.tool_changed();
        done
    }

    fn dismiss_last_change(&mut self) {
        self.last = None;
    }

    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        if self.legacy_sliders {
            self.legacy_pointer(event, host);
            return;
        }
        let view = host.view().clone();
        self.take_view(&view);
        if matches!(event.kind, PointerKind::Leave | PointerKind::DoubleClick) {
            return;
        }
        host.set_pointer_shape(
            if view.video_rect().contains(event.x, event.y) || self.drag.is_some() {
                PointerShape::SizeWE
            } else {
                PointerShape::Arrow
            },
        );
        if event.kind == PointerKind::Wheel && event.wheel_steps != 0 {
            if host.gesture().is_some() {
                return;
            }
            if event.shift {
                let order = self.list_order(host);
                if order.is_empty() {
                    return;
                }
                let pos = order
                    .iter()
                    .position(|&x| x == self.list_selection)
                    .unwrap_or(0) as i32;
                let count = order.len() as i32;
                let next = ((pos - event.wheel_steps) % count + count) % count;
                let _ = self.set_option("tag", order[next as usize], host);
                return;
            }
            let name = self.marked_name();
            let mv = self.is_move(&name);
            let mut f = if mv {
                Fields::default()
            } else {
                self.fields.clone()
            };
            let step = if self.actual_tag.step > 0.0 {
                self.actual_tag.step
            } else {
                1.0
            };
            let base_val = if mv {
                0.0
            } else {
                self.field(&f, &name, self.mode)
            };
            let next_val = base_val + if event.wheel_steps > 0 { step } else { -step };
            if !self.put_field(&mut f, &name, next_val) {
                return;
            }
            let base = self.base;
            let caret = host.editor_selection();
            if self.run(&f, true, host) {
                if !mv {
                    self.fields = f.clone();
                }
                self.fields.set.fill(None);
                self.read_base(host);
                self.remember(f, base, caret, host);
            }
            host.tool_changed();
            return;
        }
        let left_down = event.kind == PointerKind::Press && event.button == PointerButton::Left;
        let left_up = event.kind == PointerKind::Release && event.button == PointerButton::Left;
        if left_down && host.gesture().is_none() && view.video_rect().contains(event.x, event.y) {
            let name = self.marked_name();
            let from = if self.is_move(&name) {
                0.0
            } else {
                self.field(&self.fields, &name, self.mode)
            };
            self.drag = Some(Drag {
                x: event.x,
                at_x: event.x,
                at_y: event.y,
                name,
                from,
                active: false,
            });
            return;
        }
        if self.drag.is_none() {
            return;
        }
        if event.kind == PointerKind::Move && event.left_down {
            let (dx, active, dname, dfrom) = {
                let d = self.drag.as_mut().unwrap();
                let dx = event.x - d.x;
                if !d.active && dx.abs() < 3 {
                    return;
                }
                d.active = true;
                d.at_x = event.x;
                d.at_y = event.y;
                (dx, d.active, d.name.clone(), d.from)
            };
            let _ = active;
            let step = (if self.actual_tag.step > 0.0 {
                self.actual_tag.step
            } else {
                1.0
            }) * if event.shift { 0.1 } else { 1.0 };
            let mut f = if self.is_move(&dname) {
                Fields::default()
            } else {
                self.fields.clone()
            };
            if !self.put_field(&mut f, &dname, dfrom + (dx as f32) * step) {
                return;
            }
            self.sample = Some(f.clone());
            if !self.run(&f, false, host) {
                self.drop_drag(host);
                self.reset(host);
            }
            host.tool_changed();
            return;
        }
        if left_up {
            let active = self.drag.as_ref().is_some_and(|d| d.active) && self.sample.is_some();
            if !active {
                self.drag = None;
                return;
            }
            let f = self.sample.take().unwrap();
            let base = self.base;
            let caret = host.editor_selection();
            let done = self.run(&f, true, host);
            if host.gesture().is_some() {
                host.cancel_gesture();
            }
            self.drag = None;
            if done {
                self.fields = f.clone();
                self.fields.set.fill(None);
                self.read_base(host);
                self.remember(f, base, caret, host);
            }
            host.tool_changed();
        }
    }

    fn key(&mut self, event: &Key, host: &mut dyn VisualHost) -> bool {
        if self.legacy_sliders {
            return self.legacy_key(event, host);
        }
        if event.release {
            return false;
        }
        if !(self.actual_tag.tag == "fad" || (self.tag_mode & IS_T_ANIMATION) != 0) {
            return false;
        }
        let hkeystart = key_matches_accelerator(event, host.editor_hotkey(3015));
        let hkeyend = key_matches_accelerator(event, host.editor_hotkey(3016));
        if !(hkeystart || hkeyend) {
            return false;
        }
        let active = {
            let ctx = Context::from_host(host, false);
            if !host.view().has_video() || host.gesture().is_some() {
                None
            } else {
                ctx.active
            }
        };
        let Some(active) = active else {
            host.bell();
            return true;
        };
        let vidtime = host.video_time_ms() as i32;
        if vidtime < start_ms(&active) || vidtime > end_ms(&active) {
            host.bell();
            return true;
        }
        let diff = if hkeystart || (self.tag_mode & IS_T_ANIMATION) != 0 {
            vidtime - zeroit(start_ms(&active))
        } else {
            (vidtime - zeroit(end_ms(&active))).abs()
        };
        let mode = self.mode;
        let in_cursor = self.replace_tags_in_cursor_position;
        self.mode = PASTE_INSERT;
        self.replace_tags_in_cursor_position = true;
        let mut f = Fields::default();
        f.set[usize::from(!hkeystart)] = Some(diff as f32);
        let done = self.run(&f, true, host);
        if host.gesture().is_some() {
            host.cancel_gesture();
        }
        self.mode = mode;
        self.replace_tags_in_cursor_position = in_cursor;
        if done {
            self.read_base(host);
            self.last = None;
        }
        host.tool_changed();
        true
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        if self.legacy_sliders {
            let n = usize::from(self.actual_tag.num_of_values).min(4);
            for i in 0..n {
                self.draw_slider(&mut out, host, &self.slider[i]);
            }
            return out;
        }
        let session = host.session();
        let view = host.view();
        let time = host.video_time_ms();
        let targets = self.edited_targets(host);
        let draft = session.and_then(DocumentSession::draft_record);
        let draft_key = draft
            .as_ref()
            .map(|d| {
                let mut k = d.text.clone();
                k.push(0);
                k.extend_from_slice(d.translation());
                k
            })
            .unwrap_or_default();
        let gesture = host.gesture();
        let fresh = gesture.is_none()
            && session.is_some_and(|s| {
                self.outlines.borrow().as_ref().is_some_and(|o| {
                    o.revision == s.revision()
                        && o.time == time
                        && o.targets == targets
                        && o.draft == draft_key
                        && o.coeff_w == view.coeff_w()
                        && o.coeff_h == view.coeff_h()
                        && o.zoom_move == view.zoom_move()
                        && o.zoom_scale == view.zoom_scale()
                })
            });
        if !fresh && let Some(session) = session {
            let mut o = Outlines {
                revision: session.revision(),
                time,
                targets: targets.clone(),
                draft: draft_key,
                coeff_w: view.coeff_w(),
                coeff_h: view.coeff_h(),
                zoom_move: view.zoom_move(),
                zoom_scale: view.zoom_scale(),
                overlay: Overlay::default(),
            };
            let ctx = Context::from_host(host, true);
            let to_view = |p: PointF| {
                PointF::new(
                    ((p.x / o.coeff_w) - o.zoom_move.x) * o.zoom_scale.x,
                    ((p.y / o.coeff_h) - o.zoom_move.y) * o.zoom_scale.y,
                )
            };
            let mut at = BTreeMap::new();
            for (i, &id) in targets.iter().enumerate() {
                at.insert(id, i);
            }
            let mut records: Vec<Option<&Line>> = vec![None; targets.len()];
            for record in session.document().lines() {
                if let Some(&idx) = at.get(&record.id) {
                    records[idx] = Some(record);
                }
            }
            const MOST_OUTLINED: usize = 64;
            let mut outlined = 0usize;
            for (i, &tid) in targets.iter().enumerate() {
                if outlined >= MOST_OUTLINED {
                    break;
                }
                let found: Option<&Line> = match draft.as_ref() {
                    Some(d) if d.id == tid => Some(d),
                    _ => records[i],
                };
                let Some(found) = found else {
                    continue;
                };
                let staged_line;
                let line: &Line = if let Some(g) = gesture {
                    let t = g.staged(tid, false);
                    let tl = g.staged(tid, true);
                    if t.is_some() || tl.is_some() {
                        let mut copy = found.clone();
                        if let Some(b) = t {
                            copy.text = b.to_vec();
                        }
                        if let Some(b) = tl {
                            copy.set_translation(b.to_vec());
                        }
                        staged_line = copy;
                        &staged_line
                    } else {
                        found
                    }
                } else {
                    found
                };
                if line_warning(Family::Hydra, line, time) != LineWarning::None {
                    continue;
                }
                let Some((ba, bb)) = line_box(&ctx, line, &mut |_| {}) else {
                    continue;
                };
                outlined += 1;
                let a = to_view(ba);
                let b = to_view(bb);
                let pts = vec![
                    PointF::new(a.x, a.y),
                    PointF::new(b.x, a.y),
                    PointF::new(b.x, b.y),
                    PointF::new(a.x, b.y),
                ];
                o.overlay.polygons.push(OverlayPolygon {
                    points: pts.clone(),
                    fill: 0,
                    border: OUTLINE_COLOUR,
                    more: Vec::new(),
                    above: false,
                });
                o.overlay.named.push(NamedHandle {
                    path: pts,
                    reach: 4.0 * out.unit,
                    name: 0,
                    closed: true,
                    filled: false,
                });
                if targets.len() > 1 {
                    let number = (i + 1).to_string();
                    let (w, h) = host.measure_label(&number);
                    let x = a.x as i32;
                    let y = a.y as i32 - h;
                    o.overlay.texts.push(OverlayText {
                        rect: IntRect::new(x, y, x + w, y + h),
                        text: number,
                        argb: OUTLINE_COLOUR,
                        outline: true,
                        pixel_size: 0,
                    });
                }
            }
            if gesture.is_some() {
                out = o.overlay;
            } else {
                *self.outlines.borrow_mut() = Some(o);
            }
        }
        if gesture.is_none()
            && let Some(ref o) = *self.outlines.borrow()
        {
            out = o.overlay.clone();
        }
        if let Some(ref d) = self.drag
            && d.active
            && let Some(ref sample) = self.sample
        {
            let text = format!(
                "{}  {} \u{2192} {}",
                self.actual_tag.name,
                self.value_text(d.from),
                self.value_text(self.field(sample, &d.name, self.mode))
            );
            let (w, h) = host.measure_label(&text);
            let u = unit_of(host);
            let x = d.at_x + (14.0 * u) as i32;
            let y = d.at_y - h - (10.0 * u) as i32;
            out.texts.push(OverlayText {
                rect: IntRect::new(x, y, x + w, y + h),
                text,
                argb: 0xFFFF_FFFF,
                outline: true,
                pixel_size: 0,
            });
        }
        out
    }
}
