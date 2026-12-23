use hikari_override_tags::{TagName, TokenKind, parse_transform, tokenize, tokenize_block};

const MAX_PIECES: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind<'a> {
    Text,
    Note,
    Tag(TagName),
    UnknownTag(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Piece<'a> {
    kind: Kind<'a>,
    text: &'a str,
}

/// The text the user changed from `was` to `now`, with what they left alone as it is in `made`.
pub(crate) fn merge_text(was: &str, now: &str, made: &str) -> String {
    if was == made || now == made {
        return now.to_owned();
    }
    if now == was {
        return made.to_owned();
    }
    let pieces = [was, now, made].map(pieces_of);
    if pieces.iter().any(|pieces| pieces.len() > MAX_PIECES) {
        return now.to_owned();
    }
    let [was, now, made] = &pieces;
    let mut text = String::new();
    let mut is_in_braces = false;
    for (kind, piece) in merge(was, now, made) {
        let belongs_in_braces = kind != Kind::Text;
        if is_in_braces && (!belongs_in_braces || kind == Kind::Note) {
            text.push('}');
            is_in_braces = false;
        }
        if belongs_in_braces && !is_in_braces {
            text.push('{');
            is_in_braces = true;
        }
        text.push_str(&piece);
    }
    if is_in_braces {
        text.push('}');
    }
    text
}

fn piece<'a>(kind: TokenKind, text: &'a str, whole: &'a str) -> Option<Piece<'a>> {
    let kind = match kind {
        TokenKind::PlainText => Kind::Text,
        TokenKind::RawComment => Kind::Note,
        TokenKind::BlockOpen | TokenKind::BlockClose => return None,
        TokenKind::Tag {
            name, name_span, ..
        } => match name {
            TagName::Unknown => Kind::UnknownTag(name_span.as_str(whole)),
            TagName::C1 => Kind::Tag(TagName::C),
            TagName::Frz => Kind::Tag(TagName::Fr),
            TagName::CapitalK => Kind::Tag(TagName::Kf),
            name => Kind::Tag(name),
        },
    };
    Some(Piece { kind, text })
}

fn pieces_of(text: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let mut opened_last = false;
    for token in tokenize(text) {
        if opened_last && token.kind == TokenKind::BlockClose {
            pieces.push(Piece {
                kind: Kind::Note,
                text: "",
            });
        }
        opened_last = token.kind == TokenKind::BlockOpen;
        pieces.extend(piece(token.kind, token.span.as_str(text), text));
    }
    pieces
}

fn pieces_of_block(text: &str) -> Vec<Piece<'_>> {
    let tokens = tokenize_block(text).into_iter();
    tokens
        .filter_map(|token| piece(token.kind, token.span.as_str(text), text))
        .collect()
}

/// For each piece of `a`, the piece of `b` it is matched with: in order, with the most equal pieces, then the most
/// of the same kind.
fn matched(a: &[Piece<'_>], b: &[Piece<'_>]) -> Vec<Option<usize>> {
    let same_kind = 1u32;
    let equal = u32::try_from(a.len().min(b.len())).unwrap_or(u32::MAX - 1) + 1;
    let worth = |x: &Piece<'_>, y: &Piece<'_>| match (x == y, x.kind == y.kind) {
        (true, _) => equal,
        (false, true) => same_kind,
        (false, false) => 0,
    };
    let width = b.len() + 1;
    let mut takes = vec![Step::Neither; (a.len() + 1) * width];
    let mut below = vec![0u32; width];
    for (row, x) in a.iter().enumerate().rev() {
        let mut here = vec![0u32; width];
        for (column, y) in b.iter().enumerate().rev() {
            let worth = worth(x, y);
            let both = below[column + 1] + worth;
            let (best, step) = if worth > 0 && both >= below[column] && both >= here[column + 1] {
                (both, Step::Both)
            } else if below[column] >= here[column + 1] {
                (below[column], Step::SkipA)
            } else {
                (here[column + 1], Step::SkipB)
            };
            here[column] = best;
            takes[row * width + column] = step;
        }
        below = here;
    }
    let mut of_a = vec![None; a.len()];
    let (mut row, mut column) = (0, 0);
    while row < a.len() && column < b.len() {
        match takes[row * width + column] {
            Step::Both => {
                of_a[row] = Some(column);
                row += 1;
                column += 1;
            }
            Step::SkipA | Step::Neither => row += 1,
            Step::SkipB => column += 1,
        }
    }
    of_a
}

#[derive(Clone, Copy)]
enum Step {
    Neither,
    Both,
    SkipA,
    SkipB,
}

/// The pieces of `other` that match none of `was`, by the number of pieces of `was` before them.
fn added<'a, 'b>(other: &'b [Piece<'a>], of_was: &[Option<usize>]) -> Vec<Vec<&'b Piece<'a>>> {
    let mut added = vec![Vec::new(); of_was.len() + 1];
    let mut next = 0;
    let mut after = 0;
    for (at, matched) in of_was.iter().enumerate() {
        if let Some(matched) = matched {
            added[after].extend(&other[next..*matched]);
            next = matched + 1;
            after = at + 1;
        }
    }
    added[after].extend(&other[next..]);
    added
}

fn merge<'a>(was: &[Piece<'a>], now: &[Piece<'a>], made: &[Piece<'a>]) -> Vec<(Kind<'a>, String)> {
    let (in_now, in_made) = (matched(was, now), matched(was, made));
    let (new_now, new_made) = (added(now, &in_now), added(made, &in_made));
    let mut merged = Vec::new();
    let mut keep = |kind: Kind<'a>, text: &str| merged.push((kind, text.to_owned()));
    for at in 0..=was.len() {
        for piece in &new_made[at] {
            keep(piece.kind, piece.text);
        }
        for piece in new_now[at].iter().filter(|new| !new_made[at].contains(new)) {
            keep(piece.kind, piece.text);
        }
        let Some(before) = was.get(at) else {
            break;
        };
        let Some(now) = in_now[at].map(|at| now[at]) else {
            continue;
        };
        let made = in_made[at].map(|at| made[at]);
        match made {
            None if now == *before => {}
            Some(made) if now == *before => keep(made.kind, made.text),
            Some(made) if made != *before && now.kind == Kind::Tag(TagName::T) => {
                let text = merge_transform(before.text, now.text, made.text);
                keep(now.kind, text.as_deref().unwrap_or(now.text));
            }
            _ => keep(now.kind, now.text),
        }
    }
    merged
}

fn merge_transform(was: &str, now: &str, made: &str) -> Option<String> {
    let mut parts = Vec::with_capacity(3);
    for text in [was, now, made] {
        let value = text.strip_prefix("\\t")?;
        let split = parse_transform(value)?;
        parts.push([split.head, split.tags, split.tail].map(|span| span.as_str(value)));
    }
    let user_or_made = |part: usize| {
        let [was, now, made] = [parts[0][part], parts[1][part], parts[2][part]];
        if now == was { made } else { now }
    };
    let [was, now, made] = [0, 1, 2].map(|side| pieces_of_block(parts[side][1]));
    let tags = merge(&was, &now, &made).into_iter().map(|(_, text)| text);
    let tags: String = tags.collect();
    Some(format!("\\t{}{tags}{}", user_or_made(0), user_or_made(2)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_edit_stays_and_the_rest_follows_the_made_text() {
        let table = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/hss/change-texts.txt"
        ))
        .expect("the conformance file");
        let mut cases = 0;
        for case in table.split("\n\n").filter(|case| !case.starts_with('#')) {
            let lines: Vec<&str> = case.lines().collect();
            let field = |at: usize, key: &str| {
                let line = lines[at].strip_prefix(key);
                line.unwrap_or_else(|| panic!("{key} in {case}"))
            };
            let (was, now) = (field(1, "was: "), field(2, "changed: "));
            let (made, expected) = (field(3, "made now: "), field(4, "result: "));
            assert_eq!(merge_text(was, now, made), expected, "{}", lines[0]);
            assert_eq!(merge_text(was, now, was), now, "made as it was");
            assert_eq!(merge_text(was, was, made), made, "nothing changed");
            cases += 1;
        }
        assert!(cases >= 10, "{cases}");
    }
}
