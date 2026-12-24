use crate::merge::BlockKey;
use crate::merge::side::{Entry, Side};
use crate::merge::units::{BlockShape, HEAD};
use crate::merge::with_head_id;

const PLACE: [&str; 6] = ["source", "by", "node", "at", "unit", "source-times"];

impl Entry {
    fn place(&self) -> Vec<(String, String)> {
        let units = self.units().into_iter();
        let units = units.filter(|unit| PLACE.contains(&unit.key.as_str()));
        units.map(|unit| (unit.value(), unit.key)).collect()
    }

    fn without_its_change(&self) -> Self {
        let units = self.units().into_iter();
        let units = units.filter(|unit| unit.key == HEAD || PLACE.contains(&unit.key.as_str()));
        let text: String = units.map(|unit| unit.text).collect();
        Self {
            source: text.clone(),
            canonical: text,
            ..self.clone()
        }
    }
}

/// Where both sides started to change the same generated Line, theirs takes the id of ours, and the base has the block
/// with nothing changed. So the two merge field by field.
pub fn match_changes_of_one_line(base: &mut Side, ours: &Side, theirs: &mut Side) {
    let new_in = |side: &Side, other: &Side| -> Vec<(BlockKey, Vec<(String, String)>)> {
        let changes = side.order.iter().filter_map(|key| {
            let entry = side.entries.get(key)?;
            let is_new = !base.entries.contains_key(key) && !other.entries.contains_key(key);
            (entry.shape == BlockShape::Change && is_new).then(|| (key.clone(), entry.place()))
        });
        changes.collect()
    };
    let mut our_changes = new_in(ours, theirs);
    let mut matched = Vec::new();
    for (their_key, place) in new_in(theirs, ours) {
        if let Some(at) = our_changes.iter().position(|(_, ours)| *ours == place) {
            matched.push((our_changes.remove(at).0, their_key));
        }
    }
    for (our_key, their_key) in matched {
        let (BlockKey::Id(our_id), BlockKey::Id(their_id)) = (&our_key, &their_key) else {
            continue;
        };
        let Some(mut entry) = theirs.entries.remove(&their_key) else {
            continue;
        };
        for text in [&mut entry.source, &mut entry.canonical] {
            *text = with_head_id(text, their_id, our_id);
        }
        base.entries
            .insert(our_key.clone(), entry.without_its_change());
        for key in theirs.order.iter_mut().filter(|key| **key == their_key) {
            key.clone_from(&our_key);
        }
        theirs.entries.insert(our_key, entry);
    }
}
