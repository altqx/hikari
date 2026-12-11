use hikari_editor_core::{
    BlockScope, CleanupOptions, TAG_FAMILY_COUNT, TagCleanupOptions, TagFamilies, TagFamily,
    lua_pattern, tag_cleanup,
};

fn remove(text: &str, list: &[TagFamily], scope: BlockScope) -> String {
    tag_cleanup::remove_tags(
        text,
        TagFamilies::from_iter_families(list.iter().copied()),
        scope,
    )
}

// parity: LuaPattern.FindsAndSubstitutesAsLuaDoes
#[test]
fn finds_and_substitutes_as_lua_does() {
    let m = lua_pattern::find("a{\\b1}c", "{(.-)}", 0).unwrap().unwrap();
    assert_eq!(m.start, 1);
    assert_eq!(m.end, 6);
    assert_eq!(m.captures, vec!["\\b1"]);
    assert_eq!(
        lua_pattern::gsub("hello world", "o", "0").unwrap().text,
        "hell0 w0rld"
    );
    assert_eq!(lua_pattern::gsub("abc", "", "-").unwrap().text, "-a-b-c-");
    assert_eq!(lua_pattern::gsub("abc", "^a", "x").unwrap().count, 1);
    assert_eq!(
        lua_pattern::gsub("x(a(b)c)y", "%b()", "").unwrap().text,
        "xy"
    );
    assert_eq!(
        lua_pattern::gsub("THE (quick) fox", "%f[%a]%a+", "W")
            .unwrap()
            .text,
        "W (W) W"
    );
    assert_eq!(lua_pattern::gsub("abc", "()b", "%1").unwrap().text, "a2c");
    assert_eq!(
        lua_pattern::gsub("aaa", "(a)%1", "<%0>").unwrap().text,
        "<aa>a"
    );
    assert_eq!(
        lua_pattern::gsub("a b", "(%w+)", "%1%%").unwrap().text,
        "a% b%"
    );
    assert!(lua_pattern::find("x", "[a", 0).is_err());
    assert!(lua_pattern::find("x", "%", 0).is_err());
}

// parity: TagCleanup.FamiliesNameTheirTags
#[test]
fn families_name_their_tags() {
    assert_eq!(tag_cleanup::family_of("c"), TagFamily::Colour);
    assert_eq!(tag_cleanup::family_of("3a"), TagFamily::Alpha);
    assert_eq!(tag_cleanup::family_of("fr"), TagFamily::Rotation);
    assert_eq!(tag_cleanup::family_of("kf"), TagFamily::Karaoke);
    assert_eq!(tag_cleanup::family_of("jitter"), TagFamily::Other);
    assert_eq!(TagFamily::Other as usize + 1, TAG_FAMILY_COUNT);
}

// parity: TagCleanup.RemovesAFamilyEverywhereAndDropsEmptiedBlocks
#[test]
fn removes_a_family_everywhere_and_drops_emptied_blocks() {
    assert_eq!(
        remove(
            "{\\c&HFF&\\b1}a{\\3c&H00FF00&}b{\\1c&H0&}c",
            &[TagFamily::Colour],
            BlockScope::All,
        ),
        "{\\b1}abc"
    );
    assert_eq!(
        remove(
            "{\\fscx120\\fs30\\fsp2\\fscy80}a",
            &[TagFamily::Scale],
            BlockScope::All,
        ),
        "{\\fs30\\fsp2}a"
    );
    assert_eq!(
        remove("{\\fad(1,2)}{}a", &[TagFamily::Fade], BlockScope::All),
        "{}a"
    );
    assert_eq!(
        remove("{note\\b1}a", &[TagFamily::FontStyle], BlockScope::All),
        "{note}a"
    );
}

// parity: TagCleanup.ScopeChoosesTheBlocks
#[test]
fn scope_chooses_the_blocks() {
    let text = "{\\b1\\i1}a{\\b0}b{\\i0}";
    assert_eq!(
        remove(text, &[TagFamily::FontStyle], BlockScope::Start),
        "a{\\b0}b{\\i0}"
    );
    assert_eq!(
        remove(text, &[TagFamily::FontStyle], BlockScope::Inline),
        "{\\b1\\i1}ab"
    );
    assert_eq!(
        remove("a{\\b1}b", &[TagFamily::FontStyle], BlockScope::Start),
        "a{\\b1}b"
    );
}

// parity: TagCleanup.RemovesInsideTransforms
#[test]
fn removes_inside_transforms() {
    assert_eq!(
        remove(
            "{\\t(0,100,\\bord2\\blur3)}a",
            &[TagFamily::Border],
            BlockScope::All,
        ),
        "{\\t(0,100,\\blur3)}a"
    );
    assert_eq!(
        remove(
            "{\\b1\\t(0,100,\\bord2)}a",
            &[TagFamily::Border],
            BlockScope::All,
        ),
        "{\\b1}a"
    );
    assert_eq!(
        remove(
            "{\\t(\\bord2)\\bord1}a",
            &[TagFamily::Transform],
            BlockScope::All,
        ),
        "{\\bord1}a"
    );
}

// parity: TagCleanup.EveryFamilyStripsWhatStripTagsStrips
#[test]
fn every_family_strips_what_strip_tags_strips() {
    let options = TagCleanupOptions {
        families: TagFamilies::ALL,
        scope: BlockScope::All,
        cleanup: CleanupOptions {
            remove_comments: true,
            ..CleanupOptions::default()
        },
    };
    assert_eq!(
        tag_cleanup::apply(
            "{\\an8\\pos(1,2)}Hello {\\i1}world{\\i0}{note}{\\jitter(1,2,3,4)}",
            options,
        ),
        "Hello world"
    );
}

// parity: TagCleanup.RemoveCommentsKeepsTagBlocks
#[test]
fn remove_comments_keeps_tag_blocks() {
    assert_eq!(
        tag_cleanup::remove_comments("{TS 0:01}{\\b1}a{note}b{}c{\\N}d"),
        "{\\b1}abcd"
    );
}

// parity: TagCleanup.MergeBlocksJoinsAdjacentTagBlocks
#[test]
fn merge_blocks_joins_adjacent_tag_blocks() {
    assert_eq!(
        tag_cleanup::merge_blocks("{\\b1}{\\i1}{\\k10}a{\\u1}{note}{\\s1}b"),
        "{\\b1\\i1\\k10}a{\\u1}{note}{\\s1}b"
    );
}

// parity: TagCleanup.DropRedundantKeepsWhatRenders
#[test]
fn drop_redundant_keeps_what_renders() {
    assert_eq!(
        tag_cleanup::drop_redundant("{\\bord1\\b1\\bord2\\c&H1&\\1c&H2&}a"),
        "{\\b1\\bord2\\1c&H2&}a"
    );
    assert_eq!(
        tag_cleanup::drop_redundant("{\\pos(1,2)}a{\\pos(3,4)\\move(1,2,3,4)\\an8}b{\\an2}"),
        "{\\pos(1,2)}a{\\an8}b"
    );
    assert_eq!(
        tag_cleanup::drop_redundant("{\\fs20\\fs+5}a"),
        "{\\fs20\\fs+5}a"
    );
    assert_eq!(
        tag_cleanup::drop_redundant("{\\fs20\\fs+5\\fs30}a"),
        "{\\fs30}a"
    );
    assert_eq!(
        tag_cleanup::drop_redundant("{\\b1\\r\\b1}a"),
        "{\\b1\\r\\b1}a"
    );
    assert_eq!(
        tag_cleanup::drop_redundant("{\\bord1\\t(\\bord3)\\bord2}a"),
        "{\\t(\\bord3)\\bord2}a"
    );
    assert_eq!(
        tag_cleanup::drop_redundant("{\\k10\\k20}a"),
        "{\\k10\\k20}a"
    );
}

// parity: TagCleanup.ApplyRunsTheCleanupAfterTheRemoval
#[test]
fn apply_runs_the_cleanup_after_the_removal() {
    let options = TagCleanupOptions {
        families: TagFamilies::from_iter_families([TagFamily::Blur]),
        scope: BlockScope::All,
        cleanup: CleanupOptions {
            clean_tags: true,
            ..CleanupOptions::default()
        },
    };
    assert_eq!(
        tag_cleanup::apply("{\\blur1}{\\b1}a{\\pos(1,2)}", options),
        "{\\pos(1,2)\\b1}a"
    );
}
