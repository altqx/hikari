use std::pin::pin;

use ashpd::desktop::settings::{ColorScheme, Settings};
use futures_lite::{StreamExt as _, stream};

/// The side the desktop asks programs to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferredLook {
    Dark,
    Light,
}

enum PortalEvent {
    Started,
    Changed(ColorScheme),
}

/// Reports the desktop portal's light or dark preference now and after every change, until the
/// session bus closes. `None` means the desktop has no preference; nothing is reported while there
/// is no portal.
pub async fn follow_preferred_look(
    mut report: impl FnMut(Option<PreferredLook>),
) -> Result<(), ashpd::Error> {
    let settings = Settings::new().await?;
    let changes = settings
        .receive_color_scheme_changed()
        .await?
        .map(PortalEvent::Changed);
    let starts = settings
        .receive_owner_changed()
        .await?
        .filter_map(|owner| owner.map(|_| PortalEvent::Started));
    let mut events = pin!(stream::once(PortalEvent::Started).chain(stream::or(changes, starts)));
    let mut answered = false;
    while let Some(event) = events.next().await {
        let scheme = match event {
            PortalEvent::Changed(scheme) => scheme,
            PortalEvent::Started if answered => continue,
            PortalEvent::Started => match settings.color_scheme().await {
                Ok(scheme) => scheme,
                Err(_) => continue,
            },
        };
        answered = true;
        report(match scheme {
            ColorScheme::PreferDark => Some(PreferredLook::Dark),
            ColorScheme::PreferLight => Some(PreferredLook::Light),
            ColorScheme::NoPreference => None,
        });
    }
    Ok(())
}
