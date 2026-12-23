use std::sync::Arc;

use hikari_visual_tools::{
    AllTagsSetting, ShapePreset, Tier, TieredItem, combine_tiers, default_all_tags,
    default_shape_presets, items_in, same_name_ignoring_case, visible_items,
};
use hikari_workspace::list_files::{
    ListFile, ShapeListItem, TagListItem, shapes_from_toml, shapes_to_toml, tags_from_toml,
    tags_to_toml,
};

pub(crate) trait PresetItem: TieredItem + Clone + PartialEq {
    fn read(file: &Arc<ListFile>) -> Option<Vec<Self>>;
    fn write(file: &Arc<ListFile>, items: &[Self]);
    fn user_items(stored: Option<Vec<Self>>) -> Vec<Self>;
}

impl PresetItem for ShapePreset {
    fn read(file: &Arc<ListFile>) -> Option<Vec<Self>> {
        let stored = shapes_from_toml(&file.read()?).ok()?;
        Some(
            stored
                .into_iter()
                .map(|item| Self {
                    name: item.name,
                    shape: item.shape,
                    mode: item.mode,
                    scaling_mode: item.scaling_mode,
                    ..Self::default()
                })
                .collect(),
        )
    }

    fn write(file: &Arc<ListFile>, items: &[Self]) {
        let stored: Vec<_> = items
            .iter()
            .map(|item| ShapeListItem {
                name: item.name.clone(),
                shape: item.shape.clone(),
                mode: item.mode,
                scaling_mode: item.scaling_mode,
            })
            .collect();
        file.write(shapes_to_toml(&stored));
    }

    fn user_items(stored: Option<Vec<Self>>) -> Vec<Self> {
        stored.unwrap_or_else(default_shape_presets)
    }
}

impl PresetItem for AllTagsSetting {
    fn read(file: &Arc<ListFile>) -> Option<Vec<Self>> {
        let stored = tags_from_toml(&file.read()?).ok()?;
        Some(
            stored
                .into_iter()
                .map(|item| Self {
                    name: item.name,
                    tag: item.tag,
                    range_min: item.range_min,
                    range_max: item.range_max,
                    step: item.step,
                    values: item.values,
                    mode: item.mode,
                    digits_after_dot: item.digits_after_dot,
                    num_of_values: item.num_of_values,
                    tag_mode: item.tag_mode,
                    ..Self::default()
                })
                .collect(),
        )
    }

    fn write(file: &Arc<ListFile>, items: &[Self]) {
        let stored: Vec<_> = items
            .iter()
            .map(|item| TagListItem {
                name: item.name.clone(),
                tag: item.tag.clone(),
                range_min: item.range_min,
                range_max: item.range_max,
                step: item.step,
                values: item.values,
                digits_after_dot: item.digits_after_dot,
                mode: item.mode,
                tag_mode: item.tag_mode,
                num_of_values: item.num_of_values,
            })
            .collect();
        file.write(tags_to_toml(&stored));
    }

    fn user_items(stored: Option<Vec<Self>>) -> Vec<Self> {
        stored
            .filter(|items| !items.is_empty())
            .unwrap_or_else(default_all_tags)
    }
}

/// The user's and the open project's presets of one kind, with the list files they are saved to.
pub(crate) struct PresetList<T> {
    user_file: Option<Arc<ListFile>>,
    project_file: Option<Arc<ListFile>>,
    tiered: Vec<T>,
    visible: Vec<T>,
}

impl<T: PresetItem> Default for PresetList<T> {
    fn default() -> Self {
        let mut list = Self {
            user_file: None,
            project_file: None,
            tiered: Vec::new(),
            visible: Vec::new(),
        };
        list.load();
        list
    }
}

impl<T: PresetItem> PresetList<T> {
    pub(crate) fn set_user_file(&mut self, file: Option<Arc<ListFile>>) {
        self.user_file = file;
        self.load();
    }

    pub(crate) fn set_project_file(&mut self, file: Option<Arc<ListFile>>) {
        self.flush();
        self.project_file = file;
        self.load();
    }

    pub(crate) fn has_project(&self) -> bool {
        self.project_file.is_some()
    }

    /// Every preset, including the user's own that a project preset of the same name hides.
    pub(crate) fn tiered(&self) -> &[T] {
        &self.tiered
    }

    pub(crate) fn visible(&self) -> &[T] {
        &self.visible
    }

    pub(crate) fn tiered_index(&self, visible: usize) -> usize {
        self.visible
            .get(visible)
            .and_then(|shown| self.tiered.iter().position(|item| item == shown))
            .unwrap_or(0)
    }

    pub(crate) fn replace(&mut self, tiered: Vec<T>) {
        self.visible = visible_items(&tiered);
        self.tiered = tiered;
        self.save();
    }

    pub(crate) fn edit_visible(&mut self, visible: usize, edit: impl FnOnce(&mut T)) {
        if visible < self.visible.len() {
            let mut tiered = self.tiered.clone();
            edit(&mut tiered[self.tiered_index(visible)]);
            self.replace(tiered);
        }
    }

    pub(crate) fn flush(&self) {
        for file in [&self.user_file, &self.project_file].into_iter().flatten() {
            file.flush();
        }
    }

    pub(crate) fn load(&mut self) {
        let mine = T::user_items(self.user_file.as_ref().and_then(T::read));
        let project = self
            .project_file
            .as_ref()
            .and_then(T::read)
            .unwrap_or_default();
        self.tiered = combine_tiers(project, mine, same_name_ignoring_case);
        self.visible = visible_items(&self.tiered);
    }

    fn save(&self) {
        if let Some(file) = &self.user_file {
            T::write(file, &items_in(&self.tiered, Tier::Mine));
        }
        if let Some(file) = &self.project_file {
            let project = items_in(&self.tiered, Tier::Project);
            if !project.is_empty() || file.path().exists() {
                T::write(file, &project);
            }
        }
    }
}
