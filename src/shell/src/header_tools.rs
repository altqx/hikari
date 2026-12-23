use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, Global, IntoElement, ParentElement as _, SharedString, Styled as _,
    Window, canvas, div, px,
};
use hikari_dock::DockToolbarRoom;
use hikari_settings::WindowId;

use crate::controls::ToolButton;
use crate::i18n_layout::{LocaleDirectionExt as _, program_direction};
use crate::menu_bar::MenuItem;
use crate::shell_windows::{active_shell_window, shell_window_of};

const ROW_PREFIX: &str = "toolbar_";

pub type HeaderToolAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// A button in a panel's header. The panel's ⋯ menu lists it while the header has no room for it.
#[derive(Clone)]
pub struct HeaderTool {
    pub id: SharedString,
    pub text: SharedString,
    pub icon: Option<&'static str>,
    pub checked: Option<bool>,
    pub enabled: bool,
    pub run: HeaderToolAction,
}

impl HeaderTool {
    pub fn new(
        id: impl Into<SharedString>,
        text: impl Into<SharedString>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            icon: None,
            checked: None,
            enabled: true,
            run: Rc::new(run),
        }
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The tool as an icon button of the header.
    pub fn button(&self) -> ToolButton {
        let run = Rc::clone(&self.run);
        ToolButton::new(
            self.id.clone(),
            self.icon.unwrap_or_default(),
            self.text.clone(),
        )
        .checked(self.checked == Some(true))
        .disabled(!self.enabled)
        .on_click(move |_, window, cx| run(window, cx))
    }

    fn menu_row(&self) -> MenuItem {
        let row = MenuItem::literal(format!("{ROW_PREFIX}{}", self.id), self.text.clone())
            .enabled(self.enabled);
        let row = match self.icon {
            Some(icon) => row.icon(icon),
            None => row,
        };
        match self.checked {
            Some(checked) => row.toggle(checked),
            None => row,
        }
        .into()
    }
}

/// The row a panel's header tools stand in.
pub fn header_row(cx: &App) -> Div {
    div()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(2.0))
}

#[derive(Default)]
struct HiddenTools(HashMap<(WindowId, &'static str), Vec<HeaderTool>>);

impl Global for HiddenTools {}

#[derive(Default)]
struct Measured {
    tools: Vec<SharedString>,
    width: Option<f32>,
}

/// Hides a panel's header tools, all at once, while the header is narrower than they are.
#[derive(Default)]
pub struct HeaderTools {
    measured: Rc<RefCell<Measured>>,
}

impl HeaderTools {
    /// `row` drawn for the header, or `None` when it doesn't fit and `tools` go into the menu.
    pub fn fit(
        &self,
        panel: &'static str,
        tools: Vec<HeaderTool>,
        row: impl IntoElement,
        window: &Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let room = cx
            .try_global::<DockToolbarRoom>()
            .map_or(f32::INFINITY, |room| room.0);
        let ids: Vec<_> = tools.iter().map(|tool| tool.id.clone()).collect();
        let hides = {
            let mut measured = self.measured.borrow_mut();
            if measured.tools != ids {
                *measured = Measured {
                    tools: ids,
                    width: None,
                };
            }
            measured.width.is_some_and(|width| width > room)
        };
        if let Some(shell) = shell_window_of(window.window_handle().window_id(), cx) {
            let hidden = &mut cx.default_global::<HiddenTools>().0;
            if hides {
                hidden.insert((shell, panel), tools);
            } else {
                hidden.remove(&(shell, panel));
            }
        }
        if hides {
            return None;
        }
        let measured = Rc::clone(&self.measured);
        let measure = canvas(
            move |bounds, window, _| {
                let width = f32::from(bounds.size.width);
                if measured.borrow_mut().width.replace(width) != Some(width) && width > room {
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, _, _, _| {},
        );
        Some(
            div()
                .relative()
                .flex_shrink_0()
                .child(measure.absolute().size_full())
                .child(row)
                .into_any_element(),
        )
    }
}

pub(crate) fn hidden_tool_rows(panel: &str, cx: &App) -> Vec<MenuItem> {
    let shell = active_shell_window(cx);
    hidden_tools(shell, panel, cx)
        .iter()
        .map(HeaderTool::menu_row)
        .collect()
}

pub(crate) fn run_hidden_tool(panel: &str, row: &str, window: &mut Window, cx: &mut App) -> bool {
    let run = row.strip_prefix(ROW_PREFIX).and_then(|id| {
        let shell = shell_window_of(window.window_handle().window_id(), cx)?;
        let tools = hidden_tools(shell, panel, cx);
        Some(Rc::clone(
            &tools.iter().find(|tool| tool.id.as_ref() == id)?.run,
        ))
    });
    match run {
        Some(run) => {
            run(window, cx);
            true
        }
        None => false,
    }
}

fn hidden_tools<'a>(shell: WindowId, panel: &str, cx: &'a App) -> &'a [HeaderTool] {
    cx.try_global::<HiddenTools>()
        .and_then(|hidden| {
            hidden
                .0
                .iter()
                .find(|((window, name), _)| *window == shell && *name == panel)
        })
        .map_or(&[], |(_, tools)| tools.as_slice())
}
