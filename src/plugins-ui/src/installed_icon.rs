use std::fs::File;
use std::io::Read as _;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Asset, RenderImage, SvgRenderer, Window};
use hikari_plugin_runtime::package::PackageFile;
use hikari_shell::active_theme;
use hikari_theme::IconColours;

use crate::market_client::{MAX_ICON_BYTES, MediaKind, decode_media};
use crate::runtime::ManagedPluginSnapshot;

/// An installed plugin's own icon. An update can bring a new one under the same path.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct InstalledIcon {
    path: PathBuf,
    version: String,
}

impl InstalledIcon {
    pub(crate) fn of(plugin: &ManagedPluginSnapshot) -> Option<Self> {
        let icon = &plugin.manifest.icon;
        (!icon.is_empty()).then(|| Self {
            path: plugin.package_root.join(icon),
            version: plugin.version.clone(),
        })
    }

    pub(crate) fn picture(&self, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
        let colours = IconColours::from_theme(&active_theme(cx));
        window.use_asset::<InstalledIcons>(&(self.clone(), colours), cx)?
    }

    fn read(&self, colours: IconColours, svg: &SvgRenderer) -> Option<Arc<RenderImage>> {
        let mut data = Vec::new();
        let limit = u64::try_from(MAX_ICON_BYTES).ok()? + 1;
        File::open(&self.path)
            .ok()?
            .take(limit)
            .read_to_end(&mut data)
            .ok()?;
        let path = self.path.to_str()?.to_owned();
        decode_media(&PackageFile { path, data }, MediaKind::Icon(colours), svg)
    }
}

struct InstalledIcons;

impl Asset for InstalledIcons {
    type Source = (InstalledIcon, IconColours);
    type Output = Option<Arc<RenderImage>>;

    fn load(
        (icon, colours): Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let svg = cx.svg_renderer();
        async move { icon.read(colours, &svg) }
    }
}
