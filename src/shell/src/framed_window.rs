use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext, Context, Entity, Global, IntoElement, KeyDownEvent,
    Pixels, Render, Result, SharedString, Size, Task, TitlebarOptions, WeakEntity, Window,
    WindowHandle, WindowId, WindowOptions, div, prelude::*, px, size,
};
use hikari_theme::UiFontStyled as _;

use crate::controls::DialogCard;
use crate::guide::{GuideSurface, has_guide_page, open_guide};
use crate::i18n_layout::program_direction;
use crate::key_router::is_user_guide_key;
use crate::seams_adapters::I18nHandle;
use crate::window_frame::{FrameMode, frame_mode, granted_frame, resize_edges};

const TOP_MARGIN: f32 = 24.0;
const TOP_MARGIN_UNDER_TITLE_BAR: f32 = 12.0;

type MayClose = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

#[derive(Default)]
struct WindowFrames(HashMap<WindowId, WeakEntity<WindowFrame>>);

impl Global for WindowFrames {}

pub struct FramedWindowSpec {
    /// Also the window's page in the user guide.
    pub id: &'static str,
    pub title: SharedString,
    pub resizable: bool,
    pub closable: bool,
}

/// The root of a window opened with [`open_framed_window`].
pub struct WindowFrame {
    spec: FramedWindowSpec,
    may_close: Option<MayClose>,
    view: Option<AnyView>,
}

impl WindowFrame {
    fn may_close(frame: &WeakEntity<Self>, window: &mut Window, cx: &mut App) -> bool {
        let Some(frame) = frame.upgrade() else {
            return true;
        };
        let frame = frame.read(cx);
        if !frame.spec.closable {
            return false;
        }
        let may_close = frame.may_close.clone();
        may_close.is_none_or(|may_close| may_close(window, cx))
    }
}

impl Render for WindowFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let word = |key: &str| match cx.try_global::<I18nHandle>() {
            Some(i18n) => SharedString::from(i18n.0.read(cx).get(key).into_owned()),
            None => SharedString::from(key.to_owned()),
        };
        let id = self.spec.id;
        let mut card = DialogCard::new(id, self.spec.title.clone())
            .windowed(granted_frame(window, cx))
            .direction(program_direction(cx))
            .whole_body();
        if has_guide_page(GuideSurface::Window, id) {
            card = card.title_button(
                "help",
                word("main-window-help-6d7d018d"),
                move |_, _, cx| {
                    open_guide(GuideSurface::Window, id, cx);
                },
            );
        }
        if self.spec.resizable {
            let maximized = window.is_maximized();
            let label = word(if maximized {
                "main-window-restore"
            } else {
                "main-window-maximise"
            });
            card = card.zoom_button(maximized, label);
        }
        if self.spec.closable {
            let frame = cx.entity().downgrade();
            card = card.on_close(word("main-window-close"), move |_, window, cx| {
                if Self::may_close(&frame, window, cx) {
                    window.remove_window();
                }
            });
        }
        let view = self.view.clone();
        let card = card.body(div().flex_1().min_h_0().w_full().children(view));
        div()
            .relative()
            .size_full()
            .ui_font(cx)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if is_user_guide_key(&event.keystroke, window, cx) {
                    open_guide(GuideSurface::Window, id, cx);
                    cx.stop_propagation();
                }
            })
            .child(card)
            .when(self.spec.resizable, |root| {
                root.children(resize_edges(window, cx))
            })
    }
}

/// Opens a window with the title bar of the app's dialogs, or the system's if that is the user's
/// choice. `options` gives everything but the title, the frame and whether the size can change.
pub fn open_framed_window<V: Render>(
    spec: FramedWindowSpec,
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Task<Result<WindowHandle<WindowFrame>>> {
    let mode = frame_mode(cx);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(spec.title.clone()),
            appears_transparent: mode == FrameMode::Custom,
            ..Default::default()
        }),
        window_decorations: Some(mode.decorations()),
        is_resizable: spec.resizable,
        ..options
    };
    cx.open_window(options, move |window, cx| {
        let id = window.window_handle().window_id();
        let frame = cx.new(|_| WindowFrame {
            spec,
            may_close: None,
            view: None,
        });
        cx.default_global::<WindowFrames>()
            .0
            .insert(id, frame.downgrade());
        cx.on_window_closed(move |cx, closed| {
            if closed == id {
                cx.default_global::<WindowFrames>().0.remove(&id);
            }
        })
        .detach();
        let closing = frame.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            WindowFrame::may_close(&closing, window, cx)
        });
        let view = build(window, cx);
        frame.update(cx, |frame, _| frame.view = Some(view.into()));
        frame
    })
}

fn frame_of(window: WindowId, cx: &App) -> Option<WeakEntity<WindowFrame>> {
    cx.try_global::<WindowFrames>()?.0.get(&window).cloned()
}

/// Asks before the title bar or the system closes a framed window; `false` keeps it open.
pub fn ask_before_close(
    window: &Window,
    cx: &mut App,
    may_close: impl Fn(&mut Window, &mut App) -> bool + 'static,
) {
    if let Some(frame) = frame_of(window.window_handle().window_id(), cx) {
        let _ = frame.update(cx, |frame, _| frame.may_close = Some(Rc::new(may_close)));
    }
}

pub fn set_window_title(title: SharedString, window: &mut Window, cx: &mut App) {
    window.set_window_title(&title);
    if let Some(frame) = frame_of(window.window_handle().window_id(), cx) {
        cx.defer(move |cx| {
            let _ = frame.update(cx, |frame, cx| {
                frame.spec.title = title;
                cx.notify();
            });
        });
    }
}

/// A view inside a window opened with [`open_framed_window`].
pub struct FramedView<V> {
    window: AnyWindowHandle,
    view: WeakEntity<V>,
}

impl<V: 'static> FramedView<V> {
    pub fn in_window(window: AnyWindowHandle, cx: &App) -> Option<Self> {
        let frame = frame_of(window.window_id(), cx)?.upgrade()?;
        let view = frame.read(cx).view.clone()?.downcast::<V>().ok()?;
        Some(Self {
            window,
            view: view.downgrade(),
        })
    }

    pub fn window(&self) -> AnyWindowHandle {
        self.window
    }

    pub fn update<C: AppContext, R>(
        &self,
        cx: &mut C,
        update: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R,
    ) -> Result<R> {
        cx.update_window(self.window, |_, window, cx| {
            self.view.update(cx, |view, cx| update(view, window, cx))
        })?
    }
}

/// How far a dialog's body starts from the top of its view: less under the title bar we draw.
pub fn dialog_top_margin(window: &Window, cx: &App) -> Pixels {
    top_margin(granted_frame(window, cx))
}

fn top_margin(mode: FrameMode) -> Pixels {
    px(match mode {
        FrameMode::Custom => TOP_MARGIN_UNDER_TITLE_BAR,
        FrameMode::System => TOP_MARGIN,
    })
}

pub fn title_bar_height(window: &Window, cx: &App) -> Pixels {
    bar_height(granted_frame(window, cx))
}

fn bar_height(mode: FrameMode) -> Pixels {
    px(match mode {
        FrameMode::Custom => DialogCard::TITLE_BAR_HEIGHT,
        FrameMode::System => 0.0,
    })
}

/// The size of a new framed window for a dialog that is `system_framed` under the system's title bar.
pub fn new_dialog_size(system_framed: Size<Pixels>, flush: bool, cx: &App) -> Size<Pixels> {
    in_frame(system_framed, flush, frame_mode(cx))
}

/// [`new_dialog_size`] for a window that is open.
pub fn framed_dialog_size(system_framed: Size<Pixels>, window: &Window, cx: &App) -> Size<Pixels> {
    in_frame(system_framed, false, granted_frame(window, cx))
}

fn in_frame(system_framed: Size<Pixels>, flush: bool, mode: FrameMode) -> Size<Pixels> {
    let margin = if flush {
        px(0.0)
    } else {
        top_margin(FrameMode::System) - top_margin(mode)
    };
    size(
        system_framed.width,
        system_framed.height + bar_height(mode) - margin,
    )
}
