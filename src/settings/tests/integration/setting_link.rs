use hikari_settings::parse_setting_link;

// parity: SettingLink.NamesASettingAndATab
#[test]
fn names_a_setting_and_a_tab() {
    let link = parse_setting_link("hikarisub://settings/grid.autoHideColumns").expect("valid link");
    assert_eq!(link.setting, "grid.autoHideColumns");
    assert!(!link.project);

    let project = parse_setting_link("HikariSub://Settings/editor.spellchecker?scope=project")
        .expect("case-insensitive link");
    assert_eq!(project.setting, "editor.spellchecker");
    assert!(project.project);

    assert_eq!(
        parse_setting_link("hikarisub://settings/plugin.line-tools.width")
            .expect("plugin link")
            .setting,
        "plugin.line-tools.width"
    );
}

// parity: SettingLink.WithoutAnIdOpensTheWindowAlone
#[test]
fn without_an_id_opens_the_window_alone() {
    assert_eq!(
        parse_setting_link("hikarisub://settings").unwrap().setting,
        ""
    );
    assert_eq!(
        parse_setting_link("hikarisub://settings/").unwrap().setting,
        ""
    );
    assert!(
        !parse_setting_link("hikarisub://settings?scope=yours")
            .unwrap()
            .project
    );
}

// parity: SettingLink.RefusesOtherLinksAndOddIds
#[test]
fn refuses_other_links_and_odd_ids() {
    assert!(parse_setting_link("hikarisub://plugin/install?id=x").is_none());
    assert!(parse_setting_link("hikarisub://settingsx/grid.a").is_none());
    assert!(parse_setting_link("hikarisub://settings/grid a").is_none());
    assert!(parse_setting_link("hikarisub://settings/a/b").is_none());
    assert!(parse_setting_link(&format!("hikarisub://settings/{}", "a".repeat(201))).is_none());
}

// parity: SettingLink.IgnoresOtherParameters
#[test]
fn ignores_other_parameters() {
    let link =
        parse_setting_link("hikarisub://settings/grid.a?page=video&scope=project&x").unwrap();
    assert_eq!(link.setting, "grid.a");
    assert!(link.project);
    assert!(
        !parse_setting_link("hikarisub://settings/grid.a?scope=other")
            .unwrap()
            .project
    );
}
