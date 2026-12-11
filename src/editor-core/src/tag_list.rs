pub const TAG_ENTRY_COUNT: usize = 77;
pub const TAG_LIST_MAX_VISIBLE: usize = 10;

/// Category of an ASS override tag in the legacy 77-entry table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TagType {
    Normal = 0,
    UsedInVisual = 1,
    VsFilterMod = 2,
}

/// Bitflag options matching legacy `textEditor.tagListOptions` (`1 | 2 | 4`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TagListOptions(pub u8);

impl TagListOptions {
    pub const NONE: Self = Self(0);
    pub const SHOW_ALL_TAGS: Self = Self(1);
    pub const SHOW_VSFILTER_MOD: Self = Self(2);
    pub const SHOW_DESCRIPTION: Self = Self(4);

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & 0x7)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    pub const fn toggle(self, flag: Self) -> Self {
        Self((self.0 ^ flag.0) & 0x7)
    }
}

/// One entry in the 77-entry legacy ASS tag completion table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagEntry {
    pub tag: &'static str,
    pub tag_type: TagType,
    pub need_brackets: bool,
}

/// All 77 ASS override tags in legacy order.
pub const TAG_ENTRIES: [TagEntry; TAG_ENTRY_COUNT] = [
    TagEntry {
        tag: "1a",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "2a",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "3a",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "4a",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "1c",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "2c",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "3c",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "4c",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "1img",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "2img",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "3img",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "4img",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "1va",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "2va",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "3va",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "4va",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "1vc",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "2vc",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "3vc",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "4vc",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "a",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "alpha",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "an",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "b",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "be",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "blur",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "bord",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "clip",
        tag_type: TagType::UsedInVisual,
        need_brackets: true,
    },
    TagEntry {
        tag: "distort",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "fad",
        tag_type: TagType::Normal,
        need_brackets: true,
    },
    TagEntry {
        tag: "fade",
        tag_type: TagType::Normal,
        need_brackets: true,
    },
    TagEntry {
        tag: "fax",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "fay",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "fe",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "fn",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "frs",
        tag_type: TagType::VsFilterMod,
        need_brackets: false,
    },
    TagEntry {
        tag: "frx",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "fry",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "frz",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "fs",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "fsc",
        tag_type: TagType::VsFilterMod,
        need_brackets: false,
    },
    TagEntry {
        tag: "fscx",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "fscy",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "fsp",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "fsvp",
        tag_type: TagType::VsFilterMod,
        need_brackets: false,
    },
    TagEntry {
        tag: "i",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "iclip",
        tag_type: TagType::UsedInVisual,
        need_brackets: true,
    },
    TagEntry {
        tag: "jitter",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "k",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "K",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "ko",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "kt",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "move",
        tag_type: TagType::UsedInVisual,
        need_brackets: true,
    },
    TagEntry {
        tag: "mover",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "moves3",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "moves4",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "movevc",
        tag_type: TagType::VsFilterMod,
        need_brackets: true,
    },
    TagEntry {
        tag: "org",
        tag_type: TagType::UsedInVisual,
        need_brackets: true,
    },
    TagEntry {
        tag: "p",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "pbo",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "pos",
        tag_type: TagType::UsedInVisual,
        need_brackets: true,
    },
    TagEntry {
        tag: "q",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "r",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "rnd",
        tag_type: TagType::VsFilterMod,
        need_brackets: false,
    },
    TagEntry {
        tag: "rnds",
        tag_type: TagType::VsFilterMod,
        need_brackets: false,
    },
    TagEntry {
        tag: "rndx",
        tag_type: TagType::VsFilterMod,
        need_brackets: false,
    },
    TagEntry {
        tag: "rndy",
        tag_type: TagType::VsFilterMod,
        need_brackets: false,
    },
    TagEntry {
        tag: "rndz",
        tag_type: TagType::VsFilterMod,
        need_brackets: false,
    },
    TagEntry {
        tag: "s",
        tag_type: TagType::UsedInVisual,
        need_brackets: false,
    },
    TagEntry {
        tag: "shad",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "t",
        tag_type: TagType::Normal,
        need_brackets: true,
    },
    TagEntry {
        tag: "u",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "xbord",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "ybord",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "xshad",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "yshad",
        tag_type: TagType::Normal,
        need_brackets: false,
    },
    TagEntry {
        tag: "z",
        tag_type: TagType::VsFilterMod,
        need_brackets: false,
    },
];

/// Returns whether `entry` is visible under `options`.
pub const fn shown_by_options(entry: TagEntry, options: TagListOptions) -> bool {
    match entry.tag_type {
        TagType::Normal => true,
        TagType::UsedInVisual => options.contains(TagListOptions::SHOW_ALL_TAGS),
        TagType::VsFilterMod => options.contains(TagListOptions::SHOW_VSFILTER_MOD),
    }
}

/// Formats the inserted tag text, appending `"()"` when `entry.need_brackets` is true.
pub fn inserted_tag(entry: TagEntry) -> String {
    if entry.need_brackets {
        format!("{}()", entry.tag)
    } else {
        entry.tag.to_owned()
    }
}

/// Stateful filtered tag popup model.
#[derive(Debug, Clone)]
pub struct TagList {
    options: TagListOptions,
    shown: [bool; TAG_ENTRY_COUNT],
    keyword: String,
    last_items: usize,
    popup: bool,
    selection: isize,
    scroll: isize,
    block_mouse: bool,
    popup_calls: usize,
}

impl TagList {
    pub fn new(options: TagListOptions) -> Self {
        let shown = std::array::from_fn(|i| shown_by_options(TAG_ENTRIES[i], options));
        Self {
            options,
            shown,
            keyword: String::new(),
            last_items: 0,
            popup: false,
            selection: 0,
            scroll: 0,
            block_mouse: true,
            popup_calls: 0,
        }
    }

    pub fn options(&self) -> TagListOptions {
        self.options
    }

    pub fn show_description(&self) -> bool {
        self.options.contains(TagListOptions::SHOW_DESCRIPTION)
    }

    pub fn keyword(&self) -> &str {
        &self.keyword
    }

    pub fn entry_shown(&self, entry: usize) -> bool {
        self.shown.get(entry).copied().unwrap_or(false)
    }

    pub fn count(&self) -> usize {
        self.shown.iter().filter(|&&on| on).count()
    }

    pub fn shown_entries(&self) -> Vec<usize> {
        self.shown
            .iter()
            .enumerate()
            .filter_map(|(i, &on)| on.then_some(i))
            .collect()
    }

    pub fn entry_at(&self, row: isize) -> Option<usize> {
        if row < 0 {
            return None;
        }
        self.shown
            .iter()
            .enumerate()
            .filter_map(|(i, &on)| on.then_some(i))
            .nth(row as usize)
    }

    pub fn popup_shown(&self) -> bool {
        self.popup
    }

    pub fn selection(&self) -> isize {
        if self.popup { self.selection } else { -1 }
    }

    pub fn scroll_position(&self) -> isize {
        self.scroll
    }

    pub fn popup_calls(&self) -> usize {
        self.popup_calls
    }

    pub fn append_to_keyword(&mut self, ch: char) {
        self.keyword.push(ch);
        let keyword = self.keyword.clone();
        self.filter_by_keyword(&keyword, false);
    }

    pub fn filter_by_keyword(&mut self, keyword: &str, set_keyword: bool) {
        if set_keyword {
            self.keyword.clear();
            self.keyword.push_str(keyword);
        }
        for (i, slot) in self.shown.iter_mut().enumerate() {
            if *slot {
                *slot = TAG_ENTRIES[i].tag.starts_with(keyword);
            }
        }
        let now = self.count();
        if self.last_items > now {
            self.popup(0);
        } else if self.popup {
            self.set_selection(if now > 0 { 0 } else { -1 });
        }
    }

    pub fn filter_by_options(&mut self, options: TagListOptions) {
        self.options = options;
        for (i, slot) in self.shown.iter_mut().enumerate() {
            *slot = shown_by_options(TAG_ENTRIES[i], options);
        }
        self.popup(0);
    }

    pub fn popup(&mut self, selected: isize) {
        self.popup_calls += 1;
        let now = self.count();
        self.popup = now > 0;
        if self.popup {
            self.selection = 0;
            self.scroll = 0;
            self.block_mouse = true;
            self.set_selection(selected);
        }
        self.last_items = now;
    }

    pub fn set_selection(&mut self, mut row: isize) {
        if !self.popup {
            return;
        }
        let shown = self.count() as isize;
        if row < 0 {
            row = shown - 1;
        } else if row >= shown {
            row = 0;
        }
        self.selection = row;
        let max_vis = TAG_LIST_MAX_VISIBLE as isize;
        if self.selection < self.scroll && self.selection != -1 {
            self.scroll = self.selection;
        } else if self.selection >= self.scroll + max_vis && self.selection - max_vis + 1 >= 0 {
            self.scroll = self.selection - max_vis + 1;
        }
        self.paint_clamp();
    }

    pub fn scroll_by(&mut self, rows: isize) {
        if !self.popup {
            return;
        }
        self.scroll += rows;
        let shown = self.count() as isize;
        let max_vis = TAG_LIST_MAX_VISIBLE as isize;
        if self.scroll < 0 {
            self.scroll = 0;
        } else if self.scroll > shown - max_vis {
            self.scroll = shown - max_vis;
        }
        self.paint_clamp();
    }

    pub fn wheel(&mut self, rows: isize) -> bool {
        if !self.popup {
            return false;
        }
        if self.block_mouse {
            self.block_mouse = false;
            return false;
        }
        self.scroll_by(rows);
        true
    }

    pub fn pointer_at(&mut self, row: isize) -> bool {
        if !self.popup {
            return false;
        }
        if self.block_mouse {
            self.block_mouse = false;
            return false;
        }
        let element = row + self.scroll;
        if row < 0 || element < 0 || element >= self.count() as isize {
            return false;
        }
        let max_vis = TAG_LIST_MAX_VISIBLE as isize;
        if element != self.selection {
            if element >= self.scroll + max_vis || element < self.scroll {
                return false;
            }
            self.selection = element;
        }
        true
    }

    fn paint_clamp(&mut self) {
        let shown = self.count() as isize;
        let max_vis = TAG_LIST_MAX_VISIBLE as isize;
        if self.scroll >= shown - max_vis {
            self.scroll = shown - max_vis;
        }
        if self.scroll < 0 {
            self.scroll = 0;
        }
    }
}

/// Replacement text and UTF-16 caret offset returned by [`TagCompletion::put`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagPut {
    pub text: String,
    pub caret: usize,
}

/// Core ASS override-tag completion state machine (positions are UTF-16 code units).
#[derive(Debug, Clone, Default)]
pub struct TagCompletion {
    list: Option<TagList>,
}

impl TagCompletion {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open(&self) -> bool {
        self.list.is_some()
    }

    pub fn list(&self) -> Option<&TagList> {
        self.list.as_ref()
    }

    pub fn list_mut(&mut self) -> Option<&mut TagList> {
        self.list.as_mut()
    }

    pub fn close(&mut self) {
        self.list = None;
    }

    pub fn typed(
        &mut self,
        text: &str,
        caret_utf16: usize,
        key: char,
        options: TagListOptions,
    ) -> bool {
        let units: Vec<u16> = text.encode_utf16().collect();
        let c = caret_utf16.min(units.len()) as isize;
        let len = units.len() as isize;
        if self.list.is_none() {
            let open_trigger = key == '\\'
                || (c >= 2 && units[(c - 2) as usize] == u16::from(b'\\'))
                || (c < len
                    && (units[c as usize] == u16::from(b'\\')
                        || units[c as usize] == u16::from(b'}')));
            if !open_trigger {
                return false;
            }
            let mut part_tag_rev: Vec<u16> = Vec::new();
            let mut has_part_tag = false;
            let mut i = c - 1;
            while i >= 0 {
                let ch = units[i as usize];
                if ch == u16::from(b'}') {
                    break;
                }
                if ch == u16::from(b'{') {
                    let mut list = TagList::new(options);
                    if key != '\\' {
                        if part_tag_rev.is_empty() {
                            list.append_to_keyword(key);
                        } else {
                            part_tag_rev.reverse();
                            let part = String::from_utf16_lossy(&part_tag_rev);
                            list.filter_by_keyword(&part, true);
                        }
                    }
                    list.popup(0);
                    self.list = Some(list);
                    return true;
                }
                if !has_part_tag {
                    if ch == u16::from(b'\\') {
                        has_part_tag = true;
                        i -= 1;
                        continue;
                    }
                    part_tag_rev.push(ch);
                }
                i -= 1;
            }
            return false;
        }
        let list = self.list.as_mut().unwrap();
        list.append_to_keyword(key);
        if list.count() == 0 {
            self.list = None;
        }
        true
    }

    pub fn move_selection(&mut self, delta: isize) -> bool {
        let Some(list) = self.list.as_mut() else {
            return false;
        };
        if list.popup_shown() {
            list.set_selection(list.selection() + delta);
        }
        true
    }

    pub fn put(&mut self, text: &str, caret_utf16: usize) -> Option<TagPut> {
        let list = self.list.as_ref()?;
        let entry_idx = list.entry_at(list.selection())?;
        let mut units: Vec<u16> = text.encode_utf16().collect();
        let caret = caret_utf16.min(units.len());
        let mut i = caret;
        while i > 0 {
            i -= 1;
            if units[i] != u16::from(b'\\') {
                continue;
            }
            let tag = inserted_tag(TAG_ENTRIES[entry_idx]);
            let tag_u16: Vec<u16> = tag.encode_utf16().collect();
            let mut position = i + 1 + tag_u16.len();
            if tag.ends_with(')') {
                position -= 1;
            }
            units.splice(i + 1..caret, tag_u16);
            self.list = None;
            return Some(TagPut {
                text: String::from_utf16_lossy(&units),
                caret: position,
            });
        }
        None
    }
}
