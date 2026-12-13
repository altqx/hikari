use hikari_editor_core::tag_cleanup::{clean_tags, merge_blocks};
use hikari_luajit::mlua::{Function, Lua};
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

struct CleanTagsLua {
    lua: Lua,
}

impl CleanTagsLua {
    fn new() -> Self {
        let lua = hikari_luajit::new_lua().expect("new_lua");
        lua.load(
            "aegisub = { progress = { is_cancelled = function() return false end } }\n\
             function tagmerge(t) repeat t,r=t:gsub(\"({\\\\[^}]-)}{(\\\\[^}]-})\",\"%1%2\") until r==0 return t end",
        )
        .exec()
        .expect("load stub");

        let path = repo_root().join("Automation/automation/Include/cleantags.lua");
        let bytes = std::fs::read(&path).expect("read cleantags.lua");
        let source = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
        lua.load(source)
            .set_name("cleantags.lua")
            .exec()
            .expect("load cleantags.lua");
        Self { lua }
    }

    fn clean(&self, text: &str) -> String {
        let func: Function = self.lua.globals().get("cleantags").expect("cleantags");
        func.call(text).expect("call cleantags")
    }

    fn tagmerge(&self, text: &str) -> String {
        let func: Function = self.lua.globals().get("tagmerge").expect("tagmerge");
        func.call(text).expect("call tagmerge")
    }
}

fn collect_fixture_texts(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_fixture_texts(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("ass")
            && let Ok(bytes) = std::fs::read(&path)
        {
            let content = String::from_utf8_lossy(&bytes);
            for line in content.lines() {
                if !line.starts_with("Dialogue:") && !line.starts_with("Comment:") {
                    continue;
                }
                let mut at = 0usize;
                let mut ok = true;
                for _ in 0..9 {
                    let search_from = if at == 0 { 0 } else { at + 1 };
                    if let Some(rel) = line[search_from..].find(',') {
                        at = search_from + rel;
                    } else {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    continue;
                }
                let text = line[at + 1..].trim_end_matches('\r');
                out.push(text.to_owned());
            }
        }
    }
}

// parity: CleanTagsParity.HandWrittenCases
#[test]
fn hand_written_cases() {
    let lua = CleanTagsLua::new();
    for text in [
        "",
        "plain",
        "{\\b1}{\\i1}text",
        "{\\k10}{\\k20}a",
        "{\\k10}{\\k20}{\\k30}a{\\b1}{\\k5}b",
        "{\\b1\\k10\\i1\\kf20\\u1}x",
        "a{\\an8}b{\\an2}c{\\pos(1,2)}d{\\move(1,2,3,4)}",
        "{\\fad(10,20)}{\\fade(1,2,3,4,5,6,7)}x",
        "{\\pos( 10 , 20 )\\clip( 1, 2, 3, 4)}x",
        "{\\iclip(m 0 0 l 10 10)\\clip(1 ,2)}x",
        "{\\t( 0 , 100 , \\fs20 )}x",
        "{ }{}x{  }",
        "{comment}{\\b1}text{\\org(1,2)}",
        "\x01{\\b1}\x02text",
        "{\\an8\\a5}{\\org(3,4)\\org(5,6)}t",
        "{unclosed\\b1 text",
        "text}{\\b1}",
        "日本{\\i1}語{\\i0}",
    ] {
        assert_eq!(clean_tags(text), lua.clean(text), "{text:?}");
    }
}

// parity: CleanTagsParity.FixtureLines
#[test]
fn fixture_lines() {
    let lua = CleanTagsLua::new();
    let mut texts = Vec::new();
    collect_fixture_texts(&repo_root().join("tests/fixtures"), &mut texts);
    assert!(texts.len() > 100);
    for text in &texts {
        assert_eq!(clean_tags(text), lua.clean(text), "{text:?}");
    }
}

// parity: CleanTagsParity.GeneratedLines
#[test]
fn generated_lines() {
    let lua = CleanTagsLua::new();
    let tokens = [
        "{",
        "}",
        "{",
        "}",
        "\\k10",
        "\\kf5",
        "\\ko3",
        "\\K7",
        "\\b1",
        "\\i0",
        "\\an8",
        "\\a5",
        "\\an",
        "\\pos(1,2)",
        "\\pos( 1 , 2 )",
        "\\move(1,2,3,4)",
        "\\move(1,2,3,4,5,6)",
        "\\org(3,4)",
        "\\fad(10,20)",
        "\\fade(1,2,3,4,5,6,7)",
        "\\clip(1, 2, 3, 4)",
        "\\iclip(m 0 0 l 1 1)",
        "\\clip( 1,2)",
        "\\t(0,100,\\bord2)",
        "\\t( \\fs20 )",
        " ",
        "  ",
        "\t",
        "text",
        "日本",
        "\\N",
        "\x01",
        "\x02",
        "\\fnArial Bold",
        "(",
        ")",
        ",",
        "\\1c&HFF&",
        "\\",
        "%",
        "comment",
    ];
    let mut state = 839u64;
    let mut next_u64 = || -> u64 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state >> 16
    };
    for _ in 0..20_000 {
        let len = (next_u64() % 25) as usize;
        let mut text = String::new();
        for _ in 0..len {
            let idx = (next_u64() as usize) % tokens.len();
            text.push_str(tokens[idx]);
        }
        assert_eq!(clean_tags(&text), lua.clean(&text), "{text:?}");
        assert_eq!(merge_blocks(&text), lua.tagmerge(&text), "{text:?}");
    }
}
