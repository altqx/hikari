use hikari_visual_tools::{
    Renamed, ShapeNameCheck, ShapePreset, ShapesEdition, ShapesStep, default_shape_presets,
};

// parity: ShapesEdition.EachChangeIsKeptAndUndoneInSteps
#[test]
fn each_change_is_kept_and_undone_in_steps() {
    let mut e = ShapesEdition::new(default_shape_presets(), 2);
    assert_eq!(e.set_name("r", None), ShapeNameCheck::Ok);
    assert_eq!(e.set_name("ro", None), ShapeNameCheck::Ok);
    assert_eq!(e.set_name("round", None), ShapeNameCheck::Ok);
    assert_eq!(e.presets()[2].name, "round");
    assert_eq!(e.undo_step(), ShapesStep::Rename as i32);
    e.end_typing();
    assert!(e.set_shape("m 0 0 l 10 0\n10 10"));
    assert_eq!(e.current().shape, "m 0 0 l 10 0 10 10");
    e.set_mode(ShapePreset::ONLY_SCALE_X);
    assert_eq!(e.current().mode, ShapePreset::ONLY_SCALE_X);
    assert_eq!(e.undo_step(), ShapesStep::ChangeScaling as i32);

    assert!(e.undo());
    assert_eq!(e.current().mode, ShapePreset::BOTH_SCALE_X);
    assert_eq!(e.redo_step(), ShapesStep::ChangeScaling as i32);
    assert!(e.undo());
    assert_eq!(e.current().shape, default_shape_presets()[2].shape);
    assert!(e.undo());
    assert_eq!(e.current().name, "rounded square 1");
    assert!(!e.can_undo());
    assert!(e.redo());
    assert_eq!(e.current().name, "round");
    e.set_mode(ShapePreset::SEPARATE_SCALE_XY);
    assert!(!e.can_redo());
    e.select(0);
    assert_eq!(e.set_name("square", None), ShapeNameCheck::Ok);
    assert!(e.undo());
    assert_eq!(e.presets()[0].name, "rectangle");
    assert_eq!(e.presets()[2].name, "round");
}

// parity: ShapesEdition.RenamesFollowUndoRedoAndUndoAll
#[test]
fn renames_follow_undo_redo_and_undo_all() {
    let through = |mut name: String, renames: &[Renamed]| -> String {
        for r in renames {
            if name == r.from {
                name = r.to.clone();
            }
        }
        name
    };
    let opened = default_shape_presets();
    let mut e = ShapesEdition::new(opened.clone(), 3);
    e.replace_named("Circle");
    assert_eq!(through(opened[3].name.clone(), e.renamed()), "Circle");
    assert!(e.undo());
    assert_eq!(through("Circle".to_owned(), e.renamed()), opened[3].name);
    assert!(e.redo());
    assert_eq!(through(opened[3].name.clone(), e.renamed()), "Circle");
    assert!(e.set_shape("m 0 0 l 9 9"));
    assert!(e.renamed().is_empty());
    assert!(e.undo_all());
    assert_eq!(through("Circle".to_owned(), e.renamed()), opened[3].name);
    assert!(e.undo());
    e.select(1);
    let before = e.current().name.clone();
    assert_eq!(e.set_name("r", None), ShapeNameCheck::Ok);
    assert_eq!(e.set_name("ring", None), ShapeNameCheck::Ok);
    assert_eq!(through("r".to_owned(), e.renamed()), "ring");
    assert!(e.undo());
    assert_eq!(through("ring".to_owned(), e.renamed()), before);
    assert!(e.remove());
    assert!(e.renamed().is_empty());
    let mut same = ShapesEdition::new(opened.clone(), 3);
    same.replace_named("Circle");
    assert!(same.undo());
    let revision = same.revision();
    same.restore_defaults(opened.clone());
    assert_eq!(same.revision(), revision);
    same.select((opened.len() as i32) - 1);
    assert!(same.remove());
    assert_eq!(same.selection(), (opened.len() as i32) - 2);
}

// parity: ShapesEdition.RedoBringsBackTheStepsOwnSelection
#[test]
fn redo_brings_back_the_steps_own_selection() {
    let mut e = ShapesEdition::new(default_shape_presets(), 2);
    e.duplicate();
    assert_eq!(e.selection(), 3);
    e.select(0);
    assert!(e.undo());
    assert_eq!(e.selection(), 2);
    e.select(4);
    assert!(e.redo());
    assert_eq!(e.selection(), 3);
    assert_eq!(e.current().name, "rounded square copy");
    e.select(1);
    assert!(e.undo());
    assert_eq!(e.selection(), 2);
}
