use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, Pixels, Render, SharedString, Subscription, Window, accesskit, canvas, div,
    prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};

use super::button::{Button, ToolButton};
use super::field::TextField;
use super::popover::Popover;
use super::style::{BODY_TEXT, ControlColours, rgba};
use crate::adapters::{I18nEntity, LocaleChanged};
use crate::i18n_layout::{LocaleDirectionExt as _, program_direction};
use crate::popup_kit::CalendarDate;

const MONTH_KEYS: [&str; 12] = [
    "main-window-month-january",
    "main-window-month-february",
    "main-window-month-march",
    "main-window-month-april",
    "main-window-month-may",
    "main-window-month-june",
    "main-window-month-july",
    "main-window-month-august",
    "main-window-month-september",
    "main-window-month-october",
    "main-window-month-november",
    "main-window-month-december",
];

const WEEKDAY_KEYS: [&str; 7] = [
    "main-window-weekday-sun",
    "main-window-weekday-mon",
    "main-window-weekday-tue",
    "main-window-weekday-wed",
    "main-window-weekday-thu",
    "main-window-weekday-fri",
    "main-window-weekday-sat",
];

const LONG_WEEKDAY_KEYS: [&str; 7] = [
    "main-window-sunday",
    "main-window-monday",
    "main-window-tuesday",
    "main-window-wednesday",
    "main-window-thursday",
    "main-window-friday",
    "main-window-saturday",
];

const CELL_SPACING: f32 = 6.0;
const CELL_HEIGHT: f32 = 28.0;
const GRID_WIDTH: f32 = 7.0 * 32.0;

/// The date the system clock reads in the local time zone.
pub fn local_today() -> CalendarDate {
    let today = jiff::ZonedDateTime::now().date();
    CalendarDate::new(
        i32::from(today.year()),
        today.month() as u8,
        today.day() as u8,
    )
    .unwrap_or(CalendarDate {
        year: 1970,
        month: 1,
        day: 1,
    })
}

fn language(locale: &str) -> &str {
    locale.split(['-', '_']).next().unwrap_or(locale)
}

/// Qt's `ShortFormat` date pattern for `locale`, with a two-digit year widened to four as qt-final does.
pub fn short_date_pattern(locale: &str) -> &'static str {
    match language(locale) {
        "ko" => "yyyy. M. d.",
        "pl" | "ru" => "dd.MM.yyyy",
        "id" | "pt" | "vi" => "dd/MM/yyyy",
        "ta" | "th" => "d/M/yyyy",
        "ja" | "zh" => "yyyy/M/d",
        _ => "M/d/yyyy",
    }
}

/// The weekday the locale's calendar starts on, 0 for Sunday.
pub fn first_weekday(locale: &str) -> u8 {
    match language(locale) {
        "pl" | "ru" | "vi" => 1,
        "zh" => {
            let mut traditional_region = false;
            for subtag in locale.split(['-', '_']).skip(1) {
                if subtag.eq_ignore_ascii_case("hant") {
                    return 0;
                }
                if subtag.eq_ignore_ascii_case("hans") {
                    return 1;
                }
                if subtag.eq_ignore_ascii_case("tw")
                    || subtag.eq_ignore_ascii_case("hk")
                    || subtag.eq_ignore_ascii_case("mo")
                {
                    traditional_region = true;
                }
            }
            u8::from(!traditional_region)
        }
        _ => 0,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Year,
    Month,
    Day,
}

enum Token<'a> {
    Field(Part, usize),
    Literal(&'a str),
}

fn tokens(pattern: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let bytes = pattern.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let part = match bytes[i] {
            b'y' => Some(Part::Year),
            b'M' => Some(Part::Month),
            b'd' => Some(Part::Day),
            _ => None,
        };
        let start = i;
        if let Some(part) = part {
            while i < bytes.len() && bytes[i] == bytes[start] {
                i += 1;
            }
            out.push(Token::Field(part, i - start));
        } else {
            while i < bytes.len() && !matches!(bytes[i], b'y' | b'M' | b'd') {
                i += 1;
            }
            out.push(Token::Literal(&pattern[start..i]));
        }
    }
    out
}

pub fn format_date(date: CalendarDate, pattern: &str) -> String {
    tokens(pattern)
        .into_iter()
        .map(|token| match token {
            Token::Literal(text) => text.to_owned(),
            Token::Field(Part::Year, _) => format!("{:04}", date.year),
            Token::Field(Part::Month, width) => format!("{:0width$}", date.month),
            Token::Field(Part::Day, width) => format!("{:0width$}", date.day),
        })
        .collect()
}

pub fn parse_date(text: &str, pattern: &str) -> Option<CalendarDate> {
    let mut rest = text.trim();
    let (mut year, mut month, mut day) = (None, None, None);
    for token in tokens(pattern) {
        match token {
            Token::Literal(literal) => rest = rest.strip_prefix(literal)?,
            Token::Field(part, _) => {
                let most = if part == Part::Year { 4 } else { 2 };
                let digits = rest
                    .bytes()
                    .take(most)
                    .take_while(u8::is_ascii_digit)
                    .count();
                if digits == 0 {
                    return None;
                }
                let value: i32 = rest[..digits].parse().ok()?;
                rest = &rest[digits..];
                match part {
                    Part::Year => year = Some(value),
                    Part::Month => month = Some(value),
                    Part::Day => day = Some(value),
                }
            }
        }
    }
    if !rest.is_empty() {
        return None;
    }
    CalendarDate::new(year?, u8::try_from(month?).ok()?, u8::try_from(day?).ok()?)
}

/// The 42 days a six-week month grid shows, starting on the locale's first weekday.
pub fn month_grid(year: i32, month: u8, first_weekday: u8) -> [CalendarDate; 42] {
    let first = CalendarDate::new(year, month, 1).unwrap_or(CalendarDate {
        year,
        month: 1,
        day: 1,
    });
    let lead = (i64::from(first.weekday()) - i64::from(first_weekday)).rem_euclid(7);
    let start = first.add_days(-lead);
    std::array::from_fn(|i| start.add_days(i as i64))
}

/// One of `DatePicker`'s quick picks: `months` then `days` before today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateShortcut {
    pub label: SharedString,
    pub months: u32,
    pub days: i64,
}

impl DateShortcut {
    pub fn days(label: impl Into<SharedString>, days: i64) -> Self {
        Self {
            label: label.into(),
            months: 0,
            days,
        }
    }

    pub fn months(label: impl Into<SharedString>, months: u32) -> Self {
        Self {
            label: label.into(),
            months,
            days: 0,
        }
    }

    pub fn from_today(&self, today: CalendarDate) -> CalendarDate {
        today.back_months(self.months).add_days(-self.days)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatePickerEvent {
    Edited(CalendarDate),
}

/// qt-final's `DatePicker`: a short-format date field with a calendar button that opens a
/// month grid in a `Popover`. Emits `DatePickerEvent::Edited` whenever the user sets a date.
pub struct DatePicker {
    i18n: Entity<I18nEntity>,
    field: Entity<InputState>,
    written_as: &'static str,
    date: CalendarDate,
    pending: CalendarDate,
    accessible_name: SharedString,
    shortcuts: Option<Vec<DateShortcut>>,
    open: bool,
    field_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    grid_focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<DatePickerEvent> for DatePicker {}

impl Focusable for DatePicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.read(cx).focus_handle(cx)
    }
}

impl DatePicker {
    pub fn new(
        i18n: Entity<I18nEntity>,
        date: CalendarDate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pattern = short_date_pattern(i18n.read(cx).locale());
        let text = format_date(date, pattern);
        let field = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let subscriptions = [
            cx.subscribe_in(&field, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_typed(window, cx);
                }
            }),
            cx.subscribe_in(&i18n, window, |this, _, _: &LocaleChanged, window, cx| {
                this.commit_typed(window, cx);
                this.refill(window, cx);
                cx.notify();
            }),
        ];
        Self {
            i18n,
            field,
            written_as: pattern,
            date,
            pending: date,
            accessible_name: SharedString::default(),
            shortcuts: None,
            open: false,
            field_bounds: Rc::default(),
            grid_focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    pub fn date(&self) -> CalendarDate {
        self.date
    }

    /// Sets the shown date without emitting `Edited`, like assigning Qt's `date` property.
    pub fn set_date(&mut self, date: CalendarDate, window: &mut Window, cx: &mut Context<Self>) {
        self.date = date;
        self.pending = date;
        if !self.field.read(cx).focus_handle(cx).is_focused(window) {
            self.refill(window, cx);
        }
        cx.notify();
    }

    pub fn set_accessible_name(&mut self, name: impl Into<SharedString>) {
        self.accessible_name = name.into();
    }

    /// Replaces the default "A week ago" / "A month ago" picks.
    pub fn set_shortcuts(&mut self, shortcuts: Vec<DateShortcut>) {
        self.shortcuts = Some(shortcuts);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn field(&self) -> &Entity<InputState> {
        &self.field
    }

    fn long_date(&self, date: CalendarDate, cx: &App) -> SharedString {
        let mut args = hikari_i18n::FluentArgs::new();
        args.set(
            "weekday",
            self.text(LONG_WEEKDAY_KEYS[usize::from(date.weekday())], cx)
                .to_string(),
        );
        args.set(
            "month",
            self.text(MONTH_KEYS[usize::from(date.month) - 1], cx)
                .to_string(),
        );
        args.set("day", date.day.to_string());
        args.set("year", date.year.to_string());
        self.i18n
            .read(cx)
            .format("main-window-long-date", &args)
            .into()
    }

    fn pattern(&self, cx: &App) -> &'static str {
        short_date_pattern(self.i18n.read(cx).locale())
    }

    fn text(&self, key: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(key).into_owned().into()
    }

    fn refill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.written_as = self.pattern(cx);
        let text = format_date(self.date, self.written_as);
        self.field
            .update(cx, |field, cx| field.set_value(text, window, cx));
    }

    fn take(&mut self, date: CalendarDate, window: &mut Window, cx: &mut Context<Self>) {
        self.date = date;
        self.pending = date;
        self.open = false;
        self.refill(window, cx);
        cx.emit(DatePickerEvent::Edited(date));
        cx.notify();
    }

    fn typed(&self, cx: &App) -> Option<CalendarDate> {
        parse_date(&self.field.read(cx).value(), self.written_as)
    }

    fn commit_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.typed(cx) {
            Some(date) if date != self.date => self.take(date, window, cx),
            Some(_) => {}
            None => self.refill(window, cx),
        }
    }

    pub fn open_calendar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(typed) = self.typed(cx)
            && typed != self.date
        {
            self.take(typed, window, cx);
        }
        self.pending = self.date;
        self.open = true;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    fn move_days(&mut self, days: i64, cx: &mut Context<Self>) {
        self.pending = self.pending.add_days(days);
        cx.notify();
    }

    fn move_months(&mut self, months: i32, cx: &mut Context<Self>) {
        self.pending = if months >= 0 {
            self.pending.forward_months(months.unsigned_abs())
        } else {
            self.pending.back_months(months.unsigned_abs())
        };
        cx.notify();
    }

    fn grid_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.shift {
            return;
        }
        let rtl = self.i18n.read(cx).right_to_left();
        match ks.key.as_str() {
            "left" => self.move_days(if rtl { 1 } else { -1 }, cx),
            "right" => self.move_days(if rtl { -1 } else { 1 }, cx),
            "up" => self.move_days(-7, cx),
            "down" => self.move_days(7, cx),
            "pageup" => self.move_months(-1, cx),
            "pagedown" => self.move_months(1, cx),
            "enter" => self.take(self.pending, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn calendar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Popover {
        let dir = program_direction(cx);
        let c = ControlColours::active(cx);
        let entity = cx.entity();
        let locale = self.i18n.read(cx).locale().to_owned();
        let first = first_weekday(&locale);
        let today = local_today();
        let pending = self.pending;
        let grid_focused = self.grid_focus.is_focused(window);
        let title = if self.accessible_name.is_empty() {
            self.text("main-window-choose-a-date", cx)
        } else {
            self.accessible_name.clone()
        };
        let month_name = self.text(MONTH_KEYS[usize::from(pending.month) - 1], cx);

        let header = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(5.0))
            .child(
                ToolButton::new(
                    "date-picker-previous",
                    "chevron-left",
                    self.text("main-window-previous-month", cx),
                )
                .no_focus()
                .on_click({
                    let entity = entity.clone();
                    move |_, _, cx| entity.update(cx, |p, cx| p.move_months(-1, cx))
                }),
            )
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{month_name} {}", pending.year)),
            )
            .child(
                ToolButton::new(
                    "date-picker-next",
                    "chevron-right",
                    self.text("main-window-next-month", cx),
                )
                .no_focus()
                .on_click({
                    let entity = entity.clone();
                    move |_, _, cx| entity.update(cx, |p, cx| p.move_months(1, cx))
                }),
            );

        let weekdays = div()
            .flex()
            .flex_row_for(dir)
            .gap(px(CELL_SPACING))
            .py(px(6.0))
            .text_size(px((BODY_TEXT * 11.0 / 13.0).round()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgba(c.muted))
            .children((0..7).map(|i| {
                let key = WEEKDAY_KEYS[usize::from((first + i) % 7)];
                div()
                    .flex_1()
                    .flex_basis(px(0.0))
                    .text_center()
                    .child(self.text(key, cx))
            }));

        let days = month_grid(pending.year, pending.month, first);
        let rows = days.chunks(7).enumerate().map(|(row, week)| {
            div()
                .flex()
                .flex_row_for(dir)
                .gap(px(CELL_SPACING))
                .children(week.iter().enumerate().map(|(col, &day)| {
                    let chosen = day == pending;
                    let ink = if chosen {
                        c.on_accent
                    } else if day.month == pending.month {
                        c.text
                    } else {
                        c.disabled
                    };
                    let mut cell = div()
                        .id(("date-picker-day", row * 7 + col))
                        .role(accesskit::Role::Cell)
                        .aria_label(self.long_date(day, cx))
                        .aria_selected(chosen)
                        .relative()
                        .flex_1()
                        .flex_basis(px(0.0))
                        .h(px(CELL_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(1.0))
                        .text_color(rgba(ink))
                        .child(day.day.to_string())
                        .on_click({
                            let entity = entity.clone();
                            move |_, window, cx| entity.update(cx, |p, cx| p.take(day, window, cx))
                        });
                    if chosen {
                        cell = cell
                            .aria_active_descendant()
                            .bg(rgba(c.accent))
                            .font_weight(FontWeight::SEMIBOLD);
                    }
                    if day == today {
                        cell = cell.border_1().border_color(rgba(c.line));
                    }
                    if chosen && grid_focused {
                        cell = cell.child(
                            div()
                                .absolute()
                                .top(px(-2.0))
                                .bottom(px(-2.0))
                                .left(px(-2.0))
                                .right(px(-2.0))
                                .border_1()
                                .border_color(rgba(c.focus))
                                .rounded(px(2.0)),
                        );
                    }
                    cell
                }))
        });
        let grid = div()
            .id("date-picker-grid")
            .role(accesskit::Role::Table)
            .aria_label(title.clone())
            .track_focus(&self.grid_focus)
            .min_w(px(GRID_WIDTH))
            .flex()
            .flex_col()
            .gap(px(CELL_SPACING))
            .on_key_down(cx.listener(|p, event, window, cx| p.grid_key(event, window, cx)))
            .children(rows);

        let shortcuts = self.shortcuts.clone().unwrap_or_else(|| {
            vec![
                DateShortcut::days(self.text("main-window-a-week-ago", cx), 7),
                DateShortcut::months(self.text("main-window-a-month-ago", cx), 1),
            ]
        });
        let picks = div()
            .flex()
            .flex_row_for(dir)
            .gap(px(4.0))
            .children(shortcuts.into_iter().enumerate().map(|(i, shortcut)| {
                let entity = entity.clone();
                Button::new(("date-picker-shortcut", i), shortcut.label.clone())
                    .flat()
                    .no_focus()
                    .on_click(move |_, window, cx| {
                        let date = shortcut.from_today(local_today());
                        entity.update(cx, |p, cx| p.take(date, window, cx));
                    })
            }))
            .child(div().flex_1())
            .child(
                Button::new("date-picker-today", self.text("main-window-today", cx))
                    .flat()
                    .no_focus()
                    .on_click({
                        let entity = entity.clone();
                        move |_, window, cx| {
                            entity.update(cx, |p, cx| p.take(local_today(), window, cx))
                        }
                    }),
            );

        let keep = entity.clone();
        let revert = entity;
        Popover::new("date-picker-calendar", self.field_bounds.get(), title)
            .initial_focus(&self.grid_focus)
            .on_keep(move |_, cx| keep.update(cx, |p, cx| p.close(cx)))
            .on_revert(move |_, cx| revert.update(cx, |p, cx| p.close(cx)))
            .child(header)
            .child(weekdays)
            .child(grid)
            .child(picks)
    }
}

impl Render for DatePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pattern = self.pattern(cx);
        let description = {
            let mut args = hikari_i18n::FluentArgs::new();
            args.set("arg1", pattern);
            self.i18n
                .read(cx)
                .runtime()
                .format("main-window-date-as", &args)
        };
        let entity = cx.entity();
        let button = ToolButton::new(
            "date-picker-open",
            "calendar",
            self.text("main-window-choose-a-date", cx),
        )
        .no_focus()
        .on_click({
            let entity = entity.clone();
            move |_, window, cx| entity.update(cx, |p, cx| p.open_calendar(window, cx))
        });
        let field = TextField::new("date-picker-field", &self.field);
        let field = if self.accessible_name.is_empty() {
            field.aria_label(description)
        } else {
            field
                .aria_label(self.accessible_name.clone())
                .aria_description(description)
        };
        let bounds = self.field_bounds.clone();
        let mut root = div()
            .id(("date-picker", cx.entity_id().as_u64() as usize))
            .relative()
            .min_w(px(112.0))
            .capture_key_down(cx.listener(|p, event: &KeyDownEvent, window, cx| {
                let ks = &event.keystroke;
                if ks.key == "down" && ks.modifiers.alt && !p.open {
                    p.open_calendar(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(field.trailing(button, 32.0))
            .child(
                canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            );
        if self.open {
            root = root.child(self.calendar(window, cx));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn a_date_typed_in_one_language_stays_the_same_day_in_another(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::install_shell_globals(cx);
        });
        let i18n = cx.new(|_| I18nEntity::bundled());
        let start = CalendarDate::new(2026, 11, 23).unwrap();
        let language = i18n.clone();
        let (picker, cx) =
            cx.add_window_view(|window, cx| DatePicker::new(language, start, window, cx));
        let sixth_of_may = CalendarDate::new(2026, 5, 6).unwrap();
        let shown = |cx: &mut gpui::VisualTestContext| {
            picker.read_with(cx, |picker, cx| {
                (picker.date(), picker.field.read(cx).value().to_string())
            })
        };

        cx.update(|window, cx| {
            picker.focus_handle(cx).focus(window, cx);
            let field = picker.read(cx).field.clone();
            field.update(cx, |field, cx| field.set_value("5/6/2026", window, cx));
            i18n.update(cx, |i18n, cx| i18n.set_language("th-TH", cx));
        });
        cx.run_until_parked();
        assert_eq!(shown(cx), (sixth_of_may, "6/5/2026".to_owned()));

        cx.update(|window, cx| {
            picker.update(cx, |picker, cx| picker.open_calendar(window, cx));
            i18n.update(cx, |i18n, cx| i18n.set_language("en", cx));
        });
        cx.run_until_parked();
        assert_eq!(shown(cx), (sixth_of_may, "5/6/2026".to_owned()));
    }

    #[test]
    fn short_dates_roundtrip_in_every_shipped_locale_and_grids_start_on_the_first_weekday() {
        let dates = [
            CalendarDate::new(2026, 12, 14).unwrap(),
            CalendarDate::new(2024, 2, 29).unwrap(),
            CalendarDate::new(1999, 1, 5).unwrap(),
        ];
        for (locale, expected_pattern, expected_first_weekday) in [
            ("en", "M/d/yyyy", 0),
            ("id", "dd/MM/yyyy", 0),
            ("ja", "yyyy/M/d", 0),
            ("ko-KR", "yyyy. M. d.", 0),
            ("pl", "dd.MM.yyyy", 1),
            ("pt", "dd/MM/yyyy", 0),
            ("ru", "dd.MM.yyyy", 1),
            ("ta", "d/M/yyyy", 0),
            ("th-TH", "d/M/yyyy", 0),
            ("vi", "dd/MM/yyyy", 1),
            ("zh-Hans", "yyyy/M/d", 1),
            ("zh-Hant", "yyyy/M/d", 0),
        ] {
            let pattern = short_date_pattern(locale);
            assert_eq!(pattern, expected_pattern, "{locale}");
            assert_eq!(first_weekday(locale), expected_first_weekday, "{locale}");
            for date in dates {
                assert_eq!(
                    parse_date(&format_date(date, pattern), pattern),
                    Some(date),
                    "{locale}"
                );
            }
        }
        assert_eq!(format_date(dates[0], "M/d/yyyy"), "12/14/2026");
        assert_eq!(format_date(dates[2], "dd.MM.yyyy"), "05.01.1999");
        assert_eq!(format_date(dates[2], "dd/MM/yyyy"), "05/01/1999");
        assert_eq!(format_date(dates[2], "yyyy/M/d"), "1999/1/5");
        assert_eq!(format_date(dates[0], "yyyy. M. d."), "2026. 12. 14.");
        assert_eq!(parse_date(" 2/29/2024 ", "M/d/yyyy"), Some(dates[1]));
        assert_eq!(parse_date("2/30/2024", "M/d/yyyy"), None);
        assert_eq!(parse_date("12-14-2026", "M/d/yyyy"), None);
        assert_eq!(parse_date("12/14/2026x", "M/d/yyyy"), None);

        let sunday_first = month_grid(2026, 12, 0);
        assert_eq!(sunday_first[0], CalendarDate::new(2026, 11, 29).unwrap());
        assert_eq!(sunday_first[2], CalendarDate::new(2026, 12, 1).unwrap());
        let monday_first = month_grid(2026, 12, 1);
        assert_eq!(monday_first[0], CalendarDate::new(2026, 11, 30).unwrap());
        assert_eq!(monday_first[41], CalendarDate::new(2027, 1, 10).unwrap());

        let today = CalendarDate::new(2026, 3, 31).unwrap();
        let month_ago = DateShortcut::months("m", 1).from_today(today);
        assert_eq!(month_ago, CalendarDate::new(2026, 2, 28).unwrap());
        let everything = DateShortcut::days("e", -1).from_today(today);
        assert_eq!(everything, CalendarDate::new(2026, 4, 1).unwrap());
    }
}
