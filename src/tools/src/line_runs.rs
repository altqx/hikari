use std::collections::HashMap;
use std::sync::Arc;

use hikari_document::SubtitleDocument;
use hikari_subtitle::{Line, Record, SharedLine};

type Run = Arc<Vec<Record<SharedLine>>>;

/// What was worked out for each stored run of a Document's Lines, kept while the Document has that same run.
pub struct RunCache<T> {
    runs: Vec<(Run, T)>,
}

impl<T> Default for RunCache<T> {
    fn default() -> Self {
        Self { runs: Vec::new() }
    }
}

impl<T> RunCache<T> {
    pub fn clear(&mut self) {
        self.runs.clear();
    }

    /// The result for every run in order, calling `work_out` only for the runs that are new.
    pub fn refresh(
        &mut self,
        document: &SubtitleDocument,
        mut work_out: impl FnMut(&mut dyn Iterator<Item = &Line>) -> T,
    ) -> impl Iterator<Item = &T> {
        let mut kept: HashMap<*const Vec<Record<SharedLine>>, (Run, T)> = self
            .runs
            .drain(..)
            .map(|run| (Arc::as_ptr(&run.0), run))
            .collect();
        let sections = &document.parts().sections;
        self.runs.extend(
            sections
                .iter()
                .flat_map(|section| section.records.chunks())
                .map(|run| {
                    kept.remove(&Arc::as_ptr(run)).unwrap_or_else(|| {
                        let mut lines = run.iter().filter_map(|record| match record {
                            Record::Line(line) => Some(&**line),
                            _ => None,
                        });
                        (run.clone(), work_out(&mut lines))
                    })
                }),
        );
        self.runs.iter().map(|(_, result)| result)
    }
}
