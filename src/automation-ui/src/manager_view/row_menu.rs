use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{Bounds, canvas};
use hikari_shell::{ContextMenuSpec, MenuItem, show_context_menu};
use serde_json::Value;

use super::*;
use crate::macro_keys;

const MACRO_MENU_INDENT: f32 = 40.0;

/// Where the rows' menus open: a macro's row and a script's "More options" button, by row number.
pub(super) type MenuAnchors = Rc<RefCell<BTreeMap<usize, Bounds<Pixels>>>>;

pub(super) fn menu_anchor(anchors: &MenuAnchors, index: usize) -> impl IntoElement + use<> {
    let anchors = anchors.clone();
    canvas(
        move |bounds, _, _| {
            anchors.borrow_mut().insert(index, bounds);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

impl AutomationPanelView {
    fn below_row(&self, index: usize, window: &Window) -> Point<Pixels> {
        let anchors = self.anchors.borrow();
        anchors
            .get(&index)
            .map_or_else(|| window.mouse_position(), Bounds::bottom_left)
    }

    fn show_menu(
        items: Vec<MenuItem>,
        at: Point<Pixels>,
        run: impl Fn(&mut Self, &str, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(at, items).on_activate(
            move |command: &str, _: &Value, window, cx| {
                this.update(cx, |view, cx| run(view, command, window, cx))
                    .is_ok()
            },
        );
        show_context_menu(window, cx, spec);
    }

    pub(super) fn open_script_menu(
        &mut self,
        index: usize,
        path: &str,
        clicked: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scripts = self.runtime.read(cx).scripts();
        let status = scripts.iter().find(|s| s.path == *path);
        let state = status.map(|s| ScriptRowState::from_protocol(s.state));
        let own = !hikari_automation::is_builtin_script(path);
        let loaded = state.is_some_and(|s| s != ScriptRowState::Running);
        let idle = loaded && state != Some(ScriptRowState::Loading);
        let item = |id, icon, key, enabled| -> MenuItem {
            MenuItem::literal(id, self.tr(key, cx))
                .icon(icon)
                .enabled(enabled)
                .into()
        };
        let items = vec![
            item("reload", "refresh", "automation-reload", idle),
            item("edit", "edit", "automation-edit-script", own),
            MenuItem::Separator,
            item("unload", "unload", "automation-unload", loaded && own),
        ];
        let at = clicked.unwrap_or_else(|| self.below_row(index, window));
        let path = path.to_owned();
        let run =
            move |this: &mut Self, command: &str, window: &mut Window, cx: &mut Context<Self>| {
                match command {
                    "reload" => this.runtime.update(cx, |rt, cx| {
                        rt.reload(&path, cx);
                    }),
                    "unload" => this.runtime.update(cx, |rt, cx| rt.unload(&path, cx)),
                    _ => crate::runtime::edit_script(&path, window.modifiers().shift, cx),
                }
            };
        Self::show_menu(items, at, run, window, cx);
    }

    pub(super) fn open_macro_menu(
        &mut self,
        index: usize,
        path: &str,
        ordinal: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.current = Some(Current::Macro(path.to_owned(), ordinal));
        let id = macro_keys::shortcut_id(path, ordinal);
        let keys = macro_keys::keys_of(&id, cx).map(|(keys, _)| keys);
        let runnable = {
            let rt = self.runtime.read(cx);
            let script = rt.scripts().iter().find(|s| s.path == *path);
            script.is_some_and(|s| s.state == hikari_lua_protocol::ScriptState::Ready)
                && !rt.running()
        };
        let item = |id, icon, key, enabled| {
            MenuItem::literal(id, self.tr(key, cx))
                .icon(icon)
                .enabled(enabled)
        };
        let items = vec![
            item("run", "run-script", "automation-run", runnable)
                .shortcut(keys.clone().unwrap_or_default())
                .into(),
            MenuItem::Separator,
            item("record", "hotkeys", "automation-set-shortcut", true).into(),
            item(
                "clear",
                "clear",
                "automation-clear-shortcut",
                keys.is_some(),
            )
            .into(),
        ];
        let at = self.below_row(index, window) + gpui::point(px(MACRO_MENU_INDENT), px(0.0));
        let path = path.to_owned();
        let run = move |this: &mut Self,
                        command: &str,
                        window: &mut Window,
                        cx: &mut Context<Self>| match command {
            "run" => this.run_macro(&path, ordinal, cx),
            "record" => this.record(&path, ordinal, window, cx),
            _ => macro_keys::clear(&id, cx),
        };
        Self::show_menu(items, at, run, window, cx);
        cx.notify();
    }
}
