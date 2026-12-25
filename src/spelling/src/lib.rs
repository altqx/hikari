#![forbid(unsafe_code)]

mod checker;
pub mod fake;
mod merge_folder;
mod scan;
mod scripts;
mod segment;
mod suggest;
mod user_dict;
mod walk;

pub use checker::{
    DictionaryRequest, InvalidationHandler, LoadedDictionaries, PluginDictionary,
    SharedSpellChecker, SpellCheckStatus, SpellChecker, SpellStatus, SpellingBackend,
    SpellingBackendLoader, WordTier, editor_marks,
};
pub use merge_folder::merge_dictionary_folder;
pub use scan::{
    Misspell, SpellMark, SpellMarkKind, SpellMarks, SpellScratch, check_text,
    check_text_and_brackets, check_text_and_brackets_into, find_misspells, is_all_upper_case,
    legacy_is_number, line_words, replace_misspell, right_case,
};
pub use scripts::{
    Script, Scripts, dictionary_scripts, dominant_script, script_of, scripts_of_dictionary,
    word_scripts,
};
pub use segment::{
    CaseMapping, CustomSegmenter, SpellingText, WordSegment, WordSegmenter,
    ascii_word_segments_into, icu_word_segments_into, legacy_case_mapping, legacy_spelling_text,
};
pub use suggest::{bounded_edit_distance, is_subsequence, suggest_from_words};
pub use user_dict::{
    RemovedUserWords, append_to_project_words, append_to_word_list, append_user_word,
    available_dictionaries, available_dictionaries_in_folders, dictionary_aff_problem,
    dictionary_dic_problem, read_user_dictionary, read_word_list, remove_user_words,
    user_dictionary_entries, user_dictionary_words, write_user_dictionary,
};
pub use walk::{
    FoundMisspell, SpellCheckWalk, WalkOptions, WalkResult, WalkTally, replace_in_editor,
    spells_translation,
};
