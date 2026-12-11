use hikari_spelling::{Script, Scripts, dictionary_scripts, dominant_script, word_scripts};

// parity: SpellingScripts.WordScriptsComeFromTheLetters
#[test]
fn word_scripts_come_from_the_letters() {
    assert_eq!(word_scripts("Hello"), Scripts::from(Script::Latin));
    assert_eq!(word_scripts("gęś"), Scripts::from(Script::Latin));
    assert_eq!(word_scripts("Đặng"), Scripts::from(Script::Latin));
    assert_eq!(word_scripts("don't"), Scripts::from(Script::Latin));
    assert_eq!(word_scripts("안녕하세요"), Scripts::from(Script::Hangul));
    assert_eq!(word_scripts("வணக்கம்"), Scripts::from(Script::Tamil));
    assert_eq!(word_scripts("สวัสดี"), Scripts::from(Script::Thai));
    assert_eq!(word_scripts("привет"), Scripts::from(Script::Cyrillic));
    assert_eq!(word_scripts("γειά"), Scripts::from(Script::Greek));
    assert_eq!(word_scripts("שלום"), Scripts::from(Script::Hebrew));
    assert_eq!(word_scripts("नमस्ते"), Scripts::from(Script::Devanagari));
    assert_eq!(word_scripts("こんにちは"), Scripts::from(Script::Kana));
    assert_eq!(word_scripts("世界"), Scripts::from(Script::Han));
    assert_eq!(word_scripts("\u{20000}"), Scripts::from(Script::Han));
    assert_eq!(word_scripts("Seoul서울"), Script::Latin | Script::Hangul);
    assert_eq!(word_scripts("e\u{0301}"), Scripts::from(Script::Latin));
    assert!(word_scripts("123").is_empty());
    assert_eq!(word_scripts("١wrold"), Scripts::from(Script::Latin));
    assert_eq!(word_scripts("१wrold"), Scripts::from(Script::Latin));
    assert!(word_scripts("١٢٣۴").is_empty());
    assert!(word_scripts("௧௨௰๕").is_empty());
    assert_eq!(word_scripts("ك١"), Scripts::from(Script::Arabic));
    assert!(word_scripts("\u{0301}").is_empty());
    assert!(word_scripts("Ꭰ").is_empty());
}

// parity: SpellingScripts.DictionaryScriptsComeFromTheSymbol
#[test]
fn dictionary_scripts_come_from_the_symbol() {
    assert_eq!(dictionary_scripts("en_US"), Scripts::from(Script::Latin));
    assert_eq!(dictionary_scripts("pl"), Scripts::from(Script::Latin));
    assert_eq!(dictionary_scripts("pl_PL"), Scripts::from(Script::Latin));
    assert_eq!(
        dictionary_scripts("de_DE_frami"),
        Scripts::from(Script::Latin)
    );
    assert_eq!(dictionary_scripts("ko_KR"), Scripts::from(Script::Hangul));
    assert_eq!(dictionary_scripts("ta"), Scripts::from(Script::Tamil));
    assert_eq!(dictionary_scripts("ta_IN"), Scripts::from(Script::Tamil));
    assert_eq!(dictionary_scripts("th_TH"), Scripts::from(Script::Thai));
    assert_eq!(dictionary_scripts("ru_RU"), Scripts::from(Script::Cyrillic));
    assert_eq!(dictionary_scripts("he_IL"), Scripts::from(Script::Hebrew));
    assert_eq!(dictionary_scripts("ja"), Script::Kana | Script::Han);
    assert_eq!(dictionary_scripts("EN-gb"), Scripts::from(Script::Latin));
    assert_eq!(dictionary_scripts("sr"), Scripts::from(Script::Cyrillic));
    assert_eq!(
        dictionary_scripts("sr_Latn_RS"),
        Scripts::from(Script::Latin)
    );
    assert_eq!(dictionary_scripts("sr-Latn"), Scripts::from(Script::Latin));
    assert!(dictionary_scripts("qq").is_empty());
    assert!(dictionary_scripts("custom-words").is_empty());
    assert!(dictionary_scripts("").is_empty());
}

// parity: SpellingScripts.DominantScriptIsMostLetters
#[test]
fn dominant_script_is_most_letters() {
    assert_eq!(dominant_script("'-ابتثa"), Some(Script::Arabic));
    assert_eq!(
        dominant_script("esianrtolcdugmphbyfvkwz'"),
        Some(Script::Latin)
    );
    assert_eq!(dominant_script("'-0123"), None);
}
