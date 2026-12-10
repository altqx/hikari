#![forbid(unsafe_code)]

pub mod cache;
pub mod generate;
pub mod grid;
pub mod metrics;
pub mod model;
pub mod tags;

#[cfg(test)]
mod tests {
    use crate::cache::{ShapeCache, ShapeKey};
    use crate::generate::generate_ass;
    use crate::grid::SubtitleGridView;
    use crate::metrics::{linear_slope, sha256_hex, summarize};
    use crate::model::{ColumnId, GridModel, NavMove};
    use crate::tags::{GridTagsMode, compute_cps, format_ass_text};
    use gpui::{Modifiers, ShapedLine, TestAppContext, VisualTestContext, point, px};
    use hikari_subtitle::LineId;

    #[test]
    fn ass_tags_format_matches_all_three_modes_without_mutating_source() {
        let raw = br"{\pos(320,40)\c&H123456&}{note}{\i1}Hello{\i0} world {unclosed";
        let shown = format_ass_text(raw, GridTagsMode::Show, GridTagsMode::DEFAULT_SYMBOL);
        assert_eq!(
            shown.text,
            r"{\pos(320,40)\c&H123456&}{note}{\i1}Hello{\i0} world {unclosed"
        );
        assert!(shown.spans.iter().any(|s| s.is_tag));
        assert!(shown.spans.iter().any(|s| !s.is_tag));

        let sym = format_ass_text(
            raw,
            GridTagsMode::ReplaceWithSymbol,
            GridTagsMode::DEFAULT_SYMBOL,
        );
        assert_eq!(sym.text, "◆◆◆Hello◆ world {unclosed");

        let hidden = format_ass_text(raw, GridTagsMode::Hide, GridTagsMode::DEFAULT_SYMBOL);
        assert_eq!(hidden.text, "Hello world {unclosed");
        assert!(hidden.spans.iter().all(|s| !s.is_tag));
    }

    #[test]
    fn cps_excludes_tags_and_line_breaks() {
        let raw = br"{\i1}Hello\Nworld{\i0}";
        assert_eq!(compute_cps(raw, 0, 1_000_000), Some(10));
        assert_eq!(compute_cps(raw, 1_000_000, 1_000_000), None);
    }

    #[test]
    fn selection_and_keyboard_navigation_at_100k_rows() {
        let ass = generate_ass(100_000);
        let mut model = GridModel::from_ass_bytes(ass.as_bytes());
        assert_eq!(model.row_count(), 100_000);
        assert_eq!(model.selected_count(), 1);
        assert_eq!(model.active_row(), Some(0));

        model.click_row(10, false, false);
        assert_eq!(model.selected_count(), 1);
        assert_eq!(model.active_row(), Some(10));

        model.click_row(50_010, true, false);
        assert_eq!(model.selected_count(), 50_001);
        assert_eq!(model.active_row(), Some(50_010));
        assert_eq!(model.anchor_line(), model.line_id(10));

        model.click_row(20, false, true);
        assert_eq!(model.selected_count(), 50_000);
        assert!(!model.is_row_selected(20));

        model.click_row(20, false, true);
        assert_eq!(model.selected_count(), 50_001);
        assert!(model.is_row_selected(20));

        model.click_row(25, true, true);
        assert_eq!(model.selected_count(), 50_001);

        model.navigate(NavMove::End, false);
        assert_eq!(model.active_row(), Some(99_999));
        assert_eq!(model.selected_count(), 1);

        model.navigate(NavMove::Up, true);
        assert_eq!(model.active_row(), Some(99_998));
        assert_eq!(model.selected_count(), 2);

        model.select_all();
        assert_eq!(model.selected_count(), 100_000);

        model.navigate(NavMove::Home, false);
        assert_eq!(model.active_row(), Some(0));
        assert_eq!(model.selected_count(), 1);
    }

    #[test]
    fn column_resize_and_reset() {
        let mut model = GridModel::from_ass_bytes(generate_ass(200).as_bytes());
        let before = model.column_widths();
        model.resize_column(ColumnId::Style.index(), 180.0);
        let after = model.column_widths();
        assert_eq!(after[ColumnId::Style.index()], 180.0);
        assert_ne!(
            after[ColumnId::Style.index()],
            before[ColumnId::Style.index()]
        );

        model.resize_column(ColumnId::Style.index(), 5.0);
        assert_eq!(
            model.column_widths()[ColumnId::Style.index()],
            ColumnId::Style.min_width()
        );

        model.reset_column_width(ColumnId::Style.index());
        assert_eq!(model.column_widths(), before);
    }

    #[test]
    fn shape_cache_enforces_hard_capacity_bound() {
        let mut cache = ShapeCache::new(32);
        for i in 0..200u64 {
            let key = ShapeKey {
                line_id: LineId(i + 1),
                column: 8,
                tags_mode: GridTagsMode::Show,
                width_bucket: 600,
                style_bits: 0,
            };
            let _ = cache.get_or_shape(key, ShapedLine::default);
        }
        assert_eq!(cache.len(), 32);
        assert_eq!(cache.misses, 200);
        let hot = ShapeKey {
            line_id: LineId(199),
            column: 8,
            tags_mode: GridTagsMode::Show,
            width_bucket: 600,
            style_bits: 0,
        };
        let _ = cache.get_or_shape(hot, ShapedLine::default);
        assert_eq!(cache.hits, 1);
    }

    #[test]
    fn stats_and_sha256_are_exact() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let s = summarize(&[10.0, 1.0, 5.0, 2.0, 8.0, 4.0, 9.0, 3.0, 7.0, 6.0]);
        assert_eq!(s.p50, 5.0);
        assert_eq!(s.p95, 10.0);
        assert_eq!(s.max, 10.0);
        assert!((linear_slope(&[1.0, 3.0, 5.0, 7.0]) - 2.0).abs() < 1e-9);
    }

    #[gpui::test]
    fn gpui_grid_renders_visible_slice_and_handles_selection_keyboard_and_resize(
        cx: &mut TestAppContext,
    ) {
        let ass = generate_ass(100_000);
        let model = GridModel::from_ass_bytes(ass.as_bytes());
        let window = cx.add_window(|_window, cx| SubtitleGridView::new(model, cx));
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();

        let (painted, row_h, header_h, widths) = window
            .read_with(&vcx, |view, _| {
                (
                    view.last_painted_rows,
                    view.model.row_height,
                    view.model.header_height,
                    view.model.column_widths(),
                )
            })
            .unwrap();
        assert!(painted > 0 && painted < 100, "painted={painted}");

        let row5_y = header_h + 5.5 * row_h;
        vcx.simulate_click(point(px(120.0), px(row5_y)), Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(
            window.read_with(&vcx, |v, _| v.model.active_row()).unwrap(),
            Some(5)
        );

        let row10_y = header_h + 10.5 * row_h;
        vcx.simulate_click(
            point(px(120.0), px(row10_y)),
            Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        vcx.run_until_parked();
        assert_eq!(
            window
                .read_with(&vcx, |v, _| v.model.selected_count())
                .unwrap(),
            6
        );

        vcx.simulate_click(
            point(px(120.0), px(header_h + 7.5 * row_h)),
            Modifiers {
                control: true,
                ..Default::default()
            },
        );
        vcx.run_until_parked();
        assert_eq!(
            window
                .read_with(&vcx, |v, _| v.model.selected_count())
                .unwrap(),
            5
        );

        vcx.simulate_keystrokes("down down pagedown");
        vcx.run_until_parked();
        let after_nav = window
            .read_with(&vcx, |v, _| v.model.active_row().unwrap_or(0))
            .unwrap();
        assert!(after_nav > 10, "after_nav={after_nav}");

        vcx.simulate_keystrokes("end");
        vcx.run_until_parked();
        assert_eq!(
            window.read_with(&vcx, |v, _| v.model.active_row()).unwrap(),
            Some(99_999)
        );

        vcx.simulate_keystrokes("2");
        vcx.run_until_parked();
        assert_eq!(
            window.read_with(&vcx, |v, _| v.model.tags_mode).unwrap(),
            GridTagsMode::ReplaceWithSymbol
        );

        let divider_x = widths[0];
        vcx.simulate_mouse_down(
            point(px(divider_x), px(header_h * 0.5)),
            gpui::MouseButton::Left,
            Modifiers::none(),
        );
        vcx.simulate_mouse_move(
            point(px(divider_x + 40.0), px(header_h * 0.5)),
            gpui::MouseButton::Left,
            Modifiers::none(),
        );
        vcx.simulate_mouse_up(
            point(px(divider_x + 40.0), px(header_h * 0.5)),
            gpui::MouseButton::Left,
            Modifiers::none(),
        );
        vcx.run_until_parked();
        let resized = window
            .read_with(&vcx, |v, _| v.model.column_widths()[0])
            .unwrap();
        assert!(
            (resized - (widths[0] + 40.0)).abs() < 1.0,
            "resized={resized}"
        );
    }

    #[gpui::test]
    fn gpui_grid_works_at_1536x768_viewport(cx: &mut TestAppContext) {
        let ass = generate_ass(10_000);
        let model = GridModel::from_ass_bytes(ass.as_bytes());
        let window = cx.add_window(|_window, cx| SubtitleGridView::new(model, cx));
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.simulate_window_resize(window.into(), gpui::size(px(1536.0), px(768.0)));
        vcx.run_until_parked();

        let (row_h, header_h, painted) = window
            .read_with(&vcx, |v, _| {
                (
                    v.model.row_height,
                    v.model.header_height,
                    v.last_painted_rows,
                )
            })
            .unwrap();
        assert!(painted > 20 && painted < 50, "painted={painted}");
        vcx.simulate_click(
            point(px(120.0), px(header_h + 12.5 * row_h)),
            Modifiers::none(),
        );
        vcx.run_until_parked();
        assert_eq!(
            window.read_with(&vcx, |v, _| v.model.active_row()).unwrap(),
            Some(12)
        );
    }
}
