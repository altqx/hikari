use std::collections::BTreeSet;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr;

use hikari_fonts::subset::{SubsetNames, renamed_table};
use skrifa::FontRef;

#[repr(C)]
struct HbBlob {
    _private: [u8; 0],
}

#[repr(C)]
struct HbFace {
    _private: [u8; 0],
}

#[repr(C)]
struct HbSet {
    _private: [u8; 0],
}

#[repr(C)]
struct HbSubsetInput {
    _private: [u8; 0],
}

#[repr(C)]
struct HbUnicodeFuncs {
    _private: [u8; 0],
}

const HB_MEMORY_MODE_DUPLICATE: c_int = 0;
const HB_SUBSET_SETS_UNICODE: c_int = 1;
const HB_SUBSET_SETS_NAME_ID: c_int = 4;
const HB_SUBSET_SETS_NAME_LANG_ID: c_int = 5;
const HB_SUBSET_SETS_LAYOUT_FEATURE_TAG: c_int = 6;
const HB_SUBSET_FLAGS_NAME_LEGACY: c_uint = 0x08;
const HB_SUBSET_FLAGS_NOTDEF_OUTLINE: c_uint = 0x40;
const HB_SUBSET_FLAGS_NO_PRUNE_UNICODE_RANGES: c_uint = 0x100;
const NAME: c_uint = c_uint::from_be_bytes(*b"name");

type HbDestroy = Option<unsafe extern "C" fn(*mut c_void)>;

unsafe extern "C" {
    fn hb_blob_create(
        data: *const c_char,
        length: c_uint,
        mode: c_int,
        user_data: *mut c_void,
        destroy: HbDestroy,
    ) -> *mut HbBlob;
    fn hb_blob_destroy(blob: *mut HbBlob);
    fn hb_blob_get_data(blob: *mut HbBlob, length: *mut c_uint) -> *const c_char;
    fn hb_face_create(blob: *mut HbBlob, index: c_uint) -> *mut HbFace;
    fn hb_face_destroy(face: *mut HbFace);
    fn hb_face_reference_blob(face: *mut HbFace) -> *mut HbBlob;
    fn hb_face_reference_table(face: *const HbFace, tag: c_uint) -> *mut HbBlob;
    fn hb_face_get_table_tags(
        face: *const HbFace,
        start: c_uint,
        count: *mut c_uint,
        tags: *mut c_uint,
    ) -> c_uint;
    fn hb_face_builder_create() -> *mut HbFace;
    fn hb_face_builder_add_table(face: *mut HbFace, tag: c_uint, blob: *mut HbBlob) -> c_int;
    fn hb_set_add(set: *mut HbSet, value: c_uint);
    fn hb_set_clear(set: *mut HbSet);
    fn hb_set_invert(set: *mut HbSet);
    fn hb_unicode_funcs_get_default() -> *mut HbUnicodeFuncs;
    fn hb_unicode_compose(
        funcs: *mut HbUnicodeFuncs,
        a: c_uint,
        b: c_uint,
        ab: *mut c_uint,
    ) -> c_int;
    fn hb_unicode_decompose(
        funcs: *mut HbUnicodeFuncs,
        ab: c_uint,
        a: *mut c_uint,
        b: *mut c_uint,
    ) -> c_int;
    fn hb_subset_input_create_or_fail() -> *mut HbSubsetInput;
    fn hb_subset_input_destroy(input: *mut HbSubsetInput);
    fn hb_subset_input_set(input: *mut HbSubsetInput, which: c_int) -> *mut HbSet;
    fn hb_subset_input_set_flags(input: *mut HbSubsetInput, flags: c_uint);
    fn hb_subset_or_fail(source: *mut HbFace, input: *const HbSubsetInput) -> *mut HbFace;
}

/// Vowels that HarfBuzz's Thai, Lao and Khmer shapers split, which Unicode doesn't.
const SPLIT_BY_SHAPERS: [(c_uint, [c_uint; 2]); 7] = [
    (0x0E33, [0x0E4D, 0x0E32]),
    (0x0EB3, [0x0ECD, 0x0EB2]),
    (0x17BE, [0x17C1, 0x17BE]),
    (0x17BF, [0x17C1, 0x17BF]),
    (0x17C0, [0x17C1, 0x17C0]),
    (0x17C4, [0x17C1, 0x17C4]),
    (0x17C5, [0x17C1, 0x17C5]),
];

struct Blob(*mut HbBlob);

impl Blob {
    fn new(bytes: &[u8]) -> Option<Self> {
        let length = c_uint::try_from(bytes.len()).ok()?;
        let data = bytes.as_ptr().cast();
        // SAFETY: HarfBuzz copies the bytes, and a failed copy gives its empty blob.
        let blob = unsafe {
            hb_blob_create(
                data,
                length,
                HB_MEMORY_MODE_DUPLICATE,
                ptr::null_mut(),
                None,
            )
        };
        Some(Self(blob))
    }

    fn bytes(&self) -> &[u8] {
        let mut length = 0;
        // SAFETY: the blob is alive, and `length` is what its data has.
        let data = unsafe { hb_blob_get_data(self.0, &raw mut length) };
        if data.is_null() {
            return &[];
        }
        // SAFETY: the data stays as it is for as long as the blob lives.
        unsafe { std::slice::from_raw_parts(data.cast(), length as usize) }
    }
}

impl Drop for Blob {
    fn drop(&mut self) {
        // SAFETY: this value owns one reference to the blob.
        unsafe { hb_blob_destroy(self.0) }
    }
}

struct Face(*mut HbFace);

impl Face {
    fn new(font: &[u8], index: u32) -> Option<Self> {
        let blob = Blob::new(font)?;
        // SAFETY: the face takes its own reference to the blob.
        Some(Self(unsafe { hb_face_create(blob.0, index) }))
    }

    fn tables(&self) -> Vec<(c_uint, Blob)> {
        const AT_ONCE: usize = 64;
        let mut tables = Vec::new();
        loop {
            let mut tags = [0; AT_ONCE];
            let mut count = AT_ONCE as c_uint;
            let start = tables.len() as c_uint;
            // SAFETY: `tags` has room for `count` tags.
            unsafe {
                hb_face_get_table_tags(self.0, start, &raw mut count, tags.as_mut_ptr());
            }
            for tag in &tags[..(count as usize).min(AT_ONCE)] {
                // SAFETY: the face is alive, and the caller owns the blob it gives.
                let blob = Blob(unsafe { hb_face_reference_table(self.0, *tag) });
                tables.push((*tag, blob));
            }
            if (count as usize) < AT_ONCE {
                return tables;
            }
        }
    }

    fn blob(&self) -> Blob {
        // SAFETY: the face is alive, and the caller owns the blob it gives.
        Blob(unsafe { hb_face_reference_blob(self.0) })
    }
}

impl Drop for Face {
    fn drop(&mut self) {
        // SAFETY: this value owns one reference to the face.
        unsafe { hb_face_destroy(self.0) }
    }
}

struct Input(*mut HbSubsetInput);

impl Input {
    fn new(characters: &BTreeSet<c_uint>) -> Option<Self> {
        // SAFETY: a failure gives null.
        let input = unsafe { hb_subset_input_create_or_fail() };
        if input.is_null() {
            return None;
        }
        let input = Self(input);
        // SAFETY: the sets belong to the input, which is alive.
        unsafe {
            let unicode = hb_subset_input_set(input.0, HB_SUBSET_SETS_UNICODE);
            for character in characters {
                hb_set_add(unicode, *character);
            }
            for everything in [
                HB_SUBSET_SETS_LAYOUT_FEATURE_TAG,
                HB_SUBSET_SETS_NAME_ID,
                HB_SUBSET_SETS_NAME_LANG_ID,
            ] {
                let set = hb_subset_input_set(input.0, everything);
                hb_set_clear(set);
                hb_set_invert(set);
            }
            hb_subset_input_set_flags(
                input.0,
                HB_SUBSET_FLAGS_NAME_LEGACY
                    | HB_SUBSET_FLAGS_NOTDEF_OUTLINE
                    | HB_SUBSET_FLAGS_NO_PRUNE_UNICODE_RANGES,
            );
        }
        Some(input)
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        // SAFETY: this value owns the input.
        unsafe { hb_subset_input_destroy(self.0) }
    }
}

/// The characters of `text`, the ones HarfBuzz may put in their place, and the ones it falls back
/// to for hyphens, spaces and marks without a letter.
fn characters_to_keep(text: &str) -> BTreeSet<c_uint> {
    let mut keep = BTreeSet::from([0x20, 0xA0, 0x2010, 0x25CC]);
    // SAFETY: HarfBuzz's own functions live as long as the process.
    let funcs = unsafe { hb_unicode_funcs_get_default() };
    let mut before = None;
    for character in text.chars().map(c_uint::from) {
        let mut composed = 0;
        // SAFETY: `composed` is a place for one character.
        let is_composed = |before| unsafe {
            hb_unicode_compose(funcs, before, character, &raw mut composed) != 0
        };
        let is_composed = before.is_some_and(is_composed);
        before = Some(if is_composed { composed } else { character });
        let is_new = keep.insert(character);
        keep.extend(before);
        if !is_new {
            continue;
        }
        let split = SPLIT_BY_SHAPERS
            .iter()
            .find(|(whole, _)| *whole == character);
        keep.extend(split.into_iter().flat_map(|(_, parts)| parts));
        let mut whole = character;
        loop {
            let (mut first, mut mark) = (0, 0);
            // SAFETY: `first` and `mark` are places for one character each.
            let is_split =
                unsafe { hb_unicode_decompose(funcs, whole, &raw mut first, &raw mut mark) != 0 };
            if !is_split || first == whole {
                break;
            }
            keep.extend([first, mark]);
            whole = first;
        }
    }
    keep.remove(&0);
    keep
}

pub fn subset_face(font: &[u8], index: u32, text: &str, names: &SubsetNames) -> Option<Vec<u8>> {
    let whole = Face::new(font, index)?;
    let input = Input::new(&characters_to_keep(text))?;
    // SAFETY: both are alive, and a failure gives null.
    let subset = unsafe { hb_subset_or_fail(whole.0, input.0) };
    if subset.is_null() {
        return None;
    }
    let subset = Face(subset);
    let bytes = subset.blob();
    let name_table = renamed_table(&FontRef::new(bytes.bytes()).ok()?, names);
    // SAFETY: a failure gives HarfBuzz's empty face, which refuses every table.
    let built = Face(unsafe { hb_face_builder_create() });
    for (tag, blob) in subset.tables() {
        let blob = match tag {
            NAME => Blob::new(&name_table)?,
            _ => blob,
        };
        // SAFETY: the builder takes its own reference to the blob.
        if unsafe { hb_face_builder_add_table(built.0, tag, blob.0) } == 0 {
            return None;
        }
    }
    let bytes = built.blob().bytes().to_vec();
    (!bytes.is_empty()).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_of_a_letter_are_kept_with_it() {
        for (text, parts) in [
            ("\u{0BCA}", &[0x0BC6, 0x0BBE][..]),
            ("\u{0E33}", &[0x0E4D, 0x0E32]),
            ("\u{17C4}", &[0x17C1]),
            ("\u{1EAE}", &[0x0102, 0x0041, 0x0306, 0x0301]),
            ("A\u{0301}", &[0x00C1]),
        ] {
            let kept = characters_to_keep(text);
            let all = text.chars().map(c_uint::from).chain(parts.iter().copied());
            for part in all {
                assert!(kept.contains(&part), "{part:04X} of {text}");
            }
        }
    }
}
