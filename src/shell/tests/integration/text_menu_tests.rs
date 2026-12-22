use gpui::{
    AppContext as _, Context, Entity, Focusable as _, IntoElement, Modifiers, MouseButton,
    ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, div, point, px,
};
use gpui_component::input::{InputState, SelectAll};
use hikari_i18n::I18n;
use hikari_shell::controls::TextField;
use hikari_shell::{I18nEntity, I18nHandle, context_menu_for, ensure_theme_initialized};

struct FieldWindow(Entity<InputState>);

impl Render for FieldWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(div().w(px(200.0)).child(TextField::new("field", &self.0)))
    }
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
    cx.update(|cx| {
        gpui_component::init(cx);
        ensure_theme_initialized(cx);
        let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
        cx.set_global(I18nHandle(i18n));
    });
    let (view, cx) = cx.add_window_view(|window, cx| {
        FieldWindow(cx.new(|cx| InputState::new(window, cx).default_value("abc")))
    });
    let field = view.read_with(cx, |view, _| view.0.clone());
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
}
