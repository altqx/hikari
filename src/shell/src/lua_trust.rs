use gpui::{App, BorrowAppContext as _, Global};
use hikari_automation::SharedLuaTrust;

/// The app's one record of which open documents may run their Lua. Observe it to hear when the
/// user trusts a document.
#[derive(Default)]
pub struct LuaTrustGlobal(SharedLuaTrust);

impl Global for LuaTrustGlobal {}

pub fn lua_trust(cx: &mut App) -> SharedLuaTrust {
    if !cx.has_global::<LuaTrustGlobal>() {
        cx.set_global(LuaTrustGlobal::default());
    }
    cx.global::<LuaTrustGlobal>().0.clone()
}

/// Tells the editors that a document was just trusted.
pub fn lua_trust_given(cx: &mut App) {
    if cx.has_global::<LuaTrustGlobal>() {
        cx.update_global::<LuaTrustGlobal, _>(|_, _| ());
    }
}
