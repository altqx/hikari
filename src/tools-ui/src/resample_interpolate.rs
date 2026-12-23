use gpui::{App, Entity};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_seams::ComparisonSnapshot;
use hikari_shell::{I18nHandle, WorkspaceEntity};
use hikari_tools::resample::{Edges, ResampleOptions, change_resolution, fitting_edges};
use hikari_tools::script_resolution::Resolution;
use hikari_tools::subtitle_comparison::{ComparedDocument, SubtitleComparison};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolutionMismatchPrompt {
    pub visible: bool,
    pub video_resolution: Resolution,
    pub script_resolution: Resolution,
    pub chosen: String,
    pub dont_ask_visible: bool,
    pub set_layout_visible: bool,
}

impl ResolutionMismatchPrompt {
    pub fn for_mismatch(
        video_resolution: Resolution,
        script_resolution: Resolution,
    ) -> Option<Self> {
        if video_resolution == script_resolution
            || video_resolution.width <= 0
            || video_resolution.height <= 0
        {
            return None;
        }
        Some(Self {
            visible: true,
            video_resolution,
            script_resolution,
            chosen: "resample".to_owned(),
            dont_ask_visible: true,
            set_layout_visible: false,
        })
    }

    pub fn title(&self, cx: &App) -> String {
        cx.try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).get("conversion-open-video").into_owned())
            .unwrap_or_default()
    }

    pub fn sizes_text(&self, cx: &App) -> String {
        cx.try_global::<I18nHandle>()
            .map(|h| {
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from(self.video_resolution.width));
                args.set("arg2", FluentValue::from(self.video_resolution.height));
                args.set("arg3", FluentValue::from(self.script_resolution.width));
                args.set("arg4", FluentValue::from(self.script_resolution.height));
                h.0.read(cx)
                    .format("conversion-video-the-subtitles-were-laid", &args)
            })
            .unwrap_or_default()
    }

    pub fn answer_label(&self, cx: &App) -> String {
        cx.try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).get("conversion-resample").into_owned())
            .unwrap_or_default()
    }

    pub fn choices(&self) -> Vec<&'static str> {
        let same_aspect = i64::from(self.video_resolution.width)
            * i64::from(self.script_resolution.height)
            == i64::from(self.video_resolution.height) * i64::from(self.script_resolution.width);
        if same_aspect {
            vec!["resample", "keep", "sizeOnly"]
        } else {
            vec!["resample", "keep", "stretch", "sizeOnly"]
        }
    }

    pub fn answer(
        &mut self,
        choice: &str,
        workspace: &Entity<WorkspaceEntity>,
        cx: &mut App,
    ) -> bool {
        if !self.visible {
            return false;
        }
        self.chosen = choice.to_owned();
        if choice == "keep" {
            self.visible = false;
            return true;
        }
        let Some(session_entity) = workspace.read(cx).active_session_entity() else {
            return false;
        };
        let from = self.script_resolution;
        let to = self.video_resolution;
        let (resample, stretch) = match choice {
            "resample" => (true, false),
            "stretch" => (true, true),
            "sizeOnly" => (false, false),
            _ => return false,
        };
        let edges = if stretch {
            Edges::default()
        } else {
            fitting_edges(from, to, false)
        };
        let ok = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let opts = ResampleOptions {
                    stretch,
                    edges,
                    ..ResampleOptions::default()
                };
                change_resolution(session, from, to, resample, opts).is_ok()
            })
        });
        if ok {
            self.visible = false;
        }
        ok
    }
}

/// Thin L3 coordinator publishing L0 `SubtitleComparison` results as read-only [`ComparisonSnapshot`]s
/// for L3 Grid / Comparison strip consumers.
#[derive(Default)]
pub struct ComparisonController {
    inner: SubtitleComparison,
}

impl ComparisonController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn inner(&self) -> &SubtitleComparison {
        &self.inner
    }

    pub fn inner_mut(&mut self) -> &mut SubtitleComparison {
        &mut self.inner
    }

    pub fn compare_workspace_tabs(
        &mut self,
        workspace: &WorkspaceEntity,
        first_id: DocumentId,
        second_id: DocumentId,
        compare_by: i32,
        cx: &App,
    ) -> Option<(ComparisonSnapshot, ComparisonSnapshot)> {
        let first_session = workspace.session(first_id, cx)?;
        let second_session = workspace.session(second_id, cx)?;
        let first_doc = ComparedDocument {
            document: first_session.document(),
            selected: first_session.selection().selected.clone(),
            translation_mode: false,
        };
        let second_doc = ComparedDocument {
            document: second_session.document(),
            selected: second_session.selection().selected.clone(),
            translation_mode: false,
        };
        self.inner
            .compare(first_id.0, second_id.0, &first_doc, &second_doc, compare_by);
        let snap1 = self
            .inner
            .snapshot_for(first_id.0, first_session.document(), false);
        let snap2 = self
            .inner
            .snapshot_for(second_id.0, second_session.document(), false);
        Some((snap1, snap2))
    }
}
