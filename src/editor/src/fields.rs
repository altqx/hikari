use hikari_document::DraftProblem;
use hikari_editor_core::{
    EditorProblem, LAYER_RANGE, LineEditorState, MARGIN_RANGE, MapRefusal, MarginSlot,
    NumberFieldDrag, NumberFieldRange, TimeCtrlForm, TimeFieldDrag, TimeFieldForm, TimeFieldMouse,
    TimeFieldRole, TimeFieldState, backspace_time_field, begin_time_field_drag, drag_number_field,
    drag_time_field, editor_time_texts, number_field_value, paste_into_time_field, to_utf8,
    to_utf16, type_into_time_field, wheel_number_field, wheel_time_field,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_subtitle::{Line, LockReason, SubtitleFormat};

const DRAG_DISTANCE: f64 = 10.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaskedTimeFieldState {
    pub role: TimeFieldRole,
    pub form: TimeFieldForm,
    pub mouse_form: TimeCtrlForm,
    pub frames: bool,
    pub value: String,
    pub text: String,
    pub sel_start: usize,
    pub sel_end: usize,
    pub bells: u32,
    pub typed_count: u32,
    pub modified: bool,
    drag: Option<TimeFieldDrag>,
    pressed_at: (i32, i32),
    dragged: bool,
}

impl MaskedTimeFieldState {
    pub fn new(role: TimeFieldRole) -> Self {
        Self {
            role,
            form: TimeFieldForm::Ass,
            mouse_form: TimeCtrlForm::Ass,
            frames: false,
            value: String::new(),
            text: String::new(),
            sel_start: 0,
            sel_end: 0,
            bells: 0,
            typed_count: 0,
            modified: false,
            drag: None,
            pressed_at: (0, 0),
            dragged: false,
        }
    }

    pub fn sync_from_value(
        &mut self,
        value: &str,
        form: TimeFieldForm,
        mouse_form: TimeCtrlForm,
        frames: bool,
    ) {
        self.form = form;
        self.mouse_form = mouse_form;
        self.frames = frames;
        self.value = value.to_owned();
        if self.text != value {
            self.text = value.to_owned();
            self.modified = false;
            let end = to_utf16(value).len();
            self.sel_start = end;
            self.sel_end = end;
        }
    }

    pub fn select(&mut self, start: usize, end: usize) {
        let len = to_utf16(&self.text).len();
        self.sel_start = start.min(len);
        self.sel_end = end.min(len);
    }

    pub fn select_all(&mut self) {
        let len = to_utf16(&self.text).len();
        self.sel_start = 0;
        self.sel_end = len;
    }

    pub fn selected_text(&self) -> String {
        let units = to_utf16(&self.text);
        let a = self.sel_start.min(self.sel_end).min(units.len());
        let b = self.sel_start.max(self.sel_end).min(units.len());
        to_utf8(&units[a..b])
    }

    pub fn cursor_utf16(&self) -> usize {
        self.sel_end
    }

    pub fn needs_apply(&self) -> bool {
        self.modified || self.text != self.value
    }

    pub fn clear_modified(&mut self) {
        self.modified = false;
    }

    fn state(&self) -> TimeFieldState {
        TimeFieldState::from_str(&self.text, self.sel_start, self.sel_end)
    }

    fn mouse(&self) -> TimeFieldMouse {
        TimeFieldMouse {
            form: self.mouse_form,
            frames: self.frames,
        }
    }

    pub fn type_char(&mut self, ch: char) -> bool {
        let mut buf = [0u16; 2];
        let units = ch.encode_utf16(&mut buf);
        if units.len() != 1 {
            self.bells += 1;
            return false;
        }
        let edit = type_into_time_field(self.form, &self.state(), units[0]);
        if edit.bell {
            self.bells += 1;
        }
        if edit.changed {
            self.text = to_utf8(&edit.state.text);
            self.sel_start = edit.state.selection_start;
            self.sel_end = edit.state.selection_end;
            self.typed_count += 1;
            return true;
        }
        false
    }

    pub fn type_str(&mut self, s: &str) -> bool {
        let mut any = false;
        for ch in s.chars() {
            any |= self.type_char(ch);
        }
        any
    }

    pub fn backspace(&mut self, ctrl: bool) -> bool {
        if ctrl && self.form != TimeFieldForm::Number {
            self.bells += 1;
            return false;
        }
        if self.form == TimeFieldForm::Number {
            let mut units = to_utf16(&self.text);
            let a = self.sel_start.min(self.sel_end).min(units.len());
            let b = self.sel_start.max(self.sel_end).min(units.len());
            if a != b {
                units.drain(a..b);
                self.text = to_utf8(&units);
                self.sel_start = a;
                self.sel_end = a;
                self.typed_count += 1;
                return true;
            }
            if a == 0 {
                return false;
            }
            units.remove(a - 1);
            self.text = to_utf8(&units);
            self.sel_start = a - 1;
            self.sel_end = a - 1;
            self.typed_count += 1;
            return true;
        }
        let edit = backspace_time_field(&self.state());
        if edit.bell {
            self.bells += 1;
        }
        self.text = to_utf8(&edit.state.text);
        self.sel_start = edit.state.selection_start;
        self.sel_end = edit.state.selection_end;
        if edit.changed {
            self.typed_count += 1;
        }
        edit.changed
    }

    pub fn delete_key(&mut self) -> bool {
        if self.form != TimeFieldForm::Number {
            return false;
        }
        let mut units = to_utf16(&self.text);
        let a = self.sel_start.min(self.sel_end).min(units.len());
        let b = self.sel_start.max(self.sel_end).min(units.len());
        if a != b {
            units.drain(a..b);
            self.text = to_utf8(&units);
            self.sel_start = a;
            self.sel_end = a;
            self.typed_count += 1;
            return true;
        }
        if a >= units.len() {
            return false;
        }
        units.remove(a);
        self.text = to_utf8(&units);
        self.typed_count += 1;
        true
    }

    pub fn paste(&mut self, pasted: &str) -> bool {
        let units = to_utf16(pasted);
        let edit = paste_into_time_field(self.form, &self.state(), &units);
        if edit.bell {
            self.bells += 1;
        }
        if edit.changed {
            self.text = to_utf8(&edit.state.text);
            self.sel_start = edit.state.selection_start;
            self.sel_end = edit.state.selection_end;
            self.typed_count += 1;
            return true;
        }
        false
    }

    pub fn copy_text(&self) -> String {
        if self.form != TimeFieldForm::Number {
            return self.text.clone();
        }
        let sel = self.selected_text();
        if sel.is_empty() {
            self.text.clone()
        } else {
            sel
        }
    }

    pub fn cut_key(&mut self) -> String {
        if self.form != TimeFieldForm::Number {
            return self.text.clone();
        }
        let copied = self.copy_text();
        let _ = self.delete_key();
        copied
    }

    pub fn reject_unmasked_edit(&mut self) {
        self.bells += 1;
    }

    pub fn wheel(&mut self, column: usize, notches: i32) -> Option<String> {
        let units = to_utf16(&self.text);
        let next = wheel_time_field(self.mouse(), &units, column, notches)?;
        let s = to_utf8(&next);
        self.text = s.clone();
        Some(s)
    }

    pub fn right_press(&mut self, column: usize, x: i32, y: i32) {
        let units = to_utf16(&self.text);
        let col = column.min(units.len());
        self.sel_start = col;
        self.sel_end = col;
        self.drag = Some(begin_time_field_drag(self.mouse(), &units, col, x, y));
        self.pressed_at = (x, y);
        self.dragged = false;
    }

    pub fn right_move(&mut self, x: i32, y: i32) -> Option<String> {
        let mouse = self.mouse();
        let drag = self.drag.as_mut()?;
        self.dragged |= is_drag(self.pressed_at, (x, y));
        let next = drag_time_field(mouse, drag, x, y)?;
        let s = to_utf8(&next);
        self.text = s.clone();
        self.dragged = true;
        self.modified = true;
        Some(s)
    }

    /// Ends a right-button press/drag; returns `true` when no drag occurred (context menu should open).
    pub fn right_release(&mut self) -> bool {
        let had_drag = self.drag.take().is_some();
        let open_menu = had_drag && !self.dragged;
        self.dragged = false;
        open_menu
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumberFieldState {
    pub role: usize,
    pub range: NumberFieldRange,
    pub value: String,
    pub text: String,
    pub modified: bool,
    drag: Option<NumberFieldDrag>,
    pressed_at: (i32, i32),
    dragged: bool,
}

impl NumberFieldState {
    pub fn layer() -> Self {
        Self::new(0, LAYER_RANGE)
    }

    pub fn margin(slot: MarginSlot) -> Self {
        Self::new(slot as usize + 1, MARGIN_RANGE)
    }

    fn new(role: usize, range: NumberFieldRange) -> Self {
        Self {
            role,
            range,
            value: "0".to_owned(),
            text: "0".to_owned(),
            modified: false,
            drag: None,
            pressed_at: (0, 0),
            dragged: false,
        }
    }

    pub fn sync_from_value(&mut self, value: &str) {
        self.modified &= self.text == value;
        self.value = value.to_owned();
        self.text = value.to_owned();
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
    }

    pub fn needs_apply(&self) -> bool {
        self.modified || self.text != self.value
    }

    pub fn clear_modified(&mut self) {
        self.modified = false;
    }

    pub fn wheel(&mut self, notches: i32) -> Option<String> {
        let units = to_utf16(&self.text);
        let mut current = number_field_value(&units).unwrap_or(0);
        let next = wheel_number_field(&mut current, notches, self.range)?;
        let s = to_utf8(&next);
        self.text = s.clone();
        Some(s)
    }

    pub fn right_press(&mut self, x: i32, y: i32) {
        let units = to_utf16(&self.text);
        let current = number_field_value(&units).unwrap_or(0);
        self.drag = Some(NumberFieldDrag {
            value: current,
            x,
            y,
        });
        self.pressed_at = (x, y);
        self.dragged = false;
    }

    pub fn right_move(&mut self, x: i32, y: i32) -> Option<String> {
        let drag = self.drag.as_mut()?;
        self.dragged |= is_drag(self.pressed_at, (x, y));
        let next = drag_number_field(drag, x, y, self.range)?;
        let s = to_utf8(&next);
        self.text = s.clone();
        self.dragged = true;
        self.modified = true;
        Some(s)
    }

    pub fn right_release(&mut self) -> bool {
        let had_drag = self.drag.take().is_some();
        let open_menu = had_drag && !self.dragged;
        self.dragged = false;
        open_menu
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }
}

#[derive(Clone, Copy)]
pub(crate) enum DraggedField {
    Time(TimeFieldRole),
    Number(usize),
}

fn is_drag(from: (i32, i32), to: (i32, i32)) -> bool {
    f64::from(to.0 - from.0).hypot(f64::from(to.1 - from.1)) >= DRAG_DISTANCE
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AlignmentPopoverState {
    pub open: bool,
    pub highlighted: i32,
    pub opened_by_hover: bool,
}

impl AlignmentPopoverState {
    pub fn open_for(&mut self, alignment: i32, mixed: bool, by_hover: bool) {
        self.open = true;
        self.opened_by_hover = by_hover;
        self.highlighted = if mixed || !(1..=9).contains(&alignment) {
            5
        } else {
            alignment
        };
    }

    pub fn close(&mut self) {
        self.open = false;
        self.opened_by_hover = false;
    }

    pub fn takes_keys(&self) -> bool {
        self.open && !self.opened_by_hover
    }

    pub fn move_highlight(&mut self, dx: i32, dy: i32) {
        let (col, row) = alignment_cell_grid(self.highlighted);
        let next_col = (col as i32 + dx).clamp(0, 2) as usize;
        let next_row = (row as i32 + dy).clamp(0, 2) as usize;
        self.highlighted = alignment_from_grid(next_col, next_row);
    }
}

/// Returns `(col, row)` in the 3×3 alignment grid (`7,8,9` top row, `4,5,6` middle, `1,2,3` bottom).
pub fn alignment_cell_grid(alignment: i32) -> (usize, usize) {
    let clamped = alignment.clamp(1, 9) as usize;
    let col = (clamped - 1) % 3;
    let row = 2 - (clamped - 1) / 3;
    (col, row)
}

pub fn alignment_from_grid(col: usize, row: usize) -> i32 {
    let c = col.min(2) as i32;
    let r = row.min(2) as i32;
    (2 - r) * 3 + c + 1
}

pub fn alignment_icon_role(alignment: i32, mixed: bool) -> String {
    if mixed || !(1..=9).contains(&alignment) {
        "alignment-mixed".to_owned()
    } else {
        format!("alignment-{alignment}")
    }
}

pub fn alignment_tooltip(i18n: &I18n, alignment: i32, mixed: bool) -> String {
    let title = i18n.get("editor-text-position");
    let position = alignment_name(i18n, if mixed { 0 } else { alignment });
    format!("{title}: {position}")
}

pub fn alignment_name(i18n: &I18n, alignment: i32) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", format!("\\an{alignment}"));
    match alignment {
        1 => i18n.format("position-bottom-left", &args),
        2 => i18n.format("position-bottom-centre", &args),
        3 => i18n.format("position-bottom-right", &args),
        4 => i18n.format("position-middle-left", &args),
        5 => i18n.format("position-middle-centre", &args),
        6 => i18n.format("position-middle-right", &args),
        7 => i18n.format("position-top-left", &args),
        8 => i18n.format("position-top-centre", &args),
        9 => i18n.format("position-top-right", &args),
        _ => i18n.get("editor-mixed").into_owned(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectorStep {
    Wide,
    Medium,
    Narrow,
}

impl InspectorStep {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wide => "wide",
            Self::Medium => "medium",
            Self::Narrow => "narrow",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InspectorSlot {
    Start,
    End,
    Duration,
    Style,
    Comment,
    Layer,
    Actor,
    Effect,
    Margins,
    Speaker,
    Status,
    Forced,
    Sound,
}

impl InspectorSlot {
    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
            Self::Duration => "duration",
            Self::Style => "style",
            Self::Comment => "comment",
            Self::Layer => "layer",
            Self::Actor => "actor",
            Self::Effect => "effect",
            Self::Margins => "margins",
            Self::Speaker => "speaker",
            Self::Status => "status",
            Self::Forced => "forced",
            Self::Sound => "sound",
        }
    }

    pub fn smallest_width(self) -> f32 {
        match self {
            Self::Start | Self::End | Self::Duration => 112.0,
            Self::Style => 156.0,
            Self::Comment => 86.0,
            Self::Layer => 84.0,
            Self::Actor => 118.0,
            Self::Effect => 118.0,
            Self::Margins => 188.0,
            Self::Speaker => 128.0,
            Self::Status => 156.0,
            Self::Forced => 66.0,
            Self::Sound => 136.0,
        }
    }

    fn height(self, heights: InspectorHeights) -> f32 {
        match self {
            Self::Start | Self::End | Self::Duration | Self::Layer | Self::Margins => {
                heights.text_field
            }
            Self::Actor | Self::Effect | Self::Speaker => heights.value_box,
            Self::Style | Self::Comment | Self::Status | Self::Forced | Self::Sound => {
                INSPECTOR_CONTROL_HEIGHT
            }
        }
    }
}

const SLOT_SPACING: f32 = 6.0;
const ROW_SPACING: f32 = 6.0;
pub const INSPECTOR_CONTROL_HEIGHT: f32 = 24.0;
pub const INSPECTOR_CHROME_X: f32 = 2.0 * hikari_shell::PANEL_CONTENT_PADDING;

/// Heights that follow the program font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InspectorHeights {
    pub text_field: f32,
    pub value_box: f32,
}

impl Default for InspectorHeights {
    fn default() -> Self {
        Self {
            text_field: INSPECTOR_CONTROL_HEIGHT,
            value_box: INSPECTOR_CONTROL_HEIGHT,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotPlacement {
    pub slot: InspectorSlot,
    pub row: usize,
    pub x: f32,
    pub y: f32,
    pub label_width: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InspectorLayout {
    pub step: InspectorStep,
    pub wide_minimum: f32,
    pub medium_minimum: f32,
    pub narrow_minimum: f32,
    pub placements: Vec<SlotPlacement>,
    pub height: f32,
}

fn rows_minimum(rows: &[&[InspectorSlot]], smallest: &impl Fn(InspectorSlot) -> f32) -> f32 {
    rows.iter()
        .map(|row| {
            let sum: f32 = row.iter().map(|&s| smallest(s)).sum();
            sum + (row.len().saturating_sub(1) as f32) * SLOT_SPACING
        })
        .fold(0.0_f32, f32::max)
}

const WIDE_ROWS: &[&[InspectorSlot]] = &[
    &[
        InspectorSlot::Start,
        InspectorSlot::End,
        InspectorSlot::Duration,
        InspectorSlot::Style,
    ],
    &[
        InspectorSlot::Comment,
        InspectorSlot::Layer,
        InspectorSlot::Actor,
        InspectorSlot::Effect,
        InspectorSlot::Margins,
    ],
];

const MEDIUM_ROWS: &[&[InspectorSlot]] = &[
    &[
        InspectorSlot::Start,
        InspectorSlot::End,
        InspectorSlot::Duration,
    ],
    &[InspectorSlot::Style, InspectorSlot::Actor],
    &[
        InspectorSlot::Layer,
        InspectorSlot::Effect,
        InspectorSlot::Comment,
        InspectorSlot::Margins,
    ],
];

const NARROW_ROWS: &[&[InspectorSlot]] = &[
    &[
        InspectorSlot::Start,
        InspectorSlot::End,
        InspectorSlot::Duration,
    ],
    &[InspectorSlot::Style, InspectorSlot::Actor],
    &[
        InspectorSlot::Layer,
        InspectorSlot::Effect,
        InspectorSlot::Comment,
    ],
    &[InspectorSlot::Margins],
];

const DETAILS_ROW: &[&[InspectorSlot]] = &[&[
    InspectorSlot::Speaker,
    InspectorSlot::Status,
    InspectorSlot::Forced,
    InspectorSlot::Sound,
]];

const NARROW_DETAILS_ROWS: &[&[InspectorSlot]] = &[
    &[InspectorSlot::Speaker, InspectorSlot::Status],
    &[InspectorSlot::Forced, InspectorSlot::Sound],
];

impl InspectorLayout {
    /// Lays out the inspector for `available_width` with each slot's measured minimum width, and the Line details
    /// below the other rows when the file keeps them.
    pub fn compute_with(
        available_width: f32,
        heights: InspectorHeights,
        details: bool,
        smallest: impl Fn(InspectorSlot) -> f32,
    ) -> Self {
        let wide_minimum = rows_minimum(WIDE_ROWS, &smallest);
        let medium_minimum = rows_minimum(MEDIUM_ROWS, &smallest);
        let details_rows: &[&[InspectorSlot]] = if !details {
            &[]
        } else if available_width >= rows_minimum(DETAILS_ROW, &smallest) {
            DETAILS_ROW
        } else {
            NARROW_DETAILS_ROWS
        };
        let narrow_minimum = rows_minimum(NARROW_ROWS, &smallest).max(if details {
            rows_minimum(NARROW_DETAILS_ROWS, &smallest)
        } else {
            0.0
        });
        let step = if available_width >= wide_minimum {
            InspectorStep::Wide
        } else if available_width >= medium_minimum {
            InspectorStep::Medium
        } else {
            InspectorStep::Narrow
        };
        let rows = match step {
            InspectorStep::Wide => WIDE_ROWS,
            InspectorStep::Medium => MEDIUM_ROWS,
            InspectorStep::Narrow => NARROW_ROWS,
        };
        let row_width = available_width.max(narrow_minimum);
        let mut placements = Vec::with_capacity(9);
        let mut y = 0.0;
        for (row_idx, row) in rows.iter().chain(details_rows).enumerate() {
            let row_height = row
                .iter()
                .map(|slot| slot.height(heights))
                .fold(INSPECTOR_CONTROL_HEIGHT, f32::max);
            let min_sum: f32 = row.iter().map(|&s| smallest(s)).sum();
            let gaps = (row.len().saturating_sub(1) as f32) * SLOT_SPACING;
            let extra = (row_width - min_sum - gaps).max(0.0);
            let stretch_count = row
                .iter()
                .filter(|s| {
                    matches!(
                        s,
                        InspectorSlot::Style | InspectorSlot::Actor | InspectorSlot::Effect
                    )
                })
                .count();
            let mut x = 0.0_f32;
            for &slot in *row {
                let mut w = smallest(slot);
                if stretch_count > 0
                    && matches!(
                        slot,
                        InspectorSlot::Style | InspectorSlot::Actor | InspectorSlot::Effect
                    )
                {
                    let weight = if slot == InspectorSlot::Style && step == InspectorStep::Narrow {
                        0.6
                    } else if slot == InspectorSlot::Actor && step == InspectorStep::Narrow {
                        0.4
                    } else {
                        1.0 / stretch_count as f32
                    };
                    w += extra * weight;
                }
                let label_width = if matches!(
                    slot,
                    InspectorSlot::Comment | InspectorSlot::Forced | InspectorSlot::Sound
                ) {
                    0.0
                } else {
                    38.0
                };
                placements.push(SlotPlacement {
                    slot,
                    row: row_idx,
                    x,
                    y,
                    label_width,
                    width: w,
                    height: row_height,
                });
                x += w + SLOT_SPACING;
            }
            y += row_height + ROW_SPACING;
        }
        let height = y - ROW_SPACING;
        Self {
            step,
            wide_minimum,
            medium_minimum,
            narrow_minimum,
            placements,
            height,
        }
    }

    pub fn row_orders(&self) -> Vec<String> {
        let max_row = self.placements.iter().map(|p| p.row).max().unwrap_or(0);
        let mut out = Vec::with_capacity(max_row + 1);
        for r in 0..=max_row {
            let mut slots: Vec<&SlotPlacement> =
                self.placements.iter().filter(|p| p.row == r).collect();
            slots.sort_by(|a, b| a.x.total_cmp(&b.x));
            let joined: Vec<&str> = slots.into_iter().map(|p| p.slot.name()).collect();
            out.push(joined.join(","));
        }
        out
    }

    pub fn placement(&self, slot: InspectorSlot) -> Option<&SlotPlacement> {
        self.placements.iter().find(|p| p.slot == slot)
    }

    pub fn minimum_panel_width(&self) -> f32 {
        self.narrow_minimum + INSPECTOR_CHROME_X
    }

    pub fn minimum_panel_height(&self, translation_mode: bool, two_line_slot_height: f32) -> f32 {
        let strip_h = 28.0;
        let text_h = if translation_mode {
            two_line_slot_height * 2.0 + 6.0
        } else {
            two_line_slot_height
        };
        let padding = 16.0;
        self.height + strip_h + text_h + padding
    }
}

pub fn inspector_label_font_pt(body_pt: f32) -> f32 {
    (body_pt * 12.0 / 13.0).max(8.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorFocusField {
    Alignment,
    TagButton(usize),
    MoreOptions,
    LineText,
    TranslationText,
    Start,
    End,
    Duration,
    StyleChoice,
    StyleEdit,
    Comment,
    Layer,
    Actor,
    Effect,
    MarginLeft,
    MarginRight,
    MarginVertical,
    Speaker,
    Status,
    Forced,
    Sound,
}

impl EditorFocusField {
    pub fn name(self) -> &'static str {
        match self {
            Self::Alignment => "alignmentChoice",
            Self::TagButton(_) => "tagButton",
            Self::MoreOptions => "tagStripMore",
            Self::LineText => "lineText",
            Self::TranslationText => "translationText",
            Self::Start => "startField",
            Self::End => "endField",
            Self::Duration => "durationField",
            Self::StyleChoice => "styleChoice",
            Self::StyleEdit => "styleEditButton",
            Self::Comment => "commentBox",
            Self::Layer => "layerField",
            Self::Actor => "actorBox",
            Self::Effect => "effectBox",
            Self::MarginLeft => "marginLeftField",
            Self::MarginRight => "marginRightField",
            Self::MarginVertical => "marginVerticalField",
            Self::Speaker => "speakerBox",
            Self::Status => "statusChoice",
            Self::Forced => "forcedBox",
            Self::Sound => "soundBox",
        }
    }

    pub fn time_role(self) -> Option<TimeFieldRole> {
        match self {
            Self::Start => Some(TimeFieldRole::Start),
            Self::End => Some(TimeFieldRole::End),
            Self::Duration => Some(TimeFieldRole::Duration),
            _ => None,
        }
    }
}

pub fn editor_tab_order(
    translation_mode: bool,
    original_shown: bool,
    ass_fields: bool,
    has_end: bool,
    details: bool,
) -> Vec<EditorFocusField> {
    let mut order = Vec::with_capacity(15);
    if !original_shown {
        order.push(EditorFocusField::LineText);
    }
    if translation_mode {
        order.push(EditorFocusField::TranslationText);
    }
    order.push(EditorFocusField::Start);
    if has_end {
        order.push(EditorFocusField::End);
        order.push(EditorFocusField::Duration);
    }
    if ass_fields {
        order.push(EditorFocusField::StyleChoice);
        order.push(EditorFocusField::StyleEdit);
        order.push(EditorFocusField::Actor);
        order.push(EditorFocusField::Layer);
        order.push(EditorFocusField::Effect);
        order.push(EditorFocusField::Comment);
        order.push(EditorFocusField::MarginLeft);
        order.push(EditorFocusField::MarginRight);
        order.push(EditorFocusField::MarginVertical);
    }
    if details {
        order.extend([
            EditorFocusField::Speaker,
            EditorFocusField::Status,
            EditorFocusField::Forced,
            EditorFocusField::Sound,
        ]);
    }
    order
}

pub fn pending_field_text(i18n: &I18n) -> String {
    i18n.get("editor-changed-not-applied-to-the").into_owned()
}

pub fn margin_hint_text(i18n: &I18n, hint: &str) -> String {
    if hint.is_empty() {
        return String::new();
    }
    let mut args = FluentArgs::new();
    args.set("arg1", hint);
    i18n.format("editor-0-the-style-s", &args)
}

pub fn field_base_tooltip(i18n: &I18n, field: EditorFocusField) -> String {
    match field {
        EditorFocusField::Alignment => i18n.get("editor-text-position").into_owned(),
        EditorFocusField::TagButton(_) => String::new(),
        EditorFocusField::MoreOptions => i18n.get("workspace-more-options").into_owned(),
        EditorFocusField::Start => i18n.get("editor-line-start-time").into_owned(),
        EditorFocusField::End => i18n.get("editor-line-end-time").into_owned(),
        EditorFocusField::Duration => i18n.get("editor-line-duration").into_owned(),
        EditorFocusField::StyleChoice => i18n.get("editor-line-style").into_owned(),
        EditorFocusField::StyleEdit => i18n.get("editor-edits-the-current-line-s").into_owned(),
        EditorFocusField::Comment => i18n.get("editor-sets-the-line-as-a").into_owned(),
        EditorFocusField::Layer => i18n.get("editor-line-layer-higher-layers-are").into_owned(),
        EditorFocusField::Actor => i18n.get("editor-line-actor-label-does-not").into_owned(),
        EditorFocusField::Effect => i18n.get("editor-line-effect-used-to-mark").into_owned(),
        EditorFocusField::MarginLeft => i18n.get("editor-line-left-margin").into_owned(),
        EditorFocusField::MarginRight => i18n.get("editor-line-right-margin").into_owned(),
        EditorFocusField::MarginVertical => {
            i18n.get("editor-line-top-and-bottom-margins").into_owned()
        }
        EditorFocusField::Speaker => i18n.get("editor-line-speaker").into_owned(),
        EditorFocusField::Status => i18n.get("editor-line-status").into_owned(),
        EditorFocusField::Forced => i18n.get("editor-line-forced").into_owned(),
        EditorFocusField::Sound => i18n.get("editor-line-sound-description").into_owned(),
        EditorFocusField::LineText => i18n.get("editor-line-text").into_owned(),
        EditorFocusField::TranslationText => i18n.get("editor-translated-text").into_owned(),
    }
}

pub fn field_label_text(i18n: &I18n, slot: InspectorSlot) -> String {
    match slot {
        InspectorSlot::Start => i18n.get("editor-start").into_owned(),
        InspectorSlot::End => i18n.get("editor-end").into_owned(),
        InspectorSlot::Duration => i18n.get("editor-duration").into_owned(),
        InspectorSlot::Style => i18n.get("editor-style").into_owned(),
        InspectorSlot::Comment => i18n.get("editor-comment").into_owned(),
        InspectorSlot::Layer => i18n.get("editor-layer").into_owned(),
        InspectorSlot::Actor => i18n.get("editor-actor").into_owned(),
        InspectorSlot::Effect => i18n.get("editor-effect").into_owned(),
        InspectorSlot::Margins => i18n.get("editor-margins").into_owned(),
        InspectorSlot::Speaker => i18n.get("grid-speaker").into_owned(),
        InspectorSlot::Status => i18n.get("grid-status").into_owned(),
        InspectorSlot::Forced => i18n.get("grid-forced").into_owned(),
        InspectorSlot::Sound => i18n.get("grid-sound-description").into_owned(),
    }
}

fn refusal_key(refusal: MapRefusal) -> &'static str {
    match refusal {
        MapRefusal::SplitsCharacter => "editor-select-whole-characters",
        MapRefusal::AssSyntax => "editor-braces-and-backslashes-are-ass",
        MapRefusal::Protected => "editor-this-touches-a-drawing-or",
        MapRefusal::SplitsToken => "editor-select-the-whole-line-break",
        MapRefusal::Reinterpreted => "editor-here-the-text-would-become",
    }
}

fn invalid_time_text(i18n: &I18n, role: TimeFieldRole, editor: &LineEditorState) -> String {
    let in_frames = editor.active_timebase().is_some();
    let example = match editor.format() {
        SubtitleFormat::Ass | SubtitleFormat::PlainText => None,
        format => {
            let times = editor_time_texts(&Line::default(), format, None);
            let example = match role {
                TimeFieldRole::Start => times.start,
                _ => times.end,
            };
            Some(FluentArgs::from_iter([("arg1", example)]))
        }
    };
    let (frame, ass_time, other_time) = match role {
        TimeFieldRole::Start => (
            "editor-start-is-not-a-frame",
            "editor-start-is-not-a-time-1d995e50",
            "editor-start-is-not-a-time-2f26651d",
        ),
        TimeFieldRole::End => (
            "editor-end-is-not-a-frame",
            "editor-end-is-not-a-time-b0a59f9d",
            "editor-end-is-not-a-time-3b29e5fe",
        ),
        TimeFieldRole::Duration => {
            let key = if in_frames {
                "editor-duration-is-not-a-frame"
            } else {
                "editor-duration-is-not-a-time"
            };
            return i18n.get(key).into_owned();
        }
    };
    match example {
        _ if in_frames => i18n.get(frame).into_owned(),
        Some(example) => i18n.format(other_time, &example),
        None => i18n.get(ass_time).into_owned(),
    }
}

pub fn draft_problem_key(problem: DraftProblem) -> &'static str {
    match problem {
        DraftProblem::EndBeforeStart => "editor-end-time-is-before-start",
        DraftProblem::MarginOutOfRange => "editor-margins-must-be-between-0",
    }
}

pub fn editor_problem_text(i18n: &I18n, editor: &LineEditorState) -> String {
    let key = match editor.problem() {
        EditorProblem::None
        | EditorProblem::ReadOnly
        | EditorProblem::Protected
        | EditorProblem::CommandRefused(_) => return String::new(),
        EditorProblem::InvalidTime(role) => return invalid_time_text(i18n, role, editor),
        EditorProblem::ProtectedSpanEdit(refusal) => refusal_key(refusal),
        EditorProblem::MarginNotWhole => "editor-margins-must-be-whole-numbers",
        EditorProblem::InvalidDraft(problem) => draft_problem_key(problem),
        EditorProblem::UnconfirmedTranslationOnly => {
            "editor-unconfirmed-applies-in-translation-mode"
        }
        EditorProblem::SearchTranslationOnly => "editor-this-search-applies-in-translation",
        EditorProblem::NoUnconfirmedLines => "editor-no-unconfirmed-lines-found",
        EditorProblem::NoUntranslatedLines => "editor-no-untranslated-lines-found",
        EditorProblem::NothingToRevert => "editor-nothing-to-revert-the-line",
        EditorProblem::NothingToSplit => "editor-nothing-to-split-both-halves",
        EditorProblem::LineLocked(LockReason::Included) => "editor-line-from-included-file",
        EditorProblem::LineLocked(LockReason::Karaoke | LockReason::KaraokePart) => {
            "editor-line-from-karaoke-block"
        }
        EditorProblem::LineLocked(LockReason::Generated) => return String::new(),
    };
    i18n.get(key).into_owned()
}
