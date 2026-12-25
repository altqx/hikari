//! Editing a style that comes from an included `.hss` file.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use gpui::{App, Context, Entity, Window};
use hikari_document::{Command, DocumentId, DocumentSession, SubtitleDocument, atomic_write};
use hikari_hss_session::{
    ChangedIncludes, FsIncludeResolver, HssBinding, IncludeSource, NameOnDisk, open_hss_file,
};
use hikari_i18n::FluentValue;
use hikari_shell::{
    DialogButton, DialogButtonLook, DialogButtonRole, DialogSpec, DocumentSessionEntity,
    NoticeSeverity, WorkspaceEntity,
};
use hikari_subtitle::{Line, SavePlace, SharedLine};
use hikari_tools::style_manager::{
    StyleEdit, commit_style, compare_styles, document_styles, set_document_styles,
};
use hikari_workspace::nearest_project_root;

use crate::style_catalogue_actions::ListsKey;
use crate::style_direction::choose_direction;
use crate::style_manager_panel::StyleManagerView;
use crate::style_manager_window::{StyleStep, text};
use crate::style_row::included_file_label;

pub(crate) struct PendingIncludedEdit {
    pub(crate) rel_path: String,
    pub(crate) after: AfterIncludedEdit,
}

pub(crate) enum AfterIncludedEdit {
    Stay,
    Close,
    Step(StyleStep, ListsKey),
}

fn resolve_included_file(hss_path: &Path, rel_path: &str) -> Option<PathBuf> {
    let folder = hss_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let canon_folder = fs::canonicalize(folder).ok()?;
    let project = nearest_project_root(hss_path)
        .and_then(|root| fs::canonicalize(root).ok())
        .filter(|root| canon_folder.starts_with(root));
    let root = project.unwrap_or(canon_folder);
    let target = fs::canonicalize(folder.join(rel_path)).ok()?;
    if !target.starts_with(&root) || !fs::metadata(&target).ok()?.is_file() {
        return None;
    }
    Some(target)
}

fn refresh_open_includes(workspace: &Entity<WorkspaceEntity>, cx: &mut App) {
    let open: Vec<(DocumentId, PathBuf, Entity<DocumentSessionEntity>)> = {
        let ws = workspace.read(cx);
        ws.open_documents()
            .iter()
            .filter_map(|&id| {
                let path = ws.destination(id)?.to_path_buf();
                let session = ws.session_entity(id)?;
                Some((id, path, session))
            })
            .collect()
    };
    for (_, path, session) in open {
        let document = session.read(cx).document().clone();
        let Some(expected) = HssBinding::of(&document)
            .filter(|binding| {
                !binding.hss().is_read_only() && !binding.hss().header.includes.is_empty()
            })
            .map(|binding| binding.hss().header.includes.clone())
        else {
            continue;
        };
        let folder = path.parent().unwrap_or(Path::new(""));
        let root_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let resolver = FsIncludeResolver::new(&path, nearest_project_root(&path).as_deref());
        let source = IncludeSource {
            root_path: &root_name,
            resolver: &resolver,
            unsaved: false,
            folder: Some(folder),
        };
        let Some(changed) = ChangedIncludes::read(&document, |_| {}, &source)
            .filter(|changed| changed.differs(&document))
        else {
            continue;
        };
        session.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                session.amend_documents(|doc| {
                    let same = HssBinding::of(doc).is_some_and(|binding| {
                        binding.hss().header.includes == expected && changed.differs(doc)
                    });
                    same && changed.clone().apply(doc)
                })
            })
        });
    }
}

impl StyleManagerView {
    /// The relative path of the included file providing all currently edited style(s), when none are overridden here.
    pub(crate) fn included_style_source(&self, cx: &App) -> Option<String> {
        if self.editor.in_store || self.editor.original.is_none() {
            return None;
        }
        let session_entity = self.active_session(cx)?;
        let session = session_entity.read(cx).session();
        let document = session.document();
        let binding = HssBinding::of(document)?;
        let names: Vec<Vec<u8>> = if self.edits_several() {
            let styles = document_styles(session)?;
            self.selected_rows(false)
                .iter()
                .filter_map(|&row| Some(styles.get(row)?.name.clone()))
                .collect()
        } else {
            vec![self.editor.original.as_ref()?.name.clone()]
        };
        let mut files = names
            .iter()
            .map(|name| binding.included_style_file(document, name));
        let first = files.next()??;
        files
            .all(|other| other == Some(first))
            .then(|| first.to_owned())
    }

    pub(crate) fn ask_if_included(
        &mut self,
        after: AfterIncludedEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.dirty() || self.name_problem(cx).is_some() || self.ui.pending_included.is_some() {
            return false;
        }
        let Some(rel_path) = self.included_style_source(cx) else {
            return false;
        };
        if let Some(messages) = self.ui.messages.clone() {
            let question = self.included_question(&rel_path, window, cx);
            messages.update(cx, |messages, cx| messages.open(question, cx));
        }
        self.ui.pending_included = Some(PendingIncludedEdit { rel_path, after });
        cx.notify();
        true
    }

    fn included_question(
        &self,
        rel_path: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> DialogSpec {
        let display = included_file_label(rel_path);
        let file = FluentValue::from(display);
        let message = self
            .tf(
                "styles-change-included-style",
                &[("file", file.clone())],
                cx,
            )
            .to_string();
        let in_file = self.tf("styles-in-included-file", &[("file", file)], cx);
        let button = |id: &'static str, label: &'static str, role| DialogButton {
            id: id.into(),
            label_ftl: label.into(),
            role,
        };
        let buttons = vec![
            button(
                "only-here",
                "styles-only-in-this-file",
                DialogButtonRole::Primary,
            ),
            button(
                "in-included",
                "styles-in-included-file",
                DialogButtonRole::Secondary,
            ),
            button("cancel", "styles-cancel", DialogButtonRole::Cancel),
        ];
        let view = cx.entity().downgrade();
        let host = window.window_handle();
        DialogSpec::new("styleIncludedEdit", "styles-edit-style-c247fa55")
            .message(message)
            .severity(NoticeSeverity::Question)
            .buttons(buttons)
            .button_state(move |id, _| {
                (id == "in-included").then(|| DialogButtonLook {
                    label: Some(in_file.clone()),
                    enabled: true,
                })
            })
            .default_button("only-here")
            .on_close(move |answer, cx| {
                let answer = answer.map(str::to_owned);
                cx.defer(move |cx| {
                    let _ = host.update(cx, |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.answer_included(answer.as_deref(), window, cx);
                        })
                    });
                });
            })
    }

    /// `answer` is `"only-here"`, `"in-included"`, or anything else to cancel.
    pub fn answer_included(
        &mut self,
        answer: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.ui.pending_included.take() else {
            return;
        };
        let applied = match answer {
            Some("only-here") => self.apply_edit(window, cx),
            Some("in-included") => self.apply_edit_in_included(&pending.rel_path, window, cx),
            _ => return,
        };
        if !applied {
            return;
        }
        match pending.after {
            AfterIncludedEdit::Stay => {}
            AfterIncludedEdit::Close => window.remove_window(),
            AfterIncludedEdit::Step(step, since) => {
                let names_old_rows =
                    step != StyleStep::FollowDocument && self.lists_key(cx) != since;
                if !names_old_rows {
                    self.take_step(step, window, cx);
                }
                self.follow_active_document(window, cx);
            }
        }
    }

    fn apply_edit_in_included(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let display = included_file_label(rel_path);
        let file_arg = [("file", FluentValue::from(display))];
        let not_editable = self
            .tf("styles-included-file-not-editable", &file_arg, cx)
            .to_string();
        let Some(session_entity) = self.active_session(cx) else {
            self.ui.problem = Some(not_editable);
            cx.notify();
            return false;
        };
        let doc_path = {
            let ws = self.workspace.read(cx);
            let id = self.document.or_else(|| ws.active_document());
            id.and_then(|id| ws.destination(id).map(Path::to_path_buf))
        };
        let Some(target_path) = doc_path
            .as_deref()
            .and_then(|doc_path| resolve_included_file(doc_path, rel_path))
        else {
            self.ui.problem = Some(not_editable);
            cx.notify();
            return false;
        };
        let open_tab: Option<(DocumentId, Entity<DocumentSessionEntity>)> = {
            let ws = self.workspace.read(cx);
            ws.open_documents().iter().find_map(|&id| {
                let dest = ws.destination(id)?;
                let same = fs::canonicalize(dest).ok().as_deref() == Some(target_path.as_path());
                same.then(|| ws.session_entity(id).map(|ent| (id, ent)))
                    .flatten()
            })
        };
        if let Some((_, ref tab_session)) = open_tab {
            let session = tab_session.read(cx).session();
            if session.is_dirty() {
                self.ui.problem = Some(
                    self.tf("styles-included-file-has-unsaved-changes", &file_arg, cx)
                        .to_string(),
                );
                cx.notify();
                return false;
            }
            if session.is_read_only() {
                self.ui.problem = Some(not_editable);
                cx.notify();
                return false;
            }
        }

        let Ok(bytes) = fs::read(&target_path) else {
            self.ui.problem = Some(not_editable);
            cx.notify();
            return false;
        };
        let project = nearest_project_root(&target_path);
        let loaded = open_hss_file(&bytes, &target_path, project.as_deref());
        let mut inc_session = DocumentSession::new(SubtitleDocument::new(loaded.document), false);
        if inc_session.is_read_only() {
            self.ui.problem = Some(not_editable);
            cx.notify();
            return false;
        }

        let values = self.editor.draft.clone();
        let old_name = self
            .editor
            .original
            .as_ref()
            .map(|o| o.name.clone())
            .unwrap_or_default();
        let fields = self.editor.original.as_ref().map_or(u32::MAX, |orig| {
            compare_styles(orig, &values) | self.editor.opened_mixed & !self.editor.mixed
        });
        let selected_names: Vec<Vec<u8>> = if self.edits_several() {
            let current = document_styles(session_entity.read(cx).session()).unwrap_or_default();
            self.selected_rows(false)
                .iter()
                .filter_map(|&row| Some(current.get(row)?.name.clone()))
                .collect()
        } else {
            Vec::new()
        };

        let mut inc_styles = document_styles(&inc_session).unwrap_or_default();
        let old_len = inc_styles.len();
        let (inc_row, inc_selected) = if selected_names.is_empty() {
            let Some(row) = inc_styles.iter().position(|s| s.name == old_name) else {
                self.ui.problem = Some(not_editable);
                cx.notify();
                return false;
            };
            (Some(row), Vec::new())
        } else {
            let rows: Option<Vec<usize>> = selected_names
                .iter()
                .map(|name| inc_styles.iter().position(|s| s.name == *name))
                .collect();
            let Some(rows) = rows else {
                self.ui.problem = Some(not_editable);
                cx.notify();
                return false;
            };
            (None, rows)
        };
        let inc_edit = StyleEdit {
            row: inc_row,
            style: values.clone(),
            old_name: old_name.clone(),
            selected: inc_selected.clone(),
            fields,
        };
        if let Err(dup) = commit_style(&mut inc_styles, &inc_edit) {
            self.ui.problem = Some(
                self.tf(
                    "styles-style-named-already-exists",
                    &[("arg1", FluentValue::from(text(&dup)))],
                    cx,
                )
                .to_string(),
            );
            cx.notify();
            return false;
        }
        let mut origin: Vec<Option<usize>> = (0..old_len).map(Some).collect();
        while origin.len() < inc_styles.len() {
            origin.push(None);
        }
        let rename = if self.ui.rename_lines
            && selected_names.is_empty()
            && !old_name.is_empty()
            && old_name != values.name
        {
            Some((old_name, values.name.clone()))
        } else {
            None
        };
        let named: Vec<Vec<u8>> = match inc_selected.as_slice() {
            [] => vec![values.name.clone()],
            rows => rows
                .iter()
                .filter_map(|&row| Some(inc_styles.get(row)?.name.clone()))
                .collect(),
        };
        let direction = self.editor.direction;
        let applied =
            set_document_styles(&mut inc_session, &inc_styles, &origin, rename.clone(), None)
                .is_ok()
                && match direction {
                    Some(chosen) => choose_direction(&mut inc_session, &named, chosen),
                    None => true,
                };
        if !applied {
            self.ui.problem = Some(not_editable);
            cx.notify();
            return false;
        }
        let place = SavePlace {
            file: &target_path,
            ..SavePlace::default()
        };
        let save = HssBinding::of(inc_session.document()).and_then(|binding| {
            binding
                .encode_at(inc_session.document(), place, &|_, _| NameOnDisk::Free)
                .ok()
        });
        let Some(save) = save else {
            self.ui.problem = Some(not_editable);
            cx.notify();
            return false;
        };
        if atomic_write(&target_path, &save.bytes, Some(&target_path)).is_err() {
            self.ui.problem = Some(not_editable);
            cx.notify();
            return false;
        }

        if let Some((tab_id, tab_session)) = open_tab {
            let reloaded = open_hss_file(&save.bytes, &target_path, project.as_deref());
            self.workspace
                .update(cx, |ws, _| ws.set_known_bytes(tab_id, save.bytes.clone()));
            tab_session.update(cx, |ent, cx| {
                ent.update_session(cx, |session| {
                    session.amend_documents(|doc| {
                        *doc = SubtitleDocument::new(reloaded.document.clone());
                        true
                    })
                })
            });
        }
        refresh_open_includes(&self.workspace, cx);
        if let Some((from, to)) = rename {
            session_entity.update(cx, |ent, cx| {
                ent.update_session(cx, |session| {
                    let rev = session.revision();
                    let _ = session.run_on_unlocked(Command::new(
                        "Style editing",
                        rev,
                        BTreeSet::new(),
                        false,
                        move |doc| {
                            doc.update_lines(|line| {
                                if line.style != from {
                                    return None;
                                }
                                let mut next = Line::clone(line);
                                next.style = to.as_slice().into();
                                Some(SharedLine::new(next))
                            }) > 0
                        },
                    ));
                })
            });
        }

        self.editor.direction = None;
        self.see_document(cx);
        let refreshed = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let rows: Vec<usize> = named
            .iter()
            .filter_map(|name| refreshed.iter().position(|s| s.name == *name))
            .collect();
        self.choose_rows(false, rows, window, cx);
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_document::StagedOpen;
    use hikari_settings::Defaults;
    use hikari_shell::{I18nEntity, SettingsEntity, WorkspaceEntity, install_shell_globals};

    use super::*;

    const OP: &str = "HikariSub Source 1\n\n[style Song]\nfont: 40 Arial\n\n\
        @bbbbbbbb 0:01.000 0:02.000\nstyle: Song\n> La\n";
    const INC: &str = "HikariSub Source 1\ninclude: songs/op.hss\n\n[style Default]\nfont: 30 Arial\n\n\
        @aaaaaaaa 0:03.000 0:04.000\nstyle: Song\n> Mine\n";

    #[gpui::test]
    fn included_style_shows_its_file_and_asks_whether_to_edit_shared_or_local(
        cx: &mut TestAppContext,
    ) {
        let dir = std::env::temp_dir().join(format!("hk-inc-style-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("songs")).unwrap();
        let op_path = dir.join("songs/op.hss");
        let inc_path = dir.join("inc.hss");
        fs::write(&op_path, OP).unwrap();
        fs::write(&inc_path, INC).unwrap();

        let (workspace, settings, i18n) = cx.update(|cx| {
            install_shell_globals(cx);
            let workspace = cx.new(|_| WorkspaceEntity::new());
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            (workspace, settings, i18n)
        });
        let cx = cx.add_empty_window();
        cx.update(|window, cx| {
            let open = |path: &Path, cx: &mut App| {
                let bytes = fs::read(path).unwrap();
                let loaded = open_hss_file(&bytes, path, None);
                let staged = StagedOpen {
                    path: path.to_path_buf(),
                    loaded,
                    file_bytes: bytes,
                    replaces: None,
                };
                workspace
                    .update(cx, |ws, cx| ws.activate_staged(staged, cx))
                    .unwrap()
            };
            let inc_id = open(&inc_path, cx);
            let view = cx.new(|cx| {
                StyleManagerView::new(
                    dir.join("catalogues"),
                    workspace.clone(),
                    settings.clone(),
                    i18n.clone(),
                    cx,
                )
            });

            let rows = view.update(cx, |view, cx| view.document_rows(cx)).unwrap();
            let song_row = rows.iter().position(|r| r.style.name == b"Song").unwrap();
            let def_row = rows
                .iter()
                .position(|r| r.style.name == b"Default")
                .unwrap();
            assert_eq!(rows[song_row].included_from.as_deref(), Some("op.hss"));
            assert_eq!(rows[def_row].included_from, None);

            view.update(cx, |view, cx| {
                view.begin_edit(false, song_row, cx).unwrap();
                view.editor_mut().draft.bold = true;
                view.commit(false, window, cx);
                assert!(view.ui.pending_included.is_some());
                view.answer_included(Some("in-included"), window, cx);
            });
            assert!(fs::read_to_string(&op_path).unwrap().contains("bold"));
            assert!(!workspace.read(cx).session(inc_id, cx).unwrap().is_dirty());
            let rows = view.update(cx, |view, cx| view.document_rows(cx)).unwrap();
            let song = rows.iter().find(|r| r.style.name == b"Song").unwrap();
            assert_eq!(song.included_from.as_deref(), Some("op.hss"));
            assert!(song.style.bold);

            let op_id = open(&op_path, cx);
            let op_ent = workspace.read(cx).session_entity(op_id).unwrap();
            op_ent.update(cx, |ent, cx| {
                ent.update_session(cx, |s| s.mark_unsaved());
            });
            workspace.update(cx, |ws, cx| {
                let _ = ws.set_active(inc_id, cx);
            });
            let song_row = rows.iter().position(|r| r.style.name == b"Song").unwrap();
            view.update(cx, |view, cx| {
                view.begin_edit(false, song_row, cx).unwrap();
                view.editor_mut().draft.italic = true;
                view.commit(false, window, cx);
                view.answer_included(Some("in-included"), window, cx);
                assert!(view.ui.problem.is_some());
                view.ui.problem = None;
                view.commit(false, window, cx);
                view.answer_included(Some("only-here"), window, cx);
            });
            assert!(!fs::read_to_string(&op_path).unwrap().contains("italic"));
            assert!(workspace.read(cx).session(inc_id, cx).unwrap().is_dirty());
            let rows = view.update(cx, |view, cx| view.document_rows(cx)).unwrap();
            let song = rows.iter().find(|r| r.style.name == b"Song").unwrap();
            assert_eq!(song.included_from, None);
            assert!(song.style.italic);

            view.update(cx, |view, cx| {
                view.editor_mut().draft.underline = true;
                view.commit(false, window, cx);
                assert!(view.ui.pending_included.is_none());
            });
        });
        let _ = fs::remove_dir_all(&dir);
    }
}
