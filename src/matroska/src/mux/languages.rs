/// One ISO 639-1 or ISO 639-2 language entry recognised by MKVToolNix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageEntry {
    /// Preferred BCP 47 primary language subtag (ISO 639-1 when one exists, else ISO 639-2).
    pub tag: &'static str,
    /// ISO 639-2 bibliographic code, or empty when none exists.
    pub iso639_2b: &'static str,
    /// ISO 639-2 terminological or ISO 639-3 code.
    pub iso639_2t: &'static str,
    /// English language name from MKVToolNix.
    pub english_name: &'static str,
}

/// Looks up a primary language code (ISO 639-1, ISO 639-2/B, or ISO 639-2/T), ASCII case-insensitively.
pub fn find_language(code: &str) -> Option<&'static LanguageEntry> {
    let code = code.trim();
    if code.is_empty() || code.len() > 3 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    LANGUAGES.iter().find(|entry| {
        entry.tag.eq_ignore_ascii_case(code)
            || (!entry.iso639_2b.is_empty() && entry.iso639_2b.eq_ignore_ascii_case(code))
            || (!entry.iso639_2t.is_empty() && entry.iso639_2t.eq_ignore_ascii_case(code))
    })
}

fn is_reserved_local_use(code: &str) -> bool {
    let [b0, b1, b2] = code.as_bytes() else {
        return false;
    };
    b0.eq_ignore_ascii_case(&b'q')
        && (b'a'..=b't').contains(&b1.to_ascii_lowercase())
        && b2.is_ascii_alphabetic()
}

fn canonical_primary(code: &str) -> Option<String> {
    if let Some(entry) = find_language(code) {
        return Some(entry.tag.to_owned());
    }
    if is_reserved_local_use(code) {
        return Some(code.to_ascii_lowercase());
    }
    None
}

fn is_alpha(sub: &str, len: usize) -> bool {
    sub.len() == len && sub.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_alnum_len(sub: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&sub.len()) && sub.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_variant(sub: &str) -> bool {
    if is_alnum_len(sub, 5, 8) {
        return true;
    }
    sub.len() == 4
        && sub.as_bytes()[0].is_ascii_digit()
        && sub.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn titlecase_ascii(sub: &str) -> String {
    let mut out = String::with_capacity(sub.len());
    let mut chars = sub.chars();
    if let Some(first) = chars.next() {
        out.push(first.to_ascii_uppercase());
        for ch in chars {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

/// Validates a BCP 47 language tag against ISO 639-1/639-2 codes and returns its canonical form.
pub fn canonical_language_tag(tag: &str) -> Option<String> {
    let tag = tag.trim();
    if tag.is_empty() {
        return None;
    }
    let parts: Vec<&str> = tag.split('-').collect();
    let primary = canonical_primary(parts[0])?;
    let mut out = vec![primary];
    let mut idx = 1;

    let mut extlangs = 0;
    while idx < parts.len() && extlangs < 3 && is_alpha(parts[idx], 3) {
        out.push(parts[idx].to_ascii_lowercase());
        idx += 1;
        extlangs += 1;
    }

    if idx < parts.len() && is_alpha(parts[idx], 4) {
        out.push(titlecase_ascii(parts[idx]));
        idx += 1;
    }

    if idx < parts.len()
        && (is_alpha(parts[idx], 2)
            || (parts[idx].len() == 3 && parts[idx].bytes().all(|b| b.is_ascii_digit())))
    {
        out.push(parts[idx].to_ascii_uppercase());
        idx += 1;
    }

    let mut variants: Vec<String> = Vec::new();
    while idx < parts.len() && is_variant(parts[idx]) {
        let lower = parts[idx].to_ascii_lowercase();
        if variants.contains(&lower) {
            return None;
        }
        variants.push(lower.clone());
        out.push(lower);
        idx += 1;
    }

    let mut singletons: Vec<u8> = Vec::new();
    while idx < parts.len() {
        let sub = parts[idx];
        if sub.len() != 1 {
            return None;
        }
        let singleton = sub.as_bytes()[0].to_ascii_lowercase();
        if !singleton.is_ascii_alphanumeric() {
            return None;
        }
        if singleton == b'x' {
            out.push("x".to_owned());
            idx += 1;
            let start = idx;
            while idx < parts.len() && is_alnum_len(parts[idx], 1, 8) {
                out.push(parts[idx].to_ascii_lowercase());
                idx += 1;
            }
            if idx == start || idx != parts.len() {
                return None;
            }
            break;
        }
        if singletons.contains(&singleton) {
            return None;
        }
        singletons.push(singleton);
        out.push((singleton as char).to_string());
        idx += 1;
        let start = idx;
        while idx < parts.len() && is_alnum_len(parts[idx], 2, 8) {
            out.push(parts[idx].to_ascii_lowercase());
            idx += 1;
        }
        if idx == start {
            return None;
        }
    }

    Some(out.join("-"))
}

/// Returns whether `tag` is a valid non-empty BCP 47 language tag recognised by MKVToolNix.
pub fn is_valid_bcp47_language(tag: &str) -> bool {
    canonical_language_tag(tag).is_some()
}

/// ISO 639-1 and ISO 639-2 languages recognised by MKVToolNix (plus `cmn` and `yue`).
pub const LANGUAGES: &[LanguageEntry] = &[
    LanguageEntry {
        tag: "ab",
        iso639_2b: "abk",
        iso639_2t: "abk",
        english_name: "Abkhazian",
    },
    LanguageEntry {
        tag: "ace",
        iso639_2b: "ace",
        iso639_2t: "ace",
        english_name: "Achinese",
    },
    LanguageEntry {
        tag: "ach",
        iso639_2b: "ach",
        iso639_2t: "ach",
        english_name: "Acoli",
    },
    LanguageEntry {
        tag: "ada",
        iso639_2b: "ada",
        iso639_2t: "ada",
        english_name: "Adangme",
    },
    LanguageEntry {
        tag: "ady",
        iso639_2b: "ady",
        iso639_2t: "ady",
        english_name: "Adyghe",
    },
    LanguageEntry {
        tag: "aa",
        iso639_2b: "aar",
        iso639_2t: "aar",
        english_name: "Afar",
    },
    LanguageEntry {
        tag: "afh",
        iso639_2b: "afh",
        iso639_2t: "afh",
        english_name: "Afrihili",
    },
    LanguageEntry {
        tag: "af",
        iso639_2b: "afr",
        iso639_2t: "afr",
        english_name: "Afrikaans",
    },
    LanguageEntry {
        tag: "afa",
        iso639_2b: "afa",
        iso639_2t: "afa",
        english_name: "Afro-Asiatic languages",
    },
    LanguageEntry {
        tag: "ain",
        iso639_2b: "ain",
        iso639_2t: "ain",
        english_name: "Ainu (Japan)",
    },
    LanguageEntry {
        tag: "ak",
        iso639_2b: "aka",
        iso639_2t: "aka",
        english_name: "Akan",
    },
    LanguageEntry {
        tag: "akk",
        iso639_2b: "akk",
        iso639_2t: "akk",
        english_name: "Akkadian",
    },
    LanguageEntry {
        tag: "sq",
        iso639_2b: "alb",
        iso639_2t: "sqi",
        english_name: "Albanian",
    },
    LanguageEntry {
        tag: "ale",
        iso639_2b: "ale",
        iso639_2t: "ale",
        english_name: "Aleut",
    },
    LanguageEntry {
        tag: "alg",
        iso639_2b: "alg",
        iso639_2t: "alg",
        english_name: "Algonquian languages",
    },
    LanguageEntry {
        tag: "tut",
        iso639_2b: "tut",
        iso639_2t: "tut",
        english_name: "Altaic languages",
    },
    LanguageEntry {
        tag: "am",
        iso639_2b: "amh",
        iso639_2t: "amh",
        english_name: "Amharic",
    },
    LanguageEntry {
        tag: "anp",
        iso639_2b: "anp",
        iso639_2t: "anp",
        english_name: "Angika",
    },
    LanguageEntry {
        tag: "apa",
        iso639_2b: "apa",
        iso639_2t: "apa",
        english_name: "Apache languages",
    },
    LanguageEntry {
        tag: "ar",
        iso639_2b: "ara",
        iso639_2t: "ara",
        english_name: "Arabic",
    },
    LanguageEntry {
        tag: "an",
        iso639_2b: "arg",
        iso639_2t: "arg",
        english_name: "Aragonese",
    },
    LanguageEntry {
        tag: "arp",
        iso639_2b: "arp",
        iso639_2t: "arp",
        english_name: "Arapaho",
    },
    LanguageEntry {
        tag: "arw",
        iso639_2b: "arw",
        iso639_2t: "arw",
        english_name: "Arawak",
    },
    LanguageEntry {
        tag: "hy",
        iso639_2b: "arm",
        iso639_2t: "hye",
        english_name: "Armenian",
    },
    LanguageEntry {
        tag: "art",
        iso639_2b: "art",
        iso639_2t: "art",
        english_name: "Artificial languages",
    },
    LanguageEntry {
        tag: "as",
        iso639_2b: "asm",
        iso639_2t: "asm",
        english_name: "Assamese",
    },
    LanguageEntry {
        tag: "ast",
        iso639_2b: "ast",
        iso639_2t: "ast",
        english_name: "Asturian",
    },
    LanguageEntry {
        tag: "ath",
        iso639_2b: "ath",
        iso639_2t: "ath",
        english_name: "Athapascan languages",
    },
    LanguageEntry {
        tag: "aus",
        iso639_2b: "aus",
        iso639_2t: "aus",
        english_name: "Australian languages",
    },
    LanguageEntry {
        tag: "map",
        iso639_2b: "map",
        iso639_2t: "map",
        english_name: "Austronesian languages",
    },
    LanguageEntry {
        tag: "av",
        iso639_2b: "ava",
        iso639_2t: "ava",
        english_name: "Avaric",
    },
    LanguageEntry {
        tag: "ae",
        iso639_2b: "ave",
        iso639_2t: "ave",
        english_name: "Avestan",
    },
    LanguageEntry {
        tag: "awa",
        iso639_2b: "awa",
        iso639_2t: "awa",
        english_name: "Awadhi",
    },
    LanguageEntry {
        tag: "ay",
        iso639_2b: "aym",
        iso639_2t: "aym",
        english_name: "Aymara",
    },
    LanguageEntry {
        tag: "az",
        iso639_2b: "aze",
        iso639_2t: "aze",
        english_name: "Azerbaijani",
    },
    LanguageEntry {
        tag: "ban",
        iso639_2b: "ban",
        iso639_2t: "ban",
        english_name: "Balinese",
    },
    LanguageEntry {
        tag: "bat",
        iso639_2b: "bat",
        iso639_2t: "bat",
        english_name: "Baltic languages",
    },
    LanguageEntry {
        tag: "bal",
        iso639_2b: "bal",
        iso639_2t: "bal",
        english_name: "Baluchi",
    },
    LanguageEntry {
        tag: "bm",
        iso639_2b: "bam",
        iso639_2t: "bam",
        english_name: "Bambara",
    },
    LanguageEntry {
        tag: "bai",
        iso639_2b: "bai",
        iso639_2t: "bai",
        english_name: "Bamileke languages",
    },
    LanguageEntry {
        tag: "bad",
        iso639_2b: "bad",
        iso639_2t: "bad",
        english_name: "Banda languages",
    },
    LanguageEntry {
        tag: "bnt",
        iso639_2b: "bnt",
        iso639_2t: "bnt",
        english_name: "Bantu languages",
    },
    LanguageEntry {
        tag: "bas",
        iso639_2b: "bas",
        iso639_2t: "bas",
        english_name: "Basa (Cameroon)",
    },
    LanguageEntry {
        tag: "ba",
        iso639_2b: "bak",
        iso639_2t: "bak",
        english_name: "Bashkir",
    },
    LanguageEntry {
        tag: "eu",
        iso639_2b: "baq",
        iso639_2t: "eus",
        english_name: "Basque",
    },
    LanguageEntry {
        tag: "btk",
        iso639_2b: "btk",
        iso639_2t: "btk",
        english_name: "Batak languages",
    },
    LanguageEntry {
        tag: "bej",
        iso639_2b: "bej",
        iso639_2t: "bej",
        english_name: "Beja",
    },
    LanguageEntry {
        tag: "be",
        iso639_2b: "bel",
        iso639_2t: "bel",
        english_name: "Belarusian",
    },
    LanguageEntry {
        tag: "bem",
        iso639_2b: "bem",
        iso639_2t: "bem",
        english_name: "Bemba (Zambia)",
    },
    LanguageEntry {
        tag: "bn",
        iso639_2b: "ben",
        iso639_2t: "ben",
        english_name: "Bengali",
    },
    LanguageEntry {
        tag: "ber",
        iso639_2b: "ber",
        iso639_2t: "ber",
        english_name: "Berber languages",
    },
    LanguageEntry {
        tag: "bho",
        iso639_2b: "bho",
        iso639_2t: "bho",
        english_name: "Bhojpuri",
    },
    LanguageEntry {
        tag: "bih",
        iso639_2b: "bih",
        iso639_2t: "bih",
        english_name: "Bihari languages",
    },
    LanguageEntry {
        tag: "bik",
        iso639_2b: "bik",
        iso639_2t: "bik",
        english_name: "Bikol",
    },
    LanguageEntry {
        tag: "byn",
        iso639_2b: "byn",
        iso639_2t: "byn",
        english_name: "Bilin",
    },
    LanguageEntry {
        tag: "bin",
        iso639_2b: "bin",
        iso639_2t: "bin",
        english_name: "Bini",
    },
    LanguageEntry {
        tag: "bi",
        iso639_2b: "bis",
        iso639_2t: "bis",
        english_name: "Bislama",
    },
    LanguageEntry {
        tag: "zbl",
        iso639_2b: "zbl",
        iso639_2t: "zbl",
        english_name: "Blissymbols",
    },
    LanguageEntry {
        tag: "bs",
        iso639_2b: "bos",
        iso639_2t: "bos",
        english_name: "Bosnian",
    },
    LanguageEntry {
        tag: "bra",
        iso639_2b: "bra",
        iso639_2t: "bra",
        english_name: "Braj",
    },
    LanguageEntry {
        tag: "br",
        iso639_2b: "bre",
        iso639_2t: "bre",
        english_name: "Breton",
    },
    LanguageEntry {
        tag: "bug",
        iso639_2b: "bug",
        iso639_2t: "bug",
        english_name: "Buginese",
    },
    LanguageEntry {
        tag: "bg",
        iso639_2b: "bul",
        iso639_2t: "bul",
        english_name: "Bulgarian",
    },
    LanguageEntry {
        tag: "bua",
        iso639_2b: "bua",
        iso639_2t: "bua",
        english_name: "Buriat",
    },
    LanguageEntry {
        tag: "my",
        iso639_2b: "bur",
        iso639_2t: "mya",
        english_name: "Burmese",
    },
    LanguageEntry {
        tag: "cad",
        iso639_2b: "cad",
        iso639_2t: "cad",
        english_name: "Caddo",
    },
    LanguageEntry {
        tag: "ca",
        iso639_2b: "cat",
        iso639_2t: "cat",
        english_name: "Catalan",
    },
    LanguageEntry {
        tag: "cau",
        iso639_2b: "cau",
        iso639_2t: "cau",
        english_name: "Caucasian languages",
    },
    LanguageEntry {
        tag: "ceb",
        iso639_2b: "ceb",
        iso639_2t: "ceb",
        english_name: "Cebuano",
    },
    LanguageEntry {
        tag: "cel",
        iso639_2b: "cel",
        iso639_2t: "cel",
        english_name: "Celtic languages",
    },
    LanguageEntry {
        tag: "cai",
        iso639_2b: "cai",
        iso639_2t: "cai",
        english_name: "Central American Indian languages",
    },
    LanguageEntry {
        tag: "chg",
        iso639_2b: "chg",
        iso639_2t: "chg",
        english_name: "Chagatai",
    },
    LanguageEntry {
        tag: "cmc",
        iso639_2b: "cmc",
        iso639_2t: "cmc",
        english_name: "Chamic languages",
    },
    LanguageEntry {
        tag: "ch",
        iso639_2b: "cha",
        iso639_2t: "cha",
        english_name: "Chamorro",
    },
    LanguageEntry {
        tag: "ce",
        iso639_2b: "che",
        iso639_2t: "che",
        english_name: "Chechen",
    },
    LanguageEntry {
        tag: "chr",
        iso639_2b: "chr",
        iso639_2t: "chr",
        english_name: "Cherokee",
    },
    LanguageEntry {
        tag: "chy",
        iso639_2b: "chy",
        iso639_2t: "chy",
        english_name: "Cheyenne",
    },
    LanguageEntry {
        tag: "chb",
        iso639_2b: "chb",
        iso639_2t: "chb",
        english_name: "Chibcha",
    },
    LanguageEntry {
        tag: "zh",
        iso639_2b: "chi",
        iso639_2t: "zho",
        english_name: "Chinese",
    },
    LanguageEntry {
        tag: "chn",
        iso639_2b: "chn",
        iso639_2t: "chn",
        english_name: "Chinook jargon",
    },
    LanguageEntry {
        tag: "chp",
        iso639_2b: "chp",
        iso639_2t: "chp",
        english_name: "Chipewyan",
    },
    LanguageEntry {
        tag: "cho",
        iso639_2b: "cho",
        iso639_2t: "cho",
        english_name: "Choctaw",
    },
    LanguageEntry {
        tag: "cu",
        iso639_2b: "chu",
        iso639_2t: "chu",
        english_name: "Church Slavic",
    },
    LanguageEntry {
        tag: "chk",
        iso639_2b: "chk",
        iso639_2t: "chk",
        english_name: "Chuukese",
    },
    LanguageEntry {
        tag: "cv",
        iso639_2b: "chv",
        iso639_2t: "chv",
        english_name: "Chuvash",
    },
    LanguageEntry {
        tag: "nwc",
        iso639_2b: "nwc",
        iso639_2t: "nwc",
        english_name: "Classical Newari",
    },
    LanguageEntry {
        tag: "syc",
        iso639_2b: "syc",
        iso639_2t: "syc",
        english_name: "Classical Syriac",
    },
    LanguageEntry {
        tag: "cop",
        iso639_2b: "cop",
        iso639_2t: "cop",
        english_name: "Coptic",
    },
    LanguageEntry {
        tag: "kw",
        iso639_2b: "cor",
        iso639_2t: "cor",
        english_name: "Cornish",
    },
    LanguageEntry {
        tag: "co",
        iso639_2b: "cos",
        iso639_2t: "cos",
        english_name: "Corsican",
    },
    LanguageEntry {
        tag: "cr",
        iso639_2b: "cre",
        iso639_2t: "cre",
        english_name: "Cree",
    },
    LanguageEntry {
        tag: "mus",
        iso639_2b: "mus",
        iso639_2t: "mus",
        english_name: "Creek",
    },
    LanguageEntry {
        tag: "crp",
        iso639_2b: "crp",
        iso639_2t: "crp",
        english_name: "Creoles and pidgins",
    },
    LanguageEntry {
        tag: "cpe",
        iso639_2b: "cpe",
        iso639_2t: "cpe",
        english_name: "Creoles and pidgins, English based",
    },
    LanguageEntry {
        tag: "cpf",
        iso639_2b: "cpf",
        iso639_2t: "cpf",
        english_name: "Creoles and pidgins, French-based",
    },
    LanguageEntry {
        tag: "cpp",
        iso639_2b: "cpp",
        iso639_2t: "cpp",
        english_name: "Creoles and pidgins, Portuguese-based",
    },
    LanguageEntry {
        tag: "crh",
        iso639_2b: "crh",
        iso639_2t: "crh",
        english_name: "Crimean Tatar",
    },
    LanguageEntry {
        tag: "hr",
        iso639_2b: "hrv",
        iso639_2t: "hrv",
        english_name: "Croatian",
    },
    LanguageEntry {
        tag: "cus",
        iso639_2b: "cus",
        iso639_2t: "cus",
        english_name: "Cushitic languages",
    },
    LanguageEntry {
        tag: "cs",
        iso639_2b: "cze",
        iso639_2t: "ces",
        english_name: "Czech",
    },
    LanguageEntry {
        tag: "dak",
        iso639_2b: "dak",
        iso639_2t: "dak",
        english_name: "Dakota",
    },
    LanguageEntry {
        tag: "da",
        iso639_2b: "dan",
        iso639_2t: "dan",
        english_name: "Danish",
    },
    LanguageEntry {
        tag: "dar",
        iso639_2b: "dar",
        iso639_2t: "dar",
        english_name: "Dargwa",
    },
    LanguageEntry {
        tag: "del",
        iso639_2b: "del",
        iso639_2t: "del",
        english_name: "Delaware",
    },
    LanguageEntry {
        tag: "dv",
        iso639_2b: "div",
        iso639_2t: "div",
        english_name: "Dhivehi",
    },
    LanguageEntry {
        tag: "din",
        iso639_2b: "din",
        iso639_2t: "din",
        english_name: "Dinka",
    },
    LanguageEntry {
        tag: "doi",
        iso639_2b: "doi",
        iso639_2t: "doi",
        english_name: "Dogri (macrolanguage)",
    },
    LanguageEntry {
        tag: "dra",
        iso639_2b: "dra",
        iso639_2t: "dra",
        english_name: "Dravidian languages",
    },
    LanguageEntry {
        tag: "dua",
        iso639_2b: "dua",
        iso639_2t: "dua",
        english_name: "Duala",
    },
    LanguageEntry {
        tag: "nl",
        iso639_2b: "dut",
        iso639_2t: "nld",
        english_name: "Dutch",
    },
    LanguageEntry {
        tag: "dyu",
        iso639_2b: "dyu",
        iso639_2t: "dyu",
        english_name: "Dyula",
    },
    LanguageEntry {
        tag: "dz",
        iso639_2b: "dzo",
        iso639_2t: "dzo",
        english_name: "Dzongkha",
    },
    LanguageEntry {
        tag: "frs",
        iso639_2b: "frs",
        iso639_2t: "frs",
        english_name: "Eastern Frisian",
    },
    LanguageEntry {
        tag: "efi",
        iso639_2b: "efi",
        iso639_2t: "efi",
        english_name: "Efik",
    },
    LanguageEntry {
        tag: "egy",
        iso639_2b: "egy",
        iso639_2t: "egy",
        english_name: "Egyptian (Ancient)",
    },
    LanguageEntry {
        tag: "eka",
        iso639_2b: "eka",
        iso639_2t: "eka",
        english_name: "Ekajuk",
    },
    LanguageEntry {
        tag: "elx",
        iso639_2b: "elx",
        iso639_2t: "elx",
        english_name: "Elamite",
    },
    LanguageEntry {
        tag: "en",
        iso639_2b: "eng",
        iso639_2t: "eng",
        english_name: "English",
    },
    LanguageEntry {
        tag: "myv",
        iso639_2b: "myv",
        iso639_2t: "myv",
        english_name: "Erzya",
    },
    LanguageEntry {
        tag: "eo",
        iso639_2b: "epo",
        iso639_2t: "epo",
        english_name: "Esperanto",
    },
    LanguageEntry {
        tag: "et",
        iso639_2b: "est",
        iso639_2t: "est",
        english_name: "Estonian",
    },
    LanguageEntry {
        tag: "ee",
        iso639_2b: "ewe",
        iso639_2t: "ewe",
        english_name: "Ewe",
    },
    LanguageEntry {
        tag: "ewo",
        iso639_2b: "ewo",
        iso639_2t: "ewo",
        english_name: "Ewondo",
    },
    LanguageEntry {
        tag: "fan",
        iso639_2b: "fan",
        iso639_2t: "fan",
        english_name: "Fang (Equatorial Guinea)",
    },
    LanguageEntry {
        tag: "fat",
        iso639_2b: "fat",
        iso639_2t: "fat",
        english_name: "Fanti",
    },
    LanguageEntry {
        tag: "fo",
        iso639_2b: "fao",
        iso639_2t: "fao",
        english_name: "Faroese",
    },
    LanguageEntry {
        tag: "fj",
        iso639_2b: "fij",
        iso639_2t: "fij",
        english_name: "Fijian",
    },
    LanguageEntry {
        tag: "fil",
        iso639_2b: "fil",
        iso639_2t: "fil",
        english_name: "Filipino",
    },
    LanguageEntry {
        tag: "fi",
        iso639_2b: "fin",
        iso639_2t: "fin",
        english_name: "Finnish",
    },
    LanguageEntry {
        tag: "fiu",
        iso639_2b: "fiu",
        iso639_2t: "fiu",
        english_name: "Finno-Ugrian languages",
    },
    LanguageEntry {
        tag: "fon",
        iso639_2b: "fon",
        iso639_2t: "fon",
        english_name: "Fon",
    },
    LanguageEntry {
        tag: "fr",
        iso639_2b: "fre",
        iso639_2t: "fra",
        english_name: "French",
    },
    LanguageEntry {
        tag: "fur",
        iso639_2b: "fur",
        iso639_2t: "fur",
        english_name: "Friulian",
    },
    LanguageEntry {
        tag: "ff",
        iso639_2b: "ful",
        iso639_2t: "ful",
        english_name: "Fulah",
    },
    LanguageEntry {
        tag: "gaa",
        iso639_2b: "gaa",
        iso639_2t: "gaa",
        english_name: "Ga",
    },
    LanguageEntry {
        tag: "car",
        iso639_2b: "car",
        iso639_2t: "car",
        english_name: "Galibi Carib",
    },
    LanguageEntry {
        tag: "gl",
        iso639_2b: "glg",
        iso639_2t: "glg",
        english_name: "Galician",
    },
    LanguageEntry {
        tag: "lg",
        iso639_2b: "lug",
        iso639_2t: "lug",
        english_name: "Ganda",
    },
    LanguageEntry {
        tag: "gay",
        iso639_2b: "gay",
        iso639_2t: "gay",
        english_name: "Gayo",
    },
    LanguageEntry {
        tag: "gba",
        iso639_2b: "gba",
        iso639_2t: "gba",
        english_name: "Gbaya (Central African Republic)",
    },
    LanguageEntry {
        tag: "gez",
        iso639_2b: "gez",
        iso639_2t: "gez",
        english_name: "Geez",
    },
    LanguageEntry {
        tag: "ka",
        iso639_2b: "geo",
        iso639_2t: "kat",
        english_name: "Georgian",
    },
    LanguageEntry {
        tag: "de",
        iso639_2b: "ger",
        iso639_2t: "deu",
        english_name: "German",
    },
    LanguageEntry {
        tag: "gem",
        iso639_2b: "gem",
        iso639_2t: "gem",
        english_name: "Germanic languages",
    },
    LanguageEntry {
        tag: "gil",
        iso639_2b: "gil",
        iso639_2t: "gil",
        english_name: "Gilbertese",
    },
    LanguageEntry {
        tag: "gon",
        iso639_2b: "gon",
        iso639_2t: "gon",
        english_name: "Gondi",
    },
    LanguageEntry {
        tag: "gor",
        iso639_2b: "gor",
        iso639_2t: "gor",
        english_name: "Gorontalo",
    },
    LanguageEntry {
        tag: "got",
        iso639_2b: "got",
        iso639_2t: "got",
        english_name: "Gothic",
    },
    LanguageEntry {
        tag: "grb",
        iso639_2b: "grb",
        iso639_2t: "grb",
        english_name: "Grebo",
    },
    LanguageEntry {
        tag: "grc",
        iso639_2b: "grc",
        iso639_2t: "grc",
        english_name: "Greek (ancient, -1453)",
    },
    LanguageEntry {
        tag: "el",
        iso639_2b: "gre",
        iso639_2t: "ell",
        english_name: "Greek (modern, 1453-)",
    },
    LanguageEntry {
        tag: "gn",
        iso639_2b: "grn",
        iso639_2t: "grn",
        english_name: "Guarani",
    },
    LanguageEntry {
        tag: "gu",
        iso639_2b: "guj",
        iso639_2t: "guj",
        english_name: "Gujarati",
    },
    LanguageEntry {
        tag: "gwi",
        iso639_2b: "gwi",
        iso639_2t: "gwi",
        english_name: "Gwichʼin",
    },
    LanguageEntry {
        tag: "hai",
        iso639_2b: "hai",
        iso639_2t: "hai",
        english_name: "Haida",
    },
    LanguageEntry {
        tag: "ht",
        iso639_2b: "hat",
        iso639_2t: "hat",
        english_name: "Haitian",
    },
    LanguageEntry {
        tag: "ha",
        iso639_2b: "hau",
        iso639_2t: "hau",
        english_name: "Hausa",
    },
    LanguageEntry {
        tag: "haw",
        iso639_2b: "haw",
        iso639_2t: "haw",
        english_name: "Hawaiian",
    },
    LanguageEntry {
        tag: "he",
        iso639_2b: "heb",
        iso639_2t: "heb",
        english_name: "Hebrew",
    },
    LanguageEntry {
        tag: "hz",
        iso639_2b: "her",
        iso639_2t: "her",
        english_name: "Herero",
    },
    LanguageEntry {
        tag: "hil",
        iso639_2b: "hil",
        iso639_2t: "hil",
        english_name: "Hiligaynon",
    },
    LanguageEntry {
        tag: "him",
        iso639_2b: "him",
        iso639_2t: "him",
        english_name: "Himachali languages; Western Pahari languages",
    },
    LanguageEntry {
        tag: "hi",
        iso639_2b: "hin",
        iso639_2t: "hin",
        english_name: "Hindi",
    },
    LanguageEntry {
        tag: "ho",
        iso639_2b: "hmo",
        iso639_2t: "hmo",
        english_name: "Hiri Motu",
    },
    LanguageEntry {
        tag: "hit",
        iso639_2b: "hit",
        iso639_2t: "hit",
        english_name: "Hittite",
    },
    LanguageEntry {
        tag: "hmn",
        iso639_2b: "hmn",
        iso639_2t: "hmn",
        english_name: "Hmong",
    },
    LanguageEntry {
        tag: "hu",
        iso639_2b: "hun",
        iso639_2t: "hun",
        english_name: "Hungarian",
    },
    LanguageEntry {
        tag: "hup",
        iso639_2b: "hup",
        iso639_2t: "hup",
        english_name: "Hupa",
    },
    LanguageEntry {
        tag: "iba",
        iso639_2b: "iba",
        iso639_2t: "iba",
        english_name: "Iban",
    },
    LanguageEntry {
        tag: "is",
        iso639_2b: "ice",
        iso639_2t: "isl",
        english_name: "Icelandic",
    },
    LanguageEntry {
        tag: "io",
        iso639_2b: "ido",
        iso639_2t: "ido",
        english_name: "Ido",
    },
    LanguageEntry {
        tag: "ig",
        iso639_2b: "ibo",
        iso639_2t: "ibo",
        english_name: "Igbo",
    },
    LanguageEntry {
        tag: "ijo",
        iso639_2b: "ijo",
        iso639_2t: "ijo",
        english_name: "Ijo languages",
    },
    LanguageEntry {
        tag: "ilo",
        iso639_2b: "ilo",
        iso639_2t: "ilo",
        english_name: "Iloko",
    },
    LanguageEntry {
        tag: "smn",
        iso639_2b: "smn",
        iso639_2t: "smn",
        english_name: "Inari Sami",
    },
    LanguageEntry {
        tag: "inc",
        iso639_2b: "inc",
        iso639_2t: "inc",
        english_name: "Indic languages",
    },
    LanguageEntry {
        tag: "ine",
        iso639_2b: "ine",
        iso639_2t: "ine",
        english_name: "Indo-European languages",
    },
    LanguageEntry {
        tag: "id",
        iso639_2b: "ind",
        iso639_2t: "ind",
        english_name: "Indonesian",
    },
    LanguageEntry {
        tag: "inh",
        iso639_2b: "inh",
        iso639_2t: "inh",
        english_name: "Ingush",
    },
    LanguageEntry {
        tag: "ia",
        iso639_2b: "ina",
        iso639_2t: "ina",
        english_name: "Interlingua (International Auxiliary Language Association)",
    },
    LanguageEntry {
        tag: "ie",
        iso639_2b: "ile",
        iso639_2t: "ile",
        english_name: "Interlingue",
    },
    LanguageEntry {
        tag: "iu",
        iso639_2b: "iku",
        iso639_2t: "iku",
        english_name: "Inuktitut",
    },
    LanguageEntry {
        tag: "ik",
        iso639_2b: "ipk",
        iso639_2t: "ipk",
        english_name: "Inupiaq",
    },
    LanguageEntry {
        tag: "ira",
        iso639_2b: "ira",
        iso639_2t: "ira",
        english_name: "Iranian languages",
    },
    LanguageEntry {
        tag: "ga",
        iso639_2b: "gle",
        iso639_2t: "gle",
        english_name: "Irish",
    },
    LanguageEntry {
        tag: "iro",
        iso639_2b: "iro",
        iso639_2t: "iro",
        english_name: "Iroquoian languages",
    },
    LanguageEntry {
        tag: "it",
        iso639_2b: "ita",
        iso639_2t: "ita",
        english_name: "Italian",
    },
    LanguageEntry {
        tag: "ja",
        iso639_2b: "jpn",
        iso639_2t: "jpn",
        english_name: "Japanese",
    },
    LanguageEntry {
        tag: "jv",
        iso639_2b: "jav",
        iso639_2t: "jav",
        english_name: "Javanese",
    },
    LanguageEntry {
        tag: "jrb",
        iso639_2b: "jrb",
        iso639_2t: "jrb",
        english_name: "Judeo-Arabic",
    },
    LanguageEntry {
        tag: "jpr",
        iso639_2b: "jpr",
        iso639_2t: "jpr",
        english_name: "Judeo-Persian",
    },
    LanguageEntry {
        tag: "kbd",
        iso639_2b: "kbd",
        iso639_2t: "kbd",
        english_name: "Kabardian",
    },
    LanguageEntry {
        tag: "kab",
        iso639_2b: "kab",
        iso639_2t: "kab",
        english_name: "Kabyle",
    },
    LanguageEntry {
        tag: "kac",
        iso639_2b: "kac",
        iso639_2t: "kac",
        english_name: "Kachin",
    },
    LanguageEntry {
        tag: "kl",
        iso639_2b: "kal",
        iso639_2t: "kal",
        english_name: "Kalaallisut",
    },
    LanguageEntry {
        tag: "xal",
        iso639_2b: "xal",
        iso639_2t: "xal",
        english_name: "Kalmyk",
    },
    LanguageEntry {
        tag: "kam",
        iso639_2b: "kam",
        iso639_2t: "kam",
        english_name: "Kamba (Kenya)",
    },
    LanguageEntry {
        tag: "kn",
        iso639_2b: "kan",
        iso639_2t: "kan",
        english_name: "Kannada",
    },
    LanguageEntry {
        tag: "kr",
        iso639_2b: "kau",
        iso639_2t: "kau",
        english_name: "Kanuri",
    },
    LanguageEntry {
        tag: "kaa",
        iso639_2b: "kaa",
        iso639_2t: "kaa",
        english_name: "Kara-Kalpak",
    },
    LanguageEntry {
        tag: "krc",
        iso639_2b: "krc",
        iso639_2t: "krc",
        english_name: "Karachay-Balkar",
    },
    LanguageEntry {
        tag: "krl",
        iso639_2b: "krl",
        iso639_2t: "krl",
        english_name: "Karelian",
    },
    LanguageEntry {
        tag: "kar",
        iso639_2b: "kar",
        iso639_2t: "kar",
        english_name: "Karen languages",
    },
    LanguageEntry {
        tag: "ks",
        iso639_2b: "kas",
        iso639_2t: "kas",
        english_name: "Kashmiri",
    },
    LanguageEntry {
        tag: "csb",
        iso639_2b: "csb",
        iso639_2t: "csb",
        english_name: "Kashubian",
    },
    LanguageEntry {
        tag: "kaw",
        iso639_2b: "kaw",
        iso639_2t: "kaw",
        english_name: "Kawi",
    },
    LanguageEntry {
        tag: "kk",
        iso639_2b: "kaz",
        iso639_2t: "kaz",
        english_name: "Kazakh",
    },
    LanguageEntry {
        tag: "kha",
        iso639_2b: "kha",
        iso639_2t: "kha",
        english_name: "Khasi",
    },
    LanguageEntry {
        tag: "km",
        iso639_2b: "khm",
        iso639_2t: "khm",
        english_name: "Khmer",
    },
    LanguageEntry {
        tag: "khi",
        iso639_2b: "khi",
        iso639_2t: "khi",
        english_name: "Khoisan languages",
    },
    LanguageEntry {
        tag: "kho",
        iso639_2b: "kho",
        iso639_2t: "kho",
        english_name: "Khotanese",
    },
    LanguageEntry {
        tag: "ki",
        iso639_2b: "kik",
        iso639_2t: "kik",
        english_name: "Kikuyu",
    },
    LanguageEntry {
        tag: "kmb",
        iso639_2b: "kmb",
        iso639_2t: "kmb",
        english_name: "Kimbundu",
    },
    LanguageEntry {
        tag: "rw",
        iso639_2b: "kin",
        iso639_2t: "kin",
        english_name: "Kinyarwanda",
    },
    LanguageEntry {
        tag: "ky",
        iso639_2b: "kir",
        iso639_2t: "kir",
        english_name: "Kirghiz",
    },
    LanguageEntry {
        tag: "tlh",
        iso639_2b: "tlh",
        iso639_2t: "tlh",
        english_name: "Klingon",
    },
    LanguageEntry {
        tag: "kv",
        iso639_2b: "kom",
        iso639_2t: "kom",
        english_name: "Komi",
    },
    LanguageEntry {
        tag: "kg",
        iso639_2b: "kon",
        iso639_2t: "kon",
        english_name: "Kongo",
    },
    LanguageEntry {
        tag: "kok",
        iso639_2b: "kok",
        iso639_2t: "kok",
        english_name: "Konkani (macrolanguage)",
    },
    LanguageEntry {
        tag: "ko",
        iso639_2b: "kor",
        iso639_2t: "kor",
        english_name: "Korean",
    },
    LanguageEntry {
        tag: "kos",
        iso639_2b: "kos",
        iso639_2t: "kos",
        english_name: "Kosraean",
    },
    LanguageEntry {
        tag: "kpe",
        iso639_2b: "kpe",
        iso639_2t: "kpe",
        english_name: "Kpelle",
    },
    LanguageEntry {
        tag: "kro",
        iso639_2b: "kro",
        iso639_2t: "kro",
        english_name: "Kru languages",
    },
    LanguageEntry {
        tag: "kj",
        iso639_2b: "kua",
        iso639_2t: "kua",
        english_name: "Kuanyama",
    },
    LanguageEntry {
        tag: "kum",
        iso639_2b: "kum",
        iso639_2t: "kum",
        english_name: "Kumyk",
    },
    LanguageEntry {
        tag: "ku",
        iso639_2b: "kur",
        iso639_2t: "kur",
        english_name: "Kurdish",
    },
    LanguageEntry {
        tag: "kru",
        iso639_2b: "kru",
        iso639_2t: "kru",
        english_name: "Kurukh",
    },
    LanguageEntry {
        tag: "kut",
        iso639_2b: "kut",
        iso639_2t: "kut",
        english_name: "Kutenai",
    },
    LanguageEntry {
        tag: "lad",
        iso639_2b: "lad",
        iso639_2t: "lad",
        english_name: "Ladino",
    },
    LanguageEntry {
        tag: "lah",
        iso639_2b: "lah",
        iso639_2t: "lah",
        english_name: "Lahnda",
    },
    LanguageEntry {
        tag: "lam",
        iso639_2b: "lam",
        iso639_2t: "lam",
        english_name: "Lamba",
    },
    LanguageEntry {
        tag: "day",
        iso639_2b: "day",
        iso639_2t: "day",
        english_name: "Land Dayak languages",
    },
    LanguageEntry {
        tag: "lo",
        iso639_2b: "lao",
        iso639_2t: "lao",
        english_name: "Lao",
    },
    LanguageEntry {
        tag: "la",
        iso639_2b: "lat",
        iso639_2t: "lat",
        english_name: "Latin",
    },
    LanguageEntry {
        tag: "lv",
        iso639_2b: "lav",
        iso639_2t: "lav",
        english_name: "Latvian",
    },
    LanguageEntry {
        tag: "lez",
        iso639_2b: "lez",
        iso639_2t: "lez",
        english_name: "Lezghian",
    },
    LanguageEntry {
        tag: "li",
        iso639_2b: "lim",
        iso639_2t: "lim",
        english_name: "Limburgan",
    },
    LanguageEntry {
        tag: "ln",
        iso639_2b: "lin",
        iso639_2t: "lin",
        english_name: "Lingala",
    },
    LanguageEntry {
        tag: "lt",
        iso639_2b: "lit",
        iso639_2t: "lit",
        english_name: "Lithuanian",
    },
    LanguageEntry {
        tag: "jbo",
        iso639_2b: "jbo",
        iso639_2t: "jbo",
        english_name: "Lojban",
    },
    LanguageEntry {
        tag: "nds",
        iso639_2b: "nds",
        iso639_2t: "nds",
        english_name: "Low German",
    },
    LanguageEntry {
        tag: "dsb",
        iso639_2b: "dsb",
        iso639_2t: "dsb",
        english_name: "Lower Sorbian",
    },
    LanguageEntry {
        tag: "loz",
        iso639_2b: "loz",
        iso639_2t: "loz",
        english_name: "Lozi",
    },
    LanguageEntry {
        tag: "lu",
        iso639_2b: "lub",
        iso639_2t: "lub",
        english_name: "Luba-Katanga",
    },
    LanguageEntry {
        tag: "lua",
        iso639_2b: "lua",
        iso639_2t: "lua",
        english_name: "Luba-Lulua",
    },
    LanguageEntry {
        tag: "lui",
        iso639_2b: "lui",
        iso639_2t: "lui",
        english_name: "Luiseno",
    },
    LanguageEntry {
        tag: "smj",
        iso639_2b: "smj",
        iso639_2t: "smj",
        english_name: "Lule Sami",
    },
    LanguageEntry {
        tag: "lun",
        iso639_2b: "lun",
        iso639_2t: "lun",
        english_name: "Lunda",
    },
    LanguageEntry {
        tag: "luo",
        iso639_2b: "luo",
        iso639_2t: "luo",
        english_name: "Luo (Kenya and Tanzania)",
    },
    LanguageEntry {
        tag: "lus",
        iso639_2b: "lus",
        iso639_2t: "lus",
        english_name: "Lushai",
    },
    LanguageEntry {
        tag: "lb",
        iso639_2b: "ltz",
        iso639_2t: "ltz",
        english_name: "Luxembourgish",
    },
    LanguageEntry {
        tag: "rup",
        iso639_2b: "rup",
        iso639_2t: "rup",
        english_name: "Macedo-Romanian",
    },
    LanguageEntry {
        tag: "mk",
        iso639_2b: "mac",
        iso639_2t: "mkd",
        english_name: "Macedonian",
    },
    LanguageEntry {
        tag: "mad",
        iso639_2b: "mad",
        iso639_2t: "mad",
        english_name: "Madurese",
    },
    LanguageEntry {
        tag: "mag",
        iso639_2b: "mag",
        iso639_2t: "mag",
        english_name: "Magahi",
    },
    LanguageEntry {
        tag: "mai",
        iso639_2b: "mai",
        iso639_2t: "mai",
        english_name: "Maithili",
    },
    LanguageEntry {
        tag: "mak",
        iso639_2b: "mak",
        iso639_2t: "mak",
        english_name: "Makasar",
    },
    LanguageEntry {
        tag: "mg",
        iso639_2b: "mlg",
        iso639_2t: "mlg",
        english_name: "Malagasy",
    },
    LanguageEntry {
        tag: "ms",
        iso639_2b: "may",
        iso639_2t: "msa",
        english_name: "Malay (macrolanguage)",
    },
    LanguageEntry {
        tag: "ml",
        iso639_2b: "mal",
        iso639_2t: "mal",
        english_name: "Malayalam",
    },
    LanguageEntry {
        tag: "mt",
        iso639_2b: "mlt",
        iso639_2t: "mlt",
        english_name: "Maltese",
    },
    LanguageEntry {
        tag: "mnc",
        iso639_2b: "mnc",
        iso639_2t: "mnc",
        english_name: "Manchu",
    },
    LanguageEntry {
        tag: "mdr",
        iso639_2b: "mdr",
        iso639_2t: "mdr",
        english_name: "Mandar",
    },
    LanguageEntry {
        tag: "cmn",
        iso639_2b: "",
        iso639_2t: "cmn",
        english_name: "Mandarin Chinese",
    },
    LanguageEntry {
        tag: "man",
        iso639_2b: "man",
        iso639_2t: "man",
        english_name: "Mandingo",
    },
    LanguageEntry {
        tag: "mni",
        iso639_2b: "mni",
        iso639_2t: "mni",
        english_name: "Manipuri",
    },
    LanguageEntry {
        tag: "mno",
        iso639_2b: "mno",
        iso639_2t: "mno",
        english_name: "Manobo languages",
    },
    LanguageEntry {
        tag: "gv",
        iso639_2b: "glv",
        iso639_2t: "glv",
        english_name: "Manx",
    },
    LanguageEntry {
        tag: "mi",
        iso639_2b: "mao",
        iso639_2t: "mri",
        english_name: "Maori",
    },
    LanguageEntry {
        tag: "arn",
        iso639_2b: "arn",
        iso639_2t: "arn",
        english_name: "Mapudungun",
    },
    LanguageEntry {
        tag: "mr",
        iso639_2b: "mar",
        iso639_2t: "mar",
        english_name: "Marathi",
    },
    LanguageEntry {
        tag: "chm",
        iso639_2b: "chm",
        iso639_2t: "chm",
        english_name: "Mari (Russia)",
    },
    LanguageEntry {
        tag: "mh",
        iso639_2b: "mah",
        iso639_2t: "mah",
        english_name: "Marshallese",
    },
    LanguageEntry {
        tag: "mwr",
        iso639_2b: "mwr",
        iso639_2t: "mwr",
        english_name: "Marwari",
    },
    LanguageEntry {
        tag: "mas",
        iso639_2b: "mas",
        iso639_2t: "mas",
        english_name: "Masai",
    },
    LanguageEntry {
        tag: "myn",
        iso639_2b: "myn",
        iso639_2t: "myn",
        english_name: "Mayan languages",
    },
    LanguageEntry {
        tag: "men",
        iso639_2b: "men",
        iso639_2t: "men",
        english_name: "Mende (Sierra Leone)",
    },
    LanguageEntry {
        tag: "mic",
        iso639_2b: "mic",
        iso639_2t: "mic",
        english_name: "Mi'kmaq",
    },
    LanguageEntry {
        tag: "dum",
        iso639_2b: "dum",
        iso639_2t: "dum",
        english_name: "Middle Dutch (ca. 1050-1350)",
    },
    LanguageEntry {
        tag: "enm",
        iso639_2b: "enm",
        iso639_2t: "enm",
        english_name: "Middle English (1100-1500)",
    },
    LanguageEntry {
        tag: "frm",
        iso639_2b: "frm",
        iso639_2t: "frm",
        english_name: "Middle French (ca. 1400-1600)",
    },
    LanguageEntry {
        tag: "gmh",
        iso639_2b: "gmh",
        iso639_2t: "gmh",
        english_name: "Middle High German (ca. 1050-1500)",
    },
    LanguageEntry {
        tag: "mga",
        iso639_2b: "mga",
        iso639_2t: "mga",
        english_name: "Middle Irish (900-1200)",
    },
    LanguageEntry {
        tag: "min",
        iso639_2b: "min",
        iso639_2t: "min",
        english_name: "Minangkabau",
    },
    LanguageEntry {
        tag: "mwl",
        iso639_2b: "mwl",
        iso639_2t: "mwl",
        english_name: "Mirandese",
    },
    LanguageEntry {
        tag: "moh",
        iso639_2b: "moh",
        iso639_2t: "moh",
        english_name: "Mohawk",
    },
    LanguageEntry {
        tag: "mdf",
        iso639_2b: "mdf",
        iso639_2t: "mdf",
        english_name: "Moksha",
    },
    LanguageEntry {
        tag: "mkh",
        iso639_2b: "mkh",
        iso639_2t: "mkh",
        english_name: "Mon-Khmer languages",
    },
    LanguageEntry {
        tag: "lol",
        iso639_2b: "lol",
        iso639_2t: "lol",
        english_name: "Mongo",
    },
    LanguageEntry {
        tag: "mn",
        iso639_2b: "mon",
        iso639_2t: "mon",
        english_name: "Mongolian",
    },
    LanguageEntry {
        tag: "cnr",
        iso639_2b: "cnr",
        iso639_2t: "cnr",
        english_name: "Montenegrin",
    },
    LanguageEntry {
        tag: "mos",
        iso639_2b: "mos",
        iso639_2t: "mos",
        english_name: "Mossi",
    },
    LanguageEntry {
        tag: "mul",
        iso639_2b: "mul",
        iso639_2t: "mul",
        english_name: "Multiple languages",
    },
    LanguageEntry {
        tag: "mun",
        iso639_2b: "mun",
        iso639_2t: "mun",
        english_name: "Munda languages",
    },
    LanguageEntry {
        tag: "nqo",
        iso639_2b: "nqo",
        iso639_2t: "nqo",
        english_name: "N'Ko",
    },
    LanguageEntry {
        tag: "nah",
        iso639_2b: "nah",
        iso639_2t: "nah",
        english_name: "Nahuatl languages",
    },
    LanguageEntry {
        tag: "na",
        iso639_2b: "nau",
        iso639_2t: "nau",
        english_name: "Nauru",
    },
    LanguageEntry {
        tag: "nv",
        iso639_2b: "nav",
        iso639_2t: "nav",
        english_name: "Navajo",
    },
    LanguageEntry {
        tag: "ng",
        iso639_2b: "ndo",
        iso639_2t: "ndo",
        english_name: "Ndonga",
    },
    LanguageEntry {
        tag: "nap",
        iso639_2b: "nap",
        iso639_2t: "nap",
        english_name: "Neapolitan",
    },
    LanguageEntry {
        tag: "new",
        iso639_2b: "new",
        iso639_2t: "new",
        english_name: "Nepal Bhasa",
    },
    LanguageEntry {
        tag: "ne",
        iso639_2b: "nep",
        iso639_2t: "nep",
        english_name: "Nepali (macrolanguage)",
    },
    LanguageEntry {
        tag: "nia",
        iso639_2b: "nia",
        iso639_2t: "nia",
        english_name: "Nias",
    },
    LanguageEntry {
        tag: "nic",
        iso639_2b: "nic",
        iso639_2t: "nic",
        english_name: "Niger-Kordofanian languages",
    },
    LanguageEntry {
        tag: "ssa",
        iso639_2b: "ssa",
        iso639_2t: "ssa",
        english_name: "Nilo-Saharan languages",
    },
    LanguageEntry {
        tag: "niu",
        iso639_2b: "niu",
        iso639_2t: "niu",
        english_name: "Niuean",
    },
    LanguageEntry {
        tag: "zxx",
        iso639_2b: "zxx",
        iso639_2t: "zxx",
        english_name: "No linguistic content",
    },
    LanguageEntry {
        tag: "nog",
        iso639_2b: "nog",
        iso639_2t: "nog",
        english_name: "Nogai",
    },
    LanguageEntry {
        tag: "nai",
        iso639_2b: "nai",
        iso639_2t: "nai",
        english_name: "North American Indian languages",
    },
    LanguageEntry {
        tag: "nd",
        iso639_2b: "nde",
        iso639_2t: "nde",
        english_name: "North Ndebele",
    },
    LanguageEntry {
        tag: "frr",
        iso639_2b: "frr",
        iso639_2t: "frr",
        english_name: "Northern Frisian",
    },
    LanguageEntry {
        tag: "se",
        iso639_2b: "sme",
        iso639_2t: "sme",
        english_name: "Northern Sami",
    },
    LanguageEntry {
        tag: "no",
        iso639_2b: "nor",
        iso639_2t: "nor",
        english_name: "Norwegian",
    },
    LanguageEntry {
        tag: "nb",
        iso639_2b: "nob",
        iso639_2t: "nob",
        english_name: "Norwegian Bokmål",
    },
    LanguageEntry {
        tag: "nn",
        iso639_2b: "nno",
        iso639_2t: "nno",
        english_name: "Norwegian Nynorsk",
    },
    LanguageEntry {
        tag: "nub",
        iso639_2b: "nub",
        iso639_2t: "nub",
        english_name: "Nubian languages",
    },
    LanguageEntry {
        tag: "nym",
        iso639_2b: "nym",
        iso639_2t: "nym",
        english_name: "Nyamwezi",
    },
    LanguageEntry {
        tag: "ny",
        iso639_2b: "nya",
        iso639_2t: "nya",
        english_name: "Nyanja",
    },
    LanguageEntry {
        tag: "nyn",
        iso639_2b: "nyn",
        iso639_2t: "nyn",
        english_name: "Nyankole",
    },
    LanguageEntry {
        tag: "nyo",
        iso639_2b: "nyo",
        iso639_2t: "nyo",
        english_name: "Nyoro",
    },
    LanguageEntry {
        tag: "nzi",
        iso639_2b: "nzi",
        iso639_2t: "nzi",
        english_name: "Nzima",
    },
    LanguageEntry {
        tag: "oc",
        iso639_2b: "oci",
        iso639_2t: "oci",
        english_name: "Occitan (post 1500)",
    },
    LanguageEntry {
        tag: "arc",
        iso639_2b: "arc",
        iso639_2t: "arc",
        english_name: "Official Aramaic (700-300 BCE)",
    },
    LanguageEntry {
        tag: "oj",
        iso639_2b: "oji",
        iso639_2t: "oji",
        english_name: "Ojibwa",
    },
    LanguageEntry {
        tag: "ang",
        iso639_2b: "ang",
        iso639_2t: "ang",
        english_name: "Old English (ca. 450-1100)",
    },
    LanguageEntry {
        tag: "fro",
        iso639_2b: "fro",
        iso639_2t: "fro",
        english_name: "Old French (842-ca. 1400)",
    },
    LanguageEntry {
        tag: "goh",
        iso639_2b: "goh",
        iso639_2t: "goh",
        english_name: "Old High German (ca. 750-1050)",
    },
    LanguageEntry {
        tag: "sga",
        iso639_2b: "sga",
        iso639_2t: "sga",
        english_name: "Old Irish (to 900)",
    },
    LanguageEntry {
        tag: "non",
        iso639_2b: "non",
        iso639_2t: "non",
        english_name: "Old Norse",
    },
    LanguageEntry {
        tag: "peo",
        iso639_2b: "peo",
        iso639_2t: "peo",
        english_name: "Old Persian (ca. 600-400 B.C.)",
    },
    LanguageEntry {
        tag: "pro",
        iso639_2b: "pro",
        iso639_2t: "pro",
        english_name: "Old Provençal (to 1500)",
    },
    LanguageEntry {
        tag: "or",
        iso639_2b: "ori",
        iso639_2t: "ori",
        english_name: "Oriya (macrolanguage)",
    },
    LanguageEntry {
        tag: "om",
        iso639_2b: "orm",
        iso639_2t: "orm",
        english_name: "Oromo",
    },
    LanguageEntry {
        tag: "osa",
        iso639_2b: "osa",
        iso639_2t: "osa",
        english_name: "Osage",
    },
    LanguageEntry {
        tag: "os",
        iso639_2b: "oss",
        iso639_2t: "oss",
        english_name: "Ossetian",
    },
    LanguageEntry {
        tag: "oto",
        iso639_2b: "oto",
        iso639_2t: "oto",
        english_name: "Otomian languages",
    },
    LanguageEntry {
        tag: "ota",
        iso639_2b: "ota",
        iso639_2t: "ota",
        english_name: "Ottoman Turkish (1500-1928)",
    },
    LanguageEntry {
        tag: "pal",
        iso639_2b: "pal",
        iso639_2t: "pal",
        english_name: "Pahlavi",
    },
    LanguageEntry {
        tag: "pau",
        iso639_2b: "pau",
        iso639_2t: "pau",
        english_name: "Palauan",
    },
    LanguageEntry {
        tag: "pi",
        iso639_2b: "pli",
        iso639_2t: "pli",
        english_name: "Pali",
    },
    LanguageEntry {
        tag: "pam",
        iso639_2b: "pam",
        iso639_2t: "pam",
        english_name: "Pampanga",
    },
    LanguageEntry {
        tag: "pag",
        iso639_2b: "pag",
        iso639_2t: "pag",
        english_name: "Pangasinan",
    },
    LanguageEntry {
        tag: "pa",
        iso639_2b: "pan",
        iso639_2t: "pan",
        english_name: "Panjabi",
    },
    LanguageEntry {
        tag: "pap",
        iso639_2b: "pap",
        iso639_2t: "pap",
        english_name: "Papiamento",
    },
    LanguageEntry {
        tag: "paa",
        iso639_2b: "paa",
        iso639_2t: "paa",
        english_name: "Papuan languages",
    },
    LanguageEntry {
        tag: "nso",
        iso639_2b: "nso",
        iso639_2t: "nso",
        english_name: "Pedi",
    },
    LanguageEntry {
        tag: "fa",
        iso639_2b: "per",
        iso639_2t: "fas",
        english_name: "Persian",
    },
    LanguageEntry {
        tag: "phi",
        iso639_2b: "phi",
        iso639_2t: "phi",
        english_name: "Philippine languages",
    },
    LanguageEntry {
        tag: "phn",
        iso639_2b: "phn",
        iso639_2t: "phn",
        english_name: "Phoenician",
    },
    LanguageEntry {
        tag: "pon",
        iso639_2b: "pon",
        iso639_2t: "pon",
        english_name: "Pohnpeian",
    },
    LanguageEntry {
        tag: "pl",
        iso639_2b: "pol",
        iso639_2t: "pol",
        english_name: "Polish",
    },
    LanguageEntry {
        tag: "pt",
        iso639_2b: "por",
        iso639_2t: "por",
        english_name: "Portuguese",
    },
    LanguageEntry {
        tag: "pra",
        iso639_2b: "pra",
        iso639_2t: "pra",
        english_name: "Prakrit languages",
    },
    LanguageEntry {
        tag: "ps",
        iso639_2b: "pus",
        iso639_2t: "pus",
        english_name: "Pushto",
    },
    LanguageEntry {
        tag: "qu",
        iso639_2b: "que",
        iso639_2t: "que",
        english_name: "Quechua",
    },
    LanguageEntry {
        tag: "raj",
        iso639_2b: "raj",
        iso639_2t: "raj",
        english_name: "Rajasthani",
    },
    LanguageEntry {
        tag: "rap",
        iso639_2b: "rap",
        iso639_2t: "rap",
        english_name: "Rapanui",
    },
    LanguageEntry {
        tag: "rar",
        iso639_2b: "rar",
        iso639_2t: "rar",
        english_name: "Rarotongan",
    },
    LanguageEntry {
        tag: "roa",
        iso639_2b: "roa",
        iso639_2t: "roa",
        english_name: "Romance languages",
    },
    LanguageEntry {
        tag: "ro",
        iso639_2b: "rum",
        iso639_2t: "ron",
        english_name: "Romanian",
    },
    LanguageEntry {
        tag: "rm",
        iso639_2b: "roh",
        iso639_2t: "roh",
        english_name: "Romansh",
    },
    LanguageEntry {
        tag: "rom",
        iso639_2b: "rom",
        iso639_2t: "rom",
        english_name: "Romany",
    },
    LanguageEntry {
        tag: "rn",
        iso639_2b: "run",
        iso639_2t: "run",
        english_name: "Rundi",
    },
    LanguageEntry {
        tag: "ru",
        iso639_2b: "rus",
        iso639_2t: "rus",
        english_name: "Russian",
    },
    LanguageEntry {
        tag: "sal",
        iso639_2b: "sal",
        iso639_2t: "sal",
        english_name: "Salishan languages",
    },
    LanguageEntry {
        tag: "sam",
        iso639_2b: "sam",
        iso639_2t: "sam",
        english_name: "Samaritan Aramaic",
    },
    LanguageEntry {
        tag: "smi",
        iso639_2b: "smi",
        iso639_2t: "smi",
        english_name: "Sami languages",
    },
    LanguageEntry {
        tag: "sm",
        iso639_2b: "smo",
        iso639_2t: "smo",
        english_name: "Samoan",
    },
    LanguageEntry {
        tag: "sad",
        iso639_2b: "sad",
        iso639_2t: "sad",
        english_name: "Sandawe",
    },
    LanguageEntry {
        tag: "sg",
        iso639_2b: "sag",
        iso639_2t: "sag",
        english_name: "Sango",
    },
    LanguageEntry {
        tag: "sa",
        iso639_2b: "san",
        iso639_2t: "san",
        english_name: "Sanskrit",
    },
    LanguageEntry {
        tag: "sat",
        iso639_2b: "sat",
        iso639_2t: "sat",
        english_name: "Santali",
    },
    LanguageEntry {
        tag: "sc",
        iso639_2b: "srd",
        iso639_2t: "srd",
        english_name: "Sardinian",
    },
    LanguageEntry {
        tag: "sas",
        iso639_2b: "sas",
        iso639_2t: "sas",
        english_name: "Sasak",
    },
    LanguageEntry {
        tag: "sco",
        iso639_2b: "sco",
        iso639_2t: "sco",
        english_name: "Scots",
    },
    LanguageEntry {
        tag: "gd",
        iso639_2b: "gla",
        iso639_2t: "gla",
        english_name: "Scottish Gaelic",
    },
    LanguageEntry {
        tag: "sel",
        iso639_2b: "sel",
        iso639_2t: "sel",
        english_name: "Selkup",
    },
    LanguageEntry {
        tag: "sem",
        iso639_2b: "sem",
        iso639_2t: "sem",
        english_name: "Semitic languages",
    },
    LanguageEntry {
        tag: "sr",
        iso639_2b: "srp",
        iso639_2t: "srp",
        english_name: "Serbian",
    },
    LanguageEntry {
        tag: "sh",
        iso639_2b: "",
        iso639_2t: "hbs",
        english_name: "Serbo-Croatian",
    },
    LanguageEntry {
        tag: "srr",
        iso639_2b: "srr",
        iso639_2t: "srr",
        english_name: "Serer",
    },
    LanguageEntry {
        tag: "shn",
        iso639_2b: "shn",
        iso639_2t: "shn",
        english_name: "Shan",
    },
    LanguageEntry {
        tag: "sn",
        iso639_2b: "sna",
        iso639_2t: "sna",
        english_name: "Shona",
    },
    LanguageEntry {
        tag: "ii",
        iso639_2b: "iii",
        iso639_2t: "iii",
        english_name: "Sichuan Yi",
    },
    LanguageEntry {
        tag: "scn",
        iso639_2b: "scn",
        iso639_2t: "scn",
        english_name: "Sicilian",
    },
    LanguageEntry {
        tag: "sid",
        iso639_2b: "sid",
        iso639_2t: "sid",
        english_name: "Sidamo",
    },
    LanguageEntry {
        tag: "sgn",
        iso639_2b: "sgn",
        iso639_2t: "sgn",
        english_name: "Sign Languages",
    },
    LanguageEntry {
        tag: "bla",
        iso639_2b: "bla",
        iso639_2t: "bla",
        english_name: "Siksika",
    },
    LanguageEntry {
        tag: "sd",
        iso639_2b: "snd",
        iso639_2t: "snd",
        english_name: "Sindhi",
    },
    LanguageEntry {
        tag: "si",
        iso639_2b: "sin",
        iso639_2t: "sin",
        english_name: "Sinhala",
    },
    LanguageEntry {
        tag: "sit",
        iso639_2b: "sit",
        iso639_2t: "sit",
        english_name: "Sino-Tibetan languages",
    },
    LanguageEntry {
        tag: "sio",
        iso639_2b: "sio",
        iso639_2t: "sio",
        english_name: "Siouan languages",
    },
    LanguageEntry {
        tag: "sms",
        iso639_2b: "sms",
        iso639_2t: "sms",
        english_name: "Skolt Sami",
    },
    LanguageEntry {
        tag: "den",
        iso639_2b: "den",
        iso639_2t: "den",
        english_name: "Slave (Athapascan)",
    },
    LanguageEntry {
        tag: "sla",
        iso639_2b: "sla",
        iso639_2t: "sla",
        english_name: "Slavic languages",
    },
    LanguageEntry {
        tag: "sk",
        iso639_2b: "slo",
        iso639_2t: "slk",
        english_name: "Slovak",
    },
    LanguageEntry {
        tag: "sl",
        iso639_2b: "slv",
        iso639_2t: "slv",
        english_name: "Slovenian",
    },
    LanguageEntry {
        tag: "sog",
        iso639_2b: "sog",
        iso639_2t: "sog",
        english_name: "Sogdian",
    },
    LanguageEntry {
        tag: "so",
        iso639_2b: "som",
        iso639_2t: "som",
        english_name: "Somali",
    },
    LanguageEntry {
        tag: "son",
        iso639_2b: "son",
        iso639_2t: "son",
        english_name: "Songhai languages",
    },
    LanguageEntry {
        tag: "snk",
        iso639_2b: "snk",
        iso639_2t: "snk",
        english_name: "Soninke",
    },
    LanguageEntry {
        tag: "wen",
        iso639_2b: "wen",
        iso639_2t: "wen",
        english_name: "Sorbian languages",
    },
    LanguageEntry {
        tag: "sai",
        iso639_2b: "sai",
        iso639_2t: "sai",
        english_name: "South American Indian languages",
    },
    LanguageEntry {
        tag: "nr",
        iso639_2b: "nbl",
        iso639_2t: "nbl",
        english_name: "South Ndebele",
    },
    LanguageEntry {
        tag: "alt",
        iso639_2b: "alt",
        iso639_2t: "alt",
        english_name: "Southern Altai",
    },
    LanguageEntry {
        tag: "sma",
        iso639_2b: "sma",
        iso639_2t: "sma",
        english_name: "Southern Sami",
    },
    LanguageEntry {
        tag: "st",
        iso639_2b: "sot",
        iso639_2t: "sot",
        english_name: "Southern Sotho",
    },
    LanguageEntry {
        tag: "es",
        iso639_2b: "spa",
        iso639_2t: "spa",
        english_name: "Spanish",
    },
    LanguageEntry {
        tag: "srn",
        iso639_2b: "srn",
        iso639_2t: "srn",
        english_name: "Sranan Tongo",
    },
    LanguageEntry {
        tag: "zgh",
        iso639_2b: "zgh",
        iso639_2t: "zgh",
        english_name: "Standard Moroccan Tamazight",
    },
    LanguageEntry {
        tag: "suk",
        iso639_2b: "suk",
        iso639_2t: "suk",
        english_name: "Sukuma",
    },
    LanguageEntry {
        tag: "sux",
        iso639_2b: "sux",
        iso639_2t: "sux",
        english_name: "Sumerian",
    },
    LanguageEntry {
        tag: "su",
        iso639_2b: "sun",
        iso639_2t: "sun",
        english_name: "Sundanese",
    },
    LanguageEntry {
        tag: "sus",
        iso639_2b: "sus",
        iso639_2t: "sus",
        english_name: "Susu",
    },
    LanguageEntry {
        tag: "sw",
        iso639_2b: "swa",
        iso639_2t: "swa",
        english_name: "Swahili (macrolanguage)",
    },
    LanguageEntry {
        tag: "ss",
        iso639_2b: "ssw",
        iso639_2t: "ssw",
        english_name: "Swati",
    },
    LanguageEntry {
        tag: "sv",
        iso639_2b: "swe",
        iso639_2t: "swe",
        english_name: "Swedish",
    },
    LanguageEntry {
        tag: "gsw",
        iso639_2b: "gsw",
        iso639_2t: "gsw",
        english_name: "Swiss German",
    },
    LanguageEntry {
        tag: "syr",
        iso639_2b: "syr",
        iso639_2t: "syr",
        english_name: "Syriac",
    },
    LanguageEntry {
        tag: "tl",
        iso639_2b: "tgl",
        iso639_2t: "tgl",
        english_name: "Tagalog",
    },
    LanguageEntry {
        tag: "ty",
        iso639_2b: "tah",
        iso639_2t: "tah",
        english_name: "Tahitian",
    },
    LanguageEntry {
        tag: "tai",
        iso639_2b: "tai",
        iso639_2t: "tai",
        english_name: "Tai languages",
    },
    LanguageEntry {
        tag: "tg",
        iso639_2b: "tgk",
        iso639_2t: "tgk",
        english_name: "Tajik",
    },
    LanguageEntry {
        tag: "tmh",
        iso639_2b: "tmh",
        iso639_2t: "tmh",
        english_name: "Tamashek",
    },
    LanguageEntry {
        tag: "ta",
        iso639_2b: "tam",
        iso639_2t: "tam",
        english_name: "Tamil",
    },
    LanguageEntry {
        tag: "tt",
        iso639_2b: "tat",
        iso639_2t: "tat",
        english_name: "Tatar",
    },
    LanguageEntry {
        tag: "te",
        iso639_2b: "tel",
        iso639_2t: "tel",
        english_name: "Telugu",
    },
    LanguageEntry {
        tag: "ter",
        iso639_2b: "ter",
        iso639_2t: "ter",
        english_name: "Tereno",
    },
    LanguageEntry {
        tag: "tet",
        iso639_2b: "tet",
        iso639_2t: "tet",
        english_name: "Tetum",
    },
    LanguageEntry {
        tag: "th",
        iso639_2b: "tha",
        iso639_2t: "tha",
        english_name: "Thai",
    },
    LanguageEntry {
        tag: "bo",
        iso639_2b: "tib",
        iso639_2t: "bod",
        english_name: "Tibetan",
    },
    LanguageEntry {
        tag: "tig",
        iso639_2b: "tig",
        iso639_2t: "tig",
        english_name: "Tigre",
    },
    LanguageEntry {
        tag: "ti",
        iso639_2b: "tir",
        iso639_2t: "tir",
        english_name: "Tigrinya",
    },
    LanguageEntry {
        tag: "tem",
        iso639_2b: "tem",
        iso639_2t: "tem",
        english_name: "Timne",
    },
    LanguageEntry {
        tag: "tiv",
        iso639_2b: "tiv",
        iso639_2t: "tiv",
        english_name: "Tiv",
    },
    LanguageEntry {
        tag: "dgr",
        iso639_2b: "dgr",
        iso639_2t: "dgr",
        english_name: "Tlicho",
    },
    LanguageEntry {
        tag: "tli",
        iso639_2b: "tli",
        iso639_2t: "tli",
        english_name: "Tlingit",
    },
    LanguageEntry {
        tag: "tpi",
        iso639_2b: "tpi",
        iso639_2t: "tpi",
        english_name: "Tok Pisin",
    },
    LanguageEntry {
        tag: "tkl",
        iso639_2b: "tkl",
        iso639_2t: "tkl",
        english_name: "Tokelau",
    },
    LanguageEntry {
        tag: "tog",
        iso639_2b: "tog",
        iso639_2t: "tog",
        english_name: "Tonga (Nyasa)",
    },
    LanguageEntry {
        tag: "to",
        iso639_2b: "ton",
        iso639_2t: "ton",
        english_name: "Tonga (Tonga Islands)",
    },
    LanguageEntry {
        tag: "tsi",
        iso639_2b: "tsi",
        iso639_2t: "tsi",
        english_name: "Tsimshian",
    },
    LanguageEntry {
        tag: "ts",
        iso639_2b: "tso",
        iso639_2t: "tso",
        english_name: "Tsonga",
    },
    LanguageEntry {
        tag: "tn",
        iso639_2b: "tsn",
        iso639_2t: "tsn",
        english_name: "Tswana",
    },
    LanguageEntry {
        tag: "tum",
        iso639_2b: "tum",
        iso639_2t: "tum",
        english_name: "Tumbuka",
    },
    LanguageEntry {
        tag: "tup",
        iso639_2b: "tup",
        iso639_2t: "tup",
        english_name: "Tupi languages",
    },
    LanguageEntry {
        tag: "tr",
        iso639_2b: "tur",
        iso639_2t: "tur",
        english_name: "Turkish",
    },
    LanguageEntry {
        tag: "tk",
        iso639_2b: "tuk",
        iso639_2t: "tuk",
        english_name: "Turkmen",
    },
    LanguageEntry {
        tag: "tvl",
        iso639_2b: "tvl",
        iso639_2t: "tvl",
        english_name: "Tuvalu",
    },
    LanguageEntry {
        tag: "tyv",
        iso639_2b: "tyv",
        iso639_2t: "tyv",
        english_name: "Tuvinian",
    },
    LanguageEntry {
        tag: "tw",
        iso639_2b: "twi",
        iso639_2t: "twi",
        english_name: "Twi",
    },
    LanguageEntry {
        tag: "udm",
        iso639_2b: "udm",
        iso639_2t: "udm",
        english_name: "Udmurt",
    },
    LanguageEntry {
        tag: "uga",
        iso639_2b: "uga",
        iso639_2t: "uga",
        english_name: "Ugaritic",
    },
    LanguageEntry {
        tag: "ug",
        iso639_2b: "uig",
        iso639_2t: "uig",
        english_name: "Uighur",
    },
    LanguageEntry {
        tag: "uk",
        iso639_2b: "ukr",
        iso639_2t: "ukr",
        english_name: "Ukrainian",
    },
    LanguageEntry {
        tag: "umb",
        iso639_2b: "umb",
        iso639_2t: "umb",
        english_name: "Umbundu",
    },
    LanguageEntry {
        tag: "mis",
        iso639_2b: "mis",
        iso639_2t: "mis",
        english_name: "Uncoded languages",
    },
    LanguageEntry {
        tag: "und",
        iso639_2b: "und",
        iso639_2t: "und",
        english_name: "Undetermined",
    },
    LanguageEntry {
        tag: "hsb",
        iso639_2b: "hsb",
        iso639_2t: "hsb",
        english_name: "Upper Sorbian",
    },
    LanguageEntry {
        tag: "ur",
        iso639_2b: "urd",
        iso639_2t: "urd",
        english_name: "Urdu",
    },
    LanguageEntry {
        tag: "uz",
        iso639_2b: "uzb",
        iso639_2t: "uzb",
        english_name: "Uzbek",
    },
    LanguageEntry {
        tag: "vai",
        iso639_2b: "vai",
        iso639_2t: "vai",
        english_name: "Vai",
    },
    LanguageEntry {
        tag: "ve",
        iso639_2b: "ven",
        iso639_2t: "ven",
        english_name: "Venda",
    },
    LanguageEntry {
        tag: "vi",
        iso639_2b: "vie",
        iso639_2t: "vie",
        english_name: "Vietnamese",
    },
    LanguageEntry {
        tag: "vo",
        iso639_2b: "vol",
        iso639_2t: "vol",
        english_name: "Volapük",
    },
    LanguageEntry {
        tag: "vot",
        iso639_2b: "vot",
        iso639_2t: "vot",
        english_name: "Votic",
    },
    LanguageEntry {
        tag: "wak",
        iso639_2b: "wak",
        iso639_2t: "wak",
        english_name: "Wakashan languages",
    },
    LanguageEntry {
        tag: "wa",
        iso639_2b: "wln",
        iso639_2t: "wln",
        english_name: "Walloon",
    },
    LanguageEntry {
        tag: "war",
        iso639_2b: "war",
        iso639_2t: "war",
        english_name: "Waray (Philippines)",
    },
    LanguageEntry {
        tag: "was",
        iso639_2b: "was",
        iso639_2t: "was",
        english_name: "Washo",
    },
    LanguageEntry {
        tag: "cy",
        iso639_2b: "wel",
        iso639_2t: "cym",
        english_name: "Welsh",
    },
    LanguageEntry {
        tag: "fy",
        iso639_2b: "fry",
        iso639_2t: "fry",
        english_name: "Western Frisian",
    },
    LanguageEntry {
        tag: "wal",
        iso639_2b: "wal",
        iso639_2t: "wal",
        english_name: "Wolaytta",
    },
    LanguageEntry {
        tag: "wo",
        iso639_2b: "wol",
        iso639_2t: "wol",
        english_name: "Wolof",
    },
    LanguageEntry {
        tag: "xh",
        iso639_2b: "xho",
        iso639_2t: "xho",
        english_name: "Xhosa",
    },
    LanguageEntry {
        tag: "sah",
        iso639_2b: "sah",
        iso639_2t: "sah",
        english_name: "Yakut",
    },
    LanguageEntry {
        tag: "yao",
        iso639_2b: "yao",
        iso639_2t: "yao",
        english_name: "Yao",
    },
    LanguageEntry {
        tag: "yap",
        iso639_2b: "yap",
        iso639_2t: "yap",
        english_name: "Yapese",
    },
    LanguageEntry {
        tag: "yi",
        iso639_2b: "yid",
        iso639_2t: "yid",
        english_name: "Yiddish",
    },
    LanguageEntry {
        tag: "yo",
        iso639_2b: "yor",
        iso639_2t: "yor",
        english_name: "Yoruba",
    },
    LanguageEntry {
        tag: "yue",
        iso639_2b: "",
        iso639_2t: "yue",
        english_name: "Yue Chinese",
    },
    LanguageEntry {
        tag: "ypk",
        iso639_2b: "ypk",
        iso639_2t: "ypk",
        english_name: "Yupik languages",
    },
    LanguageEntry {
        tag: "znd",
        iso639_2b: "znd",
        iso639_2t: "znd",
        english_name: "Zande languages",
    },
    LanguageEntry {
        tag: "zap",
        iso639_2b: "zap",
        iso639_2t: "zap",
        english_name: "Zapotec",
    },
    LanguageEntry {
        tag: "zza",
        iso639_2b: "zza",
        iso639_2t: "zza",
        english_name: "Zaza",
    },
    LanguageEntry {
        tag: "zen",
        iso639_2b: "zen",
        iso639_2t: "zen",
        english_name: "Zenaga",
    },
    LanguageEntry {
        tag: "za",
        iso639_2b: "zha",
        iso639_2t: "zha",
        english_name: "Zhuang",
    },
    LanguageEntry {
        tag: "zu",
        iso639_2b: "zul",
        iso639_2t: "zul",
        english_name: "Zulu",
    },
    LanguageEntry {
        tag: "zun",
        iso639_2b: "zun",
        iso639_2t: "zun",
        english_name: "Zuni",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_language_tag_normalises_known_codes_and_rejects_unknown_ones() {
        for (input, expected) in [
            ("en", Some("en")),
            ("EN", Some("en")),
            ("eng", Some("en")),
            ("ger", Some("de")),
            ("deu", Some("de")),
            ("DEU", Some("de")),
            ("jpn", Some("ja")),
            ("por", Some("pt")),
            ("pt-br", Some("pt-BR")),
            ("por-br", Some("pt-BR")),
            ("zh-hans", Some("zh-Hans")),
            ("chi-hant-tw", Some("zh-Hant-TW")),
            ("zho-hans-cn", Some("zh-Hans-CN")),
            ("es-419", Some("es-419")),
            ("und", Some("und")),
            ("fil", Some("fil")),
            ("yue", Some("yue")),
            ("qaa", Some("qaa")),
            ("sr-cyrl-rs", Some("sr-Cyrl-RS")),
            ("de-ch-1996", Some("de-CH-1996")),
            ("en-us-x-fansub", Some("en-US-x-fansub")),
            ("", None),
            ("   ", None),
            ("portug", None),
            ("portuguese", None),
            ("xx", None),
            ("zz-US", None),
            ("en-", None),
            ("en-US-GB", None),
            ("en-Hans-Latn", None),
            ("en-12", None),
            ("en-x", None),
            ("en-a-b-a-c", None),
            ("de-1996-1996", None),
        ] {
            assert_eq!(
                canonical_language_tag(input).as_deref(),
                expected,
                "input: {input:?}"
            );
        }
        assert_eq!(find_language("ger").map(|e| e.tag), Some("de"));
        assert_eq!(find_language("deu").map(|e| e.english_name), Some("German"));
        assert_eq!(
            find_language("por").map(|e| e.english_name),
            Some("Portuguese")
        );
        assert!(find_language("portug").is_none());
    }
}
