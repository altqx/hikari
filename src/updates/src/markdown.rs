use std::collections::HashMap;

const MAX_MARKDOWN_DEPTH: usize = 32;

/// Checks whether `url` is an `http://` or `https://` web link with a host and no userinfo.
pub fn is_web_link(url: &str) -> bool {
    let rest = if let Some(r) = url.strip_prefix("https://") {
        r
    } else if let Some(r) = url.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = authority.split(':').next().unwrap_or("");
    !host.is_empty() && !host.chars().any(char::is_whitespace)
}

/// Renders GitHub-flavoured release notes Markdown into sanitized rich HTML with no raw HTML or `<img>` tags.
pub fn render_markdown(markdown: &str, muted: &str, link: &str, code: &str) -> String {
    let defs = collect_reference_definitions(markdown);
    let blocks = parse_blocks(markdown);
    let mut body = String::with_capacity(markdown.len() + 64);
    let ctx = RenderCtx {
        defs: &defs,
        muted,
        link,
        code,
    };
    for block in blocks {
        render_block(&block, &ctx, &mut body);
    }
    format!("<html><body>{body}</body></html>")
}

struct RenderCtx<'a> {
    defs: &'a HashMap<String, String>,
    muted: &'a str,
    link: &'a str,
    code: &'a str,
}

#[derive(Debug)]
enum Block {
    Heading(String),
    Paragraph(String),
    Plain(String),
    Code(String),
    List(Vec<Vec<Block>>),
    Quote(Vec<Block>),
    Table(Vec<Vec<String>>),
}

fn normalize_ref_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut in_ws = false;
    for ch in label.trim().chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            in_ws = false;
            out.extend(ch.to_lowercase());
        }
    }
    out
}

fn collect_reference_definitions(markdown: &str) -> HashMap<String, String> {
    let mut defs = HashMap::new();
    let mut in_fence: Option<(char, usize)> = None;
    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim_start_matches(' ');
        if let Some((fch, flen)) = in_fence {
            if is_closing_fence(trimmed, fch, flen) {
                in_fence = None;
            }
            continue;
        }
        if let Some(fence) = opening_fence(trimmed) {
            in_fence = Some(fence);
            continue;
        }
        let indent = raw_line.len() - trimmed.len();
        if indent <= 3
            && let Some((label, dest)) = parse_ref_def_line(trimmed)
        {
            defs.entry(normalize_ref_label(&label)).or_insert(dest);
        }
    }
    defs
}

fn parse_ref_def_line(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix('[')?;
    let close = rest.find("]:")?;
    let label = &rest[..close];
    if label.is_empty() || label.contains('[') || label.contains(']') {
        return None;
    }
    let after = rest[close + 2..].trim_start();
    if after.is_empty() {
        return None;
    }
    let dest = if let Some(inner) = after.strip_prefix('<') {
        let end = inner.find('>')?;
        inner[..end].to_owned()
    } else {
        after.split_whitespace().next().unwrap_or("").to_owned()
    };
    if dest.is_empty() {
        return None;
    }
    Some((label.to_owned(), unescape_md(&dest)))
}

fn opening_fence(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    if first == '`' && trimmed[count..].contains('`') {
        return None;
    }
    Some((first, count))
}

fn is_closing_fence(trimmed: &str, ch: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    count >= min_len && trimmed[count..].trim().is_empty()
}

fn leading_spaces(line: &str) -> usize {
    let mut n = 0;
    for b in line.bytes() {
        if b == b' ' {
            n += 1;
        } else if b == b'\t' {
            n += 4 - (n % 4);
        } else {
            break;
        }
    }
    n
}

fn strip_up_to_spaces(line: &str, max: usize) -> &str {
    let mut spaces = 0;
    let mut idx = 0;
    for (i, ch) in line.char_indices() {
        if spaces >= max {
            break;
        }
        if ch == ' ' {
            spaces += 1;
            idx = i + 1;
        } else if ch == '\t' {
            spaces += 4 - (spaces % 4);
            idx = i + 1;
        } else {
            break;
        }
    }
    &line[idx..]
}

fn list_marker_end(trimmed: &str) -> Option<usize> {
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2
        && matches!(bytes[0], b'-' | b'*' | b'+')
        && (bytes[1] == b' ' || bytes[1] == b'\t')
    {
        return Some(2);
    }
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0
        && digits <= 9
        && bytes.get(digits).is_some_and(|&b| b == b'.' || b == b')')
        && bytes
            .get(digits + 1)
            .is_some_and(|&b| b == b' ' || b == b'\t')
    {
        return Some(digits + 2);
    }
    None
}

fn parse_blocks(input: &str) -> Vec<Block> {
    parse_blocks_depth(input, 0)
}

fn parse_blocks_depth(input: &str, depth: usize) -> Vec<Block> {
    if depth >= MAX_MARKDOWN_DEPTH {
        return if input.trim().is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(input.to_owned())]
        };
    }
    let lines: Vec<&str> = input.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }

        let indent = leading_spaces(line);
        let trimmed = line.trim_start_matches(' ');

        if indent <= 3 && parse_ref_def_line(trimmed).is_some() {
            i += 1;
            continue;
        }

        if indent >= 4 {
            let mut code = Vec::new();
            while i < lines.len() {
                if lines[i].trim().is_empty() {
                    code.push("");
                    i += 1;
                } else if leading_spaces(lines[i]) >= 4 {
                    code.push(strip_up_to_spaces(lines[i], 4));
                    i += 1;
                } else {
                    break;
                }
            }
            while code.last().is_some_and(|l| l.is_empty()) {
                code.pop();
            }
            blocks.push(Block::Code(code.join("\n")));
            continue;
        }

        if let Some((fch, flen)) = opening_fence(trimmed) {
            i += 1;
            let mut code = Vec::new();
            while i < lines.len() {
                let candidate = lines[i].trim_start_matches(' ');
                if leading_spaces(lines[i]) <= 3 && is_closing_fence(candidate, fch, flen) {
                    i += 1;
                    break;
                }
                code.push(strip_up_to_spaces(lines[i], indent));
                i += 1;
            }
            blocks.push(Block::Code(code.join("\n")));
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix('>') {
            let mut quoted = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim_start_matches(' ');
                if let Some(r) = t.strip_prefix('>') {
                    quoted.push(r.strip_prefix(' ').unwrap_or(r));
                    i += 1;
                } else {
                    break;
                }
            }
            let _ = rest;
            blocks.push(Block::Quote(parse_blocks_depth(
                &quoted.join("\n"),
                depth + 1,
            )));
            continue;
        }

        if let Some(heading) = parse_heading(trimmed) {
            blocks.push(Block::Heading(heading.to_owned()));
            i += 1;
            continue;
        }

        if list_marker_end(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                let cur_trimmed = lines[i].trim_start_matches(' ');
                let cur_indent = leading_spaces(lines[i]);
                let Some(marker_len) = list_marker_end(cur_trimmed) else {
                    break;
                };
                if cur_indent > 3 {
                    break;
                }
                let content_indent = cur_indent + marker_len;
                let mut item_lines = vec![cur_trimmed[marker_len..].to_owned()];
                i += 1;
                while i < lines.len() {
                    if lines[i].trim().is_empty() {
                        let next_indented = lines
                            .get(i + 1)
                            .is_some_and(|next| leading_spaces(next) >= content_indent);
                        if next_indented {
                            item_lines.push(String::new());
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    let l_indent = leading_spaces(lines[i]);
                    if l_indent >= content_indent {
                        item_lines.push(strip_up_to_spaces(lines[i], content_indent).to_owned());
                        i += 1;
                    } else {
                        break;
                    }
                }
                items.push(parse_blocks_depth(&item_lines.join("\n"), depth + 1));
                while i < lines.len() && lines[i].trim().is_empty() {
                    let next_item = lines.get(i + 1).is_some_and(|n| {
                        leading_spaces(n) <= 3
                            && list_marker_end(n.trim_start_matches(' ')).is_some()
                    });
                    if next_item {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            blocks.push(Block::List(items));
            continue;
        }

        if i + 1 < lines.len() && trimmed.contains('|') && is_table_separator(lines[i + 1]) {
            let mut rows = Vec::new();
            rows.push(split_table_row(trimmed));
            i += 2;
            while i < lines.len() && !lines[i].trim().is_empty() && lines[i].contains('|') {
                rows.push(split_table_row(lines[i].trim()));
                i += 1;
            }
            blocks.push(Block::Table(rows));
            continue;
        }

        let mut para = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let next = lines[i];
            if next.trim().is_empty() {
                break;
            }
            let next_indent = leading_spaces(next);
            let next_trimmed = next.trim_start_matches(' ');
            if next_indent <= 3
                && (opening_fence(next_trimmed).is_some()
                    || parse_heading(next_trimmed).is_some()
                    || next_trimmed.starts_with('>')
                    || list_marker_end(next_trimmed).is_some()
                    || parse_ref_def_line(next_trimmed).is_some())
            {
                break;
            }
            para.push(next_trimmed);
            i += 1;
        }
        blocks.push(Block::Paragraph(para.join("\n")));
    }
    blocks
}

fn parse_heading(trimmed: &str) -> Option<&str> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    Some(rest.trim())
}

fn is_table_separator(line: &str) -> bool {
    let trimmed = line.trim().trim_matches('|');
    if trimmed.is_empty() {
        return false;
    }
    trimmed.split('|').all(|cell| {
        let c = cell.trim();
        !c.is_empty() && c.bytes().all(|b| matches!(b, b'-' | b':')) && c.contains('-')
    })
}

fn split_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner.split('|').map(|c| c.trim().to_owned()).collect()
}

fn render_block(block: &Block, ctx: &RenderCtx<'_>, out: &mut String) {
    match block {
        Block::Heading(text) => {
            let rendered = render_inline(text, ctx, false);
            if !rendered.trim().is_empty() {
                out.push_str(&format!(
                    "<p style=\"color:{};font-weight:600\">{rendered}</p>",
                    ctx.muted
                ));
            }
        }
        Block::Paragraph(text) => {
            let rendered = render_inline(text, ctx, false);
            if !rendered.trim().is_empty() {
                out.push_str("<p>");
                out.push_str(&rendered);
                out.push_str("</p>");
            }
        }
        Block::Plain(text) => {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                out.push_str("<p>");
                push_escaped(trimmed, out);
                out.push_str("</p>");
            }
        }
        Block::Code(code) => {
            out.push_str(&format!("<pre style=\"background:{}\"><code>", ctx.code));
            push_escaped(code, out);
            out.push_str("</code></pre>");
        }
        Block::List(items) => {
            out.push_str("<ul>");
            for item in items {
                out.push_str("<li>");
                for child in item {
                    render_block(child, ctx, out);
                }
                out.push_str("</li>");
            }
            out.push_str("</ul>");
        }
        Block::Quote(children) => {
            out.push_str("<blockquote>");
            for child in children {
                render_block(child, ctx, out);
            }
            out.push_str("</blockquote>");
        }
        Block::Table(rows) => {
            out.push_str("<table>");
            for (idx, row) in rows.iter().enumerate() {
                out.push_str("<tr>");
                let tag = if idx == 0 { "th" } else { "td" };
                for cell in row {
                    out.push('<');
                    out.push_str(tag);
                    out.push('>');
                    out.push_str(&render_inline(cell, ctx, false));
                    out.push_str("</");
                    out.push_str(tag);
                    out.push('>');
                }
                out.push_str("</tr>");
            }
            out.push_str("</table>");
        }
    }
}

fn push_escaped(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}

fn push_escaped_attr(text: &str, out: &mut String) {
    push_escaped(text, out);
}

fn unescape_md(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_punctuation() {
            out.push(bytes[i + 1] as char);
            i += 2;
        } else {
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn render_inline(input: &str, ctx: &RenderCtx<'_>, inside_link: bool) -> String {
    render_inline_depth(input, ctx, inside_link, 0)
}

fn render_inline_depth(
    input: &str,
    ctx: &RenderCtx<'_>,
    inside_link: bool,
    depth: usize,
) -> String {
    if depth >= MAX_MARKDOWN_DEPTH {
        let mut out = String::with_capacity(input.len());
        push_escaped(input, &mut out);
        return out;
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'\\' {
            if i + 1 < bytes.len() && bytes[i + 1].is_ascii_punctuation() {
                push_escaped(&input[i + 1..i + 2], &mut out);
                i += 2;
                continue;
            }
            out.push('\\');
            i += 1;
            continue;
        }

        if bytes[i] == b'`' {
            let ticks = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            if let Some(end_rel) = find_closing_backticks(&input[i + ticks..], ticks) {
                let raw_code = &input[i + ticks..i + ticks + end_rel];
                let normalized = raw_code.replace('\n', " ");
                let stripped = if normalized.len() >= 2
                    && normalized.starts_with(' ')
                    && normalized.ends_with(' ')
                    && normalized.bytes().any(|b| b != b' ')
                {
                    &normalized[1..normalized.len() - 1]
                } else {
                    normalized.as_str()
                };
                out.push_str(&format!("<code style=\"background:{}\">", ctx.code));
                push_escaped(stripped, &mut out);
                out.push_str("</code>");
                i += ticks + end_rel + ticks;
                continue;
            }
            for _ in 0..ticks {
                out.push('`');
            }
            i += ticks;
            continue;
        }

        if bytes[i] == b'<'
            && let Some(skip) = match_raw_html_drop(&input[i..])
        {
            i += skip;
            continue;
        }

        if bytes[i] == b'&'
            && let Some((ch, len)) = decode_angle_entity(&input[i..])
        {
            push_escaped(ch, &mut out);
            i += len;
            continue;
        }

        if bytes[i] == b'!'
            && bytes.get(i + 1) == Some(&b'[')
            && let Some((alt, end)) = parse_image(&input[i..], ctx.defs)
        {
            out.push_str(&render_inline_depth(&alt, ctx, inside_link, depth + 1));
            i += end;
            continue;
        }

        if !inside_link
            && bytes[i] == b'['
            && let Some((label, href, end)) = parse_link(&input[i..], ctx.defs)
        {
            let label_html = render_inline_depth(&label, ctx, true, depth + 1);
            if is_web_link(&href) {
                out.push_str("<a href=\"");
                push_escaped_attr(&href, &mut out);
                out.push_str(&format!(
                    "\" style=\"color:{};text-decoration:underline\">{label_html}</a>",
                    ctx.link
                ));
            } else {
                out.push_str(&label_html);
            }
            i += end;
            continue;
        }

        if !inside_link
            && (input[i..].starts_with("https://") || input[i..].starts_with("http://"))
            && (i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric()
                    && bytes[i - 1] != b'_'
                    && bytes[i - 1] != b'/'))
        {
            let raw_len = scan_bare_url(&input[i..]);
            let trimmed_len = trim_bare_url(&input[i..i + raw_len]);
            let url = &input[i..i + trimmed_len];
            let scheme_end = url.find("://").map(|p| p + 3).unwrap_or(0);
            if url.len() > scheme_end && is_web_link(url) {
                out.push_str("<a href=\"");
                push_escaped_attr(url, &mut out);
                out.push_str(&format!(
                    "\" style=\"color:{};text-decoration:underline\">",
                    ctx.link
                ));
                push_escaped(url, &mut out);
                out.push_str("</a>");
                i += trimmed_len;
                continue;
            }
        }

        if (bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'*'))
            || (bytes[i] == b'_' && bytes.get(i + 1) == Some(&b'_'))
        {
            let delim = &input[i..i + 2];
            if let Some(end_rel) = input[i + 2..].find(delim)
                && end_rel > 0
            {
                out.push_str("<strong>");
                out.push_str(&render_inline_depth(
                    &input[i + 2..i + 2 + end_rel],
                    ctx,
                    inside_link,
                    depth + 1,
                ));
                out.push_str("</strong>");
                i += end_rel + 4;
                continue;
            }
        }

        if bytes[i] == b'\n' {
            out.push(' ');
            i += 1;
            continue;
        }

        let ch = input[i..].chars().next().unwrap();
        push_escaped(&input[i..i + ch.len_utf8()], &mut out);
        i += ch.len_utf8();
    }
    out
}

fn find_closing_backticks(s: &str, count: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            if run == count {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

fn decode_angle_entity(s: &str) -> Option<(&'static str, usize)> {
    let semi = s.bytes().skip(1).take(9).position(|b| b == b';')?;
    if semi == 0 {
        return None;
    }
    let body = &s[1..1 + semi];
    let lower = body.to_ascii_lowercase();
    let decoded = match lower.as_str() {
        "lt" => "<",
        "gt" => ">",
        _ if lower.starts_with("#x") => {
            let num = u32::from_str_radix(&lower[2..], 16).ok()?;
            match num {
                0x3c => "<",
                0x3e => ">",
                _ => return None,
            }
        }
        _ if lower.starts_with('#') => {
            let num = lower[1..].parse::<u32>().ok()?;
            match num {
                60 => "<",
                62 => ">",
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((decoded, semi + 2))
}

fn match_raw_html_drop(s: &str) -> Option<usize> {
    if let Some(rest) = s.strip_prefix("<!--") {
        return Some(rest.find("-->").map(|p| 4 + p + 3).unwrap_or(s.len()));
    }
    if let Some(rest) = s.strip_prefix("<?") {
        return Some(rest.find("?>").map(|p| 2 + p + 2).unwrap_or(s.len()));
    }
    if let Some(rest) = s.strip_prefix("<![CDATA[") {
        return Some(rest.find("]]>").map(|p| 9 + p + 3).unwrap_or(s.len()));
    }
    if s.len() >= 3
        && s.as_bytes()[0] == b'<'
        && s.as_bytes()[1] == b'!'
        && s.as_bytes()[2].is_ascii_alphabetic()
    {
        return Some(s[2..].find('>').map(|p| 2 + p + 1).unwrap_or(s.len()));
    }

    let bytes = s.as_bytes();
    if bytes.len() < 3 {
        return None;
    }

    if let Some(tag) = match_dropped_container(s) {
        let open_end = find_tag_end(s)?;
        if s[..open_end].trim_end().ends_with("/>") {
            return Some(open_end);
        }
        let close_needle = format!("</{tag}");
        let rest_lower = s[open_end..].to_ascii_lowercase();
        let mut search = 0;
        while let Some(rel) = rest_lower[search..].find(&close_needle) {
            let after_name = search + rel + close_needle.len();
            let tail = &rest_lower[after_name..];
            let ws = tail.bytes().take_while(|b| b.is_ascii_whitespace()).count();
            if tail.as_bytes().get(ws) == Some(&b'>') {
                return Some(open_end + after_name + ws + 1);
            }
            search = after_name;
        }
        return Some(s.len());
    }

    let start = if bytes[1] == b'/' { 2 } else { 1 };
    if bytes.get(start).is_none_or(|b| !b.is_ascii_alphabetic()) {
        return None;
    }
    let name_end = start
        + bytes[start..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || **b == b'-')
            .count();
    let next = *bytes.get(name_end)?;
    if !matches!(next, b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r') {
        return None;
    }
    find_tag_end(s)
}

fn match_dropped_container(s: &str) -> Option<&'static str> {
    for tag in ["script", "style"] {
        let len = 1 + tag.len();
        let named = s.as_bytes().get(1..len);
        if named.is_some_and(|name| name.eq_ignore_ascii_case(tag.as_bytes()))
            && s.as_bytes()
                .get(len)
                .is_none_or(|&b| b.is_ascii_whitespace() || b == b'>' || b == b'/')
        {
            return Some(tag);
        }
    }
    None
}

const LABEL_BYTES: usize = 1000;
const TAG_BYTES: usize = 2000;
const ADDRESS_BYTES: usize = 2000;

/// Keeps a text of nothing but opening marks from being read to its end for each of them.
fn first_bytes(s: &str, most: usize) -> &str {
    &s[..s.floor_char_boundary(most)]
}

fn find_tag_end(s: &str) -> Option<usize> {
    let bytes = first_bytes(s, TAG_BYTES).as_bytes();
    let mut i = 1;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

fn parse_bracket_content(s: &str) -> Option<(&str, usize)> {
    let s = first_bytes(s, LABEL_BYTES);
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut depth = 1usize;
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => i += 2,
            b'`' => {
                let ticks = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                if let Some(end) = find_closing_backticks(&s[i + ticks..], ticks) {
                    i += ticks + end + ticks;
                } else {
                    i += ticks;
                }
            }
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[1..i], i + 1));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn parse_paren_dest(s: &str) -> Option<(String, usize)> {
    let s = first_bytes(s, ADDRESS_BYTES);
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'(') {
        return None;
    }
    let mut i = 1;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    let dest = if bytes[i] == b'<' {
        let start = i + 1;
        let mut j = start;
        while j < bytes.len() && bytes[j] != b'>' && bytes[j] != b'\n' {
            if bytes[j] == b'\\' && j + 1 < bytes.len() {
                j += 2;
            } else {
                j += 1;
            }
        }
        if bytes.get(j) != Some(&b'>') {
            return None;
        }
        let raw = &s[start..j];
        i = j + 1;
        unescape_md(raw)
    } else {
        let start = i;
        let mut parens = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' if i + 1 < bytes.len() => i += 2,
                b'(' => {
                    parens += 1;
                    i += 1;
                }
                b')' => {
                    if parens == 0 {
                        break;
                    }
                    parens -= 1;
                    i += 1;
                }
                b if b.is_ascii_whitespace() => break,
                _ => i += 1,
            }
        }
        unescape_md(&s[start..i])
    };
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
        let q = bytes[i];
        i += 1;
        while i < bytes.len() && bytes[i] != q && bytes[i] != b'\n' {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
            } else {
                i += 1;
            }
        }
        if bytes.get(i) != Some(&q) {
            return None;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
    }
    if bytes.get(i) != Some(&b')') {
        return None;
    }
    Some((dest, i + 1))
}

fn parse_image(s: &str, defs: &HashMap<String, String>) -> Option<(String, usize)> {
    if !s.starts_with("![") {
        return None;
    }
    let (alt, after_alt_rel) = parse_bracket_content(&s[1..])?;
    let after_alt = 1 + after_alt_rel;
    let rest = &s[after_alt..];
    if let Some((_, dest_len)) = parse_paren_dest(rest) {
        return Some((alt.to_owned(), after_alt + dest_len));
    }
    if rest.starts_with("[]") {
        let key = normalize_ref_label(alt);
        if defs.contains_key(&key) {
            return Some((alt.to_owned(), after_alt + 2));
        }
    } else if rest.starts_with('[')
        && let Some((ref_label, ref_len)) = parse_bracket_content(rest)
    {
        let key = normalize_ref_label(ref_label);
        if defs.contains_key(&key) {
            return Some((alt.to_owned(), after_alt + ref_len));
        }
    }
    None
}

fn parse_link(s: &str, defs: &HashMap<String, String>) -> Option<(String, String, usize)> {
    let (label, after_label) = parse_bracket_content(s)?;
    let rest = &s[after_label..];
    if let Some((dest, dest_len)) = parse_paren_dest(rest) {
        return Some((label.to_owned(), dest, after_label + dest_len));
    }
    if rest.starts_with("[]") {
        let key = normalize_ref_label(label);
        if let Some(dest) = defs.get(&key) {
            return Some((label.to_owned(), dest.clone(), after_label + 2));
        }
    } else if rest.starts_with('[')
        && let Some((ref_label, ref_len)) = parse_bracket_content(rest)
    {
        let key = normalize_ref_label(ref_label);
        if let Some(dest) = defs.get(&key) {
            return Some((label.to_owned(), dest.clone(), after_label + ref_len));
        }
    }
    None
}

fn scan_bare_url(s: &str) -> usize {
    let mut end = 0;
    for (idx, ch) in first_bytes(s, ADDRESS_BYTES).char_indices() {
        if ch.is_whitespace() || matches!(ch, '<' | '>' | '`') {
            break;
        }
        end = idx + ch.len_utf8();
    }
    end
}

fn trim_bare_url(url: &str) -> usize {
    let bytes = url.as_bytes();
    let mut opening = 0usize;
    let mut closing = 0usize;
    for &b in bytes {
        if b == b'(' {
            opening += 1;
        } else if b == b')' {
            closing += 1;
        }
    }
    let mut end = bytes.len();
    while end > 0 {
        let last = bytes[end - 1];
        if matches!(
            last,
            b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~' | b'\'' | b'"'
        ) {
            end -= 1;
        } else if last == b';' {
            let mut from = end - 1;
            while from > 0 && bytes[from - 1].is_ascii_alphanumeric() {
                from -= 1;
            }
            if from > 0 && from < end - 1 && bytes[from - 1] == b'&' {
                end = from - 1;
            } else {
                end -= 1;
            }
        } else if last == b')' && opening < closing {
            closing -= 1;
            end -= 1;
        } else {
            break;
        }
    }
    end
}

#[cfg(test)]
mod tests {
    use super::{render_markdown, split_table_row};

    #[test]
    fn deeply_nested_quotes_and_inline_markup_stay_bounded() {
        let quotes = format!("{}<script>alert(1)</script>", "> ".repeat(200));
        let rendered_quotes = render_markdown(&quotes, "#888", "#0af", "#222");
        assert!(!rendered_quotes.contains("<script>"));
        assert!(rendered_quotes.contains("&lt;script&gt;"));

        let images = format!(
            "{}alt{}",
            "![".repeat(200),
            "](https://example.com/a.png)".repeat(200)
        );
        let rendered_images = render_markdown(&images, "#888", "#0af", "#222");
        assert!(rendered_images.contains("alt"));
        assert!(!rendered_images.contains("<img"));

        let bold = format!("{}inner{}", "**".repeat(200), "**".repeat(200));
        let rendered_bold = render_markdown(&bold, "#888", "#0af", "#222");
        assert!(rendered_bold.contains("inner"));
    }

    #[test]
    fn a_table_row_may_leave_out_either_outer_pipe() {
        for row in ["| 1 | 2 |", "| 1 | 2", "1 | 2 |", "1 | 2"] {
            assert_eq!(split_table_row(row), ["1", "2"], "{row}");
        }
    }

    #[test]
    fn an_opening_mark_before_any_script_is_text() {
        for text in [
            "<日本語>",
            "<ありがとう>",
            "<привет>",
            "<مرحبا>",
            "<3 ありがとう",
            "a < b → c",
        ] {
            let shown = render_markdown(text, "#000", "#000", "#000");
            let rest = text.split('<').next_back().unwrap().trim_end_matches('>');
            assert!(shown.contains(rest), "{text}: {shown}");
        }
        assert!(!render_markdown("<script>x</script>", "#000", "#000", "#000").contains("script"));
    }
}
