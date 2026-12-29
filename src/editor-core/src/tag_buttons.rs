pub const MAX_TAG_BUTTONS: usize = 20;

/// Icon roles offered for custom tag buttons.
pub const TAG_BUTTON_ICON_ROLES: &[&str] = &[
    "tag-bold",
    "tag-italic",
    "tag-underline",
    "tag-strikeout",
    "tag-font",
    "colour-primary",
    "colour-secondary",
    "colour-outline",
    "colour-shadow",
    "alignment-1",
    "alignment-2",
    "alignment-3",
    "alignment-4",
    "alignment-5",
    "alignment-6",
    "alignment-7",
    "alignment-8",
    "alignment-9",
    "scale-x",
    "scale-y",
    "tool-rotate-z",
    "tool-rotate-xy",
    "tool-position",
    "tool-move",
    "tool-clip-rect",
    "tool-clip-vector",
    "tool-drawing",
    "karaoke",
];

/// Returns whether `icon` is in [`TAG_BUTTON_ICON_ROLES`].
pub fn is_known_tag_button_icon(icon: &str) -> bool {
    TAG_BUTTON_ICON_ROLES.contains(&icon)
}

fn known_icon(icon: &str) -> String {
    if is_known_tag_button_icon(icon) {
        icon.to_owned()
    } else {
        String::new()
    }
}

/// How a custom tag button inserts its text into the edited line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TagButtonType {
    #[default]
    AtCaret = 0,
    AtStart = 1,
    PlainText = 2,
}

impl TagButtonType {
    /// Clamps a legacy integer (`0..=2`) into a [`TagButtonType`].
    pub const fn from_clamped_i32(value: i32) -> Self {
        if value <= 0 {
            Self::AtCaret
        } else if value == 1 {
            Self::AtStart
        } else {
            Self::PlainText
        }
    }

    pub const fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Validation failure returned by [`validate_tag_button`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TagButtonProblem {
    EmptyText,
    EmptyTag,
    ContainsBraces,
    MissingBackslash,
}

/// Validates a tag button's text for `kind`.
pub fn validate_tag_button(tag: &str, kind: TagButtonType) -> Result<(), TagButtonProblem> {
    if tag.trim().is_empty() {
        return Err(if kind == TagButtonType::PlainText {
            TagButtonProblem::EmptyText
        } else {
            TagButtonProblem::EmptyTag
        });
    }
    if kind == TagButtonType::PlainText {
        return Ok(());
    }
    if tag.contains('{') || tag.contains('}') {
        return Err(TagButtonProblem::ContainsBraces);
    }
    let Some(rest) = tag.strip_prefix('\\') else {
        return Err(TagButtonProblem::MissingBackslash);
    };
    if rest.split('\\').all(|segment| {
        segment
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
    }) {
        Ok(())
    } else {
        Err(TagButtonProblem::MissingBackslash)
    }
}

/// Definition of one user-configured tag button.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagButton {
    pub tag: String,
    pub kind: TagButtonType,
    pub name: String,
    pub icon: String,
}

impl TagButton {
    /// Parses the legacy `"{\n\t<tag>\n\t<type>\n\t<name>[\n\t<icon>]\n}"` option text.
    pub fn from_legacy(value: &str, index: usize) -> Self {
        let mut table = Vec::new();
        let chars: Vec<char> = value.chars().collect();
        if chars.len() > 4 {
            let middle: String = chars[2..chars.len() - 2].iter().collect();
            for entry in middle.split('\n') {
                let mut entry_chars = entry.chars();
                entry_chars.next();
                table.push(entry_chars.as_str().to_owned());
            }
        }
        let name = table
            .get(2)
            .cloned()
            .unwrap_or_else(|| format!("T{}", index + 1));
        let kind = table
            .get(1)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .map(TagButtonType::from_clamped_i32)
            .unwrap_or(TagButtonType::AtCaret);
        let tag = table.first().cloned().unwrap_or_default();
        let icon = table.get(3).map(|s| known_icon(s)).unwrap_or_default();
        Self {
            tag,
            kind,
            name,
            icon,
        }
    }

    /// Formats `self` into the legacy `"{\n\t<tag>\n\t<type>\n\t<name>[\n\t<icon>]\n}"` option text.
    pub fn to_legacy(&self) -> String {
        let mut text = format!(
            "{{\n\t{}\n\t{}\n\t{}",
            self.tag,
            self.kind.as_i32(),
            self.name
        );
        if !self.icon.is_empty() {
            text.push_str("\n\t");
            text.push_str(&self.icon);
        }
        text.push_str("\n}");
        text
    }
}
