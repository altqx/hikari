use hikari_document::SubtitleDocument;
use hikari_hss::{BlockMeta, EffectBlock, EffectKind, HssBlock, HssDocument, HssId};
use hikari_hss_generate::{gradient_spec, write_gradient};
use hikari_hss_session::{HssBinding, HssEditError, add_block, edit_hss, release_sources};
use hikari_subtitle::{LineId, NativeFormat as _};
use hikari_visual_tools::{
    GradientRefusal, GradientSpec, KeptGradient, gradient_is_between_lines, gradient_shares_a_block,
};
use std::collections::HashMap;

fn as_gradient(block: &HssBlock) -> Option<&EffectBlock> {
    match block {
        HssBlock::Effect(effect) if effect.kind == EffectKind::Gradient => Some(effect),
        _ => None,
    }
}

fn is_gradient(block: &HssBlock) -> bool {
    as_gradient(block).is_some()
}

pub(crate) fn kept_gradients(
    document: &SubtitleDocument,
    lines: &[LineId],
) -> Vec<Option<KeptGradient>> {
    let none = || vec![None; lines.len()];
    let Some(binding) = HssBinding::of(document) else {
        return none();
    };
    let mut gradients = binding
        .hss()
        .blocks
        .iter()
        .filter_map(as_gradient)
        .peekable();
    if gradients.peek().is_none() {
        return none();
    }
    let shown: HashMap<HssId, LineId> = document
        .lines()
        .filter_map(|line| Some((binding.hss_id(line.id)?, line.id)))
        .collect();
    let mut kept = none();
    for effect in gradients {
        let from: Vec<LineId> = effect
            .sources
            .iter()
            .filter_map(|id| shown.get(id).copied())
            .collect();
        let places = lines.iter().zip(&mut kept);
        let empty: Vec<_> = places
            .filter(|(line, kept)| kept.is_none() && from.contains(line))
            .collect();
        if empty.is_empty() {
            continue;
        }
        let Ok(spec) = gradient_spec(effect) else {
            continue;
        };
        for (_, kept) in empty {
            *kept = Some(KeptGradient {
                spec: spec.clone(),
                lines: from.clone(),
            });
        }
    }
    kept
}

pub(crate) fn keep_gradient(
    document: &mut SubtitleDocument,
    lines: &[LineId],
    spec: &GradientSpec,
) -> Result<(), GradientRefusal> {
    let binding = HssBinding::of(document).ok_or(GradientRefusal::NotEditable)?;
    let sources = binding
        .source_ids(lines)
        .map_err(|_| GradientRefusal::NotEditable)?;
    if lines.is_empty() {
        return Err(GradientRefusal::NotEditable);
    }
    let is_locked = lines.iter().any(|&line| binding.lock_of(line).is_some());
    let is_other_block = binding.hss().blocks.iter().any(|block| {
        !matches!(block, HssBlock::Line(_)) && block.id().is_some_and(|id| sources.contains(id))
    });
    if is_locked || is_other_block || sources.len() != lines.len() {
        return Err(GradientRefusal::NotOwnLine);
    }
    let new_ids: Vec<HssId> = sources
        .iter()
        .map(|_| binding.new_block_id())
        .collect::<Result<_, _>>()
        .map_err(|_| GradientRefusal::NotEditable)?;
    let edit = |hss: &mut HssDocument| write_blocks(hss, &sources, new_ids, spec);
    edit_hss(document, edit).map_err(|error| match error {
        HssEditError::Edit(refusal) => refusal,
        _ => GradientRefusal::NotEditable,
    })
}

fn is_of_another_tool(block: &HssBlock, sources: &[HssId]) -> bool {
    let from = match block {
        HssBlock::Effect(effect) if effect.kind != EffectKind::Gradient => &effect.sources,
        HssBlock::Motion(motion) => &motion.sources,
        _ => return false,
    };
    from.iter().any(|id| sources.contains(id))
}

fn write_blocks(
    hss: &mut HssDocument,
    sources: &[HssId],
    new_ids: Vec<HssId>,
    spec: &GradientSpec,
) -> Result<(), GradientRefusal> {
    if hss
        .blocks
        .iter()
        .any(|block| is_of_another_tool(block, sources))
    {
        return Err(GradientRefusal::AnotherTool);
    }
    let mut old: Vec<EffectBlock> = hss
        .blocks
        .iter()
        .filter_map(as_gradient)
        .filter(|effect| effect.sources.iter().all(|id| sources.contains(id)))
        .cloned()
        .collect();
    let blends = |effect: &EffectBlock| {
        gradient_spec(effect).is_ok_and(|spec| gradient_is_between_lines(&spec))
    };
    let blending: Vec<HssId> = hss
        .blocks
        .iter()
        .filter_map(as_gradient)
        .filter(|effect| blends(effect))
        .map(|effect| effect.id.clone())
        .collect();
    let size = if gradient_shares_a_block(spec) {
        sources.len()
    } else {
        1
    };
    let groups = sources.chunks(size);
    let effects: Vec<EffectBlock> = groups
        .zip(new_ids)
        .map(|(group, id)| {
            let known = old
                .iter()
                .position(|effect| effect.sources == group)
                .or_else(|| old.iter().position(|e| e.sources.contains(&group[0])));
            let mut effect = known.map_or_else(
                || EffectBlock {
                    id,
                    kind: EffectKind::Gradient,
                    sources: Vec::new(),
                    seed: None,
                    items: Vec::new(),
                    meta: BlockMeta::default(),
                },
                |at| old.remove(at),
            );
            effect.sources = group.to_vec();
            write_gradient(&mut effect, spec);
            effect
        })
        .collect();

    let is_rewritten =
        |block: &HssBlock| effects.iter().any(|effect| block.id() == Some(&effect.id));
    release_sources(hss, sources, |block| {
        is_gradient(block) && !is_rewritten(block)
    });
    hss.blocks.retain(|block| {
        as_gradient(block).is_none_or(|effect| {
            let has_nothing_to_blend_with =
                effect.sources.len() == 1 && blending.contains(&effect.id);
            is_rewritten(block) || !has_nothing_to_blend_with
        })
    });
    for effect in effects {
        let place = hss
            .blocks
            .iter_mut()
            .find(|block| block.id() == Some(&effect.id));
        match place {
            Some(block) => *block = HssBlock::Effect(effect),
            None => add_block(hss, HssBlock::Effect(effect)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::controller::visual_tools;
    use gpui::{App, AppContext as _, Entity};
    use hikari_document::{Selection, SubtitleDocument};
    use hikari_hss_session::{HssBinding, open_hss};
    use hikari_settings::WindowId;
    use hikari_shell::{
        DocumentSessionEntity, MediaSessionEntity, MediaSessionHandle, WorkspaceEntity,
        WorkspaceHandle, install_shell_globals,
    };
    use hikari_visual_tools::{Family, Key, keys};

    const HEAD: &str =
        "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 640 360\n\n[style Default]\nfont: 40 Arial\n\n";
    const LINES: &str = "@aaaaaaaa 1 5\nstyle: Default\n> Sign\n\n@bbbbbbbb 1 5\nstyle: Default\n> Post\n";

    fn saved(session: &Entity<DocumentSessionEntity>, cx: &App) -> String {
        let document = session.read(cx).document();
        let binding = HssBinding::of(document).expect("an .hss");
        let save = binding.encode(document).expect("saves");
        String::from_utf8(save.bytes).expect("UTF-8")
    }

    fn effects(file: &str) -> Vec<String> {
        file.split("\n\n")
            .filter(|block| block.contains("[effect "))
            .map(|block| {
                let fields = block.lines().filter(|line| !line.starts_with("[effect "));
                fields.collect::<Vec<_>>().join("\n")
            })
            .collect()
    }

    fn with_open_file(
        file: String,
        check: impl FnOnce(Entity<DocumentSessionEntity>, &mut App) + 'static,
    ) {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                install_shell_globals(cx);
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace.clone()));
                let media = cx.new(|_| MediaSessionEntity::new());
                cx.set_global(MediaSessionHandle(media));
                crate::register(cx);
                let document = SubtitleDocument::new(open_hss(file.as_bytes(), None).document);
                let id = workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));
                let entity = workspace.read(cx).session_entity(id).expect("session");
                check(entity, cx);
            });
            Ok(())
        })
        .expect("headless test");
    }

    const ENTER: Key = Key {
        key: keys::RETURN,
        control: false,
        alt: false,
        auto_repeat: false,
        shift: false,
        release: false,
    };

    #[test]
    fn the_tool_writes_reopens_and_changes_its_block_one_undo_step_each() {
        with_open_file(format!("{HEAD}{LINES}"), |session, cx| {
            let before = saved(&session, cx);
            let lines: Vec<_> = session.read(cx).document().lines().map(|l| l.id).collect();
            session.update(cx, |s, cx| s.set_selection(Selection::single(lines[0]), cx));
            let tools = visual_tools(WindowId(0), cx);
            let by_char = |cx: &mut App| {
                tools.update(cx, |tools, cx| {
                    tools.select_family(Family::Gradient, cx);
                    tools.set_option("mode5", 0, cx);
                    assert!(tools.handle_key(&ENTER, cx));
                });
            };
            let accel = |cx: &mut App| {
                tools.update(cx, |tools, cx| {
                    let values = tools.values(cx);
                    values.into_iter().find(|v| v.name == "accel").map(|v| v.text)
                })
            };

            by_char(cx);
            let first = saved(&session, cx);
            let block = "source: aaaaaaaa\nmode: by-char\ntag: 1c &H00FFFFFF &H00000000";
            assert_eq!(effects(&first), [block]);
            assert_eq!(session.read(cx).document().lines().count(), 2);

            session.update(cx, |s, cx| s.set_selection(Selection::single(lines[1]), cx));
            assert_eq!(effects(&saved(&session, cx)).len(), 1);
            session.update(cx, |s, cx| s.set_selection(Selection::single(lines[0]), cx));
            let shown = accel(cx);
            tools.update(cx, |tools, cx| {
                tools.set_value("accel", "2", hikari_visual_tools::ValueEdit::Commit, cx);
                assert!(tools.handle_key(&ENTER, cx));
            });
            let changed = saved(&session, cx);
            assert_eq!(effects(&changed), [format!("{block}\naccel: 2")]);
            assert_ne!(accel(cx), shown);

            session.update(cx, |s, cx| s.undo(cx));
            assert_eq!(saved(&session, cx), first);
            assert_eq!(accel(cx), shown);
            session.update(cx, |s, cx| s.undo(cx));
            assert_eq!(saved(&session, cx), before);
        });
    }

    #[test]
    fn another_tools_line_is_refused_and_a_shared_block_is_split() {
        let motion = "\n[effect cccccccc] layers\nsource: aaaaaaaa\nglow: 2\n";
        with_open_file(format!("{HEAD}{LINES}{motion}"), |session, cx| {
            let before = saved(&session, cx);
            let line = session.read(cx).document().lines().next().expect("line").id;
            session.update(cx, |s, cx| s.set_selection(Selection::single(line), cx));
            visual_tools(WindowId(0), cx).update(cx, |tools, cx| {
                tools.select_family(Family::Gradient, cx);
                tools.set_option("mode5", 0, cx);
                tools.handle_key(&ENTER, cx);
            });
            assert_eq!(saved(&session, cx), before);
            assert!(!session.read(cx).session().can_undo());
        });

        let shared = "\n[effect cccccccc] gradient\n# opening\nsource: aaaaaaaa\nsource: bbbbbbbb\nmode: by-line\ntag: 1c &H00FFFFFF &H00000000\n";
        with_open_file(format!("{HEAD}{LINES}{shared}"), |session, cx| {
            let line = session.read(cx).document().lines().next().expect("line").id;
            session.update(cx, |s, cx| s.set_selection(Selection::single(line), cx));
            visual_tools(WindowId(0), cx).update(cx, |tools, cx| {
                tools.select_family(Family::Gradient, cx);
                tools.set_option("mode5", 0, cx);
                tools.handle_key(&ENTER, cx);
            });
            let file = saved(&session, cx);
            assert_eq!(effects(&file).len(), 2, "{file}");
            assert!(file.contains("[effect cccccccc] gradient"), "{file}");
            assert_eq!(file.matches("source: ").count(), 2, "{file}");
            assert_eq!(file.matches("mode: by-char").count(), 2, "{file}");
        });
    }
}
