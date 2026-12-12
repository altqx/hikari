#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    Project,
    #[default]
    Mine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClashAction {
    Replace,
    Rename,
    #[default]
    Skip,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClashChoice {
    pub action: ClashAction,
    pub new_name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TierMark {
    pub tier: Tier,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renamed {
    pub from: String,
    pub to: String,
}

pub type Renames = Vec<Renamed>;

pub fn same_name_ignoring_case(a: &str, b: &str) -> bool {
    let mut ai = a.chars();
    let mut bi = b.chars();
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return true,
            (Some(ca), Some(cb)) => {
                if !ca.to_lowercase().eq(cb.to_lowercase()) {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

pub const fn other_tier(tier: Tier) -> Tier {
    match tier {
        Tier::Project => Tier::Mine,
        Tier::Mine => Tier::Project,
    }
}

pub fn numbered_name(base: &str, n: i32) -> String {
    format!("{base} ({n})")
}

pub fn landing_name_by<F>(
    taken: &[String],
    name: &str,
    choice: &ClashChoice,
    new_name: &str,
    mut same: F,
) -> Option<String>
where
    F: FnMut(&str, &str) -> bool,
{
    let mut is_taken = |n: &str| taken.iter().any(|t| same(t, n));
    if !is_taken(name) {
        return Some(name.to_owned());
    }
    match choice.action {
        ClashAction::Replace => Some(name.to_owned()),
        ClashAction::Skip => None,
        ClashAction::Rename => {
            let base = if new_name.is_empty() { name } else { new_name };
            if !is_taken(base) {
                return Some(base.to_owned());
            }
            for n in 2.. {
                let next = numbered_name(base, n);
                if !is_taken(&next) {
                    return Some(next);
                }
            }
            None
        }
    }
}

pub trait TieredItem {
    fn tier_mark(&self) -> TierMark;
    fn tier_mark_mut(&mut self) -> &mut TierMark;
    fn item_name(&self) -> &str;
    fn set_item_name(&mut self, name: String);
}

pub fn mark_hidden<T: TieredItem, F>(all: &mut [T], mut same: F)
where
    F: FnMut(&str, &str) -> bool,
{
    let project_names: Vec<String> = all
        .iter()
        .filter(|item| item.tier_mark().tier == Tier::Project)
        .map(|item| item.item_name().to_owned())
        .collect();
    for item in all.iter_mut() {
        let hidden = item.tier_mark().tier == Tier::Mine
            && project_names.iter().any(|p| same(p, item.item_name()));
        item.tier_mark_mut().hidden = hidden;
    }
}

pub fn combine_tiers<T: TieredItem, F>(mut project: Vec<T>, mut mine: Vec<T>, same: F) -> Vec<T>
where
    F: FnMut(&str, &str) -> bool,
{
    for item in &mut project {
        item.tier_mark_mut().tier = Tier::Project;
    }
    for item in &mut mine {
        item.tier_mark_mut().tier = Tier::Mine;
    }
    project.extend(mine);
    mark_hidden(&mut project, same);
    project
}

pub fn items_in<T: TieredItem + Clone>(all: &[T], tier: Tier) -> Vec<T> {
    all.iter()
        .filter(|item| item.tier_mark().tier == tier)
        .cloned()
        .collect()
}

pub fn visible_items<T: TieredItem + Clone>(all: &[T]) -> Vec<T> {
    all.iter()
        .filter(|item| !item.tier_mark().hidden)
        .cloned()
        .collect()
}

pub fn tier_end<T: TieredItem>(all: &[T], tier: Tier) -> usize {
    match tier {
        Tier::Mine => all.len(),
        Tier::Project => all
            .iter()
            .filter(|item| item.tier_mark().tier == Tier::Project)
            .count(),
    }
}

pub fn other_tier_clash<T: TieredItem, F>(all: &[T], index: usize, mut same: F) -> Option<usize>
where
    F: FnMut(&str, &str) -> bool,
{
    let target = all.get(index)?;
    let to = other_tier(target.tier_mark().tier);
    all.iter()
        .position(|item| item.tier_mark().tier == to && same(item.item_name(), target.item_name()))
}

pub fn send_to_other_tier<T: TieredItem + Clone, F>(
    all: &mut Vec<T>,
    mut index: usize,
    choice: &ClashChoice,
    new_name: &str,
    move_item: bool,
    mut same: F,
) -> Option<usize>
where
    F: FnMut(&str, &str) -> bool,
{
    if index >= all.len() {
        return None;
    }
    let to = other_tier(all[index].tier_mark().tier);
    let taken: Vec<String> = all
        .iter()
        .filter(|item| item.tier_mark().tier == to)
        .map(|item| item.item_name().to_owned())
        .collect();
    let landed = landing_name_by(&taken, all[index].item_name(), choice, new_name, &mut same)?;
    let mut copy = all[index].clone();
    *copy.tier_mark_mut() = TierMark {
        tier: to,
        hidden: false,
    };
    copy.set_item_name(landed.clone());
    let mut at;
    if let Some(pos) = all
        .iter()
        .position(|item| item.tier_mark().tier == to && same(item.item_name(), &landed))
    {
        at = pos;
        all[at] = copy;
    } else {
        at = tier_end(all, to);
        all.insert(at, copy);
        if at <= index {
            index += 1;
        }
    }
    if move_item {
        all.remove(index);
        if index < at {
            at -= 1;
        }
    }
    mark_hidden(all, same);
    Some(at)
}

#[derive(Clone, Debug)]
struct HistoryState<T> {
    items: Vec<T>,
    selection: i32,
}

#[derive(Clone, Debug)]
struct HistoryEntry<T> {
    state: HistoryState<T>,
    step: i32,
    other: i32,
    renamed: Renames,
}

#[derive(Clone, Debug)]
pub struct EditHistory<T> {
    state: HistoryState<T>,
    opened: HistoryState<T>,
    undo: Vec<HistoryEntry<T>>,
    redo: Vec<HistoryEntry<T>>,
    merge_key: String,
    moved: Renames,
    revision: u64,
}

impl<T: Clone + PartialEq> EditHistory<T> {
    pub fn new(items: Vec<T>, selection: i32) -> Self {
        let state = HistoryState { items, selection };
        Self {
            opened: state.clone(),
            state,
            undo: Vec::new(),
            redo: Vec::new(),
            merge_key: String::new(),
            moved: Vec::new(),
            revision: 0,
        }
    }

    pub fn items(&self) -> &[T] {
        &self.state.items
    }

    pub const fn selection(&self) -> i32 {
        self.state.selection
    }

    pub fn select(&mut self, selection: i32) {
        self.state.selection = selection;
        self.merge_key.clear();
    }

    pub fn change(
        &mut self,
        items: Vec<T>,
        selection: i32,
        step: i32,
        merge_key: String,
        renamed: Renames,
    ) {
        self.moved = renamed.clone();
        self.revision += 1;
        if !merge_key.is_empty() && merge_key == self.merge_key && !self.undo.is_empty() {
            self.state = HistoryState { items, selection };
            let last = self.undo.last_mut().unwrap();
            last.other = selection;
            last.renamed.extend(renamed);
            return;
        }
        let prev = std::mem::replace(&mut self.state, HistoryState { items, selection });
        self.undo.push(HistoryEntry {
            state: prev,
            step,
            other: selection,
            renamed,
        });
        self.redo.clear();
        self.merge_key = merge_key;
    }

    pub fn undo_all(&mut self, step: i32) -> bool {
        if self.state.items == self.opened.items {
            return false;
        }
        let mut back = Vec::new();
        for e in self.undo.iter().rev() {
            Self::append_undone(&mut back, &e.renamed);
        }
        self.change(
            self.opened.items.clone(),
            self.opened.selection,
            step,
            String::new(),
            back,
        );
        true
    }

    pub fn renamed(&self) -> &[Renamed] {
        &self.moved
    }

    pub const fn revision(&self) -> u64 {
        self.revision
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_step(&self) -> i32 {
        self.undo.last().map_or(-1, |e| e.step)
    }

    pub fn redo_step(&self) -> i32 {
        self.redo.last().map_or(-1, |e| e.step)
    }

    pub fn undo(&mut self) -> bool {
        let Some(e) = self.undo.pop() else {
            return false;
        };
        self.moved.clear();
        Self::append_undone(&mut self.moved, &e.renamed);
        self.revision += 1;
        let cur_items = std::mem::replace(&mut self.state.items, e.state.items);
        let next_sel = e.state.selection;
        self.state.selection = next_sel;
        self.redo.push(HistoryEntry {
            state: HistoryState {
                items: cur_items,
                selection: e.other,
            },
            step: e.step,
            other: next_sel,
            renamed: e.renamed,
        });
        self.merge_key.clear();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(e) = self.redo.pop() else {
            return false;
        };
        self.moved = e.renamed.clone();
        self.revision += 1;
        let cur_items = std::mem::replace(&mut self.state.items, e.state.items);
        let next_sel = e.state.selection;
        self.state.selection = next_sel;
        self.undo.push(HistoryEntry {
            state: HistoryState {
                items: cur_items,
                selection: e.other,
            },
            step: e.step,
            other: next_sel,
            renamed: e.renamed,
        });
        self.merge_key.clear();
        true
    }

    pub fn end_merge(&mut self) {
        self.merge_key.clear();
    }

    fn append_undone(out: &mut Renames, renamed: &[Renamed]) {
        for r in renamed.iter().rev() {
            out.push(Renamed {
                from: r.to.clone(),
                to: r.from.clone(),
            });
        }
    }
}
