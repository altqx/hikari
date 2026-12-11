use hikari_text_encoding::{
    LegacyTextPlatform, decode_legacy_text, legacy_detect_charset, legacy_is_utf8_without_bom,
    read_legacy_text_file,
};
use std::time::{SystemTime, UNIX_EPOCH};

const DIALOGUE: &str = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,";

fn hex(digits: &str) -> Vec<u8> {
    let (chunks, remainder) = digits.as_bytes().as_chunks::<2>();
    assert!(remainder.is_empty());
    chunks
        .iter()
        .map(|pair| {
            let s = std::str::from_utf8(pair).unwrap();
            u8::from_str_radix(s, 16).unwrap()
        })
        .collect()
}

fn folded(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn cp1250() -> Vec<u8> {
    hex(concat!(
        "4469616c6f6775653a20302c303a30303a30312e30302c303a30303a30322e30302c44656661756c742c2c302c302c302c2c5a61bff3b3e62067",
        "ea9c6cb9206a619ff12c209f649f62b36f2074726177792e0d0a4469616c6f6775653a20302c303a30303a30332e30302c303a30303a30342e30",
        "302c44656661756c742c2c302c302c302c2c5063686eb9e620772074ea20b3f3649f206a65bf61206c7562206f9c6d20736b727a79f12066696",
        "72e0d0a"
    ))
}

fn uhc() -> Vec<u8> {
    hex(concat!(
        "4469616c6f6775653a20302c303a30303a30312e30302c303a30303a30322e30302c44656661756c742c2c302c302c302c2c",
        "7b5c616e387dbec8b3e7c7cfbcbcbfe420bfa9b7afbad02c20bfc0b4c320b3afbebeb0a120c1a4b8bb20c1c1b3d7bfe4",
        "2e20bfecb8aeb4c220c7d1b1b9beee20c0dab8b7c0bb20b8b8b5e9b0ed20c0d6bdc0b4cfb4d92e208c63b9e6b0a2c7cf",
        "0d0a"
    ))
}

fn romanian() -> Vec<u8> {
    hex(concat!(
        "4469616c6f6775653a20302c303a30303a30312e30302c303a30303a30322e30302c44656661756c742c2c302c302c302c",
        "2caa7469696efe6120ba6920fe61726120726f6de26e65617363e32c20ee6e20616365617374e32064696d696e6561fe",
        "e320ee6e736f726974e32c2070e373747265617ae3207472616469fe69696c6520737472e362756e696c6f722e0d0a"
    ))
}

fn shift_jis() -> Vec<u8> {
    hex(concat!(
        "4469616c6f6775653a20302c303a30303a30312e30302c303a30303a30322e30302c44656661756c742c2c302c302c302c",
        "2c7b5c616e387d82b182f182c982bf82cd814190a28a4581428da193fa82cd82a282a293568b4382c582b782cb81428e",
        "9a968b82f0955c8ea682b582c482a282dc82b77e0d0a"
    ))
}

fn iso_2022_jp() -> Vec<u8> {
    hex(concat!(
        "4469616c6f6775653a20302c303a30303a30312e30302c303a30303a30322e30302c44656661756c742c2c302c302c30",
        "2c2c1b244224332473244b2441244f21224024332621233a23467c244f242424244537352424472439244d21231b2842",
        "0a"
    ))
}

// parity: LegacyText.Cp1250IsDetectedAndDecoded
#[test]
fn cp1250_is_detected_and_decoded() {
    let bytes = cp1250();
    assert_eq!(legacy_detect_charset(&bytes), "WINDOWS-1250");
    let windows = decode_legacy_text(&bytes, LegacyTextPlatform::Windows).unwrap();
    let expected = format!(
        "{DIALOGUE}Zażółć gęślą jaźń, źdźbło trawy.\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Pchnąć w tę łódź jeża lub ośm skrzyń fig.\n"
    );
    assert_eq!(windows, expected);
    let linux = expected.replace('\n', "\r\n");
    assert_eq!(
        decode_legacy_text(&bytes, LegacyTextPlatform::Linux),
        Some(linux)
    );
}

// parity: LegacyText.Cp1252AndCp1251AsUchardetNamesThem
#[test]
fn cp1252_and_cp1251_as_detector_names_them() {
    let mut latin = DIALOGUE.as_bytes().to_vec();
    latin.extend_from_slice(
        b"Voil\xE0 l'\xE9t\xE9, \xE7a va tr\xE8s bien \xE0 la fa\xE7ade du caf\xE9.\n",
    );
    assert_eq!(legacy_detect_charset(&latin), "ISO-8859-1");
    assert_eq!(
        decode_legacy_text(&latin, LegacyTextPlatform::Linux),
        Some(format!(
            "{DIALOGUE}Voilà l'été, ça va très bien à la façade du café.\n"
        ))
    );

    let cp1252 = hex(concat!(
        "4469616c6f6775653a20302c303a30303a30312e30302c303a30303a30322e30302c44656661756c742c2c302c302c302c2c93566f696ce094",
        "206c27e974e9209720e76120636ffb7465203520802c207472e873206269656e20e0206c61206661e761646520647520636166e92e0d0a"
    ));
    assert_eq!(legacy_detect_charset(&cp1252), "WINDOWS-1252");
    assert_eq!(
        decode_legacy_text(&cp1252, LegacyTextPlatform::Windows),
        Some(format!(
            "{DIALOGUE}“Voilà” l'été — ça coûte 5 €, très bien à la façade du café.\n"
        ))
    );

    let cp1251 = hex(concat!(
        "4469616c6f6775653a20302c303a30303a30312e30302c303a30303a30322e30302c44656661756c742c2c302c302c302c2cd1fae5f8fc20e6",
        "e520e5f9b820fdf2e8f520ecffe3eae8f520f4f0e0edf6f3e7f1eae8f520e1f3ebeeea2c20e4e020e2fbefe5e920f7e0fe2e0d0a"
    ));
    assert_eq!(legacy_detect_charset(&cp1251), "WINDOWS-1251");
    assert_eq!(
        decode_legacy_text(&cp1251, LegacyTextPlatform::Windows),
        Some(format!(
            "{DIALOGUE}Съешь же ещё этих мягких французских булок, да выпей чаю.\n"
        ))
    );
}

// parity: LegacyText.Utf8WithAndWithoutItsBom
#[test]
fn utf8_with_and_without_its_bom() {
    let bom = b"\xEF\xBB\xBFcaf\xC3\xA9\r\nx\r\n";
    assert_eq!(
        decode_legacy_text(bom, LegacyTextPlatform::Windows),
        Some("café\nx\n".to_owned())
    );
    assert_eq!(
        decode_legacy_text(bom, LegacyTextPlatform::Linux),
        Some("café\r\nx\r\n".to_owned())
    );
    assert_eq!(
        decode_legacy_text(b"caf\xC3\xA9\r\n", LegacyTextPlatform::Linux),
        Some("café\r\n".to_owned())
    );
    assert!(legacy_is_utf8_without_bom(b"caf\xC3\xA9"));
    assert!(!legacy_is_utf8_without_bom(b"plain"));
    assert_eq!(legacy_detect_charset(b"plain\r\n"), "ASCII");
    assert_eq!(
        decode_legacy_text(b"plain\r\n", LegacyTextPlatform::Windows),
        Some("plain\n".to_owned())
    );
    assert_eq!(
        decode_legacy_text(b"plain\r\n", LegacyTextPlatform::Linux),
        Some("plain\r\n".to_owned())
    );
    assert_eq!(
        decode_legacy_text(b"\xEF\xBB\xBFcaf\xE9", LegacyTextPlatform::Windows),
        None
    );
    assert_eq!(decode_legacy_text(b"", LegacyTextPlatform::Windows), None);
    assert_eq!(
        decode_legacy_text(b"\xEF\xBB\xBF", LegacyTextPlatform::Linux),
        None
    );
}

// parity: LegacyText.Utf16ByItsBomWithItsCrsOnBothPlatforms
#[test]
fn utf16_by_its_bom_with_its_crs_on_both_platforms() {
    let le = b"\xFF\xFEc\0a\0\xE9\0\r\0\n\0\x1A\x01";
    assert_eq!(legacy_detect_charset(le), "UTF-16");
    assert_eq!(
        decode_legacy_text(le, LegacyTextPlatform::Windows),
        Some("caé\r\nĚ".to_owned())
    );
    assert_eq!(
        decode_legacy_text(le, LegacyTextPlatform::Linux),
        Some("caé\r\nĚ".to_owned())
    );
    let be = b"\xFE\xFF\0c\0a\0\xE9\0\r\0\n";
    assert_eq!(
        decode_legacy_text(be, LegacyTextPlatform::Windows),
        Some("caé\r\n".to_owned())
    );
}

// parity: LegacyText.Utf16BytesThatLookLikeCrLfAreNotFolded
#[test]
fn utf16_bytes_that_look_like_crlf_are_not_folded() {
    let be = b"\xFE\xFF\x0D\x0A\0x\0\r\0\n";
    assert_eq!(legacy_detect_charset(be), "UTF-16");
    assert_eq!(
        decode_legacy_text(be, LegacyTextPlatform::Windows),
        Some("\u{0D0A}x\r\n".to_owned())
    );
    assert_eq!(
        decode_legacy_text(be, LegacyTextPlatform::Linux),
        Some("\u{0D0A}x\r\n".to_owned())
    );
    let le = b"\xFF\xFE\x15\x0D\x0A\x0Dy\0";
    assert_eq!(
        decode_legacy_text(le, LegacyTextPlatform::Windows),
        Some("\u{0D15}\u{0D0A}y".to_owned())
    );
}

// parity: LegacyText.KoreanAndRomanianAsEachPlatformsWxCSConvReadThem
#[test]
fn korean_and_romanian_decode_cleanly() {
    let uhc_bytes = uhc();
    let rom_bytes = romanian();
    let uhc_name = legacy_detect_charset(&uhc_bytes);
    assert!(uhc_name == "EUC-KR" || uhc_name == "UHC", "got {uhc_name}");
    assert_eq!(legacy_detect_charset(&rom_bytes), "ISO-8859-16");

    let korean = format!(
        "{DIALOGUE}{{\\an8}}안녕하세요 여러분, 오늘 날씨가 정말 좋네요. 우리는 한국어 자막을 만들고 있습니다. 똠방각하\r\n"
    );
    let rom = format!(
        "{DIALOGUE}Știința și țara românească, în această dimineață însorită, păstrează tradițiile străbunilor.\r\n"
    );
    assert_eq!(
        decode_legacy_text(&uhc_bytes, LegacyTextPlatform::Windows),
        Some(folded(&korean))
    );
    assert_eq!(
        decode_legacy_text(&uhc_bytes, LegacyTextPlatform::Linux),
        Some(korean)
    );
    assert_eq!(
        decode_legacy_text(&rom_bytes, LegacyTextPlatform::Linux),
        Some(rom.clone())
    );
    assert_eq!(
        decode_legacy_text(&rom_bytes, LegacyTextPlatform::Windows),
        Some(folded(&rom))
    );

    let mut cut_uhc = uhc_bytes[..uhc_bytes.len() - 2].to_vec();
    cut_uhc.push(0xB0);
    assert_eq!(
        decode_legacy_text(&cut_uhc, LegacyTextPlatform::Linux),
        None
    );
}

// parity: LegacyText.ShiftJisKeepsItsBackslashesAndTildes
#[test]
fn shift_jis_keeps_its_backslashes_and_tildes() {
    let bytes = shift_jis();
    assert_eq!(legacy_detect_charset(&bytes), "SHIFT_JIS");
    let expected = format!(
        "{DIALOGUE}{{\\an8}}こんにちは、世界。今日はいい天気ですね。字幕を表示しています~\r\n"
    );
    assert_eq!(
        decode_legacy_text(&bytes, LegacyTextPlatform::Windows),
        Some(folded(&expected))
    );
    let linux = decode_legacy_text(&bytes, LegacyTextPlatform::Linux).unwrap();
    assert_eq!(linux, expected);
    assert!(!linux.contains('\u{00A5}'));
}

// parity: LegacyText.Iso2022JpAsEachPlatformReadIt
#[test]
fn iso_2022_jp_decodes_and_rejects_mid_shift_eof() {
    let bytes = iso_2022_jp();
    assert_eq!(legacy_detect_charset(&bytes), "ISO-2022-JP");
    let expected = format!("{DIALOGUE}こんにちは、世界。今日はいい天気ですね。\n");
    assert_eq!(
        decode_legacy_text(&bytes, LegacyTextPlatform::Linux),
        Some(expected.clone())
    );
    assert_eq!(
        decode_legacy_text(&bytes, LegacyTextPlatform::Windows),
        Some(expected)
    );
    assert_eq!(
        decode_legacy_text(&bytes[..bytes.len() - 4], LegacyTextPlatform::Linux),
        None
    );
}

// parity: LegacyText.Utf8ThatUchardetNamesIsStrictOnBothPlatforms
#[test]
fn utf8_that_detector_names_is_strict_on_both_platforms() {
    let mut cut = DIALOGUE.as_bytes().to_vec();
    cut.extend_from_slice(
        b"Za\xC5\xBC\xC3\xB3\xC5\x82\xC4\x87 g\xC4\x99\xC5\x9Bl\xC4\x85 ja\xC5\xBA\xC5\x84, \xC5\xBAd\xC5\xBAb\xC5\x82o trawy. Pchn\xC4\x85\xC4\x87 w t\xC4\x99 \xC5\x82\xC3\xB3d\xC5\xBA je\xC5\xBCa lub o\xC5\x9Bm skrzy\xC5\x84 fig.\r\n\xC5\xBC\xC3",
    );
    assert!(!legacy_is_utf8_without_bom(&cut));
    assert_eq!(legacy_detect_charset(&cut), "UTF-8");
    assert_eq!(decode_legacy_text(&cut, LegacyTextPlatform::Windows), None);
    assert_eq!(decode_legacy_text(&cut, LegacyTextPlatform::Linux), None);

    let mut completed = cut;
    completed.push(0xB3);
    let decoded = decode_legacy_text(&completed, LegacyTextPlatform::Linux).unwrap();
    assert!(decoded.ends_with("fig.\r\nżó"), "got tail: {decoded:?}");
}

// parity: LegacyText.ACtrlZIsReadNotTakenAsTheEnd
#[test]
fn a_ctrl_z_is_read_not_taken_as_the_end() {
    assert_eq!(
        decode_legacy_text(b"caf\xC3\xA9 \x1A rest\r\n", LegacyTextPlatform::Windows),
        Some("café \x1A rest\n".to_owned())
    );
}

// parity: LegacyText.ReadsAFileAsThisPlatformsBuildDid
#[test]
fn reads_a_file_as_this_platforms_build_did() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "hikari-text-encoding-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.srt");
    std::fs::write(&path, cp1250()).unwrap();

    let text = read_legacy_text_file(&path).unwrap();
    #[cfg(windows)]
    assert!(!text.contains('\r'));
    #[cfg(not(windows))]
    assert_eq!(text.matches("\r\n").count(), 2);
    assert!(text.contains("Zażółć"));
    assert_eq!(read_legacy_text_file(&dir.join("missing.srt")), None);

    let _ = std::fs::remove_dir_all(&dir);
}
