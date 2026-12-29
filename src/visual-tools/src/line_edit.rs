use std::cell::Cell;

use hikari_subtitle::{Line, LineId};

use crate::script::{edits_translation, end_ms, line_text, start_ms};
use crate::tools::{ToolNotice, VisualHost, VisualTool, family_info};
use crate::transform::{Context, TagFind, calc_move_pos, several_lines};
use crate::view::{PointF, VideoView};

#[derive(Clone, Debug)]
pub(crate) struct LineEdit {
    pub(crate) from: Cell<PointF>,
    pub(crate) to: Cell<PointF>,
    pub(crate) move_values: Cell<[f64; 7]>,
    oldtime: Cell<i32>,
    pub(crate) start: i32,
    pub(crate) end: i32,
    pub(crate) replace_tags_in_cursor_position: bool,
    pub(crate) current_line_text: String,
    pub(crate) find: TagFind,
    editor_text: String,
    editor_is_translation: bool,
    editing: Option<LineId>,
}

impl Default for LineEdit {
    fn default() -> Self {
        Self {
            from: Cell::default(),
            to: Cell::default(),
            move_values: Cell::default(),
            oldtime: Cell::default(),
            start: 0,
            end: 0,
            replace_tags_in_cursor_position: true,
            current_line_text: String::new(),
            find: TagFind::default(),
            editor_text: String::new(),
            editor_is_translation: false,
            editing: None,
        }
    }
}

impl LineEdit {
    pub(crate) fn reload(&mut self, host: &dyn VisualHost) {
        let ctx = Context::from_host(host, true);
        if let Some(ref active) = ctx.active {
            self.start = start_ms(active);
            self.end = end_ms(active);
        }
        self.current_line_text = ctx.editor_text;
        self.find
            .set_several_lines(several_lines(&host.batch_targets(), host.active_line()));
        let (sel_from, sel_to) = host.editor_selection();
        self.find.set_selection(sel_from as isize, sel_to as isize);
    }

    pub(crate) fn moved_position(&self, host: &dyn VisualHost) -> Option<PointF> {
        let time = host.video_time_ms() as i32;
        let mut mv = self.move_values.get();
        if time == self.oldtime.replace(time) || mv[6] <= 3.0 {
            return None;
        }
        let ctx = Context::from_host(host, true);
        let position = calc_move_pos(&ctx, &mut mv, self.start, self.end);
        self.move_values.set(mv);
        Some(position)
    }

    pub(crate) fn follow_move(
        &self,
        host: &dyn VisualHost,
        view: &VideoView,
        origin: &Cell<PointF>,
    ) {
        let Some(position) = self.moved_position(host) else {
            return;
        };
        let origin_follows = origin.get() == self.from.get();
        let from = view.script_to_view(position);
        self.from.set(from);
        if origin_follows {
            origin.set(from);
        }
        self.to.set(origin.get());
    }
}

pub(crate) trait LineEditTool: VisualTool {
    fn line_edit(&mut self) -> &mut LineEdit;

    fn change_visual_line(
        &mut self,
        text: &mut String,
        dial: &Line,
        ctx: &Context<'_>,
        log: &mut dyn FnMut(ToolNotice),
    );

    fn change_visual_editor(&mut self, text: &mut String) -> (isize, isize);

    fn begin_edit(&mut self, host: &mut dyn VisualHost) -> bool {
        if host.gesture().is_some() {
            return true;
        }
        let targets = host.batch_targets();
        if targets.is_empty() {
            return false;
        }
        let history = family_info(self.family()).history.to_owned();
        if host.begin_gesture(targets.clone(), history).is_err() {
            return false;
        }
        let several = several_lines(&targets, host.active_line());
        let edit = self.line_edit();
        edit.find.set_several_lines(several);
        edit.editing = None;
        if !several {
            let ctx = Context::from_host(host, true);
            edit.editing = Some(targets[0]);
            edit.editor_text = ctx.editor_text;
            edit.editor_is_translation = ctx.editor_is_translation;
            let (sel_from, sel_to) = host.editor_selection();
            edit.find.set_selection(sel_from as isize, sel_to as isize);
        }
        true
    }

    fn finish_edit(&mut self, host: &mut dyn VisualHost) -> bool {
        if let Some(g) = host.gesture()
            && !g.changes_any_line()
        {
            host.cancel_gesture();
        }
        let committed = host.gesture().is_none() || host.commit_gesture().is_ok();
        self.line_edit().editing = None;
        if !committed {
            self.reset(host);
        }
        committed
    }

    fn set_visual(&mut self, dummy: bool, host: &mut dyn VisualHost) {
        if host.gesture().is_none() {
            return;
        }
        let editing = self.line_edit().editing;
        if editing.is_none() {
            let mut updates = Vec::new();
            let mut notices = Vec::new();
            {
                let ctx = Context::from_host(host, true);
                let g = host.gesture().unwrap();
                let targets = g.targets().to_vec();
                let mut log = |n: ToolNotice| notices.push(n);
                for id in targets {
                    let Some(line) = g.before(id) else {
                        continue;
                    };
                    let mut txt = line_text(ctx.document, line);
                    self.change_visual_line(&mut txt, line, &ctx, &mut log);
                    let tl = edits_translation(ctx.document, line);
                    updates.push((id, txt.into_bytes(), tl));
                }
            }
            for n in notices {
                host.log(n);
            }
            if let Some(g) = host.gesture_mut() {
                for (id, bytes, tl) in updates {
                    g.stage(id, bytes, tl);
                }
            }
            if !dummy {
                let _ = self.finish_edit(host);
            }
        } else if dummy {
            let edit = self.line_edit();
            let mut txt = if edit.replace_tags_in_cursor_position {
                edit.editor_text.clone()
            } else {
                edit.current_line_text.clone()
            };
            let pos = self.change_visual_editor(&mut txt);
            let edit = self.line_edit();
            edit.editor_text = txt.clone();
            edit.find.set_selection(pos.0, pos.0);
            let tl = edit.editor_is_translation;
            if let (Some(id), Some(g)) = (editing, host.gesture_mut()) {
                g.stage(id, txt.into_bytes(), tl);
            }
        } else {
            let edit = self.line_edit();
            let written = edit.editor_text.clone();
            let (sel_from, sel_to) = edit.find.selection();
            if self.finish_edit(host) {
                let edit = self.line_edit();
                edit.current_line_text = written;
                edit.find.set_selection(sel_from, sel_to);
                host.set_editor_selection(sel_from.max(0) as usize, sel_to.max(0) as usize);
            }
        }
        host.tool_changed();
    }
}
