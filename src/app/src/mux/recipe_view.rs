use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use hikari_shell::controls::FooterRole;
use hikari_shell::{
    FileDialogCallback, FileDialogRole, FileFilter, OpenFileRequest, SaveFileRequest,
};

use super::picks::FilePicks;
use super::recipe::{Chosen, Export, Exported, Part, import};
use super::window::{MuxWindow, Stage, dialogs};
use super::{on_own_thread, text};
use crate::lifecycle::dialog_window::{check_box, footer, plain_button, primary_button, tr};

impl Part {
    fn label(self) -> &'static str {
        match self {
            Self::Recipe => "matroska-mux-export-recipe-file",
            Self::Options => "matroska-mux-export-options-file",
            Self::Command => "matroska-mux-export-command-file",
        }
    }

    fn file_type(self) -> FileFilter {
        let (label, ending) = match self {
            Self::Recipe => ("matroska-mux-hss-files", "hss"),
            Self::Options => ("matroska-mux-json-files", "json"),
            Self::Command => ("matroska-mux-text-files", "txt"),
        };
        FileFilter::new(label, [ending])
    }
}

impl MuxWindow {
    pub(super) fn ask_what_to_export(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        self.stage = Stage::Exporting(Part::ALL.to_vec());
        cx.notify();
    }

    pub(super) fn export_button(&self, can_mux: bool, cx: &Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        plain_button(
            "mux-export-recipe",
            tr(cx, "matroska-mux-export-recipe"),
            can_mux,
            cx,
            move |_, _, cx| {
                let _ = weak.update(cx, Self::ask_what_to_export);
            },
        )
        .into_any_element()
    }

    pub(super) fn exported_buttons(
        &self,
        exported: &Exported,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let mut buttons = Vec::new();
        if let Some(file) = exported.files.first().cloned() {
            let show = primary_button(
                "mux-export-show",
                tr(cx, "matroska-mux-show-in-folder"),
                true,
                cx,
                move |_, _, cx| cx.reveal_path(&file),
            );
            buttons.push((FooterRole::Accept, show.into_any_element()));
        }
        if let Some(line) = exported.command_line.clone() {
            let copy = plain_button(
                "mux-copy-command",
                tr(cx, "matroska-mux-copy-command"),
                true,
                cx,
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(line.clone())),
            );
            buttons.push((FooterRole::Action, copy.into_any_element()));
        }
        let weak = cx.entity().downgrade();
        let back = plain_button(
            "mux-export-back",
            tr(cx, "matroska-mux-back"),
            true,
            cx,
            move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| this.escape(window, cx));
            },
        );
        buttons.push((FooterRole::Reject, back.into_any_element()));
        footer(buttons)
    }

    pub(super) fn export_form(&self, parts: &[Part], cx: &Context<Self>) -> Div {
        let rows = Part::ALL.map(|part| {
            let weak = cx.entity().downgrade();
            let label = tr(cx, part.label());
            check_box(part.ending(), parts.contains(&part), label, move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if let Stage::Exporting(parts) = &mut this.stage {
                        let was_ticked = parts.contains(&part);
                        let all = Part::ALL.into_iter();
                        let ticked = |other: &Part| {
                            if *other == part {
                                !was_ticked
                            } else {
                                parts.contains(other)
                            }
                        };
                        *parts = all.filter(ticked).collect();
                    }
                    cx.notify();
                });
            })
        });
        div().flex().flex_col().gap(px(10.0)).children(rows)
    }

    pub(super) fn choose_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Stage::Exporting(parts), Some(video)) = (&self.stage, &self.video) else {
            return;
        };
        let Some(first) = parts.first() else { return };
        let request = SaveFileRequest {
            role: FileDialogRole::Custom("muxRecipe"),
            prompt_ftl: Cow::Borrowed("matroska-mux-choose-export"),
            filters: vec![first.file_type()],
            suggested_name: Some(format!("{}.{}", self.script.stem(), first.ending())),
            default_extension: None,
            initial_dir: None,
        };
        let start = self.script.output_folder(&video.file);
        let prompt = tr(cx, &request.prompt_ftl);
        let done = self.on_picked(window, cx, |this, file, window, cx| {
            this.export(&file, window, cx);
        });
        if let Some(dialogs) = dialogs(cx) {
            dialogs.save_file(request, start, prompt, cx, done);
        }
    }

    fn export(&mut self, file: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let (Stage::Exporting(parts), Some(video), Some(tools)) =
            (&self.stage, &self.video, &self.tools)
        else {
            return;
        };
        let parts = parts.clone();
        let plan = self.current_plan(cx);
        let chosen = Chosen {
            plan: &plan,
            video,
            script: &self.script,
            fonts: &self.fonts_against_the_check(),
        };
        let export = Export::new(file, parts.clone(), chosen, &self.script, tools);
        let export = match export {
            Ok(export) => {
                let agreed = file.exists() && export.first_file().as_deref() == Some(file);
                let proof = self.font_proof(&plan, cx);
                export.replacing(agreed).proven_by(proof)
            }
            Err(problem) => {
                self.problem = Some(problem);
                return;
            }
        };
        self.problem = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.stage = Stage::WritingExport {
            cancel: Arc::clone(&cancel),
        };
        let exported = on_own_thread(move || export.write(&cancel));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(exported) = exported.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.stage = match exported {
                    Ok(exported) => Stage::Exported(exported),
                    Err(problem) => {
                        this.show_unless_cancelled(problem);
                        Stage::Exporting(parts)
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn import_button(&self, cx: &Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        plain_button(
            "mux-import-settings",
            tr(cx, "matroska-mux-import-settings"),
            self.may_import(),
            cx,
            move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let done = this.on_picked(window, cx, |this, file, window, cx| {
                        this.import_settings(file, window, cx);
                    });
                    choose_settings(done, cx);
                });
            },
        )
        .into_any_element()
    }

    /// Makes the choices of a MKVToolNix settings file the window's, over the ones of its file.
    pub(super) fn import_settings(
        &mut self,
        settings: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kept = self.picks.as_ref().map(|picks| picks.folder.clone());
        let folder = kept.unwrap_or_else(|| self.script.output_folder(&settings));
        let document = self.script.document.clone();
        self.problem = None;
        self.reading = Some(settings.clone());
        let place = folder.clone();
        let imported = on_own_thread(move || import(&settings, &place, document.as_deref()));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(imported) = imported.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.reading = None;
                match imported {
                    Ok(imported) => {
                        let picks = this
                            .picks
                            .get_or_insert_with(|| Box::new(FilePicks::none_in(&folder)));
                        picks.imported = imported.picks;
                        this.not_imported = imported.not_imported;
                        let shown = this.video.as_ref().map(|video| video.file.clone());
                        match imported.video.or(shown) {
                            Some(video) => this.read_video(video, window, cx),
                            None => this.show_the_video_step(),
                        }
                    }
                    Err(problem) => this.problem = Some(problem),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// The files that were written, for a headline that names their folder.
pub(super) fn exported_lines(exported: &Exported, cx: &App) -> Vec<SharedString> {
    let names = exported.files.iter().filter_map(|file| file.file_name());
    names
        .map(|name| name.to_string_lossy().into_owned().into())
        .chain(text::whole_fonts(&exported.whole_fonts, cx))
        .collect()
}

pub(super) fn choose_settings(done: FileDialogCallback, cx: &mut App) {
    let request = OpenFileRequest {
        role: FileDialogRole::Custom("mkvToolNixSettings"),
        prompt_ftl: Cow::Borrowed("matroska-mux-choose-settings"),
        filters: vec![FileFilter::new("matroska-mux-mtxcfg-files", ["mtxcfg"])],
        multiple: false,
        initial_dir: None,
    };
    let prompt = tr(cx, &request.prompt_ftl);
    if let Some(dialogs) = dialogs(cx) {
        dialogs.open_files(request, PathBuf::new(), prompt, cx, done);
    }
}
