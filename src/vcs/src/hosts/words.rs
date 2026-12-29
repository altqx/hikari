//! What people write in pull requests.

/// A piece of a comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// Markdown.
    Text(String),
    Suggestion(Suggestion),
}

/// Text lines to put in place of the one a comment is on and of its neighbours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// How many text lines over the comment's one it replaces too. `None` for all the lines the
    /// thread is about.
    pub above: Option<usize>,
    pub below: usize,
    pub lines: Vec<String>,
}

struct Fence<'a> {
    mark: &'a str,
    about: &'a str,
}

fn fence(line: &str) -> Option<Fence<'_>> {
    let line = line.trim_start();
    let first = line.chars().next().filter(|first| "`~".contains(*first))?;
    let about = line.trim_start_matches(first);
    let mark = &line[..line.len() - about.len()];
    let is_inline_code = first == '`' && about.contains('`');
    (mark.len() >= 3 && !is_inline_code).then(|| Fence {
        mark,
        about: about.trim(),
    })
}

impl Fence<'_> {
    fn ends_at(&self, line: &str) -> bool {
        fence(line).is_some_and(|end| end.about.is_empty() && end.mark.starts_with(self.mark))
    }

    fn suggestion(&self) -> Option<Suggestion> {
        let range = self.about.strip_prefix("suggestion")?;
        let mut suggestion = Suggestion {
            above: None,
            below: 0,
            lines: Vec::new(),
        };
        if !range.is_empty() {
            let (above, below) = range.strip_prefix(":-")?.split_once('+')?;
            suggestion.above = Some(above.parse().ok()?);
            suggestion.below = below.parse().ok()?;
        }
        Some(suggestion)
    }
}

/// Takes the suggestions out of a comment.
pub fn said(body: &str) -> Vec<Said> {
    let mut all = Vec::new();
    let mut text: Vec<&str> = Vec::new();
    let mut lines = body.lines();
    while let Some(line) = lines.next() {
        let Some(open) = fence(line) else {
            text.push(line);
            continue;
        };
        let suggestion = open.suggestion();
        let inside = lines.by_ref().take_while(|line| !open.ends_at(line));
        let inside: Vec<&str> = inside.collect();
        match suggestion {
            Some(mut suggestion) => {
                suggestion.lines = inside.into_iter().map(str::to_owned).collect();
                push_text(&mut all, &mut text);
                all.push(Said::Suggestion(suggestion));
            }
            None => {
                text.push(line);
                text.extend(inside);
                text.push(open.mark);
            }
        }
    }
    push_text(&mut all, &mut text);
    all
}

fn push_text(all: &mut Vec<Said>, text: &mut Vec<&str>) {
    let joined = text.join("\n");
    text.clear();
    if !joined.trim().is_empty() {
        all.push(Said::Text(joined));
    }
}

/// Makes every `#123` a link under `site`, such as `https://github.com/owner/repo/issues`, which
/// leads on to the pull request when it is one. Code and links stay as they are.
pub fn with_links(markdown: &str, site: &str) -> String {
    let mut linked = String::with_capacity(markdown.len());
    let mut open: Option<Fence<'_>> = None;
    for line in markdown.split_inclusive('\n') {
        match &open {
            Some(fence) => {
                if fence.ends_at(line) {
                    open = None;
                }
                linked.push_str(line);
            }
            None => {
                open = fence(line);
                if open.is_some() {
                    linked.push_str(line);
                } else {
                    push_linked(&mut linked, line, site);
                }
            }
        }
    }
    linked
}

fn push_linked(linked: &mut String, line: &str, site: &str) {
    let (mut in_code, mut in_link) = (false, 0_usize);
    let mut before = ' ';
    let mut rest = line;
    while let Some(first) = rest.chars().next() {
        let digits = rest[first.len_utf8()..].bytes();
        let digits = digits.take_while(u8::is_ascii_digit).count();
        let starts_word = !before.is_alphanumeric() && !"/&#[".contains(before);
        if first == '#' && digits > 0 && starts_word && !in_code && in_link == 0 {
            let (name, after) = rest.split_at(1 + digits);
            linked.push_str(&format!("[{name}]({site}/{})", &name[1..]));
            before = '0';
            rest = after;
            continue;
        }
        match first {
            '`' => in_code = !in_code,
            '[' | '(' | '<' if !in_code => in_link += 1,
            ']' | ')' | '>' if !in_code => in_link = in_link.saturating_sub(1),
            _ => {}
        }
        linked.push(first);
        before = first;
        rest = &rest[first.len_utf8()..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_come_out_of_the_text_with_their_range_and_other_code_stays() {
        let body = "Slower:\r\n```suggestion\r\nDialogue: a\r\n\r\n```\r\nor\n\
                    ````suggestion:-1+2\n```\n````\n```ass\n```suggestion\n```\n\
                    ```\\an8``` is wrong\n```suggestion\nb\n```\n";
        let suggestion = |above, below, lines: &[&str]| {
            Said::Suggestion(Suggestion {
                above,
                below,
                lines: lines.iter().map(|line| (*line).to_owned()).collect(),
            })
        };
        assert_eq!(
            said(body),
            [
                Said::Text("Slower:".to_owned()),
                suggestion(None, 0, &["Dialogue: a", ""]),
                Said::Text("or".to_owned()),
                suggestion(Some(1), 2, &["```"]),
                Said::Text("```ass\n```suggestion\n```\n```\\an8``` is wrong".to_owned()),
                suggestion(None, 0, &["b"]),
            ]
        );
    }

    #[test]
    fn numbers_become_links_outside_code_and_links() {
        let site = "https://git.example/o/r/issues";
        let text = "Fixes #12, #x and a#3.\n`#4` [#5](https://x.y/#6)\n```\n#7\n```\n```#9``` #8";
        let link = |number: u32| format!("[#{number}]({site}/{number})");
        let expected = format!(
            "Fixes {}, #x and a#3.\n`#4` [#5](https://x.y/#6)\n```\n#7\n```\n```#9``` {}",
            link(12),
            link(8)
        );
        assert_eq!(with_links(text, site), expected);
    }
}
