use gpui::{App, Global};
use hikari_automation::SharedLuaTrust;

#[derive(Default)]
struct LuaTrustGlobal(SharedLuaTrust);

impl Global for LuaTrustGlobal {}

/// The app's one record of which open documents may run their Lua: the Template editor, Node
/// effects, the API and the commands all use it.
pub fn lua_trust(cx: &mut App) -> SharedLuaTrust {
    cx.default_global::<LuaTrustGlobal>().0.clone()
}
