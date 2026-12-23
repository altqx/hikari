use std::sync::Arc;

use gpui::{App, Pixels, px};
use hikari_dock::{BasePanelView, DockLayout};

use super::ids;

pub(crate) const PRESET_EDITING: &str = "Editing";
pub(crate) const PRESET_TIMING: &str = "Timing";
pub(crate) const PRESET_TRANSLATION: &str = "Translation";
pub(crate) const PRESET_TYPESETTING: &str = "Typesetting";
pub(crate) const PRESET_KARAOKE: &str = "Karaoke";
pub(crate) const NODE_EFFECTS: &str = "NodeEffects";

pub(crate) const PRESETS: [&str; 5] = [
    PRESET_EDITING,
    PRESET_TIMING,
    PRESET_TRANSLATION,
    PRESET_TYPESETTING,
    PRESET_KARAOKE,
];

const VIDEO_ROW_HEIGHT: f32 = 520.0;
const GRID_LEAST_HEIGHT: f32 = 306.0;
pub(super) const EDITOR_SHARE: f32 = 0.56;
pub(super) const AUDIO_ABOVE_EDITOR: f32 = 272.0;
const TIMING_AUDIO_SHARE: f32 = 0.36;
const TIMING_EDITOR_MIN: f32 = 170.0;
const TYPESETTING_EDITOR_SHARE: f32 = 0.44;
const NODE_VIDEO_SHARE: f32 = 0.3;
const NODE_SOURCES_SHARE: f32 = 0.54;
const NODE_INSPECTOR_WIDTH: f32 = 340.0;
const GRID_HEADER: f32 = 24.0;
const GRID_ROW: f32 = 22.0;
pub(super) const PANEL_HEADER: f32 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Area {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) editor_natural: f32,
}

pub(crate) fn preset_panels(preset: &str) -> &'static [&'static str] {
    match preset {
        PRESET_TIMING => &[ids::AUDIO, ids::EDITOR, ids::GRID],
        PRESET_TRANSLATION => &[ids::VIDEO, ids::EDITOR, ids::GRID],
        PRESET_TYPESETTING => &[ids::VIDEO, ids::EDITOR, ids::GRID],
        PRESET_KARAOKE => &[
            ids::VIDEO,
            ids::EDITOR,
            ids::TEMPLATE,
            ids::AUDIO,
            ids::GRID,
        ],
        NODE_EFFECTS => &[
            ids::VIDEO,
            ids::NODE_SOURCES,
            ids::NODE_GRAPH,
            ids::NODE_INSPECTOR,
        ],
        _ => &[ids::VIDEO, ids::AUDIO, ids::EDITOR, ids::GRID],
    }
}

pub(crate) fn preset_layout(
    preset: &str,
    area: Area,
    panel: &dyn Fn(&str) -> Option<Arc<dyn BasePanelView>>,
    cx: &App,
) -> Option<DockLayout> {
    let group = |names: &[&str], active: usize| -> Option<DockLayout> {
        let views: Vec<_> = names.iter().filter_map(|name| panel(name)).collect();
        if views.is_empty() {
            return None;
        }
        let active = active.min(views.len() - 1);
        Some(
            views
                .into_iter()
                .fold(DockLayout::tabs(), |tabs, view| tabs.panel_view(view, cx))
                .active_index(active),
        )
    };
    let split =
        |vertical: bool, total: f32, children: Vec<(Option<DockLayout>, Option<Pixels>)>| {
            let present: Vec<_> = children
                .into_iter()
                .filter_map(|(child, size)| child.map(|c| (c, size)))
                .collect();
            let fixed: f32 = present
                .iter()
                .filter_map(|(_, size)| size.map(f32::from))
                .sum();
            let open = present.iter().filter(|(_, size)| size.is_none()).count();
            let rest = (open > 0).then(|| {
                px(((total - fixed) / open as f32)
                    .max(PANEL_HEADER * 2.0)
                    .floor())
            });
            let present: Vec<_> = present
                .into_iter()
                .map(|(child, size)| (child, size.or(rest)))
                .collect();
            match present.len() {
                0 => None,
                1 => present.into_iter().next().map(|(child, _)| child),
                _ => Some(present.into_iter().fold(
                    if vertical {
                        DockLayout::v_split()
                    } else {
                        DockLayout::h_split()
                    },
                    |split, (child, size)| split.child(child, size),
                )),
            }
        };
    let editor_width = Some(px((area.width * EDITOR_SHARE).round()));
    let video_row_height = VIDEO_ROW_HEIGHT
        .min(area.height - GRID_LEAST_HEIGHT)
        .max(PANEL_HEADER * 2.0);
    let video_row = Some(px(video_row_height));

    match preset {
        PRESET_TIMING => split(
            true,
            area.height,
            vec![
                (
                    group(&[ids::AUDIO], 0),
                    Some(px((area.height * TIMING_AUDIO_SHARE).round())),
                ),
                (
                    group(&[ids::EDITOR], 0),
                    Some(px(area.editor_natural.max(TIMING_EDITOR_MIN))),
                ),
                (group(&[ids::GRID], 0), None),
            ],
        ),
        PRESET_TRANSLATION => split(
            true,
            area.height,
            vec![
                (
                    split(
                        false,
                        area.width,
                        vec![
                            (group(&[ids::VIDEO], 0), None),
                            (group(&[ids::EDITOR], 0), editor_width),
                        ],
                    ),
                    video_row,
                ),
                (group(&[ids::GRID], 0), None),
            ],
        ),
        PRESET_TYPESETTING => {
            let lower = area.editor_natural.min(area.height - PANEL_HEADER * 2.0);
            split(
                true,
                area.height,
                vec![
                    (group(&[ids::VIDEO], 0), None),
                    (
                        split(
                            false,
                            area.width,
                            vec![
                                (
                                    group(&[ids::EDITOR], 0),
                                    Some(px((area.width * TYPESETTING_EDITOR_SHARE).round())),
                                ),
                                (group(&[ids::GRID], 0), None),
                            ],
                        ),
                        Some(px(lower)),
                    ),
                ],
            )
        }
        PRESET_KARAOKE => {
            let grid = PANEL_HEADER + GRID_HEADER + GRID_ROW * 8.0;
            split(
                true,
                area.height,
                vec![
                    (
                        split(
                            false,
                            area.width,
                            vec![
                                (group(&[ids::VIDEO], 0), None),
                                (group(&[ids::EDITOR, ids::TEMPLATE], 1), editor_width),
                            ],
                        ),
                        None,
                    ),
                    (group(&[ids::AUDIO], 0), Some(px(AUDIO_ABOVE_EDITOR))),
                    (group(&[ids::GRID], 0), Some(px(grid.ceil()))),
                ],
            )
        }
        NODE_EFFECTS => split(
            false,
            area.width,
            vec![
                (
                    split(
                        true,
                        area.height,
                        vec![
                            (group(&[ids::VIDEO], 0), None),
                            (
                                group(&[ids::NODE_SOURCES], 0),
                                Some(px((area.height * NODE_SOURCES_SHARE).round())),
                            ),
                        ],
                    ),
                    Some(px((area.width * NODE_VIDEO_SHARE).round())),
                ),
                (group(&[ids::NODE_GRAPH], 0), None),
                (
                    group(&[ids::NODE_INSPECTOR], 0),
                    Some(px(NODE_INSPECTOR_WIDTH)),
                ),
            ],
        ),
        _ => split(
            true,
            area.height,
            vec![
                (
                    split(
                        false,
                        area.width,
                        vec![
                            (group(&[ids::VIDEO], 0), None),
                            (
                                split(
                                    true,
                                    video_row_height,
                                    vec![
                                        (
                                            group(&[ids::AUDIO], 0),
                                            Some(px(AUDIO_ABOVE_EDITOR
                                                .min(video_row_height - area.editor_natural)
                                                .max(PANEL_HEADER * 2.0))),
                                        ),
                                        (group(&[ids::EDITOR], 0), None),
                                    ],
                                ),
                                editor_width,
                            ),
                        ],
                    ),
                    video_row,
                ),
                (group(&[ids::GRID], 0), None),
            ],
        ),
    }
}
