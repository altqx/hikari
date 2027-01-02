use gpui::{
    Action, App, AppContext as _, Entity, Focusable, InteractiveElement, MouseButton,
    ParentElement, Pixels, Point, WeakEntity, Window, point,
};
use gpui_component::input::{self as kit_input, EditorState, InputState, TextareaState};
use serde_json::{Value, json};

use crate::I18nEntity;
use crate::keymap::Keymap;
use crate::menu_bar::{LiteralMenuItem, MenuItem};
use crate::menu_hosts::{
    ShowFocusedContextMenu, context_menu_for, register_context_menu, show_context_menu,
};
use crate::overlays::{ContextMenuHost, ContextMenuSpec};
use crate::seams_adapters::I18nHandle;

/// Command id of every row [`text_menu_items`] makes; [`text_menu_action`] reads its arguments.
pub const TEXT_MENU_ROW: &str = "text.menu.action";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextMenuAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

impl TextMenuAction {
    const ALL: [Self; 7] = [
        Self::Undo,
        Self::Redo,
        Self::Cut,
        Self::Copy,
        Self::Paste,
        Self::Delete,
        Self::SelectAll,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Cut => "cut",
            Self::Copy => "copy",
            Self::Paste => "paste",
            Self::Delete => "delete",
            Self::SelectAll => "selectAll",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Cut => "edit-cut",
            Self::Copy => "edit-copy",
            Self::Paste => "edit-paste",
            Self::Delete => "clear",
            Self::SelectAll => "select-all",
        }
    }

    fn input_action(self) -> Box<dyn Action> {
        match self {
            Self::Undo => Box::new(kit_input::Undo),
            Self::Redo => Box::new(kit_input::Redo),
            Self::Cut => Box::new(kit_input::Cut),
            Self::Copy => Box::new(kit_input::Copy),
            Self::Paste => Box::new(kit_input::Paste),
            Self::Delete => Box::new(kit_input::Delete),
            Self::SelectAll => Box::new(kit_input::SelectAll),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMenuRow {
    pub id: &'static str,
    pub action: TextMenuAction,
    pub label: String,
    pub shortcut: String,
    pub help: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TextMenuCapabilities {
    pub read_only: bool,
    pub has_selection: bool,
    pub has_text: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub can_paste: bool,
}

pub fn build_text_menu_rows(i18n: &I18nEntity, cap: TextMenuCapabilities) -> Vec<TextMenuRow> {
    #[cfg(target_os = "macos")]
    let (undo_k, redo_k, cut_k, copy_k, paste_k, all_k) =
        ("Cmd+Z", "Cmd+Shift+Z", "Cmd+X", "Cmd+C", "Cmd+V", "Cmd+A");
    #[cfg(target_os = "windows")]
    let (undo_k, redo_k, cut_k, copy_k, paste_k, all_k) =
        ("Ctrl+Z", "Ctrl+Y", "Ctrl+X", "Ctrl+C", "Ctrl+V", "Ctrl+A");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let (undo_k, redo_k, cut_k, copy_k, paste_k, all_k) = (
        "Ctrl+Z",
        "Ctrl+Shift+Z",
        "Ctrl+X",
        "Ctrl+C",
        "Ctrl+V",
        "Ctrl+A",
    );

    vec![
        TextMenuRow {
            id: "textUndo",
            action: TextMenuAction::Undo,
            label: i18n.get("text-menu-undo").into_owned(),
            shortcut: undo_k.to_owned(),
            help: i18n.get("text-menu-undoes-the-last-change-to").into_owned(),
            enabled: !cap.read_only && cap.can_undo,
        },
        TextMenuRow {
            id: "textRedo",
            action: TextMenuAction::Redo,
            label: i18n.get("text-menu-redo").into_owned(),
            shortcut: redo_k.to_owned(),
            help: i18n
                .get("text-menu-redoes-the-last-change-you")
                .into_owned(),
            enabled: !cap.read_only && cap.can_redo,
        },
        TextMenuRow {
            id: "textCut",
            action: TextMenuAction::Cut,
            label: i18n.get("text-menu-cut").into_owned(),
            shortcut: cut_k.to_owned(),
            help: i18n
                .get("text-menu-moves-the-selected-text-to")
                .into_owned(),
            enabled: !cap.read_only && cap.has_selection,
        },
        TextMenuRow {
            id: "textCopy",
            action: TextMenuAction::Copy,
            label: i18n.get("text-menu-copy").into_owned(),
            shortcut: copy_k.to_owned(),
            help: i18n
                .get("text-menu-copies-the-selected-text-to")
                .into_owned(),
            enabled: cap.has_selection,
        },
        TextMenuRow {
            id: "textPaste",
            action: TextMenuAction::Paste,
            label: i18n.get("text-menu-paste").into_owned(),
            shortcut: paste_k.to_owned(),
            help: i18n.get("text-menu-inserts-the-text-from-the").into_owned(),
            enabled: !cap.read_only && cap.can_paste,
        },
        TextMenuRow {
            id: "textDelete",
            action: TextMenuAction::Delete,
            label: i18n.get("text-menu-delete").into_owned(),
            shortcut: if cfg!(target_os = "macos") {
                "⌦"
            } else {
                "Del"
            }
            .to_owned(),
            help: i18n.get("text-menu-deletes-the-selected-text").into_owned(),
            enabled: !cap.read_only && cap.has_selection,
        },
        TextMenuRow {
            id: "textSelectAll",
            action: TextMenuAction::SelectAll,
            label: i18n.get("text-menu-select-all").into_owned(),
            shortcut: all_k.to_owned(),
            help: i18n.get("text-menu-selects-all-the-text-in").into_owned(),
            enabled: cap.has_text,
        },
    ]
}

/// `rows` as menu items, in the groups of qt-final's `TextMenu`.
pub fn text_menu_items(rows: &[TextMenuRow]) -> Vec<MenuItem> {
    let mut items = Vec::new();
    for row in rows {
        if matches!(row.action, TextMenuAction::Cut | TextMenuAction::SelectAll) {
            items.push(MenuItem::Separator);
        }
        items.push(
            LiteralMenuItem::new(TEXT_MENU_ROW, row.label.clone())
                .args(json!({ "action": row.action.name() }))
                .shortcut(row.shortcut.clone())
                .help(row.help.clone())
                .icon(row.action.icon())
                .enabled(row.enabled)
                .into(),
        );
    }
    items
}

/// The Grid menu's submenu of moves that match a pasted translation to its lines.
pub const TRANSLATION_MATCHING_SUBMENU: &str = "grid-translation-matching";

pub fn line_breaks_submenu() -> MenuItem {
    use MenuItem as M;
    M::submenu(
        "text-line-breaks",
        "text-line-breaks",
        vec![
            M::command(
                "GLOBAL_TEXT_INSERT_BALANCED_BREAK",
                "hotkeys-insert-balanced-break",
            ),
            M::command("GLOBAL_TEXT_MOVE_BREAK_LEFT", "hotkeys-move-break-left"),
            M::command("GLOBAL_TEXT_MOVE_BREAK_RIGHT", "hotkeys-move-break-right"),
            M::command("GLOBAL_TEXT_REMOVE_BREAKS", "hotkeys-remove-breaks"),
            M::Separator,
            M::command(
                "GLOBAL_TEXT_WRAP_AT_BREAKS_ONLY",
                "hotkeys-wrap-only-at-n-q2",
            ),
        ],
    )
}

pub fn change_case_submenu() -> MenuItem {
    use MenuItem as M;
    M::submenu(
        "text-change-case",
        "text-change-case",
        vec![
            M::command("GLOBAL_TEXT_LOWERCASE", "text-lowercase"),
            M::command("GLOBAL_TEXT_UPPERCASE", "text-uppercase"),
            M::command("GLOBAL_TEXT_TITLE_CASE", "text-title-case"),
            M::command("GLOBAL_TEXT_SENTENCE_CASE", "text-sentence-case"),
            M::Separator,
            M::command("GLOBAL_TEXT_FULL_WIDTH", "text-full-width"),
            M::command("GLOBAL_TEXT_HALF_WIDTH", "text-half-width"),
        ],
    )
}

/// The action of an activated [`TEXT_MENU_ROW`].
pub fn text_menu_action(args: &Value) -> Option<TextMenuAction> {
    let name = args.get("action")?.as_str()?;
    TextMenuAction::ALL
        .into_iter()
        .find(|action| action.name() == name)
}

pub fn clipboard_has_text(cx: &App) -> bool {
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .is_some_and(|text| !text.is_empty())
}

/// The text menu at `anchor` for any text, also one a web view edits: `run` gets the chosen row.
/// Open it with [`crate::show_context_menu`].
pub fn text_menu_spec(
    anchor: Point<Pixels>,
    i18n: &I18nEntity,
    capabilities: TextMenuCapabilities,
    run: impl Fn(TextMenuAction, &mut Window, &mut App) + 'static,
) -> ContextMenuSpec {
    let rows = build_text_menu_rows(i18n, capabilities);
    ContextMenuSpec::new(anchor, text_menu_items(&rows)).on_activate(move |_, args, window, cx| {
        let action = text_menu_action(args);
        if let Some(action) = action {
            run(action, window, cx);
        }
        action.is_some()
    })
}

/// A text input that [`TextMenu`] can serve.
pub trait TextMenuInput: Focusable + 'static {
    fn capabilities(&self, can_paste: bool) -> TextMenuCapabilities;
    /// qt-final opens the menu at the caret, for the mouse too.
    fn menu_anchor(&self) -> Point<Pixels>;
    /// Turns off the kit's own menu, which is English only and moves the caret.
    fn disable_kit_menu(&mut self);
}

macro_rules! text_menu_input {
    ($($state:ty),+) => {
        $(impl TextMenuInput for $state {
            fn capabilities(&self, can_paste: bool) -> TextMenuCapabilities {
                TextMenuCapabilities {
                    read_only: !self.is_editable(),
                    has_selection: self.is_copyable(),
                    has_text: self.text().len() > 0,
                    can_undo: self.can_undo(),
                    can_redo: self.can_redo(),
                    can_paste,
                }
            }

            fn menu_anchor(&self) -> Point<Pixels> {
                let field = self.input_bounds();
                let caret = self.cursor();
                self.range_to_bounds(&(caret..caret))
                    .map_or_else(|| field.center(), |caret| {
                        point(
                            caret.left().max(field.left()).min(field.right()),
                            caret.center().y.max(field.top()).min(field.bottom()),
                        )
                    })
            }

            fn disable_kit_menu(&mut self) {
                self.set_context_menu_enabled(false);
            }
        })+
    };
}

text_menu_input!(InputState, TextareaState, EditorState);

#[derive(Default)]
struct TextMenuState {
    /// Made when the menu opens in a window that has no context-menu host.
    own_host: Option<Entity<ContextMenuHost>>,
    shown_in: Option<WeakEntity<ContextMenuHost>>,
}

/// The menu of one text input: Undo, Redo, Cut, Copy, Paste, Delete and Select all.
///
/// The shared fields make their own. Make one while rendering and hand it to
/// [`TextField::text_menu`](crate::controls::TextField::text_menu) to choose when it opens.
pub struct TextMenu<S> {
    input: Entity<S>,
    state: Entity<TextMenuState>,
}

impl<S> Clone for TextMenu<S> {
    fn clone(&self) -> Self {
        Self {
            input: self.input.clone(),
            state: self.state.clone(),
        }
    }
}

impl<S: TextMenuInput> TextMenu<S> {
    pub fn new(input: &Entity<S>, window: &mut Window, cx: &mut App) -> Self {
        input.update(cx, |input, _| input.disable_kit_menu());
        let state = window.use_keyed_state(("text-menu", input.entity_id()), cx, |_, _| {
            TextMenuState::default()
        });
        let menu = Self {
            input: input.clone(),
            state,
        };
        if !menu.is_open(cx) {
            menu.state.update(cx, |state, _| state.shown_in = None);
        }
        menu
    }

    pub fn is_open(&self, cx: &App) -> bool {
        self.state
            .read(cx)
            .shown_in
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .is_some_and(|host| host.read(cx).is_open())
    }

    /// Opens the menu from a right click on `frame`, which no parent sees then, and from the
    /// Menu key and Shift+F10.
    pub fn attach<E: InteractiveElement + ParentElement>(&self, frame: E, cx: &App) -> E {
        let (pressed, released) = (self.clone(), self.clone());
        let on_release = cfg!(target_os = "windows");
        let frame = frame
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                if !on_release {
                    pressed.open(window, cx);
                }
                cx.stop_propagation();
            })
            .on_mouse_up(MouseButton::Right, move |_, window, cx| {
                if on_release {
                    released.open(window, cx);
                }
                cx.stop_propagation();
            });
        self.attach_keys(frame, cx)
    }

    /// Opens the menu from the Menu key and Shift+F10 only.
    pub(crate) fn attach_keys<E: InteractiveElement + ParentElement>(
        &self,
        frame: E,
        cx: &App,
    ) -> E {
        let key = self.clone();
        frame
            .on_action(move |_: &ShowFocusedContextMenu, window, cx| key.open(window, cx))
            .children(self.state.read(cx).own_host.clone())
    }

    pub fn open(&self, window: &mut Window, cx: &mut App) {
        let Some(i18n) = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()) else {
            return;
        };
        let can_paste = clipboard_has_text(cx);
        let input = self.input.read(cx);
        let anchor = input.menu_anchor();
        let focus = input.focus_handle(cx);
        let field = focus.clone();
        let spec = text_menu_spec(
            anchor,
            i18n.read(cx),
            input.capabilities(can_paste),
            move |action, window, cx| {
                window.focus(&focus, cx);
                window.dispatch_action(action.input_action(), cx);
            },
        );
        window.focus(&field, cx);
        let window_id = window.window_handle().window_id();
        let host = context_menu_for(window_id, cx).unwrap_or_else(|| {
            let host = cx.new(|_| ContextMenuHost::new(i18n, Keymap::with_defaults()));
            register_context_menu(window_id, host.downgrade(), cx);
            self.state
                .update(cx, |state, _| state.own_host = Some(host.clone()));
            host
        });
        self.state
            .update(cx, |state, _| state.shown_in = Some(host.downgrade()));
        show_context_menu(window, cx, spec);
    }
}

/// Gives `frame`, which draws `input`, the text menu the shared fields have.
pub fn with_text_menu<S: TextMenuInput, E: InteractiveElement + ParentElement>(
    frame: E,
    input: &Entity<S>,
    window: &mut Window,
    cx: &mut App,
) -> E {
    TextMenu::new(input, window, cx).attach(frame, cx)
}
