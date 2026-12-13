pub const FULLSCREEN_LINE_INPUT_BYTES: usize = 65_536;
pub const FULLSCREEN_LINE_LABEL_UNITS: usize = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl MonitorRect {
    pub const fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.width && py >= self.y && py < self.y + self.height
    }
}

pub fn fullscreen_monitor(monitor: i32, monitors: &[MonitorRect], program: MonitorRect) -> i32 {
    if monitors.is_empty() {
        return -1;
    }
    if monitor == -1 || monitors.len() == 1 {
        return 0;
    }
    if monitor == 0 {
        let x = (program.width / 2) + program.x;
        let y = (program.height / 2) + program.y;
        for (i, m) in monitors.iter().enumerate() {
            if m.contains(x, y) {
                return i as i32;
            }
        }
        return 0;
    }
    if monitor > 0 && (monitor as usize) < monitors.len() {
        return monitor;
    }
    0
}

pub fn fullscreen_owned_by_main_window(platform_name: &str) -> bool {
    !platform_name.starts_with("wayland")
}

pub const fn fullscreen_monitor_entries(monitors: i32) -> i32 {
    if monitors > 1 { monitors } else { 0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FullscreenBarMode {
    Auto = 0,
    Always = 1,
    Never = 2,
}

pub const fn fullscreen_bar_mode(setting: i64) -> FullscreenBarMode {
    match setting {
        1 => FullscreenBarMode::Always,
        2 => FullscreenBarMode::Never,
        _ => FullscreenBarMode::Auto,
    }
}

pub const fn next_fullscreen_bar_mode(mode: FullscreenBarMode) -> FullscreenBarMode {
    match mode {
        FullscreenBarMode::Auto => FullscreenBarMode::Always,
        FullscreenBarMode::Always => FullscreenBarMode::Never,
        FullscreenBarMode::Never => FullscreenBarMode::Auto,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FullscreenBarPosition {
    Below = 0,
    Over = 1,
}

pub const fn fullscreen_bar_position(setting: i64) -> FullscreenBarPosition {
    if setting == 1 {
        FullscreenBarPosition::Over
    } else {
        FullscreenBarPosition::Below
    }
}

pub const fn fullscreen_strip_reserved(
    position: FullscreenBarPosition,
    mode: FullscreenBarMode,
) -> bool {
    matches!(position, FullscreenBarPosition::Below) && !matches!(mode, FullscreenBarMode::Never)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FullscreenMode {
    Simple = 0,
    Typesetting = 1,
}

pub const fn fullscreen_mode(setting: i64) -> FullscreenMode {
    if setting == 1 {
        FullscreenMode::Typesetting
    } else {
        FullscreenMode::Simple
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FullscreenBarState {
    pub awake: bool,
    pub playing: bool,
    pub menu_open: bool,
    pub pointer_over_bar: bool,
}

pub const fn fullscreen_idle(state: FullscreenBarState) -> bool {
    !state.awake && state.playing && !state.menu_open && !state.pointer_over_bar
}

pub const fn fullscreen_bar_shown(mode: FullscreenBarMode, state: FullscreenBarState) -> bool {
    match mode {
        FullscreenBarMode::Always => true,
        FullscreenBarMode::Never => false,
        FullscreenBarMode::Auto => !fullscreen_idle(state),
    }
}

pub const fn fullscreen_pointer_hidden(hide_with_bar: bool, state: FullscreenBarState) -> bool {
    hide_with_bar && fullscreen_idle(state)
}

pub fn fullscreen_line_input(text: &str) -> &str {
    if text.len() <= FULLSCREEN_LINE_INPUT_BYTES {
        return text;
    }
    let mut cut = FULLSCREEN_LINE_INPUT_BYTES;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    &text[..cut]
}

fn is_ws_char(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\r' | '\n' | '\x0B' | '\x0C' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

/// Projects raw ASS line text for the fullscreen subtitle strip: strips override/drawing blocks,
/// turns `\N`/`\n` into ` ↵ `, collapses whitespace, and caps at 1024 UTF-16 units.
pub fn fullscreen_line_text(text: &str) -> String {
    let input = fullscreen_line_input(text);
    let mut out = String::new();
    let mut utf16_units = 0usize;
    let mut space = false;
    let mut line_break = false;
    let mut drawing = false;
    let mut in_override = false;

    let mut chars = input.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '{' && !in_override {
            in_override = true;
            let rest = &input[idx + 1..];
            let block_end = rest.find('}').unwrap_or(rest.len());
            let block = &rest[..block_end];
            let mut b = block;
            while let Some(pos) = b.find("\\p") {
                let after = &b[pos + 2..];
                let mut digits = after.chars().take_while(|c| c.is_ascii_digit());
                if let Some(first) = digits.next() {
                    let mut num = (first as u32) - ('0' as u32);
                    for d in digits {
                        num = num.saturating_mul(10) + ((d as u32) - ('0' as u32));
                    }
                    let next_ch = after.chars().find(|c| !c.is_ascii_digit());
                    if !matches!(next_ch, Some('a'..='z' | 'A'..='Z')) {
                        drawing = num > 0;
                    }
                }
                b = after;
            }
            continue;
        }
        if in_override {
            if ch == '}' {
                in_override = false;
            }
            continue;
        }
        if drawing {
            continue;
        }
        if ch == '\\'
            && let Some(&(_, next_ch)) = chars.peek()
            && matches!(next_ch, 'N' | 'n' | 'h')
        {
            chars.next();
            if next_ch == 'h' {
                space = true;
            } else {
                line_break = true;
            }
            continue;
        }
        if is_ws_char(ch) {
            space = true;
            continue;
        }
        let need = ch.len_utf16();
        let sep_units = if out.is_empty() {
            0
        } else if line_break {
            3
        } else if space {
            1
        } else {
            0
        };
        if utf16_units + sep_units + need > FULLSCREEN_LINE_LABEL_UNITS {
            break;
        }
        if !out.is_empty() && line_break {
            out.push_str(" \u{21B5} ");
            utf16_units += 3;
        } else if !out.is_empty() && space {
            out.push(' ');
            utf16_units += 1;
        }
        space = false;
        line_break = false;
        out.push(ch);
        utf16_units += need;
    }
    out
}

pub fn fullscreen_one_row(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(
            ch,
            '\r' | '\n' | '\x0B' | '\x0C' | '\u{0085}' | '\u{2028}' | '\u{2029}'
        ) {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

fn fmt_hms(ms: i64) -> String {
    let mstime = ms as i32;
    let sec = mstime / 1000;
    let min = mstime / 60_000;
    let hours = mstime / 3_600_000;
    format!("{hours:02}:{:02}:{:02}", min % 60, sec % 60)
}

pub fn fullscreen_progress_text(position_ms: i64, duration_ms: i64) -> String {
    format!("{} / {}", fmt_hms(position_ms), fmt_hms(duration_ms))
}

pub fn fullscreen_timecode(ms: i64) -> String {
    let cs = ms.max(0) / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        (cs / 6_000) % 60,
        (cs / 100) % 60,
        cs % 100
    )
}

pub fn fullscreen_keyframe_ticks(keyframes: &[i32], frame_count: i32, width: i32) -> Vec<i32> {
    let mut ticks = Vec::new();
    if frame_count < 2 || width < 1 {
        return ticks;
    }
    for &k in keyframes {
        if k < 0 || k >= frame_count {
            continue;
        }
        let x = (i64::from(k) * i64::from(width - 1) / i64::from(frame_count - 1)) as i32;
        if ticks.last().is_none_or(|&last| last < x) {
            ticks.push(x);
        }
    }
    ticks
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FullscreenProgressBar {
    pub frame_left: i32,
    pub frame_top: i32,
    pub frame_right: i32,
    pub frame_bottom: i32,
    pub inner_left: i32,
    pub inner_top: i32,
    pub inner_right: i32,
    pub inner_bottom: i32,
    pub bar_left: i32,
    pub bar_right: i32,
    pub bar_y: i32,
    pub bar_width: i32,
    pub text_left: i32,
    pub text_top: i32,
    pub text_right: i32,
    pub text_bottom: i32,
}

pub fn fullscreen_progress_bar(
    client_width: i32,
    text_width: i32,
    text_height: i32,
    time_ms: i64,
    duration_ms: i64,
) -> FullscreenProgressBar {
    let w = client_width;
    let fw = text_width;
    let fh = text_height;
    let bar_h = (fh as f32 * 0.6) as i32;
    let margin = (fh as f32 * 0.25) as i32;
    let text_top = (bar_h as f32 + margin as f32 * 1.5) as i32;
    let rw = w - (fw - 2 + margin);
    let prog_len = fw - 4;
    let bar_width = bar_h - 2;
    let duration = duration_ms as i32;
    let bar_right = if duration > 0 {
        ((time_ms as f32 / duration as f32) * prog_len as f32 + rw as f32) as i32
    } else {
        prog_len + rw
    };
    FullscreenProgressBar {
        frame_left: w - (fw + margin),
        frame_top: margin,
        frame_right: w - margin,
        frame_bottom: bar_h + margin,
        inner_left: w - (fw - 1 + margin),
        inner_top: margin + 1,
        inner_right: w - (margin + 1),
        inner_bottom: bar_h - 1 + margin,
        bar_left: rw,
        bar_right,
        bar_y: (margin + 1) + (bar_width / 2),
        bar_width,
        text_left: w - (fw + margin),
        text_top,
        text_right: w - margin,
        text_bottom: fh + text_top,
    }
}
