use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Global, SharedString};
use serde_json::Value;

use crate::commands::CommandId;
use crate::menu_bar::MenuItem;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiteralMenuItem {
    pub command_id: CommandId,
    pub label: SharedString,
    pub args: Value,
    pub radio: bool,
    pub checked: bool,
    pub detail: Option<SharedString>,
}

impl LiteralMenuItem {
    pub fn new(command_id: impl Into<CommandId>, label: impl Into<SharedString>) -> Self {
        Self {
            command_id: command_id.into(),
            label: label.into(),
            args: Value::Null,
            radio: false,
            checked: false,
            detail: None,
        }
    }

    pub fn args(mut self, args: Value) -> Self {
        self.args = args;
        self
    }

    pub fn radio(mut self, radio: bool) -> Self {
        self.radio = radio;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

type Provider = Rc<dyn Fn(&mut App) -> Vec<MenuItem>>;

#[derive(Default)]
struct SubmenuProviders(HashMap<String, Provider>);

impl Global for SubmenuProviders {}

pub fn register_submenu_provider(
    cx: &mut App,
    submenu_id: &str,
    provider: impl Fn(&mut App) -> Vec<MenuItem> + 'static,
) {
    cx.default_global::<SubmenuProviders>()
        .0
        .insert(submenu_id.to_owned(), Rc::new(provider));
}

pub fn submenu_items(cx: &mut App, submenu_id: &str) -> Option<Vec<MenuItem>> {
    let provider = cx
        .try_global::<SubmenuProviders>()?
        .0
        .get(submenu_id)?
        .clone();
    Some(provider(cx))
}
