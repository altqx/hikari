use std::collections::BTreeSet;

use hikari_i18n::I18n;
use hikari_settings::{
    CATALOGUE_PAGES, CATALOGUE_SECTIONS, CatalogueSearchResult, catalogue_pages,
    catalogue_section_title,
};
use hikari_shell::{SettingsPageId, SettingsPageMeta, SettingsTab};

use crate::project_pages::PROJECT_PAGE_IDS;

/// Fixed sidebar geometry constants enforcing `#1658` (padded rows, child indent past parent label,
/// zero hover/selection layout shift).
pub const SIDEBAR_WIDTH_PX: f32 = 256.0;
pub const SIDEBAR_ROW_HEIGHT_PX: f32 = 32.0;
pub const SIDEBAR_ROW_INSET_X_PX: f32 = 6.0;
pub const SIDEBAR_ROW_RADIUS_PX: f32 = 6.0;
pub const SIDEBAR_ACTIVE_PILL_WIDTH_PX: f32 = 3.0;
pub const SIDEBAR_ACTIVE_PILL_INSET_Y_PX: f32 = 6.0;
pub const SIDEBAR_ROW_PAD_X_PX: f32 = 12.0;
pub const SIDEBAR_ROW_PAD_Y_PX: f32 = 6.0;
pub const SIDEBAR_CHEVRON_WIDTH_PX: f32 = 16.0;
pub const SIDEBAR_CHEVRON_GAP_PX: f32 = 4.0;
pub const SIDEBAR_ICON_WIDTH_PX: f32 = 16.0;
pub const SIDEBAR_ICON_GAP_PX: f32 = 8.0;
pub const SIDEBAR_CHILD_INDENT_STEP_PX: f32 = 12.0;

/// Horizontal origin where a top-level page's label begins (past padding, chevron, and page icon).
pub const SIDEBAR_PARENT_LABEL_X_PX: f32 = SIDEBAR_ROW_PAD_X_PX
    + SIDEBAR_CHEVRON_WIDTH_PX
    + SIDEBAR_CHEVRON_GAP_PX
    + SIDEBAR_ICON_WIDTH_PX
    + SIDEBAR_ICON_GAP_PX;

/// Built-in ordering slots matching `qt-final`'s 14 pages so external pages interleave cleanly.
pub fn builtin_page_order(page_id: &str) -> u16 {
    CATALOGUE_PAGES
        .iter()
        .position(|p| p.id == page_id)
        .map_or(u16::MAX, |idx| ((idx + 1) as u16) * 100)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarEntryKind {
    Page {
        page_id: String,
        icon: Option<String>,
        has_children: bool,
        expanded: bool,
        external: bool,
    },
    Section {
        page_id: String,
        section_id: String,
        external: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarEntry {
    pub id: String,
    pub label: String,
    pub depth: u8,
    pub match_count: Option<usize>,
    pub kind: SidebarEntryKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidebarRowGeometry {
    pub y: f32,
    pub height: f32,
    pub width: f32,
    pub left_padding: f32,
    pub label_x: f32,
}

impl SidebarEntry {
    /// Left padding for this row; child rows indent past the parent's label (`#1658`).
    pub fn left_padding_px(&self) -> f32 {
        if self.depth == 0 {
            SIDEBAR_ROW_PAD_X_PX
        } else {
            SIDEBAR_PARENT_LABEL_X_PX + SIDEBAR_CHILD_INDENT_STEP_PX * f32::from(self.depth)
        }
    }

    /// X coordinate where this row's text label starts.
    pub fn label_x_px(&self) -> f32 {
        if self.depth == 0 {
            SIDEBAR_PARENT_LABEL_X_PX
        } else {
            self.left_padding_px()
        }
    }
}

/// Computes deterministic fixed-height row boxes; independent of hover or selection state (`#1658`).
pub fn compute_sidebar_geometry(entries: &[SidebarEntry], width: f32) -> Vec<SidebarRowGeometry> {
    entries
        .iter()
        .enumerate()
        .map(|(idx, entry)| SidebarRowGeometry {
            y: idx as f32 * SIDEBAR_ROW_HEIGHT_PX,
            height: SIDEBAR_ROW_HEIGHT_PX,
            width,
            left_padding: entry.left_padding_px(),
            label_x: entry.label_x_px(),
        })
        .collect()
}

struct MergedSection {
    id: String,
    title: String,
    project: bool,
    yours: bool,
}

const EXTERNAL_PAGE_ORDER: u16 = 10_000;

struct MergedPage {
    id: String,
    name: String,
    icon: Option<String>,
    order: u16,
    external: bool,
    sections: Vec<MergedSection>,
}

/// Builds the ordered Settings sidebar tree by merging built-in pages with external [`SettingsPageMeta`].
pub fn build_sidebar_entries(
    i18n: &I18n,
    external_pages: &[SettingsPageMeta],
    tab: SettingsTab,
    expanded_pages: &BTreeSet<String>,
    search: Option<&CatalogueSearchResult>,
    extra_project_pages: &[SettingsPageId],
    project_sections: &dyn Fn(&str) -> Option<Vec<&'static str>>,
) -> Vec<SidebarEntry> {
    let tr = |id: &'static str| i18n.get(id);
    let mut merged: Vec<MergedPage> = Vec::new();
    let mut external_by_id: std::collections::HashMap<&str, &SettingsPageMeta> =
        std::collections::HashMap::new();
    for ext in external_pages {
        external_by_id.insert(ext.id.as_str(), ext);
    }

    let builtin = catalogue_pages(&tr);
    let mut seen_ids = BTreeSet::new();
    for page in builtin {
        seen_ids.insert(page.id.to_owned());
        if let Some(ext) = external_by_id.get(page.id) {
            let sections = if ext.sections.is_empty() {
                page.sections
                    .into_iter()
                    .map(|s| MergedSection {
                        id: s.id.to_owned(),
                        title: s.title,
                        project: s.project,
                        yours: s.yours,
                    })
                    .collect()
            } else {
                ext.sections
                    .iter()
                    .map(|s| MergedSection {
                        id: s.id.as_ref().to_owned(),
                        title: s.title(i18n),
                        project: s.project,
                        yours: true,
                    })
                    .collect()
            };
            merged.push(MergedPage {
                id: ext.id.as_str().to_owned(),
                name: i18n.get(ext.title_ftl.as_ref()).into_owned(),
                icon: Some(page.icon.to_owned()),
                order: builtin_page_order(page.id),
                external: true,
                sections,
            });
        } else {
            merged.push(MergedPage {
                id: page.id.to_owned(),
                name: page.name,
                icon: Some(page.icon.to_owned()),
                order: builtin_page_order(page.id),
                external: false,
                sections: page
                    .sections
                    .into_iter()
                    .map(|s| MergedSection {
                        id: s.id.to_owned(),
                        title: s.title,
                        project: s.project,
                        yours: s.yours,
                    })
                    .collect(),
            });
        }
    }

    for ext in external_pages {
        if seen_ids.contains(ext.id.as_str()) {
            continue;
        }
        merged.push(MergedPage {
            id: ext.id.as_str().to_owned(),
            name: i18n.get(ext.title_ftl.as_ref()).into_owned(),
            icon: ext.icon.as_ref().map(|s| s.as_ref().to_owned()),
            order: EXTERNAL_PAGE_ORDER.saturating_add(ext.order),
            external: true,
            sections: ext
                .sections
                .iter()
                .map(|s| MergedSection {
                    id: s.id.as_ref().to_owned(),
                    title: s.title(i18n),
                    project: s.project,
                    yours: true,
                })
                .collect(),
        });
    }

    merged.sort_by_key(|p| p.order);

    let mut entries = Vec::new();
    for page in merged {
        if tab == SettingsTab::Project
            && !PROJECT_PAGE_IDS.contains(&page.id.as_str())
            && !extra_project_pages.iter().any(|id| id.as_str() == page.id)
        {
            continue;
        }
        let page_hits = search.and_then(|res| res.pages.get(&page.id).copied());
        if search.is_some() && page_hits.unwrap_or(0) == 0 {
            continue;
        }

        let sections = match (tab == SettingsTab::Project)
            .then(|| project_sections(&page.id))
            .flatten()
        {
            Some(keys) => keys
                .into_iter()
                .map(|key| MergedSection {
                    id: key.to_owned(),
                    title: catalogue_section_title(key, &tr),
                    project: true,
                    yours: false,
                })
                .collect(),
            None => page.sections,
        };
        let visible_sections: Vec<&MergedSection> = sections
            .iter()
            .filter(|sec| match tab {
                SettingsTab::Yours => sec.yours,
                SettingsTab::Project => sec.project,
            })
            .filter(|sec| {
                search.is_none_or(|res| res.sections.get(&sec.id).copied().unwrap_or(0) > 0)
            })
            .collect();

        let has_children = !visible_sections.is_empty();
        let expanded = has_children && (search.is_some() || expanded_pages.contains(&page.id));

        entries.push(SidebarEntry {
            id: page.id.clone(),
            label: page.name,
            depth: 0,
            match_count: page_hits,
            kind: SidebarEntryKind::Page {
                page_id: page.id.clone(),
                icon: page.icon,
                has_children,
                expanded,
                external: page.external,
            },
        });

        if expanded {
            for sec in visible_sections {
                entries.push(SidebarEntry {
                    id: sec.id.clone(),
                    label: sec.title.clone(),
                    depth: 1,
                    match_count: search.and_then(|res| res.sections.get(&sec.id).copied()),
                    kind: SidebarEntryKind::Section {
                        page_id: page.id.clone(),
                        section_id: sec.id.clone(),
                        external: page.external,
                    },
                });
            }
        }
    }

    entries
}

/// Returns the parent page ID for a section or page identifier.
pub fn parent_page_of(id: &str) -> &str {
    id.split('.').next().unwrap_or(id)
}

/// Returns whether a built-in page has child sections in the static catalogue.
pub fn builtin_page_has_sections(page_id: &str) -> bool {
    CATALOGUE_SECTIONS
        .iter()
        .any(|s| parent_page_of(s.id) == page_id)
}
