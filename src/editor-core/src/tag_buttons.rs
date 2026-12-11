use hikari_settings::{Settings, SettingsStorage, ids};

pub const MAX_TAG_BUTTONS: usize = 20;

const TAG_BUTTON_KEYS: [&str; MAX_TAG_BUTTONS] = [
    ids::EDITOR_TAG_BUTTON1,
    ids::EDITOR_TAG_BUTTON2,
    ids::EDITOR_TAG_BUTTON3,
    ids::EDITOR_TAG_BUTTON4,
    ids::EDITOR_TAG_BUTTON5,
    ids::EDITOR_TAG_BUTTON6,
    ids::EDITOR_TAG_BUTTON7,
    ids::EDITOR_TAG_BUTTON8,
    ids::EDITOR_TAG_BUTTON9,
    ids::EDITOR_TAG_BUTTON10,
    ids::EDITOR_TAG_BUTTON11,
    ids::EDITOR_TAG_BUTTON12,
    ids::EDITOR_TAG_BUTTON13,
    ids::EDITOR_TAG_BUTTON14,
    ids::EDITOR_TAG_BUTTON15,
    ids::EDITOR_TAG_BUTTON16,
    ids::EDITOR_TAG_BUTTON17,
    ids::EDITOR_TAG_BUTTON18,
    ids::EDITOR_TAG_BUTTON19,
    ids::EDITOR_TAG_BUTTON20,
];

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

/// Manages up to [`MAX_TAG_BUTTONS`] custom tag buttons backed by [`hikari_settings::Settings`].
#[derive(Debug, Clone)]
pub struct TagButtonsStore {
    count: usize,
    buttons: [TagButton; MAX_TAG_BUTTONS],
    generation: u64,
    storing: bool,
}

impl Default for TagButtonsStore {
    fn default() -> Self {
        Self::new()
    }
}

impl TagButtonsStore {
    pub fn new() -> Self {
        Self {
            count: 0,
            buttons: std::array::from_fn(|i| TagButton::from_legacy("", i)),
            generation: 0,
            storing: false,
        }
    }

    pub fn load_from<S: SettingsStorage>(settings: &Settings<S>) -> Self {
        let mut store = Self::new();
        store.load(settings);
        store
    }

    pub fn count(&self) -> usize {
        self.count
    }

    /// Monotonically incremented whenever the store's observable button list changes.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn buttons(&self) -> &[TagButton] {
        &self.buttons[..self.count]
    }

    pub fn button(&self, index: usize) -> Option<&TagButton> {
        self.buttons.get(index)
    }

    pub fn stored_count<S: SettingsStorage>(&self, settings: &Settings<S>) -> usize {
        settings
            .integer(ids::EDITOR_TAG_BUTTONS)
            .clamp(0, MAX_TAG_BUTTONS as i64) as usize
    }

    pub fn load<S: SettingsStorage>(&mut self, settings: &Settings<S>) {
        self.count = self.stored_count(settings);
        for (i, slot) in self.buttons.iter_mut().enumerate() {
            *slot = TagButton::from_legacy(&settings.text(TAG_BUTTON_KEYS[i]), i);
        }
    }

    pub fn reload<S: SettingsStorage>(&mut self, settings: &Settings<S>) {
        self.load(settings);
        self.generation += 1;
    }

    /// Reloads from `settings` when an external write touches `editor.tagButton*`.
    pub fn on_setting_changed<S: SettingsStorage>(
        &mut self,
        settings: &Settings<S>,
        setting_id: &str,
    ) {
        if !self.storing && setting_id.starts_with("editor.tagButton") {
            self.reload(settings);
        }
    }

    pub fn set_count<S: SettingsStorage>(&mut self, settings: &mut Settings<S>, count: i32) {
        let clamped = count.clamp(0, MAX_TAG_BUTTONS as i32) as usize;
        self.store_count(settings, clamped);
        for i in self.count..clamped {
            self.buttons[i] = TagButton::from_legacy(&settings.text(TAG_BUTTON_KEYS[i]), i);
        }
        if clamped == self.count {
            return;
        }
        self.count = clamped;
        self.generation += 1;
    }

    pub fn add<S: SettingsStorage>(
        &mut self,
        settings: &mut Settings<S>,
        name: impl Into<String>,
        tag: impl Into<String>,
        kind: TagButtonType,
        icon: &str,
    ) -> bool {
        if self.count >= MAX_TAG_BUTTONS {
            return false;
        }
        let idx = self.count;
        self.buttons[idx] = TagButton {
            tag: tag.into(),
            kind,
            name: name.into(),
            icon: known_icon(icon),
        };
        self.store_button(settings, idx);
        self.count += 1;
        self.store_count(settings, self.count);
        self.generation += 1;
        true
    }

    pub fn edit<S: SettingsStorage>(
        &mut self,
        settings: &mut Settings<S>,
        index: usize,
        name: impl Into<String>,
        tag: impl Into<String>,
        kind: TagButtonType,
        icon: &str,
    ) {
        if index >= MAX_TAG_BUTTONS {
            return;
        }
        self.buttons[index] = TagButton {
            tag: tag.into(),
            kind,
            name: name.into(),
            icon: known_icon(icon),
        };
        self.store_button(settings, index);
        self.generation += 1;
    }

    pub fn remove<S: SettingsStorage>(&mut self, settings: &mut Settings<S>, index: usize) {
        if index >= self.count {
            return;
        }
        for i in index..self.count - 1 {
            self.buttons[i] = self.buttons[i + 1].clone();
            self.store_button(settings, i);
        }
        self.count -= 1;
        self.buttons[self.count] = TagButton::from_legacy("", self.count);
        self.forget_button(settings, self.count);
        self.store_count(settings, self.count);
        self.generation += 1;
    }

    pub fn move_button<S: SettingsStorage>(
        &mut self,
        settings: &mut Settings<S>,
        index: usize,
        step: isize,
    ) -> bool {
        let Ok(to) = usize::try_from(index as isize + step) else {
            return false;
        };
        if index >= self.count || to >= self.count || to == index {
            return false;
        }
        self.buttons.swap(index, to);
        self.store_button(settings, index);
        self.store_button(settings, to);
        self.generation += 1;
        true
    }

    pub fn replace<S: SettingsStorage>(&mut self, settings: &mut Settings<S>, list: &[TagButton]) {
        let count = list.len().min(MAX_TAG_BUTTONS);
        let mut any = count != self.count;
        for (i, item) in list.iter().take(count).enumerate() {
            let normalized = TagButton {
                tag: item.tag.clone(),
                kind: item.kind,
                name: item.name.clone(),
                icon: known_icon(&item.icon),
            };
            if i < self.count && self.buttons[i] == normalized {
                continue;
            }
            self.buttons[i] = normalized;
            self.store_button(settings, i);
            any = true;
        }
        for i in count..self.count {
            self.buttons[i] = TagButton::from_legacy("", i);
            self.forget_button(settings, i);
        }
        if !any {
            return;
        }
        self.count = count;
        self.store_count(settings, self.count);
        self.generation += 1;
    }

    /// Reads the stored option for `index` as pressed (skipping empty lines, matching legacy behaviour).
    pub fn pressed<S: SettingsStorage>(
        &self,
        settings: &Settings<S>,
        index: usize,
    ) -> Option<(String, TagButtonType)> {
        let key = TAG_BUTTON_KEYS.get(index)?;
        let value = settings.text(key);
        let chars: Vec<char> = value.chars().collect();
        let mut table = Vec::new();
        if chars.len() > 4 {
            let middle: String = chars[2..chars.len() - 2].iter().collect();
            for entry in middle.split('\n').filter(|s| !s.is_empty()) {
                let mut entry_chars = entry.chars();
                entry_chars.next();
                table.push(entry_chars.as_str().to_owned());
            }
        }
        if table.len() < 2 {
            return None;
        }
        let kind = match table[1].as_str() {
            "2" => TagButtonType::PlainText,
            "1" => TagButtonType::AtStart,
            _ => TagButtonType::AtCaret,
        };
        Some((table[0].clone(), kind))
    }

    fn store_button<S: SettingsStorage>(&mut self, settings: &mut Settings<S>, index: usize) {
        self.storing = true;
        let _ = settings.set(TAG_BUTTON_KEYS[index], self.buttons[index].to_legacy());
        self.storing = false;
    }

    fn store_count<S: SettingsStorage>(&mut self, settings: &mut Settings<S>, count: usize) {
        self.storing = true;
        let _ = settings.set(ids::EDITOR_TAG_BUTTONS, count as i64);
        self.storing = false;
    }

    fn forget_button<S: SettingsStorage>(&mut self, settings: &mut Settings<S>, index: usize) {
        self.storing = true;
        settings.reset(TAG_BUTTON_KEYS[index]);
        self.storing = false;
    }
}
