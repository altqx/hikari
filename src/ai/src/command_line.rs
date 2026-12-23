/// The program and arguments in `line`. Double quotes keep spaces, and three of them are one quote.
pub(crate) fn split_command(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part: Option<String> = None;
    let mut quoted = false;
    let mut rest = line;
    while let Some(ch) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("\"\"\"") {
            part.get_or_insert_default().push('"');
            rest = after;
            continue;
        }
        rest = &rest[ch.len_utf8()..];
        if ch == '"' {
            quoted = !quoted;
            part.get_or_insert_default();
        } else if ch.is_whitespace() && !quoted {
            parts.extend(part.take());
        } else {
            part.get_or_insert_default().push(ch);
        }
    }
    parts.extend(part);
    parts
}

/// The line [`split_command`] reads as `program` and `arguments`.
pub(crate) fn joined_command(program: &str, arguments: &[String]) -> String {
    let parts = std::iter::once(program).chain(arguments.iter().map(String::as_str));
    parts.map(quoted).collect::<Vec<_>>().join(" ")
}

fn quoted(part: &str) -> String {
    let plain = !part.is_empty() && !part.contains(|c: char| c.is_whitespace() || c == '"');
    if plain {
        part.to_owned()
    } else {
        format!("\"{}\"", part.replace('"', "\"\"\""))
    }
}

#[cfg(test)]
mod tests {
    use super::{joined_command, split_command};

    #[test]
    fn a_command_keeps_its_arguments_when_it_is_shown_and_read_again() {
        for parts in [
            vec!["npx", "-y", "@modelcontextprotocol/server-everything"],
            vec!["/opt/My Tools/server", "--root", "/home/me/two words", ""],
            vec!["server", "say \"hi\"", "it's", "\""],
        ] {
            let parts: Vec<String> = parts.into_iter().map(str::to_owned).collect();
            let line = joined_command(&parts[0], &parts[1..]);
            assert_eq!(split_command(&line), parts, "{line}");
        }
        assert_eq!(split_command("  a   b\t"), ["a", "b"]);
        assert!(split_command("   ").is_empty());
    }
}
