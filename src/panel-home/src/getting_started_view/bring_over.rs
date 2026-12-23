use std::collections::BTreeSet;
use std::path::Path;

use gpui::{AnyElement, App, AppContext as _, Context, Entity, IntoElement as _, Window};
use hikari_settings_import::{ImportStatus, SharedMacroProblemFn};

use super::{GettingStartedView, tr};
use crate::settings_import::{
    ImportReview, importer, interpretation_row, problem_row, status_text,
};

/// Qt's `SettingsImport` behind Getting started's "Bring over" page.
pub(super) struct BringOver {
    pub(super) names: Vec<String>,
    pub(super) review: Entity<ImportReview>,
    problem: ImportStatus,
}

impl BringOver {
    pub(super) fn discover(
        user_folder: &Path,
        renderers: &[String],
        macro_problem: SharedMacroProblemFn,
        cx: &mut App,
    ) -> Option<Self> {
        let importer = importer(user_folder, renderers, macro_problem, cx);
        let roots = importer.roots();
        let first = roots.first()?.path.clone();
        let mut names: Vec<String> = Vec::new();
        for root in roots {
            if !names.contains(&root.name) {
                names.push(root.name);
            }
        }
        let review = cx.new(|cx| ImportReview::new(importer, cx));
        let problem = review.update(cx, |review, cx| review.choose(&first, cx));
        Some(Self {
            names,
            review,
            problem,
        })
    }

    fn read_again(&mut self, cx: &mut App) {
        self.problem = self.review.update(cx, |review, cx| {
            let root = review.importer().root().map(|p| p.display().to_string());
            match root {
                Some(root) => review.choose(&root, cx),
                None => review.importer().status().clone(),
            }
        });
    }

    /// Qt's `importChosenBut`: stages every chosen row except the settings the later pages set.
    pub(super) fn import(&mut self, pages: &BTreeSet<String>, cx: &mut App) -> bool {
        self.review.update(cx, |review, cx| {
            let staged = review.import_but(pages, cx);
            if !staged {
                self.problem = review.importer().status().clone();
            }
            staged
        })
    }
}

impl GettingStartedView {
    pub(super) fn render_import_extras(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(bring) = self.imported.as_ref().filter(|_| self.importing) else {
            return Vec::new();
        };
        let problem = (bring.problem != ImportStatus::Clear).then(|| {
            let read_again = self.render_link(
                "read-again",
                "refresh",
                tr("getting-started-read-again", cx),
                |this, _, cx| {
                    if let Some(bring) = this.imported.as_mut() {
                        bring.read_again(cx);
                    }
                    cx.notify();
                },
                cx,
            );
            let text = status_text(&bring.problem, cx);
            problem_row(text, 8.0, Some(read_again), window, cx)
        });
        problem
            .into_iter()
            .chain(interpretation_row(&bring.review, cx))
            .chain([bring.review.clone().into_any_element()])
            .collect()
    }
}
