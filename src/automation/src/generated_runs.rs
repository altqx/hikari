use hikari_subtitle::LineFields;

pub fn is_graph_name(name: &[u8]) -> bool {
    if name.is_empty()
        || name[0] == b' '
        || name[name.len() - 1] == b' '
        || name[name.len() - 1] == b'.'
    {
        return false;
    }
    if let Ok(text) = std::str::from_utf8(name)
        && (text.contains("karaoke") || text.contains("Karaoke"))
    {
        return false;
    }
    !name.iter().any(|&c| {
        matches!(
            c,
            b',' | b'/' | b'\\' | b':' | b'*' | b'?' | b'"' | b'<' | b'>' | b'|'
        ) || c < 0x20
            || c == 0x7F
    })
}

pub fn is_foldable_generated_line<L: LineFields>(line: &L) -> bool {
    let view = line.view();
    if view.comment {
        return false;
    }
    let effect = view.effect;
    effect == b"fx"
        || effect == b"Effector [fx]"
        || effect.strip_prefix(b"fx ").is_some_and(is_graph_name)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GeneratedRun {
    pub first: usize,
    pub count: usize,
}

pub fn generated_runs<'a, L: LineFields + 'a>(
    lines: impl IntoIterator<Item = &'a L>,
) -> Vec<GeneratedRun> {
    let mut runs: Vec<GeneratedRun> = Vec::new();
    for (row, line) in lines.into_iter().enumerate() {
        if !is_foldable_generated_line(line) {
            continue;
        }
        if let Some(last) = runs.last_mut()
            && last.first + last.count == row
        {
            last.count += 1;
        } else {
            runs.push(GeneratedRun {
                first: row,
                count: 1,
            });
        }
    }
    runs
}
