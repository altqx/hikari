use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    Modifiers, MouseButton, ParentElement, Render, Styled, TestAppContext, VisualTestContext,
    Window, div, point, px,
};
use gpui_component::input::{InputState, SelectAll};
use hikari_i18n::I18n;
use hikari_shell::controls::TextField;
use hikari_shell::{I18nEntity, I18nHandle, TextMenu, context_menu_for, ensure_theme_initialized};

struct FieldWindow {
    field: Entity<InputState>,
    menu_from_caller: bool,
    menu: Option<TextMenu<InputState>>,
    parent_clicks: Rc<Cell<usize>>,
}

impl Render for FieldWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut field = TextField::new("field", &self.field);
        if self.menu_from_caller {
            let menu = TextMenu::new(&self.field, window, cx);
            field = field.text_menu(&menu);
            self.menu = Some(menu);
        }
        let (pressed, released) = (self.parent_clicks.clone(), self.parent_clicks.clone());
        div()
            .size_full()
            .on_mouse_down(MouseButton::Right, move |_, _, _| {
                pressed.set(pressed.get() + 1)
            })
            .on_mouse_up(MouseButton::Right, move |_, _, _| {
                released.set(released.get() + 1)
            })
            .child(div().w(px(200.0)).child(field))
    }
}

fn open_field(
    menu_from_caller: bool,
    cx: &mut TestAppContext,
) -> (Entity<FieldWindow>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ensure_theme_initialized(cx);
        let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
        cx.set_global(I18nHandle(i18n));
    });
    let (view, cx) = cx.add_window_view(|window, cx| FieldWindow {
        field: cx.new(|cx| InputState::new(window, cx).default_value("abc")),
        menu_from_caller,
        menu: None,
        parent_clicks: Rc::default(),
    });
    cx.run_until_parked();
    (view, cx)
}

fn right_click(cx: &mut VisualTestContext) {
    let at = point(px(150.0), px(12.0));
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
}

fn choose(row: usize, cx: &mut VisualTestContext) {
    let menu = cx.update(|window, cx| {
        context_menu_for(window.window_handle().window_id(), cx).expect("the field's menu")
    });
    for _ in 0..9 {
        if menu.read_with(cx, |menu, _| menu.highlighted_item()) == Some(row) {
            break;
        }
        cx.simulate_keystrokes("down");
    }
    assert_eq!(
        menu.read_with(cx, |menu, _| menu.highlighted_item()),
        Some(row),
        "the row can be chosen"
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

#[gpui::test]
fn text_menu_rows_act_on_their_field_in_a_window_without_a_menu_host(cx: &mut TestAppContext) {
    const UNDO: usize = 0;
    const COPY: usize = 4;
    const DELETE: usize = 6;
    let (view, cx) = open_field(false, cx);
    let (field, parent_clicks) = view.read_with(cx, |view, _| {
        (view.field.clone(), view.parent_clicks.clone())
    });
    let text = |cx: &mut VisualTestContext| field.read_with(cx, |field, _| field.value());
    cx.update(|window, cx| window.focus(&field.focus_handle(cx), cx));
    cx.run_until_parked();
    cx.dispatch_action(SelectAll);

    right_click(cx);
    choose(COPY, cx);
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("abc"));

    right_click(cx);
    choose(DELETE, cx);
    assert_eq!(text(cx), "");

    right_click(cx);
    choose(UNDO, cx);
    assert_eq!(text(cx), "abc");
    assert_eq!(parent_clicks.get(), 0, "the click stays with the field");
}

#[gpui::test]
fn a_caller_can_open_the_text_menu_itself(cx: &mut TestAppContext) {
    let (view, cx) = open_field(true, cx);
    let menu_is_open = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            context_menu_for(window.window_handle().window_id(), cx)
                .is_some_and(|menu| menu.read(cx).is_open())
        })
    };
    right_click(cx);
    assert!(!menu_is_open(cx));
    assert_eq!(view.read_with(cx, |view, _| view.parent_clicks.get()), 2);

    let menu = view.read_with(cx, |view, _| view.menu.clone().expect("the caller's menu"));
    cx.update(|window, cx| menu.open(window, cx));
    cx.run_until_parked();
    assert!(menu_is_open(cx));
}
