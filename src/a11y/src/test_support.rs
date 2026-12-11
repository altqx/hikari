use gpui::VisualTestContext;
use hikari_a11y_core::A11yTreeSnapshot;

pub use crate::capture_tree_from_window;

/// Activates accessibility on the test window and pumps a frame so the tree populates.
pub fn activate_a11y(cx: &mut VisualTestContext) {
    cx.simulate_accessibility_activation();
    let _ = cx.refresh();
    cx.run_until_parked();
}

/// Captures and parses the current accessibility tree snapshot from a [`VisualTestContext`].
pub fn capture_tree(cx: &mut VisualTestContext) -> A11yTreeSnapshot {
    let _ = cx.refresh();
    cx.run_until_parked();
    cx.update(|window, _| capture_tree_from_window(window))
        .expect("accessibility must be active before capturing the tree")
        .expect("valid GPUI accessibility JSON")
}

#[cfg(test)]
mod tests {
    use gpui::{Context, IntoElement, Render, TestAppContext, Window, div, prelude::*};

    use super::*;
    use crate::ControlA11yExt;

    struct SimpleView;

    impl Render for SimpleView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().id("ok-btn").a11y_button("OK")
        }
    }

    #[gpui::test]
    fn test_support_activates_and_captures_tree(cx: &mut TestAppContext) {
        let (_view, cx) = cx.add_window_view(|_, _| SimpleView);
        activate_a11y(cx);
        let tree = capture_tree(cx);
        assert!(tree.has_node("Button", "OK"));
    }
}
