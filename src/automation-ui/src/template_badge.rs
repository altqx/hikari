use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, Context, Entity, FontWeight, HighlightStyle, Render, SharedString,
    StyledText, Subscription, WeakEntity, Window, WindowId, accesskit, div, prelude::*, px,
};
use hikari_shell::controls::{ControlColours, icon_element, rgba};
use hikari_shell::{
    CompareKey, LocaleDirectionExt as _, VideoCover, VideoCoverHandle, program_direction,
};
use hikari_theme::UiFont;

use crate::template_state::{TemplateEditor, TemplateEditorWindows};

const INSET: f32 = 8.0;
const PADDING: f32 = 3.0;
const ICON: f32 = 16.0;
const TEXT_GAP: f32 = 12.0;

/// Shows the template editor's badge over the Video panel's picture, where the cover installed
/// before this one shows nothing.
pub fn install_video_template_cover(cx: &mut App) {
    let under = cx.try_global::<VideoCoverHandle>().map(|h| h.0.clone());
    cx.set_global(VideoCoverHandle(Rc::new(TemplateCover { under })));
}

struct TemplateCover {
    under: Option<Rc<dyn VideoCover>>,
}

impl TemplateCover {
    fn text_under(&self, window: WindowId, cx: &App) -> Option<f32> {
        self.under.as_ref()?.text_top(window, cx)
    }
}

impl VideoCover for TemplateCover {
    fn view(&self, window: WindowId, cx: &mut App) -> AnyView {
        let under = self.under.clone();
        cx.new(|cx| {
            let mut view = TemplateCoverView {
                window,
                shown: under.as_ref().map(|under| under.view(window, cx)),
                under: TemplateCover { under },
                editor: None,
                _opened: cx.observe_global::<TemplateEditorWindows>(TemplateCoverView::follow),
            };
            view.follow(cx);
            view
        })
        .into()
    }

    fn text_top(&self, window: WindowId, cx: &App) -> Option<f32> {
        self.text_under(window, cx).or_else(|| {
            badge_text(&TemplateEditor::try_of_id(window, cx)?, cx)?;
            let label = f32::from(UiFont::label_height(cx));
            Some(label.max(ICON) + 2.0 * PADDING + TEXT_GAP)
        })
    }

    fn compare_key(&self, key: CompareKey, window: WindowId, cx: &mut App) -> bool {
        let under = self.under.as_ref();
        under.is_some_and(|under| under.compare_key(key, window, cx))
    }
}

struct TemplateCoverView {
    window: WindowId,
    shown: Option<AnyView>,
    under: TemplateCover,
    editor: Option<(WeakEntity<TemplateEditor>, Subscription)>,
    _opened: Subscription,
}

impl TemplateCoverView {
    fn follow(&mut self, cx: &mut Context<Self>) {
        let open = TemplateEditor::try_of_id(self.window, cx);
        let followed = self
            .editor
            .as_ref()
            .and_then(|(editor, _)| editor.upgrade());
        if open == followed {
            return;
        }
        self.editor = open.map(|editor| {
            let changes = cx.observe(&editor, |_, _, cx| cx.notify());
            (editor.downgrade(), changes)
        });
        cx.notify();
    }
}

impl Render for TemplateCoverView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self
            .editor
            .as_ref()
            .and_then(|(editor, _)| editor.upgrade());
        let editor = editor.filter(|_| self.under.text_under(self.window, cx).is_none());
        let badge = editor.and_then(|editor| video_template_badge(&editor, window, cx));
        div()
            .size_full()
            .relative()
            .children(self.shown.clone())
            .children(
                badge.map(|badge| div().absolute().top(px(INSET)).left(px(INSET)).child(badge)),
            )
    }
}

fn badge_text(editor: &Entity<TemplateEditor>, cx: &App) -> Option<String> {
    let editor = editor.read(cx);
    editor.controller().video_badge_text(editor.session(cx)?)
}

fn video_template_badge(
    editor: &Entity<TemplateEditor>,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    let text = badge_text(editor, cx)?;
    let editor = editor.read(cx);
    let kept = editor.controller().preview_kept();
    if editor.makes_lines_live() && !kept {
        return None;
    }
    let number = editor.source_number(cx);
    let text = (editor.controller()).video_badge_text(number, editor.session(cx)?)?;
    let c = ControlColours::active(cx);
    let (icon, ink) = if kept {
        ("problem", c.warning)
    } else {
        ("template-editor", c.text)
    };
    let title = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    };
    let title_end = text.find(" · ").unwrap_or(0);
    let text = SharedString::from(text);
    Some(
        div()
            .id("video-template-badge")
            .role(accesskit::Role::Label)
            .aria_label(text.clone())
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(6.0))
            .px(px(5.0))
            .py(px(PADDING - 1.0))
            .rounded(px(3.0))
            .bg(rgba(c.panel))
            .border_1()
            .border_color(rgba(if kept { c.warning } else { c.line }))
            .text_color(rgba(c.text))
            .whitespace_nowrap()
            .children(icon_element(icon, ICON, ink, false, window, cx))
            .child(StyledText::new(text).with_highlights([(0..title_end, title)]))
            .into_any_element(),
    )
}
