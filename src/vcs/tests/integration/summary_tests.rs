use crate::guards_tests::Repo;

const HEAD: &str = "[Script Info]\nTitle: One\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

fn episode(lines: impl IntoIterator<Item = (u32, &'static str)>) -> String {
    let lines = lines.into_iter().map(|(start, text)| {
        let end = start + 1;
        format!("Dialogue: 0,0:00:{start:02}.00,0:00:{end:02}.00,Default,,0,0,0,,{text}\n")
    });
    format!("{HEAD}{}", lines.collect::<String>())
}

#[test]
fn the_next_commit_is_told_per_line_without_the_files_kept_from_ai() {
    let repo = Repo::new();
    let Repo { root, engine } = &repo;
    let write = |name: &str, text: &str| repo.write(name, text);
    let summary = || {
        let status = engine.status(root).unwrap();
        let told = engine.summarise_next_commit(root, &status, |path| path == "secret.txt");
        told.unwrap()
    };

    let names = ["One", "Two", "Three", "Four", "Five"];
    write("ep01.ass", &episode((1..).zip(names)));
    write("notes.txt", "a\nb\n");
    repo.commit(&["ep01.ass", "notes.txt"]);

    let mut lines: Vec<_> = (3..).zip(names).collect();
    lines[4] = (5, "Five!");
    lines.push((30, "Six"));
    write("ep01.ass", &episode(lines));
    write("secret.txt", "password\n");
    write("ep01.mkv", "video");
    let told = summary();
    assert_eq!(told.kept_back, ["secret.txt"]);
    assert!(!told.text.contains("secret") && !told.text.contains("password"));
    assert!(!told.text.contains("mkv"));
    let moved = "4 Lines moved: start +2.000 s, end +2.000 s";
    assert!(told.text.contains(moved), "{}", told.text);
    assert!(
        told.text.contains("#5 text “Five” → “Five!”"),
        "{}",
        told.text
    );
    assert!(
        told.text
            .contains("+ #6 0:00:30.000–0:00:31.000 Default “Six”")
    );

    write("notes.txt", "a\nc\n");
    engine.stage_files(root, &["notes.txt"]).unwrap();
    let told = summary();
    assert_eq!(told.text, "notes.txt: changed\n  -2 b\n  +2 c\n");
}
