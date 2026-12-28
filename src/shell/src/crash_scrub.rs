pub use hikari_crash_report::scrub::{
    CrashScrubber, NamesProvider, TextsKey, TextsKeyProvider, TextsProvider,
};

#[cfg(test)]
mod tests {
    use super::CrashScrubber;

    #[test]
    fn scrubs_complete_anime_unicode_and_path_filenames_without_over_redacting_prose() {
        let cases = [
            (
                "แปลงเป็น file2.hss แล้ว: [Alphabet-Works] Kumo desu ga, Nani ka - 01.ass ยังคงอยู่ในโฟลเดอร์",
                "แปลงเป็น file2.hss แล้ว: file1.ass ยังคงอยู่ในโฟลเดอร์",
                &["Alphabet-Works", "Kumo", "Nani"][..],
            ),
            (
                "แปลงเป็น [Alphabet-Works] Kumo desu ga, Nani ka - 01.hss แล้ว",
                "แปลงเป็น file1.hss แล้ว",
                &["Alphabet-Works", "Kumo", "Nani"][..],
            ),
            (
                "Saved [SubGroup] Made in Abyss (2025) - 01 [1080p].ass",
                "Saved file1.ass",
                &["SubGroup", "Made", "Abyss", "1080p"][..],
            ),
            (
                "Could not open [SubGroup] 蜘蛛ですが、なにか？ - 第01話.ass",
                "Could not open file1.ass",
                &["SubGroup", "蜘蛛", "第01話"][..],
            ),
            (
                "แปลงเป็น ซับไทย ตอนที่ 01 [Final].hss แล้ว: ซับไทย ตอนที่ 01 [Final].ass ยังคงอยู่ในโฟลเดอร์",
                "แปลงเป็น file1.hss แล้ว: file2.ass ยังคงอยู่ในโฟลเดอร์",
                &["ซับไทย", "ตอนที่", "Final"][..],
            ),
            (
                "Saved /home/alice/Projects/[Alphabet-Works] Kumo desu ga, Nani ka - 01.ass",
                "Saved file1.ass",
                &["alice", "Projects", "Alphabet-Works", "Kumo"][..],
            ),
            (
                r"Read C:\Users\Alice\Subs\[SubGroup] 蜘蛛ですが - 01 [Final].mkv now",
                "Read file1.mkv now",
                &["Alice", "SubGroup", "蜘蛛", "Final"][..],
            ),
            (
                "Renamed Old Show - 01.ass to New Show - 01.hss",
                "Renamed file1.ass to file2.hss",
                &["Old Show", "New Show"][..],
            ),
            (
                "The Apothecary Diaries - 01.ass failed to load",
                "file1.ass failed to load",
                &["Apothecary", "Diaries"][..],
            ),
            (
                "Fix minor errors was removed. Your rules stay in custom-rules.ini, unused.",
                "Fix minor errors was removed. Your rules stay in file1.ini, unused.",
                &["custom-rules"][..],
            ),
            (
                "Error: [Sub] Dr. Stone - 01.ass (missing font)",
                "Error: file1.ass (missing font)",
                &["Sub", "Stone"][..],
            ),
            (
                "Saved [SubGroup] Steins;Gate - 01.ass",
                "Saved file1.ass",
                &["SubGroup", "Steins", "Gate"][..],
            ),
            (
                "Saved [SubGroup] Girls' Last Tour - 01.ass",
                "Saved file1.ass",
                &["SubGroup", "Girls", "Last", "Tour"][..],
            ),
            (
                "Saved file1.secret_show_name.ass",
                "Saved file1.ass",
                &["secret_show_name"][..],
            ),
            (
                "05:41:45 Info    Saved foo.ass",
                "05:41:45 Info    Saved file1.ass",
                &["foo.ass"][..],
            ),
            (
                "05:41:45 Info    [Alphabet-Works] Kumo desu ga, Nani ka - 01.ass",
                "05:41:45 Info    file1.ass",
                &["Alphabet-Works", "Kumo", "Nani"][..],
            ),
            (
                "นำฟีเจอร์ “แก้ไขข้อผิดพลาดเล็กน้อย” ออกแล้ว กฎที่ตั้งไว้ยังอยู่ใน custom-rules.ini โดยไม่ได้ใช้งาน",
                "นำฟีเจอร์ “\u{2039}text\u{203A}” ออกแล้ว กฎที่ตั้งไว้ยังอยู่ใน file1.ini โดยไม่ได้ใช้งาน",
                &["custom-rules"][..],
            ),
            (
                "FFMS2 indexed episode.mkv",
                "FFMS2 indexed file1.mkv",
                &["episode.mkv"][..],
            ),
            (
                "Converted 12 lines from episode.ass",
                "Converted 12 lines from file1.ass",
                &["episode.ass"][..],
            ),
            (
                "Error parsing header of episode.ass",
                "Error parsing header of file1.ass",
                &["episode.ass"][..],
            ),
            (
                "file1.ass , \u{3000}foo.ass",
                "file1.ass , \u{3000}file1.ass",
                &["foo.ass"][..],
            ),
            (
                "file1.ass ,\u{00A0}bar.ass",
                "file1.ass ,\u{00A0}file1.ass",
                &["bar.ass"][..],
            ),
        ];

        for (input, expected, forbidden) in cases {
            let mut scrubber = CrashScrubber::new();
            let scrubbed = scrubber.scrub(input);
            assert_eq!(scrubbed, expected, "input={input}");
            for leak in forbidden {
                assert!(
                    !scrubbed.contains(leak),
                    "leaked {leak:?} in {scrubbed:?} from {input:?}"
                );
            }
        }

        let mut repeated_scrubber = CrashScrubber::new();
        let repeated = format!("file1.{}", "!a.ass".repeat(4000));
        let scrubbed_repeated = repeated_scrubber.scrub(&repeated);
        assert!(
            !scrubbed_repeated.contains("!a.ass"),
            "repeated bare filenames must be scrubbed in linear time"
        );

        let untouched_prose = [
            "Qt 6.11.2 ready",
            "Converted 12 lines in 0.4s",
            "แปลงเป็น .hss",
            "นำฟีเจอร์ แก้ไขข้อผิดพลาดเล็กน้อย ออกแล้ว กฎที่ตั้งไว้ยังอยู่ใน โฟลเดอร์ โดยไม่ได้ใช้งาน",
            "See https://example.org/docs",
            "1/2 done",
        ];
        for prose in untouched_prose {
            let mut scrubber = CrashScrubber::new();
            assert_eq!(scrubber.scrub(prose), prose, "over-redacted prose={prose}");
        }
    }
}
