const COLOURS: usize = 3;

/// Reads the value of a `Hikari srv3 <n>` key as its style and that style's `srv3:` field.
pub fn srv3_field(value: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = value.split(',').collect();
    let [style, shadows, karaoke, colours @ ..] = parts.as_slice() else {
        return None;
    };
    let one_word = |part: &&str| !part.is_empty() && !part.contains(' ');
    if style.is_empty() || colours.len() != COLOURS || ![shadows, karaoke].into_iter().all(one_word)
    {
        return None;
    }
    let mut field = format!("{shadows} {karaoke}");
    for colour in colours {
        if colour.contains(' ') {
            return None;
        }
        field.push(' ');
        field.push_str(if colour.is_empty() { "-" } else { colour });
    }
    Some(((*style).to_owned(), field))
}

/// The `Hikari srv3 <n>` value of a style's `srv3:` field.
pub fn srv3_property(style: &str, field: &str) -> Option<String> {
    let words: Vec<&str> = field.split_whitespace().collect();
    let [shadows, karaoke, colours @ ..] = words.as_slice() else {
        return None;
    };
    if colours.len() != COLOURS {
        return None;
    }
    let colours = colours
        .iter()
        .map(|colour| if *colour == "-" { "" } else { colour })
        .collect::<Vec<_>>()
        .join(",");
    Some(format!("{style},{shadows},{karaoke},{colours}"))
}
