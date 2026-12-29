use hikari_workspace::explorer::{
    ExplorerFilter, ExplorerGroup, FileKind, classify, file_shown, folder_shown, glob_matches,
    group_by_name, natural_less, opens_as_media,
};

fn names_of<'a>(names: &[&'a str], group: &ExplorerGroup) -> Vec<&'a str> {
    let mut out = vec![names[group.lead]];
    for &i in &group.members {
        out.push(names[i]);
    }
    out
}

#[test]
fn classifies_the_file_types_hikari_sub_uses() {
    assert_eq!(classify("ep01.ass"), FileKind::Subtitles);
    assert_eq!(classify("EP01.SRT"), FileKind::Subtitles);
    assert_eq!(classify("notes.txt"), FileKind::Subtitles);
    assert_eq!(classify("ep01.mkv"), FileKind::Video);
    assert_eq!(classify("ep01.MOV"), FileKind::Video);
    assert_eq!(classify("ep01.y4m"), FileKind::Video);
    assert_eq!(classify("ep01.flac"), FileKind::Audio);
    assert_eq!(classify("ep01_keyframes.txt"), FileKind::Keyframes);
    assert_eq!(classify("x264.stats"), FileKind::Keyframes);
    assert_eq!(classify("ep01_timecodes.txt"), FileKind::Timecodes);
    assert_eq!(classify("ep01_tc.txt"), FileKind::Timecodes);
    assert_eq!(classify("Chapters.xml"), FileKind::Chapters);
    assert_eq!(classify("Font.OTF"), FileKind::Fonts);
    assert_eq!(classify("readme.md"), FileKind::Other);
    assert_eq!(classify("ep01.lwi"), FileKind::Other);
    assert_eq!(classify("Makefile"), FileKind::Other);
    assert!(opens_as_media(FileKind::Audio));
    assert!(opens_as_media(FileKind::Keyframes));
    assert!(!opens_as_media(FileKind::Subtitles));
    assert!(!opens_as_media(FileKind::Fonts));
}

#[test]
fn natural_order_reads_numbers_and_ignores_case() {
    assert!(natural_less("ep2.ass", "ep10.ass"));
    assert!(!natural_less("ep10.ass", "ep2.ass"));
    assert!(natural_less("ep01.ass", "EP01.mkv"));
    assert!(natural_less("Ep01.ass", "ep02.ass"));
    assert!(natural_less("ep01.mkv", "ep01_keyframes.txt"));
    assert!(natural_less("ep", "ep01"));
    assert_ne!(
        natural_less("ep1.ass", "ep01.ass"),
        natural_less("ep01.ass", "ep1.ass")
    );
    assert!(!natural_less("a.ass", "a.ass"));
}

#[test]
fn globs_match_names_and_paths() {
    assert!(glob_matches("*.lwi", "ep01.mkv.lwi"));
    assert!(glob_matches("*.LWI", "ep01.lwi"));
    assert!(!glob_matches("*.lwi", "ep01.lwi.bak"));
    assert!(glob_matches("ep0?.ass", "ep01.ass"));
    assert!(!glob_matches("ep0?.ass", "ep010.ass"));
    assert!(glob_matches("ep0[1-3].ass", "ep02.ass"));
    assert!(!glob_matches("ep0[!1-3].ass", "ep02.ass"));
    assert!(glob_matches("ep?.ass", "epあ.ass"));
    assert!(!glob_matches("ep??.ass", "epé.ass"));
    assert!(glob_matches("ep[あé].ass", "epé.ass"));
    assert!(!glob_matches("ep[!あ].ass", "epあ.ass"));
    assert!(glob_matches("raws/*", "raws/ep01.mkv"));
    assert!(!glob_matches("raws/*", "raws/old/ep01.mkv"));
    assert!(glob_matches("raws/**", "raws/old/ep01.mkv"));
    assert!(glob_matches("**/old", "old"));
    assert!(glob_matches("**/old", "raws/old"));
    assert!(glob_matches("/raws", "raws"));
    assert!(!glob_matches("", "raws"));
}

#[test]
fn the_default_filter_shows_hikari_sub_files_and_normal_dotfiles() {
    let filter = ExplorerFilter::default();
    assert!(file_shown(&filter, "ep01.ass", "ep01.ass", false));
    assert!(file_shown(&filter, "fonts/a.ttf", "a.ttf", false));
    assert!(file_shown(&filter, ".gitignore", ".gitignore", false));
    assert!(file_shown(
        &filter,
        ".gitattributes",
        ".gitattributes",
        false
    ));
    assert!(file_shown(&filter, ".aiexclude", ".aiexclude", false));
    assert!(file_shown(&filter, ".editorconfig", ".editorconfig", false));
    assert!(file_shown(&filter, ".ep01.ass", ".ep01.ass", false));
    assert!(file_shown(
        &filter,
        ".hikari/project.toml",
        "project.toml",
        false
    ));
    assert!(!file_shown(&filter, "readme.md", "readme.md", false));
    assert!(!file_shown(&filter, "ep01.mkv.lwi", "ep01.mkv.lwi", false));
    assert!(!file_shown(
        &filter,
        "ep01.mkv.ffindex",
        "ep01.mkv.ffindex",
        false
    ));
    assert!(!file_shown(&filter, ".DS_Store", ".DS_Store", false));
    assert!(!file_shown(&filter, "ep01.ass", "ep01.ass", true));
}

#[test]
fn all_files_shows_other_and_internal_entries_while_honoring_excludes() {
    let filter = ExplorerFilter {
        all_files: true,
        ..ExplorerFilter::default()
    };
    assert!(file_shown(&filter, "readme.md", "readme.md", false));
    assert!(file_shown(&filter, ".DS_Store", ".DS_Store", false));
    assert!(folder_shown(&filter, ".git", ".git", false));
    assert!(!file_shown(&filter, "ep01.lwi", "ep01.lwi", false));
}

#[test]
fn excludes_apply_to_folders_by_name_or_path() {
    let filter = ExplorerFilter {
        excludes: vec!["old".into(), "raws/tmp".into()],
        all_files: false,
    };
    assert!(!folder_shown(&filter, "raws/old", "old", false));
    assert!(!folder_shown(&filter, "raws/tmp", "tmp", false));
    assert!(folder_shown(&filter, "tmp", "tmp", false));
    assert!(!folder_shown(&filter, ".git", ".git", false));
    assert!(!file_shown(&filter, "raws/tmp", "tmp", false));
}

#[test]
fn groups_by_name_around_the_subtitles() {
    let names = [
        "ep01.ass",
        "ep01.mkv",
        "ep01_keyframes.txt",
        "ep01_notes.ass",
        "ep02.ass",
        "op.ass",
    ];
    let groups = group_by_name(&names);
    assert_eq!(groups.len(), 1);
    assert_eq!(
        names_of(&names, &groups[0]),
        vec!["ep01.ass", "ep01.mkv", "ep01_keyframes.txt"]
    );
}

#[test]
fn pathological_globs_finish_in_polynomial_time() {
    let star_pattern = "*a".repeat(25) + "*b";
    let star_text = "a".repeat(64);
    assert!(!glob_matches(&star_pattern, &star_text));
    assert!(glob_matches(&star_pattern, &(star_text.clone() + "b")));

    let double_star_pattern = "**/".repeat(25) + "b";
    let double_star_text = "a/".repeat(40);
    assert!(!glob_matches(&double_star_pattern, &double_star_text));
    assert!(glob_matches(
        &double_star_pattern,
        &(double_star_text + "b")
    ));
}
