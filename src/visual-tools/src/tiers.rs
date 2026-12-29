pub use hikari_settings::{ClashAction, ClashChoice, Tier, landing_name_by, other_tier};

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
    let landed = landing_name_by(&taken, all[index].item_name(), choice, &mut same)?;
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

pub struct EditionSteps {
    pub duplicate: i32,
    pub delete: i32,
    pub restore_defaults: i32,
    pub undo_all: i32,
    pub copy_to_tier: i32,
    pub move_to_tier: i32,
}

pub trait EditableItem: TieredItem + Clone + Default + PartialEq {
    const STEPS: EditionSteps;

    fn may_remove(&self, _all: &[Self]) -> bool {
        true
    }

    fn copy_stem(name: &str, _suffix: &str) -> String {
        name.to_owned()
    }
}

#[derive(Clone, Debug)]
pub struct TieredEdition<T> {
    history: EditHistory<T>,
    empty: T,
}

impl<T: EditableItem> TieredEdition<T> {
    pub fn new(items: Vec<T>, selection: i32) -> Self {
        let selection = if selection < 0 || selection >= items.len() as i32 {
            0
        } else {
            selection
        };
        Self {
            history: EditHistory::new(items, selection),
            empty: T::default(),
        }
    }

    pub fn items(&self) -> &[T] {
        self.history.items()
    }

    pub const fn selection(&self) -> i32 {
        self.history.selection()
    }

    fn selected(&self) -> Option<usize> {
        usize::try_from(self.selection())
            .ok()
            .filter(|&at| at < self.items().len())
    }

    pub fn current(&self) -> &T {
        self.selected().map_or(&self.empty, |at| &self.items()[at])
    }

    pub fn select(&mut self, index: i32) {
        if index >= 0 && (index as usize) < self.items().len() {
            self.history.select(index);
        }
    }

    pub fn end_typing(&mut self) {
        self.history.end_merge();
    }

    pub fn read_only(&self) -> bool {
        self.current().tier_mark().hidden
    }

    fn change(
        &mut self,
        mut items: Vec<T>,
        selection: usize,
        step: i32,
        merge_key: String,
        renamed: Renames,
    ) {
        mark_hidden(&mut items, same_name_ignoring_case);
        self.history
            .change(items, selection as i32, step, merge_key, renamed);
    }

    pub(crate) fn edit(&mut self, item: T, step: i32, merge_key: &str, renamed: Renames) {
        let Some(at) = self.selected() else {
            return;
        };
        if self.items()[at] == item || self.read_only() {
            return;
        }
        let mut items = self.items().to_vec();
        items[at] = item;
        let key = if merge_key.is_empty() {
            String::new()
        } else {
            format!("{merge_key}:{at}")
        };
        self.change(items, at, step, key, renamed);
    }

    pub(crate) fn rename(&mut self, name: &str, step: i32) {
        let mut item = self.current().clone();
        let renamed = vec![Renamed {
            from: item.item_name().to_owned(),
            to: name.to_owned(),
        }];
        item.set_item_name(name.to_owned());
        self.edit(item, step, "name", renamed);
    }

    pub(crate) fn other_named(&self, name: &str) -> Option<usize> {
        let tier = self.current().tier_mark().tier;
        self.items().iter().enumerate().position(|(i, item)| {
            i as i32 != self.selection()
                && item.tier_mark().tier == tier
                && same_name_ignoring_case(item.item_name(), name)
        })
    }

    pub(crate) fn replace_other_named(&mut self, name: &str, step: i32) {
        let Some(mut at) = self.selected() else {
            return;
        };
        if name.is_empty() || self.read_only() {
            return;
        }
        let mut items = self.items().to_vec();
        if let Some(other) = self.other_named(name) {
            items.remove(other);
            if other < at {
                at -= 1;
            }
        }
        let renamed = vec![Renamed {
            from: items[at].item_name().to_owned(),
            to: name.to_owned(),
        }];
        items[at].set_item_name(name.to_owned());
        self.change(items, at, step, String::new(), renamed);
    }

    pub(crate) fn free_name(&self, base: &str, copy: bool, tier: Tier) -> String {
        for n in 1.. {
            let mut suffix = String::from(if copy { " copy" } else { "" });
            if n > 1 {
                suffix.push_str(&format!(" {n}"));
            }
            let stem = if copy {
                T::copy_stem(base, &suffix)
            } else {
                base.to_owned()
            };
            let name = format!("{stem}{suffix}");
            let taken = self.items().iter().any(|item| {
                item.tier_mark().tier == tier && same_name_ignoring_case(item.item_name(), &name)
            });
            if !taken {
                return name;
            }
        }
        unreachable!()
    }

    fn insert(&mut self, at: usize, item: T, step: i32) {
        let mut items = self.items().to_vec();
        items.insert(at, item);
        self.change(items, at, step, String::new(), Vec::new());
    }

    pub(crate) fn add(&mut self, item: T, step: i32) {
        let at = tier_end(self.items(), item.tier_mark().tier);
        self.insert(at, item, step);
    }

    pub fn duplicate(&mut self) {
        if self.items().is_empty() {
            return;
        }
        let mut item = self.current().clone();
        let mark = item.tier_mark();
        item.set_item_name(self.free_name(item.item_name(), true, mark.tier));
        item.tier_mark_mut().hidden = false;
        let at = (self.selection() + 1) as usize;
        self.insert(at, item, T::STEPS.duplicate);
    }

    pub fn can_remove(&self) -> bool {
        self.items().len() > 1 && self.current().may_remove(self.items())
    }

    pub fn remove(&mut self) -> bool {
        if !self.can_remove() {
            return false;
        }
        let mut items = self.items().to_vec();
        let at = self.selection() as usize;
        items.remove(at);
        let next = at.min(items.len() - 1);
        self.change(items, next, T::STEPS.delete, String::new(), Vec::new());
        true
    }

    pub fn send_to_other_tier(&mut self, move_item: bool, clash: &ClashChoice) -> bool {
        let Some(from) = self.selected() else {
            return false;
        };
        let mut items = self.items().to_vec();
        let Some(at) =
            send_to_other_tier(&mut items, from, clash, move_item, same_name_ignoring_case)
        else {
            return false;
        };
        let step = if move_item {
            T::STEPS.move_to_tier
        } else {
            T::STEPS.copy_to_tier
        };
        self.change(items, at, step, String::new(), Vec::new());
        true
    }

    pub(crate) fn restore(&mut self, mut mine: Vec<T>) {
        let mut defaults = items_in(self.items(), Tier::Project);
        for item in &mut mine {
            *item.tier_mark_mut() = TierMark::default();
        }
        defaults.extend(mine);
        mark_hidden(&mut defaults, same_name_ignoring_case);
        if defaults == self.items() {
            return;
        }
        let name = self.current().item_name();
        let choice = self
            .selected()
            .filter(|&at| {
                defaults
                    .get(at)
                    .is_some_and(|item| item.item_name() == name)
            })
            .or_else(|| defaults.iter().position(|item| item.item_name() == name))
            .unwrap_or(0);
        let step = T::STEPS.restore_defaults;
        self.change(defaults, choice, step, String::new(), Vec::new());
    }

    pub fn undo_all(&mut self) -> bool {
        self.history.undo_all(T::STEPS.undo_all)
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo_step(&self) -> i32 {
        self.history.undo_step()
    }

    pub fn redo_step(&self) -> i32 {
        self.history.redo_step()
    }

    pub fn undo(&mut self) -> bool {
        self.history.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.history.redo()
    }

    pub fn renamed(&self) -> &[Renamed] {
        self.history.renamed()
    }

    pub const fn revision(&self) -> u64 {
        self.history.revision()
    }
}
