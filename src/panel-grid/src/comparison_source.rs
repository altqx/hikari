use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, Global};
use hikari_document::DocumentId;
use hikari_grid_core::LineComparison;

/// The comparison table each compared Document's grid paints; the app replaces the whole set.
#[derive(Default)]
pub struct GridComparisonTables {
    tables: HashMap<DocumentId, Arc<[LineComparison]>>,
}

impl Global for GridComparisonTables {}

pub fn set_grid_comparison(tables: HashMap<DocumentId, Arc<[LineComparison]>>, cx: &mut App) {
    cx.set_global(GridComparisonTables { tables });
}

pub fn grid_comparison(document: Option<DocumentId>, cx: &App) -> Option<Arc<[LineComparison]>> {
    cx.try_global::<GridComparisonTables>()?
        .tables
        .get(&document?)
        .cloned()
}
