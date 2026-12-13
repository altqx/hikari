use hikari_spelling::{Script, Scripts, dominant_script, word_scripts};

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
