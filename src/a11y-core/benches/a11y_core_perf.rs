#![forbid(unsafe_code)]

use std::hint::black_box;
use std::time::Instant;

use hikari_a11y_core::{
    A11yColumnKey, A11yLineKey, FoldState, ViewportWindow, VirtualTableCache, VirtualTableSource,
};
use hikari_perf::stats::distribution_of;

const TOTAL_ROWS: usize = 100_000;
const VISIBLE_ROWS: usize = 20;
const WARMUP: usize = 20;
const SAMPLES: usize = 200;

const COLS: [(u16, &str); 13] = [
    (0, "#"),
    (1, "Layer"),
    (2, "Start"),
    (3, "End"),
    (4, "Duration"),
    (5, "Style"),
    (6, "Actor"),
    (7, "Effect"),
    (8, "L"),
    (9, "R"),
    (10, "V"),
    (11, "CPS"),
    (12, "Text"),
];

struct BenchGrid {
    first_row: usize,
    active_row: usize,
}

impl VirtualTableSource for BenchGrid {
    fn table_name(&self) -> String {
        String::from("Subtitle lines")
    }

    fn row_count(&self) -> usize {
        TOTAL_ROWS
    }

    fn column_count(&self) -> usize {
        COLS.len()
    }

    fn column_key(&self, visible_col: usize) -> A11yColumnKey {
        A11yColumnKey(COLS[visible_col].0)
    }

    fn column_title(&self, visible_col: usize) -> String {
        String::from(COLS[visible_col].1)
    }

    fn line_key(&self, visible_row: usize) -> Option<A11yLineKey> {
        (visible_row < TOTAL_ROWS).then_some(A11yLineKey((visible_row + 1) as u64))
    }

    fn row_of_line(&self, line: A11yLineKey) -> Option<usize> {
        let idx = line.0.checked_sub(1)? as usize;
        (idx < TOTAL_ROWS).then_some(idx)
    }

    fn cell_text(&self, visible_row: usize, visible_col: usize) -> String {
        match visible_col {
            0 => (visible_row + 1).to_string(),
            2 => String::from("0:00:01.00"),
            3 => String::from("0:00:03.50"),
            5 => String::from("Default"),
            12 => format!("Subtitle dialogue line {}", visible_row + 1),
            _ => String::new(),
        }
    }

    fn row_state_text(&self, _: usize) -> String {
        String::new()
    }

    fn fold_state(&self, _: usize, _: usize) -> FoldState {
        FoldState::None
    }

    fn is_row_selected(&self, visible_row: usize) -> bool {
        visible_row == self.active_row
    }

    fn hidden_selected_count(&self) -> usize {
        0
    }

    fn shown_selected_count(&self) -> usize {
        1
    }

    fn active_cell(&self) -> Option<(usize, usize)> {
        Some((self.active_row, 12))
    }

    fn viewport(&self) -> ViewportWindow {
        ViewportWindow {
            first_row: self.first_row,
            visible_rows: VISIBLE_ROWS,
            total_rows: TOTAL_ROWS,
        }
    }

    fn cell_bounds(&self, visible_row: usize, visible_col: usize) -> Option<[f64; 4]> {
        Some([
            visible_col as f64 * 60.0,
            visible_row as f64 * 24.0,
            60.0,
            24.0,
        ])
    }
}

fn bench(name: &str, mut f: impl FnMut(usize)) {
    for i in 0..WARMUP {
        f(i);
    }
    let mut samples_us = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        let start = Instant::now();
        f(WARMUP + i);
        samples_us.push(start.elapsed().as_secs_f64() * 1e6);
    }
    let dist = distribution_of(samples_us);
    println!(
        "{name}: p50={:.2} us  p95={:.2} us  max={:.2} us  (n={})",
        dist.p50, dist.p95, dist.max, dist.samples
    );
}

fn main() {
    let mut warm_cache = VirtualTableCache::default();
    let static_grid = BenchGrid {
        first_row: 50_000,
        active_row: 50_005,
    };
    bench("sync_frame_100k_warm", |_| {
        black_box(warm_cache.sync_frame(&static_grid));
    });

    let mut scroll_cache = VirtualTableCache::default();
    bench("sync_frame_100k_cold_scroll", |i| {
        let first_row = (i * VISIBLE_ROWS) % (TOTAL_ROWS - VISIBLE_ROWS);
        let grid = BenchGrid {
            first_row,
            active_row: first_row + 3,
        };
        black_box(scroll_cache.sync_frame(&grid));
    });

    let mut inactive_cache = VirtualTableCache::default();
    bench("sync_frame_inactive_fast_path", |_| {
        black_box(inactive_cache.sync_frame_if_active(false, || BenchGrid {
            first_row: 0,
            active_row: 0,
        }));
    });
}
