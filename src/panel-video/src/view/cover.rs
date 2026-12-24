use gpui::{AnyView, WindowId};
use hikari_document::DocumentId;
use hikari_shell::{CompareKey, HeldKey, VideoCover, VideoCoverHandle, after_blur};

use super::*;

pub(super) const COMPARE_ACTION: &str = "VIDEO_COMPARE_SOURCE";
const TEXT_TOP: f32 = 8.0;

#[derive(Default)]
pub(super) struct CoverState {
    view: Option<AnyView>,
    held: Option<(HeldKey, Option<Subscription>)>,
}

impl VideoPanelView {
    fn installed_cover(&self, cx: &App) -> Option<(Rc<dyn VideoCover>, WindowId)> {
        let cover = cx.try_global::<VideoCoverHandle>()?.0.clone();
        Some((cover, self.main_window?.window_id()))
    }

    pub(super) fn cover_view(&mut self, cx: &mut Context<Self>) -> Option<AnyView> {
        if self.cover.view.is_none() {
            let (cover, window) = self.installed_cover(cx)?;
            self.cover.view = Some(cover.view(window, cx));
        }
        self.cover.view.clone()
    }

    pub(super) fn corner_text_top(&self, cx: &App) -> f32 {
        self.installed_cover(cx)
            .and_then(|(cover, window)| cover.text_top(window, cx))
            .unwrap_or(TEXT_TOP)
    }

    fn send_compare_key(&self, key: CompareKey, cx: &mut Context<Self>) -> bool {
        let cover = self.installed_cover(cx);
        cover.is_some_and(|(cover, window)| cover.compare_key(key, window, cx))
            || self.compare_generated_lines(key == CompareKey::Pressed, cx)
    }

    pub(super) fn compare_generated_lines(&self, is_held: bool, cx: &mut Context<Self>) -> bool {
        let document = self.document_with_generated_lines(cx);
        let compared = document.filter(|_| is_held);
        GeneratedLinesStore::global(cx).update(cx, |store, cx| store.compare(compared, cx));
        document.is_some()
    }

    /// Selects the source of the generated text under the pointer.
    pub(super) fn select_generated_line_at(
        &self,
        at: Point2D,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = self.viewport();
        let picture = viewport.image_rect;
        let (x, y) = (
            (at.x - picture.x) / picture.width,
            (at.y - picture.y) / picture.height,
        );
        let is_inside = (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y);
        if is_inside && self.document_with_generated_lines(cx).is_some() {
            let place = json!({ "x": x, "y": y, "ms": viewport.pts_ms });
            let _ = CommandRegistry::dispatch_global(SELECT_GENERATED_AT, &place, Some(window), cx);
        }
    }

    pub(super) fn document_with_generated_lines(&self, cx: &App) -> Option<DocumentId> {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let document = workspace.active_in(self.shell)?;
        generated_lines(document, cx).map(|_| document)
    }

    pub(super) fn compare_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.cover.held.is_some() {
            return true;
        }
        if ev.is_held || !self.send_compare_key(CompareKey::Pressed, cx) {
            return ev.is_held;
        }
        let blur = window.focused(cx).map(|focus| {
            after_blur(&focus, window, cx, |this: &mut Self, cx| {
                if this.cover.held.take().is_some() {
                    this.send_compare_key(CompareKey::Cancelled, cx);
                }
            })
        });
        self.cover.held = Some((HeldKey::new(&ev.keystroke, window), blur));
        true
    }

    pub(super) fn compare_key_up(
        &mut self,
        ev: &KeyUpEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self
            .cover
            .held
            .take_if(|(held, _)| held.ends_with(&ev.keystroke, window))
            .is_none()
        {
            return false;
        }
        self.send_compare_key(CompareKey::Released, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Empty, Keystroke, Modifiers, TestAppContext};
    use hikari_settings::Defaults;
    use hikari_shell::{I18nHandle, SettingsEntity, install_shell_globals};

    use super::*;

    struct Recorded(Rc<RefCell<Vec<CompareKey>>>);

    impl VideoCover for Recorded {
        fn view(&self, _: WindowId, cx: &mut App) -> AnyView {
            cx.new(|_| Empty).into()
        }

        fn text_top(&self, _: WindowId, _: &App) -> Option<f32> {
            None
        }

        fn compare_key(&self, key: CompareKey, _: WindowId, _: &mut App) -> bool {
            self.0.borrow_mut().push(key);
            true
        }
    }

    #[gpui::test]
    fn the_compare_key_ends_with_its_release_or_when_the_keyboard_leaves(cx: &mut TestAppContext) {
        let sent = Rc::new(RefCell::new(Vec::new()));
        let i18n = cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(SettingsHandle(settings));
            cx.set_global(I18nHandle(i18n.clone()));
            cx.set_global(VideoCoverHandle(Rc::new(Recorded(Rc::clone(&sent)))));
            i18n
        });
        let (view, vcx) =
            cx.add_window_view(|_, cx| VideoPanelView::new(hikari_settings::WindowId(0), i18n, cx));
        let press = |name: &'static str, is_held: bool, vcx: &mut gpui::VisualTestContext| {
            let ev = KeyDownEvent {
                keystroke: Keystroke::parse(name).expect("a key"),
                is_held,
                prefer_character_input: false,
                numpad: false,
            };
            view.update_in(vcx, |v, window, cx| {
                assert!(v.compare_key_down(&ev, window, cx));
            });
        };
        view.update_in(vcx, |v, window, cx| {
            window.activate_window();
            window.focus(&v.focus_handle, cx);
        });
        vcx.run_until_parked();

        let release = |name: &'static str, vcx: &mut gpui::VisualTestContext| {
            let ev = KeyUpEvent {
                keystroke: Keystroke::parse(name).expect("a key"),
            };
            view.update_in(vcx, |v, window, cx| v.compare_key_up(&ev, window, cx))
        };

        press("\\", false, vcx);
        press("\\", true, vcx);
        assert!(!release("right", vcx));
        assert!(release("\\", vcx));
        assert!(!release("\\", vcx));

        vcx.simulate_modifiers_change(Modifiers::shift());
        press("|", false, vcx);
        vcx.simulate_modifiers_change(Modifiers::none());
        assert!(release("\\", vcx));

        press("\\", false, vcx);
        vcx.update(|window, cx| window.blur(cx));
        vcx.run_until_parked();
        use CompareKey::{Cancelled, Pressed, Released};
        assert_eq!(
            *sent.borrow(),
            [Pressed, Released, Pressed, Released, Pressed, Cancelled]
        );
    }
}
