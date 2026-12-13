pub const MAX_TEXT_IMPORT_SIZE: usize = 8 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextImportOptions {
    pub actor_separator: String,
    pub comment_starter: String,
    pub keep_blank_lines: bool,
    pub names_carry_over: bool,
}

impl Default for TextImportOptions {
    fn default() -> Self {
        Self {
            actor_separator: ":".to_owned(),
            comment_starter: "#".to_owned(),
            keep_blank_lines: false,
            names_carry_over: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextImportLine {
    pub actor: String,
    pub text: String,
    pub comment: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextImportProblem {
    TimecodesFile,
    NoLines,
}

fn is_import_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | 0x0c | 0x0b)
}

fn trim_import(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut start = 0;
    while start < bytes.len() && is_import_space(bytes[start]) {
        start += 1;
    }
    let mut end = bytes.len();
    while end > start && is_import_space(bytes[end - 1]) {
        end -= 1;
    }
    &s[start..end]
}

/// Imports plain UTF-8 text into dialogue and comment lines following Aegisub's rules.
pub fn import_text(
    text: &str,
    options: &TextImportOptions,
) -> Result<Vec<TextImportLine>, TextImportProblem> {
    let mut lines = Vec::new();
    let mut actor = String::new();
    let mut from = 0usize;
    while from < text.len() {
        let end = text[from..].find('\n').map_or(text.len(), |rel| from + rel);
        let mut value = &text[from..end];
        from = end + 1;
        if let Some(stripped) = value.strip_suffix('\r') {
            value = stripped;
        }
        if trim_import(value).is_empty() && !options.keep_blank_lines {
            continue;
        }
        if value.starts_with("# timecode") {
            return Err(TextImportProblem::TimecodesFile);
        }
        let mut line = TextImportLine::default();
        if !options.comment_starter.is_empty()
            && let Some(stripped) = value.strip_prefix(options.comment_starter.as_str())
        {
            line.comment = true;
            value = stripped;
        }
        if !options.names_carry_over {
            actor.clear();
        }
        if !line.comment
            && !options.actor_separator.is_empty()
            && !value.is_empty()
            && !value.starts_with([' ', '\t'])
            && let Some(at) = value.find(options.actor_separator.as_str())
        {
            actor = trim_import(&value[..at]).to_owned();
            value = &value[at + options.actor_separator.len()..];
        }
        line.text = trim_import(value).to_owned();
        line.comment = line.comment || line.text.is_empty();
        if !line.comment {
            line.actor = actor.clone();
        }
        lines.push(line);
    }
    if lines.is_empty() {
        return Err(TextImportProblem::NoLines);
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(actor: &str, text: &str, comment: bool) -> TextImportLine {
        TextImportLine {
            actor: actor.to_owned(),
            text: text.to_owned(),
            comment,
        }
    }

    fn read(text: &str, options: &TextImportOptions) -> Vec<TextImportLine> {
        import_text(text, options).expect("expected text import lines")
    }

    // parity: TextImport.NamesCommentsAndBlankLinesReadAsAegisubReadsThem
    #[test]
    fn names_comments_and_blank_lines_read_as_aegisub_reads_them() {
        let input = "Ana: Hello there\r\n\r\n  Still Ana\r\n#A note\nBen:  Hi\nPlain line\nBen:\n";
        assert_eq!(
            read(input, &TextImportOptions::default()),
            vec![
                line("Ana", "Hello there", false),
                line("Ana", "Still Ana", false),
                line("", "A note", true),
                line("Ben", "Hi", false),
                line("Ben", "Plain line", false),
                line("", "", true),
            ]
        );
    }

    // parity: TextImport.OptionsChangeTheNamesCommentsAndBlankLines
    #[test]
    fn options_change_the_names_comments_and_blank_lines() {
        let text = "Ana -- Hello: there\n\n// note\nPlain\n";
        let mut options = TextImportOptions {
            actor_separator: " -- ".to_owned(),
            comment_starter: "//".to_owned(),
            keep_blank_lines: true,
            names_carry_over: false,
        };
        assert_eq!(
            read(text, &options),
            vec![
                line("Ana", "Hello: there", false),
                line("", "", true),
                line("", "note", true),
                line("", "Plain", false),
            ]
        );

        options.actor_separator.clear();
        options.comment_starter.clear();
        options.keep_blank_lines = false;
        assert_eq!(
            read(text, &options),
            vec![
                line("", "Ana -- Hello: there", false),
                line("", "// note", false),
                line("", "Plain", false),
            ]
        );
    }

    // parity: TextImport.ATimecodesFileAndAFileWithoutLinesAreRefused
    #[test]
    fn a_timecodes_file_and_a_file_without_lines_are_refused() {
        let opts = TextImportOptions::default();
        assert_eq!(
            import_text("# timecode format v2\n0\n42\n", &opts),
            Err(TextImportProblem::TimecodesFile)
        );
        assert_eq!(
            import_text("\n \r\n\t\n", &opts),
            Err(TextImportProblem::NoLines)
        );
        assert_eq!(import_text("", &opts), Err(TextImportProblem::NoLines));
    }
}
