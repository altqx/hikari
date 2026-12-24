//! The fonts that the Lines of a `.hss` are measured with, in the order in which the picture tries them.

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use gpui::App;
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_fonts::{FontAttachment, FontServicePort, OwnFonts, subtitle_fonts_generation};
use hikari_fonts_ui::{FontCatalogsHandle, FontServiceGlobal};
use hikari_hss_generate::{InstalledFonts, Services};
use hikari_seams::{GlyphOutlinePort, TextMeasurePort};
use hikari_shell::WorkspaceHandle;
use hikari_subtitle::{AttachedFontSections, SharedLine, attached_fonts};

use crate::document_commands::window_of;
use crate::window_media::media_window;

pub(crate) struct FileFonts {
    service: Arc<dyn FontServicePort>,
    attached: Option<AttachedFontSections<SharedLine>>,
    document: Option<SubtitleDocument>,
    others: Vec<FontAttachment>,
    installed_generation: u64,
    ready: OnceLock<Ready>,
}

struct Ready {
    installed: InstalledFonts,
    text: Option<Arc<dyn TextMeasurePort>>,
    glyphs: Option<Arc<dyn GlyphOutlinePort>>,
}

impl FileFonts {
    pub(crate) fn new(service: Arc<dyn FontServicePort>, own: Vec<FontAttachment>) -> Self {
        Self {
            service,
            attached: None,
            document: None,
            others: own,
            installed_generation: subtitle_fonts_generation(),
            ready: OnceLock::new(),
        }
    }

    /// The fonts of the open `document` now. They are `before` when those are the same.
    pub(crate) fn of(
        document: DocumentId,
        before: Option<&Arc<Self>>,
        cx: &App,
    ) -> Option<Arc<Self>> {
        let service = &cx.try_global::<FontServiceGlobal>()?.0;
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let open = workspace.session(document, cx)?.document();
        let window = window_of(document, cx).unwrap_or_else(|| media_window(cx));
        let catalogs = cx.try_global::<FontCatalogsHandle>();
        let others = catalogs.map(|catalogs| {
            let catalogs = catalogs.0.read(cx);
            catalogs.font_leases(window, Some(document), cx)
        });
        let attached = AttachedFontSections::of(open.parts());
        let now = Self {
            document: attached.is_some().then(|| open.clone()),
            attached,
            ..Self::new(Arc::clone(service), others.unwrap_or_default())
        };
        let same = before.filter(|before| before.is_same(&now));
        Some(same.map_or_else(|| Arc::new(now), Arc::clone))
    }

    fn is_same(&self, other: &Self) -> bool {
        let mut others = self.others.iter().zip(&other.others);
        self.attached == other.attached
            && self.installed_generation == other.installed_generation
            && self.others.len() == other.others.len()
            && others.all(|(a, b)| a.name == b.name && Arc::ptr_eq(&a.bytes, &b.bytes))
    }

    /// Makes `services` measure with these fonts before the installed ones. The first call reads them, which is slow.
    pub(crate) fn measure_in(&self, services: &mut Services) -> &InstalledFonts {
        let ready = self.ready(services);
        services.text.clone_from(&ready.text);
        services.glyphs.clone_from(&ready.glyphs);
        &ready.installed
    }

    /// The families that the text of the last file is in and no font has.
    pub(crate) fn missing(&self) -> BTreeSet<String> {
        let ready = self.ready.get();
        ready
            .map(|ready| ready.installed.missing())
            .unwrap_or_default()
    }

    fn ready(&self, services: &Services) -> &Ready {
        self.ready.get_or_init(|| {
            let attached = self.document.iter();
            let attached = attached.flat_map(|document| attached_fonts(document.parts()));
            let attached = attached.map(|font| FontAttachment {
                name: String::from_utf8_lossy(&font.name).into_owned(),
                bytes: font.bytes.into(),
            });
            let fonts = attached.chain(self.others.iter().cloned()).collect();
            let own = OwnFonts::new(Arc::clone(&self.service), fonts);
            let (text, glyphs) = (services.text.clone(), services.glyphs.clone());
            Ready {
                installed: InstalledFonts::new(
                    Arc::clone(&self.service),
                    own.environment().clone(),
                ),
                text: text.map(|installed| own.measure_before(installed)),
                glyphs: glyphs.map(|installed| own.outlines_before(installed)),
            }
        })
    }
}
