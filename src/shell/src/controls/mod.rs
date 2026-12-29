//! Controls shared by every panel and dialog, each drawn like its `qt-final` `src/ui/style` counterpart.

mod busy_ring;
mod button;
mod choice_list;
mod date_picker;
mod field;
mod focus;
mod gallery;
mod input_box;
mod lazy_rows;
mod popover;
mod quick_frame;
mod quick_pick;
mod range;
mod selectable_text;
mod style;
mod surface;
mod switch;
mod tier_chip;
mod tier_save;
mod tier_transfer;
mod toggle;
mod tooltip;

pub use busy_ring::busy_ring;
pub use button::{
    Button, ButtonKind, ClickHandler, JoinedEdges, LinkButton, ToolButton, ToolFill, drawn_button,
    drawn_button_with_focus, icon_element, push_button, theme_icon, tinted_icon,
};
pub use choice_list::{ChoiceDetail, ChoiceSearch};
pub use date_picker::{
    DatePicker, DatePickerEvent, DateShortcut, first_weekday, format_date, local_today, month_grid,
    parse_date, short_date_pattern,
};
pub use field::{
    ComboBox, ComboPopupList, ComboTier, DismissHandler, EditableComboBox, FieldAlign, FieldInput,
    FieldLook, SelectHandler, SpinBox, SpinBoxEvent, TEXT_AREA_WRAP_ROOM, TextArea, TextField,
    completion, field_frame, int_input, next_starting_with, number_format, padded_text_area,
    room_below_text, spin_box_height,
};
pub use focus::{
    CONTROL_SCOPE_CONTEXT, ControlKeysBound, FocusNext, FocusPrevious, bind_control_keys,
    control_focus, control_scope, drawn_radio, focus_as_tab, forget_tab_focus, mark_focused_as_tab,
    pressable, push_button_focused, tab_focused, tab_key_focused,
};
pub(crate) use focus::{is_space_click, note_push_button, space_activates, space_held};
pub use gallery::{CONTROL_GALLERY_ENV, ControlGallery, open_control_gallery};
pub use input_box::{InputBox, InputBoxEvent, InputBoxOptions};
pub use lazy_rows::{
    LazyRows, draw_while_focused, expect_row_height, follow_rows, reveal_row, when_in_view,
};
pub use popover::{Popover, PopoverHandler, note_open_popover};
pub(crate) use popover::{popover_backdrop, popover_is_open, popover_panel};
pub use quick_frame::QuickPlace;
pub(crate) use quick_frame::{announce, give_key_to_quick_input, quick_input_is_open};
pub use quick_pick::{QuickPick, QuickPickEvent, QuickPickOptions, matched_text};
pub(crate) use range::window_drag_listeners;
pub use range::{
    BusyIcon, EdgeScrollBar, ProgressBar, ScrollBar, ScrollBarStyle, Scrolled, Slider,
    ValueHandler, accessible_slider, scroll_area, scroll_thumb, slider_value_at,
};
pub use selectable_text::{SelectableText, TextSelection, text_index_at};
pub use style::{
    BODY_TEXT, CONTROL_HEIGHT, ControlColours, ICON, INDICATOR, LABEL_SPACING, POPUP_RADIUS,
    RADIUS, add_circle, body_text, button_height, darker, focus_outline, label_height, over,
    paint_check_mark, paint_chevron, paint_fold_arrow, pressed_button_colour, qt_uniform_cells,
    rgba, text_width, with_opacity,
};
pub use surface::{
    DialogCard, FieldError, FooterLayout, FooterRole, GroupBox, floating_surface, footer_buttons,
    footer_order, footer_order_in, frame, popover_surface, row_focus_frame,
};
pub(crate) use switch::lerp_colour;
pub use tier_chip::TierChip;
pub use tier_save::{TierHandler, TierSaveArrow, TierSaveButton, TierSaveMenu};
pub use tier_transfer::{TierTransfer, tier_transfer_items, tier_transfer_menu};
pub(crate) use toggle::label_width;
pub use toggle::{
    CheckBox, CheckState, IndexHandler, RadioButton, Segment, SegmentedButtons, Tab, TabBar,
    ToggleHandler,
};
pub use tooltip::{
    HkTooltip, TOOLTIP_DELAY, tooltip_at_pointer, tooltip_body, with_tooltip, with_tooltip_content,
};
