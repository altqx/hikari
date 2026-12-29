use gpui::App;
use hikari_settings::{Tier, WindowId, ids, remember_save_tier, remembered_save_tier};

use crate::SettingsHandle;

pub fn remembered_tier(bucket: &str, cx: &App) -> Tier {
    cx.try_global::<SettingsHandle>()
        .and_then(|settings| {
            let rows = (settings.0.read(cx)).list(ids::WORKSPACE_SAVE_TIERS, WindowId(0));
            remembered_save_tier(&rows, bucket)
        })
        .unwrap_or(Tier::Project)
}

pub fn remember_tier(bucket: &str, tier: Tier, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    settings.update(cx, |settings, cx| {
        let rows = settings.list(ids::WORKSPACE_SAVE_TIERS, WindowId(0));
        let rows = remember_save_tier(rows, bucket, tier);
        let _ = settings.set(ids::WORKSPACE_SAVE_TIERS, rows, cx);
    });
}
