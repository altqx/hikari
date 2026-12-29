#[cfg(not(feature = "vcpkg"))]
#[test]
fn without_vcpkg_service_reports_unavailable() {
    use hikari_font_sys::{LibassFontService, is_vcpkg_enabled};
    use hikari_fonts::{FontError, FontServiceEnvironment, FontServicePort};

    assert!(!is_vcpkg_enabled());
    let service = LibassFontService::new();
    assert_eq!(
        service.resolve(&FontServiceEnvironment::default(), &[]),
        Err(FontError::RendererUnavailable)
    );
    assert!(service.system_faces().is_empty());
}

#[cfg(feature = "vcpkg")]
mod vcpkg_tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Read;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::thread;

    use flate2::read::DeflateDecoder;
    use hikari_ass::load_ass;
    use hikari_font_sys::{LibassFontService, is_vcpkg_enabled};
    use hikari_fonts::{
        CollectorAction, CollectorDocument, CollectorOutput, FolderCollectorOutput, FontAttachment,
        FontCollection, FontCollector, FontError, FontReport, FontRequest, FontServiceEnvironment,
        FontServicePort, INCOMPLETE_LABEL, NameMatch, OwnFonts, ResolvedFace, SelectionStage,
        ZipCollectorOutput, measure_face_extents, sha256_hex,
    };
    use hikari_seams::{FontQuery, FontResolver, TextMeasurePort, TextMeasureStyle};
    use hikari_subtitle::{Document, SharedLine};

    // Synthetic TrueType/OpenType/TTC/fvar fixture generator (CC0-1.0).
    #[derive(Clone)]
    struct FontSpec {
        family: String,
        postscript: String,
        typographic: String,
        width: i32,
        chars: Vec<u32>,
        weight: u16,
        width_class: u16,
        subfamily: String,
        variable: bool,
    }

    impl FontSpec {
        fn simple(family: &str, postscript: &str, width: i32) -> Self {
            Self {
                family: family.to_owned(),
                postscript: postscript.to_owned(),
                typographic: String::new(),
                width,
                chars: Vec::new(),
                weight: 400,
                width_class: 5,
                subfamily: "Regular".to_owned(),
                variable: false,
            }
        }
    }

    #[derive(Default)]
    struct Writer {
        out: Vec<u8>,
    }

    impl Writer {
        fn u8(&mut self, v: u8) -> &mut Self {
            self.out.push(v);
            self
        }
        fn u16(&mut self, v: u16) -> &mut Self {
            self.out.extend_from_slice(&v.to_be_bytes());
            self
        }
        fn i16(&mut self, v: i16) -> &mut Self {
            self.out.extend_from_slice(&v.to_be_bytes());
            self
        }
        fn u32(&mut self, v: u32) -> &mut Self {
            self.out.extend_from_slice(&v.to_be_bytes());
            self
        }
        fn i32(&mut self, v: i32) -> &mut Self {
            self.out.extend_from_slice(&v.to_be_bytes());
            self
        }
        fn i64(&mut self, v: i64) -> &mut Self {
            self.out.extend_from_slice(&v.to_be_bytes());
            self
        }
        fn bytes(&mut self, b: &[u8]) -> &mut Self {
            self.out.extend_from_slice(b);
            self
        }
        fn pad4(&mut self) -> &mut Self {
            while !self.out.len().is_multiple_of(4) {
                self.out.push(0);
            }
            self
        }
    }

    fn checksum(data: &[u8]) -> u32 {
        let mut sum = 0u32;
        let (chunks, rem) = data.as_chunks::<4>();
        for &chunk in chunks {
            sum = sum.wrapping_add(u32::from_be_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut last = [0u8; 4];
            last[..rem.len()].copy_from_slice(rem);
            sum = sum.wrapping_add(u32::from_be_bytes(last));
        }
        sum
    }

    fn utf16be(text: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len() * 2);
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_be_bytes());
        }
        out
    }

    fn floor_log2(n: usize) -> usize {
        let mut p = 0;
        while (2usize << p) <= n {
            p += 1;
        }
        p
    }

    fn fixed16(v: i32) -> i32 {
        v << 16
    }

    fn build_ttf(spec: &FontSpec) -> Vec<u8> {
        let mut chars = spec.chars.clone();
        if chars.is_empty() {
            chars.extend(32u32..127u32);
        }
        chars.sort_unstable();
        chars.dedup();
        let width = spec.width;

        let mut glyph = Writer::default();
        glyph
            .i16(1)
            .i16(0)
            .i16(0)
            .i16(width as i16)
            .i16(700)
            .u16(3)
            .u16(0)
            .u8(1)
            .u8(1)
            .u8(1)
            .u8(1)
            .i16(0)
            .i16(width as i16)
            .i16(0)
            .i16((-width) as i16)
            .i16(0)
            .i16(0)
            .i16(700)
            .i16(0)
            .pad4();

        let mut head = Writer::default();
        head.u32(0x10000)
            .u32(0x10000)
            .u32(0)
            .u32(0x5f0f3cf5)
            .u16(0)
            .u16(1000)
            .i64(0)
            .i64(0)
            .i16(0)
            .i16(0)
            .i16(width as i16)
            .i16(700)
            .u16(if spec.weight >= 700 { 1 } else { 0 })
            .u16(8)
            .i16(2)
            .i16(1)
            .i16(0);

        let mut hhea = Writer::default();
        hhea.u32(0x10000)
            .i16(800)
            .i16(-200)
            .i16(0)
            .u16((width + 80) as u16)
            .i16(0)
            .i16(0)
            .i16(width as i16)
            .i16(1)
            .i16(0)
            .i16(0)
            .i16(0)
            .i16(0)
            .i16(0)
            .i16(0)
            .i16(0)
            .u16(3);

        let mut maxp = Writer::default();
        maxp.u32(0x10000).u16(3).u16(4).u16(1).u16(0).u16(0).u16(2);
        for _ in 0..8 {
            maxp.u16(0);
        }

        let mut names: BTreeMap<u16, String> = BTreeMap::from([
            (1, spec.family.clone()),
            (2, spec.subfamily.clone()),
            (3, format!("{}-fixture-v1", spec.postscript)),
            (4, format!("{} {}", spec.family, spec.subfamily)),
            (5, "Version 1.000".to_owned()),
            (6, spec.postscript.clone()),
            (13, "Original geometric fixture, CC0-1.0".to_owned()),
            (
                14,
                "https://creativecommons.org/publicdomain/zero/1.0/".to_owned(),
            ),
        ]);
        if !spec.typographic.is_empty() {
            names.insert(16, spec.typographic.clone());
            names.insert(17, spec.subfamily.clone());
        }
        if spec.variable {
            names.insert(256, "Width".to_owned());
            names.insert(257, "Weight".to_owned());
            names.insert(258, "Regular".to_owned());
            names.insert(259, "Bold".to_owned());
            names.insert(260, "HikariProbeVar-Regular".to_owned());
            names.insert(261, "HikariProbeVar-Bold".to_owned());
        }
        let mut records = Writer::default();
        let mut strings = Vec::new();
        for (&id, text) in &names {
            let encoded = utf16be(text);
            records
                .u16(3)
                .u16(1)
                .u16(0x409)
                .u16(id)
                .u16(encoded.len() as u16)
                .u16(strings.len() as u16);
            strings.extend_from_slice(&encoded);
        }
        let mut name = Writer::default();
        name.u16(0)
            .u16(names.len() as u16)
            .u16((6 + 12 * names.len()) as u16)
            .bytes(&records.out)
            .bytes(&strings);

        let mut codes = chars.clone();
        codes.push(0xffff);
        let n = codes.len();
        let power = 1usize << floor_log2(n);
        let mut cmap4 = Writer::default();
        cmap4
            .u16(4)
            .u16((16 + 8 * n) as u16)
            .u16(0)
            .u16((2 * n) as u16)
            .u16((2 * power) as u16)
            .u16(floor_log2(power) as u16)
            .u16((2 * n - 2 * power) as u16);
        for &c in &codes {
            cmap4.u16(c as u16);
        }
        cmap4.u16(0);
        for &c in &codes {
            cmap4.u16(c as u16);
        }
        for &c in &codes {
            let delta = if c == 0xffff {
                1u16
            } else {
                let target = if c == 32 { 2i32 } else { 1i32 };
                (target - c as i32) as u16
            };
            cmap4.u16(delta);
        }
        for _ in 0..n {
            cmap4.u16(0);
        }
        let mut cmap = Writer::default();
        cmap.u16(0).u16(1).u16(3).u16(1).u32(12).bytes(&cmap4.out);

        let mut os2 = Writer::default();
        os2.u16(0)
            .i16(width as i16)
            .u16(spec.weight)
            .u16(spec.width_class)
            .u16(0)
            .i16(650)
            .i16(600)
            .i16(0)
            .i16(75)
            .i16(650)
            .i16(600)
            .i16(0)
            .i16(350)
            .i16(50)
            .i16(250)
            .i16(0);
        for _ in 0..10 {
            os2.u8(0);
        }
        os2.u32(0)
            .u32(0)
            .u32(0)
            .u32(0)
            .u8(b'H')
            .u8(b'K')
            .u8(b'P')
            .u8(b'R')
            .u16(if spec.weight >= 700 { 0x20 } else { 0x40 })
            .u16(chars[0].min(0xffff) as u16)
            .u16(chars[chars.len() - 1].min(0xffff) as u16)
            .i16(800)
            .i16(-200)
            .i16(0)
            .u16(800)
            .u16(200);

        let mut post = Writer::default();
        post.u32(0x30000)
            .u32(0)
            .i16(-75)
            .i16(50)
            .u32(0)
            .u32(0)
            .u32(0)
            .u32(0)
            .u32(0);

        let mut hmtx = Writer::default();
        hmtx.u16((width + 80) as u16)
            .i16(0)
            .u16((width + 80) as u16)
            .i16(0)
            .u16((width / 2) as u16)
            .i16(0);

        let mut loca = Writer::default();
        loca.u32(0)
            .u32(0)
            .u32(glyph.out.len() as u32)
            .u32(glyph.out.len() as u32);

        let mut tables: BTreeMap<&str, Vec<u8>> = BTreeMap::from([
            ("OS/2", os2.out),
            ("cmap", cmap.out),
            ("glyf", glyph.out),
            ("head", head.out),
            ("hhea", hhea.out),
            ("hmtx", hmtx.out),
            ("loca", loca.out),
            ("maxp", maxp.out),
            ("name", name.out),
            ("post", post.out),
        ]);

        if spec.variable {
            // OpenType fvar table with 2 axes (wdth, wght) and 2 named instances (Regular, Bold).
            let mut fvar = Writer::default();
            fvar.u16(1)
                .u16(0)
                .u16(16)
                .u16(2)
                .u16(2) // axisCount
                .u16(20) // axisSize
                .u16(2) // instanceCount
                .u16(14); // instanceSize = 4 + 2*4 + 2 (includes postScriptNameID)
            // Axis 0: wdth [75, 100, 125]
            fvar.bytes(b"wdth")
                .i32(fixed16(75))
                .i32(fixed16(100))
                .i32(fixed16(125))
                .u16(0)
                .u16(256);
            // Axis 1: wght [100, 100, 900]
            fvar.bytes(b"wght")
                .i32(fixed16(100))
                .i32(fixed16(100))
                .i32(fixed16(900))
                .u16(0)
                .u16(257);
            // Instance 1: Regular (100, 400)
            fvar.u16(258)
                .u16(0)
                .i32(fixed16(100))
                .i32(fixed16(400))
                .u16(260);
            // Instance 2: Bold (100, 700)
            fvar.u16(259)
                .u16(0)
                .i32(fixed16(100))
                .i32(fixed16(700))
                .u16(261);
            tables.insert("fvar", fvar.out);
        }

        let count = tables.len();
        let p = 1usize << floor_log2(count);
        let mut file = Writer::default();
        file.u32(0x10000)
            .u16(count as u16)
            .u16((p * 16) as u16)
            .u16(floor_log2(p) as u16)
            .u16((count * 16 - p * 16) as u16);

        let mut payload = Vec::new();
        let mut head_offset = 0usize;
        let mut directory = Writer::default();
        for (tag, data) in &tables {
            let offset = 12 + 16 * count + payload.len();
            if *tag == "head" {
                head_offset = offset;
            }
            directory.bytes(tag.as_bytes());
            directory
                .u32(checksum(data))
                .u32(offset as u32)
                .u32(data.len() as u32);
            payload.extend_from_slice(data);
            while !payload.len().is_multiple_of(4) {
                payload.push(0);
            }
        }
        let mut result = file.out;
        result.extend_from_slice(&directory.out);
        result.extend_from_slice(&payload);
        let adj = 0xb1b0afbau32.wrapping_sub(checksum(&result));
        result[head_offset + 8..head_offset + 12].copy_from_slice(&adj.to_be_bytes());
        result
    }

    fn build_ttc(fonts: &[Vec<u8>]) -> Vec<u8> {
        let mut header = Writer::default();
        header.u32(0x74746366).u32(0x10000).u32(fonts.len() as u32);
        let mut result = header.out;
        result.resize(result.len() + 4 * fonts.len(), 0);
        for (i, font) in fonts.iter().enumerate() {
            let start = result.len();
            result[12 + i * 4..16 + i * 4].copy_from_slice(&(start as u32).to_be_bytes());
            let mut face = font.clone();
            let n = ((face[4] as usize) << 8) | (face[5] as usize);
            for j in 0..n {
                let at = 12 + j * 16 + 8;
                let orig = u32::from_be_bytes([face[at], face[at + 1], face[at + 2], face[at + 3]]);
                face[at..at + 4].copy_from_slice(&orig.wrapping_add(start as u32).to_be_bytes());
            }
            result.extend_from_slice(&face);
            while !result.len().is_multiple_of(4) {
                result.push(0);
            }
        }
        result
    }

    struct FixtureEnv {
        root: PathBuf,
        fixtures_dir: PathBuf,
        #[cfg(not(windows))]
        refresh_dir: PathBuf,
        refresh_source: PathBuf,
        fc_lock: Mutex<()>,
    }

    // SAFETY: this is the C standard library's own signature of atexit.
    unsafe extern "C" {
        fn atexit(callback: extern "C" fn()) -> std::ffi::c_int;
    }

    fn fixture_root() -> PathBuf {
        std::env::temp_dir().join(format!("hikari-font-sys-{}", std::process::id()))
    }

    extern "C" fn remove_fixture_root() {
        let _ = fs::remove_dir_all(fixture_root());
    }

    fn env() -> &'static FixtureEnv {
        static ENV: OnceLock<FixtureEnv> = OnceLock::new();
        ENV.get_or_init(|| {
            let root = fixture_root();
            let _ = fs::remove_dir_all(&root);
            // SAFETY: the callback is a plain function that lives as long as the process.
            assert_eq!(unsafe { atexit(remove_fixture_root) }, 0);
            let fixtures_dir = root.join("fixtures");
            #[cfg(not(windows))]
            let refresh_dir = root.join("refresh");
            let refresh_source = root.join("refresh-source");
            #[cfg(not(windows))]
            let cache_dir = root.join("fc-cache");
            fs::create_dir_all(&fixtures_dir).expect("fixtures dir");
            #[cfg(not(windows))]
            fs::create_dir_all(&refresh_dir).expect("refresh dir");
            fs::create_dir_all(&refresh_source).expect("refresh source");
            #[cfg(not(windows))]
            fs::create_dir_all(&cache_dir).expect("cache dir");

            let files: [(&str, Vec<u8>); 9] = [
                (
                    "collision-a.ttf",
                    build_ttf(&FontSpec::simple(
                        "HikariProbeCollision",
                        "HikariProbeCollision-Regular",
                        300,
                    )),
                ),
                (
                    "collision-b.ttf",
                    build_ttf(&FontSpec::simple(
                        "HikariProbeCollision",
                        "HikariProbeCollision-Regular",
                        680,
                    )),
                ),
                (
                    "legacy.ttf",
                    build_ttf(&FontSpec {
                        family: "HikariProbeLegacy".to_owned(),
                        postscript: "HikariProbeLegacyPS".to_owned(),
                        typographic: "HikariProbeModern".to_owned(),
                        width: 450,
                        chars: Vec::new(),
                        weight: 400,
                        width_class: 5,
                        subfamily: "Regular".to_owned(),
                        variable: false,
                    }),
                ),
                (
                    "fallback.ttf",
                    build_ttf(&FontSpec {
                        family: "HikariProbeFallback".to_owned(),
                        postscript: "HikariProbeFallback-Regular".to_owned(),
                        typographic: String::new(),
                        width: 500,
                        chars: vec![32, 0x301, 0x627, 0x639, 0x4e2d],
                        weight: 400,
                        width_class: 5,
                        subfamily: "Regular".to_owned(),
                        variable: false,
                    }),
                ),
                (
                    "collection.ttc",
                    build_ttc(&[
                        build_ttf(&FontSpec::simple(
                            "HikariProbeCollectionA",
                            "HikariProbeCollectionA-Regular",
                            350,
                        )),
                        build_ttf(&FontSpec::simple(
                            "HikariProbeCollectionB",
                            "HikariProbeCollectionB-Regular",
                            650,
                        )),
                    ]),
                ),
                (
                    "base.ttf",
                    build_ttf(&FontSpec::simple(
                        "HikariProbeBase",
                        "HikariProbeBase-Regular",
                        420,
                    )),
                ),
                (
                    "base-bold.ttf",
                    build_ttf(&FontSpec {
                        family: "HikariProbeWeighted".to_owned(),
                        postscript: "HikariProbeWeighted-Bold".to_owned(),
                        typographic: String::new(),
                        width: 520,
                        chars: Vec::new(),
                        weight: 700,
                        width_class: 5,
                        subfamily: "Bold".to_owned(),
                        variable: false,
                    }),
                ),
                (
                    "weighted.ttf",
                    build_ttf(&FontSpec::simple(
                        "HikariProbeWeighted",
                        "HikariProbeWeighted-Regular",
                        400,
                    )),
                ),
                (
                    "variable.ttf",
                    build_ttf(&FontSpec {
                        family: "HikariProbeVar Thin".to_owned(),
                        postscript: "HikariProbeVar-Thin".to_owned(),
                        typographic: "HikariProbeVar".to_owned(),
                        width: 440,
                        chars: Vec::new(),
                        weight: 100,
                        width_class: 5,
                        subfamily: "Regular".to_owned(),
                        variable: true,
                    }),
                ),
            ];
            for (name, bytes) in files {
                fs::write(fixtures_dir.join(name), bytes).expect("write fixture");
            }
            for (width_class, width) in [(1, 130), (3, 220), (4, 320), (5, 420), (7, 620)] {
                let spec = FontSpec {
                    width_class,
                    ..FontSpec::simple(
                        "HikariProbeWidths",
                        &format!("HikariProbeWidths-{width_class}"),
                        width,
                    )
                };
                let name = format!("width-{width_class}.ttf");
                fs::write(fixtures_dir.join(name), build_ttf(&spec)).expect("write width");
            }
            fs::write(
                refresh_source.join("refresh.ttf"),
                build_ttf(&FontSpec::simple(
                    "HikariProbeRefresh",
                    "HikariProbeRefresh-Regular",
                    460,
                )),
            )
            .expect("write refresh");

            #[cfg(not(windows))]
            {
                let conf = root.join("font-fixtures.conf");
                let xml = format!(
                    "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"urn:fontconfig:fonts.dtd\">\n\
<fontconfig>\n  <dir>{}</dir>\n  <dir>{}</dir>\n  <cachedir>{}</cachedir>\n</fontconfig>\n",
                    fixtures_dir.display(),
                    refresh_dir.display(),
                    cache_dir.display(),
                );
                fs::write(&conf, xml).expect("write font-fixtures.conf");
                // SAFETY: called once during OnceLock initialization before any fontconfig calls run.
                unsafe {
                    std::env::set_var("FONTCONFIG_FILE", &conf);
                }
            }

            FixtureEnv {
                root,
                fixtures_dir,
                #[cfg(not(windows))]
                refresh_dir,
                refresh_source,
                fc_lock: Mutex::new(()),
            }
        })
    }

    fn fixture(name: &str) -> PathBuf {
        env().fixtures_dir.join(name)
    }

    fn load_bytes(path: &Path) -> Arc<[u8]> {
        Arc::from(fs::read(path).expect("read fixture"))
    }

    fn sha256_of(path: &Path) -> String {
        sha256_hex(&fs::read(path).expect("read for sha256"))
    }

    fn attachments(names: &[&str], default_family: &str) -> FontServiceEnvironment {
        FontServiceEnvironment {
            generation: 0,
            system_fonts: false,
            default_family: default_family.to_owned(),
            attachments: names
                .iter()
                .map(|n| FontAttachment {
                    name: (*n).to_owned(),
                    bytes: load_bytes(&fixture(n)),
                })
                .collect(),
            external_fonts: Vec::new(),
        }
    }

    fn req(family: &str, bold: bool, italic: bool, text: &str) -> FontRequest {
        FontRequest {
            family: family.to_owned(),
            bold,
            italic,
            text: text.to_owned(),
        }
    }

    fn resolve_ok(env: &FontServiceEnvironment, requests: &[FontRequest]) -> FontReport {
        FontServicePort::resolve(&LibassFontService::new(), env, requests).expect("resolve")
    }

    fn face_at(report: &FontReport, request: usize, which: usize) -> &ResolvedFace {
        &report.faces[report.requests[request].faces[which]]
    }

    fn build_script(styles: &[&str], events: &[&str]) -> Vec<u8> {
        let mut s = String::from(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        );
        for style in styles {
            let p: Vec<&str> = style.split(',').collect();
            s.push_str(&format!(
                "Style: {},{},40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,{},{},0,0,100,100,0,0,1,0,0,7,10,10,10,1\n",
                p[0],
                p[1],
                if p[2] == "1" { "-1" } else { p[2] },
                if p[3] == "1" { "-1" } else { p[3] },
            ));
        }
        s.push_str(
            "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        );
        for (i, ev) in events.iter().enumerate() {
            let (st, txt) = ev.split_once(',').expect("style,text");
            s.push_str(&format!(
                "Dialogue: 0,0:00:{i:02}.00,0:00:{:02}.00,{st},,0,0,0,,{txt}\n",
                i + 1
            ));
        }
        s.into_bytes()
    }

    struct OwnedDoc {
        tab: i32,
        script: Vec<u8>,
        doc: Document<SharedLine>,
    }

    impl OwnedDoc {
        fn new(tab: i32, styles: &[&str], events: &[&str]) -> Self {
            let script = build_script(styles, events);
            let doc = Document::new(load_ass(&script).document);
            Self { tab, script, doc }
        }

        fn as_doc(&self) -> CollectorDocument<'_, SharedLine> {
            CollectorDocument {
                tab: self.tab,
                ass: true,
                script: self.script.clone(),
                document: Some(&self.doc),
            }
        }
    }

    fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos + 30 <= bytes.len() && &bytes[pos..pos + 4] == b"PK\x03\x04" {
            let comp_len = u32::from_le_bytes([
                bytes[pos + 18],
                bytes[pos + 19],
                bytes[pos + 20],
                bytes[pos + 21],
            ]) as usize;
            let name_len = u16::from_le_bytes([bytes[pos + 26], bytes[pos + 27]]) as usize;
            let extra_len = u16::from_le_bytes([bytes[pos + 28], bytes[pos + 29]]) as usize;
            let name = String::from_utf8_lossy(&bytes[pos + 30..pos + 30 + name_len]).into_owned();
            let data_start = pos + 30 + name_len + extra_len;
            let mut dec = DeflateDecoder::new(&bytes[data_start..data_start + comp_len]);
            let mut decoded = Vec::new();
            dec.read_to_end(&mut decoded).expect("inflate");
            out.push((name, decoded));
            pos = data_start + comp_len;
        }
        out
    }

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("src")
            .parent()
            .expect("root")
            .to_path_buf()
    }

    #[test]
    fn vcpkg_feature_enabled_and_font_resolver_works() {
        let _guard = env().fc_lock.lock().expect("lock");
        assert!(is_vcpkg_enabled());
        let service = LibassFontService::new();
        let faces = FontResolver::list_faces(&service);
        assert!(!faces.is_empty());
        let query = if cfg!(windows) {
            FontQuery {
                family: "Arial".to_owned(),
                weight: 400,
                italic: false,
            }
        } else {
            FontQuery {
                family: "HikariProbeBase".to_owned(),
                weight: 400,
                italic: false,
            }
        };
        let resolved = FontResolver::resolve(&service, &query);
        assert!(resolved.is_some());
    }

    #[test]
    fn same_named_attachments_are_told_apart_by_their_bytes() {
        let _guard = env().fc_lock.lock().expect("lock");
        let ab = resolve_ok(
            &attachments(&["collision-a.ttf", "collision-b.ttf"], ""),
            &[req("HikariProbeCollision", false, false, "AB")],
        );
        let ba = resolve_ok(
            &attachments(&["collision-b.ttf", "collision-a.ttf"], ""),
            &[req("HikariProbeCollision", false, false, "AB")],
        );
        assert_eq!(ab.provider, "none");
        assert_eq!(ab.requests[0].faces.len(), 1);
        assert_eq!(
            face_at(&ab, 0, 0).postscript_name,
            face_at(&ba, 0, 0).postscript_name
        );
        assert_eq!(
            face_at(&ab, 0, 0).sha256,
            sha256_of(&fixture("collision-a.ttf"))
        );
        assert_eq!(face_at(&ab, 0, 0).attachment, "collision-a.ttf");
        assert_eq!(face_at(&ba, 0, 0).attachment, "collision-b.ttf");
        assert!(face_at(&ab, 0, 0).embedded);
        assert!(ab.complete());
    }

    #[test]
    fn collection_faces_keep_their_index() {
        let _guard = env().fc_lock.lock().expect("lock");
        let r = resolve_ok(
            &attachments(&["collection.ttc"], ""),
            &[
                req("HikariProbeCollectionA", false, false, "A"),
                req("HikariProbeCollectionB", false, false, "A"),
            ],
        );
        assert_eq!(face_at(&r, 0, 0).face_index, 0);
        assert_eq!(face_at(&r, 1, 0).face_index, 1);
        assert_eq!(face_at(&r, 1, 0).face_count, 2);
        assert_eq!(face_at(&r, 0, 0).sha256, face_at(&r, 1, 0).sha256);
        assert_eq!(
            face_at(&r, 1, 0).sha256,
            sha256_of(&fixture("collection.ttc"))
        );
    }

    #[test]
    fn authored_names_stay_as_written_and_matches_are_named() {
        let _guard = env().fc_lock.lock().expect("lock");
        let r = resolve_ok(
            &attachments(&["legacy.ttf", "fallback.ttf"], "HikariProbeFallback"),
            &[
                req("HikariProbeLegacy", false, false, "A"),
                req("HikariProbeLegacy Regular", false, false, "A"),
                req("HikariProbeModern", false, false, "A"),
                req("HikariProbeLegacyPS", false, false, "A"),
            ],
        );
        assert_eq!(r.requests[1].request.family, "HikariProbeLegacy Regular");
        assert_eq!(face_at(&r, 0, 0).name_match, NameMatch::Family);
        assert_eq!(face_at(&r, 1, 0).name_match, NameMatch::FullName);
        assert_eq!(face_at(&r, 1, 0).attachment, "legacy.ttf");
        for i in [2usize, 3usize] {
            assert!(!r.requests[i].requested_family_found);
            assert_eq!(face_at(&r, i, 0).stage, SelectionStage::DefaultFamily);
            assert_eq!(face_at(&r, i, 0).attachment, "fallback.ttf");
        }
        assert!(!r.complete());
        assert!(
            face_at(&r, 0, 0)
                .family_names
                .iter()
                .any(|n| n == "HikariProbeModern")
        );
    }

    #[test]
    fn text_is_measured_with_the_fonts_that_only_its_file_has() {
        let _guard = env().fc_lock.lock().expect("lock");
        let service = LibassFontService::new();
        let installed: Arc<dyn TextMeasurePort> = Arc::new(service.text_measure_port());
        let font = |family: &str, width| FontAttachment {
            name: format!("{family}.ttf"),
            bytes: build_ttf(&FontSpec::simple(family, family, width)).into(),
        };
        let brought = [
            font("HikariProbeOwn", 500),
            font("HikariProbeBase", 777),
            font("HikariProbeBase", 300),
        ];
        let own = OwnFonts::new(Arc::new(service), brought.to_vec());
        let own = own.measure_before(Arc::clone(&installed));
        let style = |family: &str| TextMeasureStyle {
            font_family: family.to_owned(),
            font_size: 40.0,
            ..TextMeasureStyle::default()
        };
        for (family, font) in [
            ("HikariProbeOwn", &brought[0]),
            ("HikariProbeBase", &brought[1]),
        ] {
            let style = style(family);
            let wanted = measure_face_extents(&font.bytes, 0, &style, "AB");
            assert!(wanted.is_some());
            assert_eq!(own.measure(&style, "AB"), wanted, "{family}");
            assert_ne!(installed.measure(&style, "AB"), wanted, "{family}");
        }
        let other = style("HikariProbeCollision");
        assert_eq!(own.measure(&other, "AB"), installed.measure(&other, "AB"));
    }

    #[test]
    fn real_styles_are_selected_and_synthetic_ones_reported() {
        let _guard = env().fc_lock.lock().expect("lock");
        let r = resolve_ok(
            &attachments(&["weighted.ttf", "base-bold.ttf", "base.ttf"], ""),
            &[
                req("HikariProbeWeighted", true, false, "A"),
                req("HikariProbeBase", true, true, "A"),
            ],
        );
        assert_eq!(face_at(&r, 0, 0).attachment, "base-bold.ttf");
        assert!(!face_at(&r, 0, 0).emboldened);
        assert_eq!(face_at(&r, 1, 0).attachment, "base.ttf");
        assert!(face_at(&r, 1, 0).emboldened);
        assert!(face_at(&r, 1, 0).italicized);
    }

    #[test]
    fn fallback_missing_font_and_missing_glyph_are_distinct() {
        let _guard = env().fc_lock.lock().expect("lock");
        let r = resolve_ok(
            &attachments(&["base.ttf", "fallback.ttf"], "HikariProbeFallback"),
            &[
                req("HikariProbeBase", false, false, "A中"),
                req("HikariProbeBase", false, false, "A😀"),
                req("NoSuchFamily", false, false, " "),
            ],
        );
        assert_eq!(r.requests[0].faces.len(), 2);
        assert!(r.requests[0].requested_family_found);
        assert!(r.requests[0].fallback_used);
        assert_eq!(face_at(&r, 0, 1).code, 0x4e2d);
        assert_eq!(face_at(&r, 0, 1).stage, SelectionStage::DefaultFamily);
        assert_eq!(face_at(&r, 0, 1).attachment, "fallback.ttf");
        assert!(r.requests[0].missing_glyphs.is_empty());
        assert_eq!(r.requests[1].missing_glyphs, vec![0x1f600]);
        assert_eq!(r.requests[1].faces.len(), 1);
        assert!(!r.requests[2].requested_family_found);
        assert!(!r.requests[0].captured());
        assert!(!r.requests[1].captured());
        assert!(!r.complete());
    }

    #[test]
    fn attached_variable_font_is_not_found_by_its_typographic_family() {
        let _guard = env().fc_lock.lock().expect("lock");
        let r = resolve_ok(
            &attachments(&["variable.ttf"], ""),
            &[req("HikariProbeVar", true, false, "A")],
        );
        assert!(!r.requests[0].requested_family_found);
    }

    #[test]
    fn document_environments_do_not_share_attachments() {
        let _guard = env().fc_lock.lock().expect("lock");
        let first = FontServiceEnvironment {
            system_fonts: false,
            attachments: vec![FontAttachment {
                name: "font.ttf".to_owned(),
                bytes: load_bytes(&fixture("collision-a.ttf")),
            }],
            ..FontServiceEnvironment::default()
        };
        let second = FontServiceEnvironment {
            system_fonts: false,
            attachments: vec![FontAttachment {
                name: "font.ttf".to_owned(),
                bytes: load_bytes(&fixture("collision-b.ttf")),
            }],
            ..FontServiceEnvironment::default()
        };
        let a = resolve_ok(&first, &[req("HikariProbeCollision", false, false, "A")]);
        let b = resolve_ok(&second, &[req("HikariProbeCollision", false, false, "A")]);
        assert_eq!(
            face_at(&a, 0, 0).sha256,
            sha256_of(&fixture("collision-a.ttf"))
        );
        assert_eq!(
            face_at(&b, 0, 0).sha256,
            sha256_of(&fixture("collision-b.ttf"))
        );
    }

    #[test]
    fn invalid_families_are_refused() {
        let _guard = env().fc_lock.lock().expect("lock");
        let err = FontServicePort::resolve(
            &LibassFontService::new(),
            &FontServiceEnvironment::default(),
            &[req("Bad,Name", false, false, "A")],
        )
        .expect_err("invalid");
        assert_eq!(err, FontError::InvalidInput);
    }

    #[test]
    fn external_fonts_render_and_are_named_by_their_file() {
        let _guard = env().fc_lock.lock().expect("lock");
        let refresh = env().refresh_source.join("refresh.ttf");
        let refresh_str = refresh.to_string_lossy().into_owned();
        let fenv = FontServiceEnvironment {
            system_fonts: false,
            external_fonts: vec![FontAttachment {
                name: refresh_str.clone(),
                bytes: load_bytes(&refresh),
            }],
            ..FontServiceEnvironment::default()
        };
        let r = resolve_ok(&fenv, &[req("HikariProbeRefresh", false, false, "A")]);
        assert_eq!(r.requests.len(), 1);
        assert!(!r.requests[0].faces.is_empty());
        let f = face_at(&r, 0, 0);
        assert!(r.requests[0].requested_family_found);
        assert_eq!(f.path, refresh_str);
        assert!(f.attachment.is_empty());
        assert_eq!(f.sha256, sha256_of(&refresh));
    }

    #[test]
    fn every_style_and_inline_change_is_collected_and_reimports_identically() {
        let _guard = env().fc_lock.lock().expect("lock");
        let script = build_script(
            &[
                "A,HikariProbeBase,0,0",
                "B,HikariProbeCollectionB,0,0",
                "W,HikariProbeWeighted,0,0",
            ],
            &[
                "A,Plain",
                "B,From the collection",
                "A,{\\fnHikariProbeLegacy}Inline family",
                "W,{\\b1}Real bold",
                "A,{\\p1}m 0 0 l 100 0 100 100 0 100{\\p0}",
            ],
        );
        let fenv = attachments(
            &[
                "base.ttf",
                "collection.ttc",
                "legacy.ttf",
                "weighted.ttf",
                "base-bold.ttf",
                "collision-a.ttf",
            ],
            "",
        );
        let service = LibassFontService::new();
        let c = service.collect(&script, &fenv, None).expect("collect");
        assert!(c.complete());
        assert_eq!(c.frame_hashes.len(), 5);
        let mut names: Vec<&str> = c.fonts.iter().map(|f| f.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            vec![
                "base-bold.ttf",
                "base.ttf",
                "collection.ttc",
                "legacy.ttf",
                "weighted.ttf",
            ]
        );
        let coll = c
            .fonts
            .iter()
            .find(|f| f.name == "collection.ttc")
            .expect("collection");
        assert_eq!(coll.faces, vec![1]);
        let base = c.fonts.iter().find(|f| f.name == "base.ttf").expect("base");
        assert_eq!(base.sha256, sha256_of(&fixture("base.ttf")));
        let legacy = c
            .fonts
            .iter()
            .find(|f| f.name == "legacy.ttf")
            .expect("legacy");
        assert_eq!(legacy.roles, vec!["requested HikariProbeLegacy"]);

        let reimport = service.verify_reimport(&script, &c, "").expect("reimport");
        assert!(reimport.identical);
    }

    #[test]
    fn missing_families_and_glyphs_are_reported_as_incomplete() {
        let _guard = env().fc_lock.lock().expect("lock");
        let script = build_script(
            &["A,HikariProbeBase,0,0", "N,NoSuchFamily,0,0"],
            &["A,Emoji 😀 nowhere", "N,Missing family"],
        );
        let c = LibassFontService::new()
            .collect(
                &script,
                &attachments(&["base.ttf", "fallback.ttf"], "HikariProbeFallback"),
                None,
            )
            .expect("collect");
        assert!(!c.complete());
        assert_eq!(c.missing_families, vec!["NoSuchFamily"]);
        assert!(c.missing_glyphs.contains(&0x1f600));
        let fb = c
            .fonts
            .iter()
            .find(|f| f.name == "fallback.ttf")
            .expect("fallback");
        assert_eq!(fb.roles, vec!["default family"]);
    }

    #[test]
    fn concurrent_documents_keep_their_own_bytes() {
        let _guard = env().fc_lock.lock().expect("lock");
        let script = Arc::new(build_script(
            &["A,HikariProbeCollision,0,0"],
            &["A,Same name, different bytes"],
        ));
        let first = FontServiceEnvironment {
            system_fonts: false,
            attachments: vec![FontAttachment {
                name: "font.ttf".to_owned(),
                bytes: load_bytes(&fixture("collision-a.ttf")),
            }],
            ..FontServiceEnvironment::default()
        };
        let second = FontServiceEnvironment {
            system_fonts: false,
            attachments: vec![FontAttachment {
                name: "font.ttf".to_owned(),
                bytes: load_bytes(&fixture("collision-b.ttf")),
            }],
            ..FontServiceEnvironment::default()
        };
        let s1 = Arc::clone(&script);
        let s2 = Arc::clone(&script);
        let a = thread::spawn(move || {
            let svc = LibassFontService::new();
            (0..20)
                .map(|_| {
                    svc.collect(&s1, &first, None).expect("a").fonts[0]
                        .sha256
                        .clone()
                })
                .collect::<Vec<_>>()
        });
        let b = thread::spawn(move || {
            let svc = LibassFontService::new();
            (0..20)
                .map(|_| {
                    svc.collect(&s2, &second, None).expect("b").fonts[0]
                        .sha256
                        .clone()
                })
                .collect::<Vec<_>>()
        });
        let sha_a = sha256_of(&fixture("collision-a.ttf"));
        let sha_b = sha256_of(&fixture("collision-b.ttf"));
        for h in a.join().expect("join a") {
            assert_eq!(h, sha_a);
        }
        for h in b.join().expect("join b") {
            assert_eq!(h, sha_b);
        }
    }

    #[test]
    fn an_attachment_edit_makes_a_new_generation() {
        let _guard = env().fc_lock.lock().expect("lock");
        let script = build_script(&["A,HikariProbeCollision,0,0"], &["A,Edited"]);
        let mut fenv = attachments(&["collision-a.ttf"], "");
        fenv.generation = 1;
        let service = LibassFontService::new();
        let before = service.collect(&script, &fenv, None).expect("before");
        fenv.attachments = vec![FontAttachment {
            name: "collision-a.ttf".to_owned(),
            bytes: load_bytes(&fixture("collision-b.ttf")),
        }];
        fenv.generation = 2;
        let after = service.collect(&script, &fenv, None).expect("after");
        assert_eq!(before.generation, 1);
        assert_eq!(after.generation, 2);
        assert_ne!(before.fonts[0].sha256, after.fonts[0].sha256);
        assert_ne!(before.frame_hashes, after.frame_hashes);
    }

    #[test]
    fn cancellation_ends_the_work() {
        let _guard = env().fc_lock.lock().expect("lock");
        let script = build_script(&["A,HikariProbeBase,0,0"], &["A,One", "A,Two", "A,Three"]);
        let cancel = AtomicBool::new(true);
        let err = LibassFontService::new()
            .collect(&script, &attachments(&["base.ttf"], ""), Some(&cancel))
            .expect_err("cancelled");
        assert_eq!(err, FontError::Cancelled);
    }

    #[test]
    fn multilingual_corpus_reports_what_is_incomplete() {
        let _guard = env().fc_lock.lock().unwrap_or_else(|e| e.into_inner());
        let script = build_script(
            &["L,HikariProbeBase,0,0", "F,HikariProbeFallback,0,0"],
            &[
                "L,Latin text",
                "F,اع Arabic",
                "F,e\u{0301} combining",
                "F,中 CJK",
                "L,{\\p1}m 0 0 l 50 0 50 50{\\p0}",
                "L,Mixed 中",
                "L,😀",
            ],
        );
        let fenv = attachments(&["base.ttf", "fallback.ttf"], "HikariProbeFallback");
        let service = LibassFontService::new();
        let c = service.collect(&script, &fenv, None).expect("collect");
        assert!(!c.complete());
        assert!(c.missing_glyphs.contains(&0x1f600));
        assert!(c.fonts.iter().any(|f| f.name == "fallback.ttf"));
        assert!(c.fonts.iter().any(|f| f.name == "base.ttf"));
        let reimport = service
            .verify_reimport(&script, &c, &fenv.default_family)
            .expect("reimport");
        assert!(reimport.identical);
    }

    #[test]
    fn an_installed_font_is_listed_until_it_is_removed() {
        let _guard = env().fc_lock.lock().expect("lock");
        let service = LibassFontService::new();
        #[cfg(not(windows))]
        {
            let target = env().refresh_dir.join("installed-probe.ttf");
            let _ = fs::remove_file(&target);
            service.refresh();
            let has_it = || {
                service
                    .picker_faces(&FontServiceEnvironment::default())
                    .iter()
                    .any(|f| f.families.iter().any(|n| n == "HikariProbeRefresh"))
            };
            assert!(!has_it());
            fs::copy(env().refresh_source.join("refresh.ttf"), &target).expect("copy");
            bump_dir_mtime(&env().refresh_dir);
            service.refresh();
            assert!(has_it());
            fs::remove_file(&target).expect("remove");
            bump_dir_mtime(&env().refresh_dir);
            service.refresh();
            assert!(!has_it());
        }
        #[cfg(windows)]
        {
            let faces = service.picker_faces(&FontServiceEnvironment::default());
            assert!(
                faces
                    .iter()
                    .any(|f| f.families.iter().any(|n| n == "Arial"))
            );
        }
    }

    #[test]
    fn a_folder_font_wins_over_an_installed_font_of_the_same_family() {
        let _guard = env().fc_lock.lock().expect("lock");
        let script = build_script(&["A,HikariProbeCollision,0,0"], &["A,Same family"]);
        let service = LibassFontService::new();
        let mut fenv = FontServiceEnvironment {
            generation: 1,
            system_fonts: !cfg!(windows),
            attachments: if cfg!(windows) {
                vec![FontAttachment {
                    name: "collision-a.ttf".to_owned(),
                    bytes: load_bytes(&fixture("collision-a.ttf")),
                }]
            } else {
                Vec::new()
            },
            ..FontServiceEnvironment::default()
        };
        let system = service.collect(&script, &fenv, None).expect("system");
        assert_eq!(system.fonts.len(), 1);
        assert_eq!(
            system.fonts[0].sha256,
            sha256_of(&fixture("collision-a.ttf"))
        );

        fenv.generation = 2;
        fenv.attachments.clear();
        fenv.external_fonts = vec![FontAttachment {
            name: fixture("collision-b.ttf").to_string_lossy().into_owned(),
            bytes: load_bytes(&fixture("collision-b.ttf")),
        }];
        let folder = service.collect(&script, &fenv, None).expect("folder");
        assert!(folder.complete());
        assert_eq!(folder.fonts.len(), 1);
        assert_eq!(
            folder.fonts[0].sha256,
            sha256_of(&fixture("collision-b.ttf"))
        );
    }

    #[cfg(not(windows))]
    fn bump_dir_mtime(dir: &Path) {
        use std::sync::atomic::AtomicU64;
        use std::time::{Duration, SystemTime};
        static BUMP: AtomicU64 = AtomicU64::new(1);
        let secs = BUMP.fetch_add(1, Ordering::Relaxed) * 2;
        let _ = fs::File::open(dir)
            .and_then(|f| f.set_modified(SystemTime::now() + Duration::from_secs(secs)));
    }

    #[cfg(not(windows))]
    mod linux_fontconfig_tests {
        use super::*;
        use hikari_font_sys::{
            fontconfig_generic_family_constant, fontconfig_test_generic_rule, fontconfig_version,
        };
        use hikari_fonts::listed_family;

        #[test]
        fn the_pinned_fontconfig_reads_the_private_configuration() {
            let _guard = env().fc_lock.lock().expect("lock");
            assert_eq!(fontconfig_version(), 21803);
            let file = std::env::var("FONTCONFIG_FILE").expect("FONTCONFIG_FILE set");
            assert!(file.contains("font-fixtures.conf"));
        }

        #[test]
        fn a_hosts_generic_family_rules_apply() {
            let _guard = env().fc_lock.lock().expect("lock");
            for generic in [
                "sans-serif",
                "serif",
                "monospace",
                "emoji",
                "math",
                "system-ui",
            ] {
                assert!(
                    fontconfig_generic_family_constant(generic).is_some(),
                    "missing constant {generic}"
                );
            }
            let rule = "<fontconfig><match target=\"pattern\">\
<test qual=\"first\" name=\"genericfamily\" compare=\"eq\"><const>monospace</const></test>\
<edit name=\"family\" mode=\"append\"><string>Probe</string></edit>\
</match></fontconfig>";
            assert_eq!(
                fontconfig_test_generic_rule(rule, "monospace").as_deref(),
                Some("Probe")
            );
        }

        #[test]
        fn the_provider_names_the_file_it_selected() {
            let _guard = env().fc_lock.lock().expect("lock");
            let r = resolve_ok(
                &FontServiceEnvironment::default(),
                &[req("HikariProbeBase", false, false, "A")],
            );
            assert_eq!(r.provider, "fontconfig");
            assert_eq!(
                face_at(&r, 0, 0).path,
                fixture("base.ttf").to_string_lossy()
            );
            assert_eq!(face_at(&r, 0, 0).sha256, sha256_of(&fixture("base.ttf")));
            assert!(!face_at(&r, 0, 0).embedded);
            assert!(r.complete());
        }

        #[test]
        fn text_is_measured_in_the_width_of_a_family_that_is_drawn() {
            let _guard = env().fc_lock.lock().expect("lock");
            let family = "HikariProbeWidths";
            let drawn = resolve_ok(
                &FontServiceEnvironment::default(),
                &[req(family, false, false, "hoshino")],
            );
            assert_eq!(
                face_at(&drawn, 0, 0).path,
                fixture("width-5.ttf").to_string_lossy()
            );
            let style = TextMeasureStyle {
                font_family: family.to_owned(),
                font_size: 40.0,
                ..TextMeasureStyle::default()
            };
            let port = LibassFontService::new().text_measure_port();
            let widths = ["ho", "shi", "no"].map(|text| port.measure(&style, text).unwrap().width);
            assert_eq!(widths, [40.0, 60.0, 40.0]);
        }

        #[test]
        fn glyph_fallback_comes_from_the_provider() {
            let _guard = env().fc_lock.lock().expect("lock");
            let r = resolve_ok(
                &FontServiceEnvironment::default(),
                &[req("HikariProbeBase", false, false, "A中")],
            );
            assert_eq!(r.requests[0].faces.len(), 2);
            assert_eq!(face_at(&r, 0, 1).stage, SelectionStage::Fallback);
            assert_eq!(
                face_at(&r, 0, 1).path,
                fixture("fallback.ttf").to_string_lossy()
            );
            assert!(!r.complete());
        }

        #[test]
        fn typographic_families_resolve_through_fontconfig() {
            let _guard = env().fc_lock.lock().expect("lock");
            let r = resolve_ok(
                &FontServiceEnvironment::default(),
                &[
                    req("HikariProbeModern", false, false, "A"),
                    req("HikariProbeCollectionB", false, false, "A"),
                ],
            );
            assert_eq!(
                face_at(&r, 0, 0).path,
                fixture("legacy.ttf").to_string_lossy()
            );
            assert_eq!(face_at(&r, 0, 0).name_match, NameMatch::TypographicFamily);
            assert_eq!(
                face_at(&r, 1, 0).path,
                fixture("collection.ttc").to_string_lossy()
            );
            assert_eq!(face_at(&r, 1, 0).face_index, 1);
        }

        #[test]
        fn named_instances_carry_their_index_and_coordinates() {
            let _guard = env().fc_lock.lock().expect("lock");
            let r = resolve_ok(
                &FontServiceEnvironment::default(),
                &[
                    req("HikariProbeVar", true, false, "A"),
                    req("HikariProbeVar", false, false, "A"),
                ],
            );
            let bold = face_at(&r, 0, 0);
            let regular = face_at(&r, 1, 0);
            assert_eq!(bold.path, fixture("variable.ttf").to_string_lossy());
            assert_eq!(bold.sha256, regular.sha256);
            assert_eq!(bold.face_index >> 16, 2);
            assert_eq!(regular.face_index >> 16, 1);
            assert_eq!(bold.coords, vec![100.0, 700.0]);
            assert_eq!(regular.coords, vec![100.0, 400.0]);
            assert_eq!(bold.postscript_name, "HikariProbeVar-Bold");
        }

        #[test]
        fn system_faces_are_the_providers_view() {
            let _guard = env().fc_lock.lock().expect("lock");
            let service = LibassFontService::new();
            let faces = service.system_faces();
            let find = |family: &str, index: i32| {
                faces
                    .iter()
                    .find(|f| f.families.iter().any(|n| n == family) && f.index == index)
            };
            let b = find("HikariProbeCollectionB", 1).expect("collection B");
            assert_eq!(b.path, fixture("collection.ttc").to_string_lossy());
            let inst = find("HikariProbeVar", 2 << 16).expect("variable bold instance");
            assert_eq!(inst.weight, 700);
            assert!(find("HikariProbeModern", 0).is_some());
        }

        #[test]
        fn provider_fallback_is_reported_and_does_not_replay() {
            let _guard = env().fc_lock.lock().expect("lock");
            let script = build_script(&["A,HikariProbeBase,0,0"], &["A,Latin only", "A,With 中"]);
            let service = LibassFontService::new();
            let c = service
                .collect(&script, &FontServiceEnvironment::default(), None)
                .expect("collect");
            assert_eq!(c.provider, "fontconfig");
            assert_eq!(c.fallback_glyphs, vec![0x4e2d]);
            assert!(!c.complete());
            let fb = c
                .fonts
                .iter()
                .find(|f| f.name == "fallback.ttf")
                .expect("fallback");
            assert_eq!(fb.path, fixture("fallback.ttf").to_string_lossy());
            assert_eq!(fb.roles, vec!["fallback U+4E2D"]);
            let reimport = service.verify_reimport(&script, &c, "").expect("reimport");
            assert!(!reimport.identical);
            assert_eq!(reimport.differing_frames, vec![1]);
        }

        #[test]
        fn installing_a_font_is_seen_by_the_next_generation() {
            let _guard = env().fc_lock.lock().expect("lock");
            let target = env().refresh_dir.join("gen-refresh.ttf");
            let _ = fs::remove_file(&target);
            bump_dir_mtime(&env().refresh_dir);
            let script = build_script(&["A,HikariProbeRefresh,0,0"], &["A,Refresh"]);
            let service = LibassFontService::new();
            let mut fenv = FontServiceEnvironment {
                generation: 1,
                ..FontServiceEnvironment::default()
            };
            let before = service.collect(&script, &fenv, None).expect("before");
            assert!(
                before
                    .substituted_families
                    .iter()
                    .any(|n| n == "HikariProbeRefresh")
                    || before
                        .missing_families
                        .iter()
                        .any(|n| n == "HikariProbeRefresh")
            );
            assert!(!before.complete());

            fs::copy(env().refresh_source.join("refresh.ttf"), &target).expect("copy");
            bump_dir_mtime(&env().refresh_dir);
            fenv.generation = 2;
            let after = service.collect(&script, &fenv, None).expect("after");
            let _ = fs::remove_file(&target);
            bump_dir_mtime(&env().refresh_dir);

            assert!(after.complete());
            assert_eq!(after.fonts.len(), 1);
            assert_eq!(after.fonts[0].path, target.to_string_lossy());
            assert_eq!(after.generation, 2);
        }

        #[test]
        fn installed_faces_cover_what_their_charset_holds() {
            let _guard = env().fc_lock.lock().expect("lock");
            let service = LibassFontService::new();
            let fenv = FontServiceEnvironment::default();
            let faces = service.picker_faces(&fenv);
            let mut chosen = Vec::new();
            for name in ["base.ttf", "fallback.ttf"] {
                let want = fixture(name).to_string_lossy().into_owned();
                for f in &faces {
                    if f.path == want {
                        chosen.push(f.clone());
                    }
                }
            }
            assert_eq!(chosen.len(), 2);
            assert_eq!(listed_family(&chosen[0]), "HikariProbeBase");
            assert_eq!(listed_family(&chosen[1]), "HikariProbeFallback");
            assert_eq!(
                service.faces_cover(&chosen, &fenv, &['A']),
                vec![true, false]
            );
            assert_eq!(
                service.faces_cover(&chosen, &fenv, &['中']),
                vec![false, true]
            );
            let dirs = service.font_directories();
            assert!(
                dirs.iter()
                    .any(|d| d == &env().fixtures_dir.to_string_lossy())
            );
            assert!(
                dirs.iter()
                    .any(|d| d == &env().refresh_dir.to_string_lossy())
            );
        }

        #[test]
        fn refresh_reads_the_installed_fonts_again() {
            let _guard = env().fc_lock.lock().expect("lock");
            let installed = env().refresh_dir.join("picker-refresh.ttf");
            let _ = fs::remove_file(&installed);
            bump_dir_mtime(&env().refresh_dir);
            let service = LibassFontService::new();
            service.refresh();
            let listed = || {
                let want = installed.to_string_lossy();
                service
                    .picker_faces(&FontServiceEnvironment::default())
                    .iter()
                    .any(|f| f.path == want)
            };
            assert!(!listed());
            fs::copy(env().refresh_source.join("refresh.ttf"), &installed).expect("copy");
            bump_dir_mtime(&env().refresh_dir);
            assert!(!listed());
            service.refresh();
            assert!(listed());
            let _ = fs::remove_file(&installed);
            bump_dir_mtime(&env().refresh_dir);
            service.refresh();
            assert!(!listed());
        }

        #[test]
        fn outlines_use_fallback_fonts_and_named_styles_of_variable_fonts() {
            use hikari_seams::{GlyphOutlinePort, GlyphStyle};

            let _guard = env().fc_lock.lock().expect("lock");
            let service = LibassFontService::new();
            let outlines = service.glyph_outline_port();
            let width = |family: &str, bold, text: &str| {
                let style = GlyphStyle {
                    family: family.to_owned(),
                    bold,
                    ..GlyphStyle::default()
                };
                outlines.outline(&style, text).expect("outline").width
            };
            let together = width("HikariProbeBase", false, "A中ع");
            let apart =
                width("HikariProbeBase", false, "A") + width("HikariProbeFallback", false, "中ع");
            assert!((together - apart).abs() < 0.01, "{together} {apart}");
            assert_ne!(together, width("HikariProbeBase", false, "AAA"));

            let bold = TextMeasureStyle {
                font_family: "HikariProbeVar".to_owned(),
                font_size: 40.0,
                bold: true,
                ..TextMeasureStyle::default()
            };
            let query = FontQuery {
                family: bold.font_family.clone(),
                weight: 700,
                italic: false,
            };
            let named = FontResolver::resolve(&service, &query).expect("bold style");
            assert!(named.face_index > 0xFFFF, "{}", named.face_index);
            let bytes = fs::read(fixture("variable.ttf")).expect("font");
            let measured = service.text_measure_port().measure(&bold, "AB");
            assert_eq!(measured, measure_face_extents(&bytes, 0, &bold, "AB"));
            assert_eq!(
                width("HikariProbeVar", true, "AB"),
                width("HikariProbeVar", false, "AB")
            );
        }

        #[test]
        fn a_font_installed_after_a_conversion_is_used_once_fonts_change() {
            use hikari_seams::{GlyphOutlinePort, GlyphStyle};

            let _guard = env().fc_lock.lock().expect("lock");
            let installed = env().refresh_dir.join("outline-refresh.ttf");
            let _ = fs::remove_file(&installed);
            bump_dir_mtime(&env().refresh_dir);
            let service = LibassFontService::new();
            service.refresh();

            let style = GlyphStyle {
                family: "HikariProbeRefresh".to_owned(),
                size: 40.0,
                ..GlyphStyle::default()
            };
            let outlines = service.glyph_outline_port();
            let before = outlines.outline(&style, "A").expect("substitute outline");

            fs::copy(env().refresh_source.join("refresh.ttf"), &installed).expect("copy");
            bump_dir_mtime(&env().refresh_dir);
            service.refresh();

            let fresh = service.glyph_outline_port();
            let wanted = fresh.outline(&style, "A").expect("fresh installed outline");
            let after = outlines
                .outline(&style, "A")
                .expect("refreshed installed outline");

            let _ = fs::remove_file(&installed);
            bump_dir_mtime(&env().refresh_dir);
            service.refresh();

            assert_ne!(
                wanted.drawing, before.drawing,
                "substitute and newly installed font should draw differently"
            );
            assert_eq!(after.drawing, wanted.drawing);
            assert_eq!(after.width, wanted.width);
        }
    }

    #[cfg(windows)]
    mod windows_dwrite_tests {
        use super::*;

        #[test]
        fn stream_bytes_are_the_installed_file() {
            let service = LibassFontService::new();
            let faces = service.system_faces();
            assert!(!faces.is_empty());
            let paths_of = |family: &str, weight: i32| -> Vec<String> {
                let mut paths = Vec::new();
                for f in &faces {
                    if !f.italic
                        && f.weight == weight
                        && !f.path.is_empty()
                        && f.families.iter().any(|n| n == family)
                        && !paths.contains(&f.path)
                    {
                        paths.push(f.path.clone());
                    }
                }
                paths
            };
            let regulars = paths_of("Arial", 400);
            let bolds = paths_of("Arial", 700);
            assert!(!regulars.is_empty());
            let r = resolve_ok(
                &FontServiceEnvironment::default(),
                &[
                    req("Arial", false, false, "A"),
                    req("Arial", true, false, "A"),
                ],
            );
            assert!(r.provider.starts_with("directwrite"));
            assert_eq!(face_at(&r, 0, 0).stage, SelectionStage::Requested);
            assert!(face_at(&r, 0, 0).path.is_empty());
            assert!(
                regulars
                    .iter()
                    .any(|p| sha256_of(Path::new(p)) == face_at(&r, 0, 0).sha256)
            );
            if !bolds.is_empty() {
                assert!(
                    bolds
                        .iter()
                        .any(|p| sha256_of(Path::new(p)) == face_at(&r, 1, 0).sha256)
                );
                assert!(!face_at(&r, 1, 0).emboldened);
            }
        }

        #[test]
        fn script_coverage_is_reported_not_assumed() {
            let r = resolve_ok(
                &FontServiceEnvironment::default(),
                &[
                    req("Arial", false, false, "A中"),
                    req("Arial", false, false, "Aع"),
                    req("Arial", false, false, "Aक"),
                ],
            );
            for (i, request) in r.requests.iter().enumerate() {
                if request.faces.len() > 1 {
                    let fb = face_at(&r, i, 1);
                    assert_eq!(fb.stage, SelectionStage::Fallback);
                    assert!(!fb.sha256.is_empty());
                    assert!(!request.captured());
                } else if !request.missing_glyphs.is_empty() {
                    assert!(!request.captured());
                } else {
                    assert!(request.captured());
                }
            }
        }

        #[test]
        fn system_and_user_fonts_are_listed_by_their_gdi_family_names() {
            let service = LibassFontService::new();
            let faces = service.picker_faces(&FontServiceEnvironment::default());
            let arial = faces
                .iter()
                .find(|f| f.listed_family == "Arial")
                .expect("Arial listed by GDI family name");
            assert!(!arial.path.is_empty());
            let dirs = service.font_directories();
            assert!(!dirs.is_empty());
        }
    }

    fn folder_fonts_for_collector() -> Vec<FontAttachment> {
        if cfg!(windows) {
            [
                "base.ttf",
                "base-bold.ttf",
                "weighted.ttf",
                "legacy.ttf",
                "collection.ttc",
            ]
            .into_iter()
            .map(|name| FontAttachment {
                name: fixture(name).to_string_lossy().into_owned(),
                bytes: load_bytes(&fixture(name)),
            })
            .collect()
        } else {
            Vec::new()
        }
    }

    struct CancelAfterFirstPut<'a, O: CollectorOutput> {
        inner: &'a mut O,
        cancel: &'a AtomicBool,
    }

    impl<O: CollectorOutput> CollectorOutput for CancelAfterFirstPut<'_, O> {
        fn open(&mut self) -> bool {
            self.inner.open()
        }
        fn folder_failed(&self) -> bool {
            self.inner.folder_failed()
        }
        fn put(&mut self, name: &str, bytes: &[u8]) -> bool {
            let ok = self.inner.put(name, bytes);
            self.cancel.store(true, Ordering::Relaxed);
            ok
        }
        fn link(&mut self, name: &str, target: &str) -> bool {
            self.inner.link(name, target)
        }
        fn label(&mut self, utf8_text: &str) -> bool {
            self.inner.label(utf8_text)
        }
        fn unlabel(&mut self) -> bool {
            self.inner.unlabel()
        }
        fn commit(&mut self) -> bool {
            self.inner.commit()
        }
        fn discard(&mut self) {
            self.inner.discard();
        }
    }

    #[test]
    fn zip_holds_the_selected_bytes_and_reimports_identically() {
        let _guard = env().fc_lock.lock().expect("lock");
        let doc = OwnedDoc::new(
            0,
            &[
                "A,HikariProbeBase,0,0",
                "B,HikariProbeCollectionB,0,0",
                "W,HikariProbeWeighted,1,0",
            ],
            &[
                "A,Plain",
                "B,From the collection",
                "A,{\\fnHikariProbeLegacy}Inline family",
                "W,Bold",
            ],
        );
        let service = LibassFontService::new();
        let mut collector = FontCollector::new(&service, None);
        let review = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::Zip,
                None,
                folder_fonts_for_collector(),
                None,
            )
            .expect("prepare");
        assert!(review.retrieved_fonts > 0);
        assert!(
            review.complete(),
            "{}",
            FontCollector::label_text(&review, None)
        );
        let names: Vec<&str> = review.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["base.ttf", "collection.ttc", "legacy.ttf", "base-bold.ttf"]
        );
        assert_eq!(review.reimports.len(), 1);
        assert!(review.reimports[0].identical);
        assert_eq!(review.reimports[0].frames, 4);

        let archive = env().root.join("zip-reimport/nested/fonts.zip");
        let mut out = ZipCollectorOutput::new(&archive);
        let result = collector.apply(&review, &mut out, false, None);
        assert!(result.complete);
        assert!(result.written);
        assert!(!result.labelled);
        assert_eq!(result.found_count, 4);

        let entries = unzip(&fs::read(&archive).expect("read zip"));
        assert_eq!(entries.len(), 4);
        let mut col = FontCollection {
            frame_hashes: service
                .collect(
                    &doc.script,
                    &FontServiceEnvironment {
                        external_fonts: folder_fonts_for_collector(),
                        ..FontServiceEnvironment::default()
                    },
                    None,
                )
                .expect("collect")
                .frame_hashes,
            ..FontCollection::default()
        };
        for (name, bytes) in &entries {
            assert_eq!(sha256_hex(bytes), sha256_of(&fixture(name)));
            col.fonts.push(hikari_fonts::CollectedFont {
                sha256: sha256_hex(bytes),
                bytes: Some(Arc::from(bytes.as_slice())),
                name: name.clone(),
                ..hikari_fonts::CollectedFont::default()
            });
        }
        assert!(
            service
                .verify_reimport(&doc.script, &col, "")
                .expect("reimport")
                .identical
        );
    }

    #[test]
    fn folder_fonts_are_collected_before_the_systems() {
        let _guard = env().fc_lock.lock().expect("lock");
        let path = repo_root().join("tests/fixtures/attachments/HikariAttachedTest.ttf");
        let bytes = fs::read(&path).expect("read attached fixture");
        let doc = OwnedDoc::new(0, &["A,HikariAttachedTest,0,0"], &["A,Abc"]);
        let service = LibassFontService::new();
        let mut collector = FontCollector::new(&service, None);
        let alone = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::Check,
                None,
                Vec::new(),
                None,
            )
            .expect("alone");
        assert!(alone.not_found.contains_key("HikariAttachedTest"));

        let review = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::CopyToFolder,
                None,
                vec![FontAttachment {
                    name: path.to_string_lossy().into_owned(),
                    bytes: Arc::from(bytes.as_slice()),
                }],
                None,
            )
            .expect("with folder");
        assert!(review.found.contains_key("HikariAttachedTest"));
        assert_eq!(review.not_found_count, 0);
        let collected = review
            .files
            .iter()
            .find(|f| f.name == "HikariAttachedTest.ttf")
            .expect("collected");
        assert_eq!(collected.sha256, sha256_hex(&bytes));
        assert_eq!(collected.bytes.as_ref().map(|b| b.len()), Some(bytes.len()));
    }

    #[test]
    fn a_family_with_a_comma_is_asked_for_whole() {
        let _guard = env().fc_lock.lock().expect("lock");
        let doc = OwnedDoc::new(
            0,
            &["A,HikariProbeBase,0,0"],
            &["A,Plain", "A,{\\fnHikariProbeBase,Bold}Comma"],
        );
        let service = LibassFontService::new();
        let mut collector = FontCollector::new(&service, None);
        let review = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::Check,
                None,
                folder_fonts_for_collector(),
                None,
            )
            .expect("prepare");
        assert!(review.found.contains_key("HikariProbeBase"));
        assert!(review.not_found.contains_key("HikariProbeBase,Bold"));
        assert!(!review.found.contains_key("HikariProbeBase,Bold"));
        assert_eq!(review.not_found_count, 1);
        assert!(!review.complete());
    }

    #[test]
    fn both_meanings_of_the_font_count() {
        let _guard = env().fc_lock.lock().expect("lock");
        let doc = OwnedDoc::new(
            0,
            &["W,HikariProbeWeighted,0,0", "A,HikariProbeBase,0,0"],
            &["W,Regular", "W,{\\b1}Bold", "A,Base"],
        );
        let service = LibassFontService::new();
        let mut collector = FontCollector::new(&service, None);
        let check = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::Check,
                None,
                folder_fonts_for_collector(),
                None,
            )
            .expect("check");
        assert_eq!(collector.result(&check).found_count, 2);
        assert!(check.complete());

        let copy = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::CopyToFolder,
                None,
                folder_fonts_for_collector(),
                None,
            )
            .expect("copy");
        let folder = env().root.join("both-meanings");
        let _ = fs::remove_dir_all(&folder);
        let mut out = FolderCollectorOutput::new(&folder);
        let res = collector.apply(&copy, &mut out, false, None);
        assert_eq!(res.found_count, 3);
        assert!(res.complete);
    }

    #[test]
    fn partial_output_only_after_acknowledgment_and_labelled() {
        let _guard = env().fc_lock.lock().expect("lock");
        let doc = OwnedDoc::new(
            0,
            &["A,HikariProbeBase,0,0", "N,NoSuchFamily,0,0"],
            &["A,With 中", "N,Missing"],
        );
        let service = LibassFontService::new();
        let mut collector = FontCollector::new(&service, None);
        let review = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::CopyToFolder,
                None,
                folder_fonts_for_collector(),
                None,
            )
            .expect("prepare");
        assert!(!review.complete());

        let folder = env().root.join("partial-out");
        let _ = fs::remove_dir_all(&folder);
        let mut out = FolderCollectorOutput::new(&folder);
        let refused = collector.apply(&review, &mut out, false, None);
        assert!(refused.refused);
        assert!(!folder.exists());

        let ack = collector.apply(&review, &mut out, true, None);
        assert!(ack.labelled);
        let label = fs::read_to_string(folder.join(INCOMPLETE_LABEL)).expect("label");
        assert!(label.contains("INCOMPLETE"));
        assert!(label.contains("NoSuchFamily"));
        assert!(label.contains("U+4E2D"));

        let archive = env().root.join("partial-out.zip");
        let _ = fs::remove_file(&archive);
        let zip_review = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::Zip,
                None,
                folder_fonts_for_collector(),
                None,
            )
            .expect("zip prepare");
        let mut zip_out = ZipCollectorOutput::new(&archive);
        let zipped = collector.apply(&zip_review, &mut zip_out, true, None);
        assert!(zipped.labelled);
        let entries = unzip(&fs::read(&archive).expect("read zip"));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].0, "base.ttf");
        assert_eq!(entries[1].0, INCOMPLETE_LABEL);
        assert!(String::from_utf8_lossy(&entries[1].1).contains("U+4E2D"));
    }

    #[test]
    fn cancellation_mid_write_leaves_nothing_unlabelled() {
        let _guard = env().fc_lock.lock().expect("lock");
        let doc = OwnedDoc::new(
            0,
            &["W,HikariProbeWeighted,0,0", "A,HikariProbeBase,0,0"],
            &["W,Regular", "W,{\\b1}Bold", "A,Base"],
        );
        let service = LibassFontService::new();
        let mut collector = FontCollector::new(&service, None);
        let folder_review = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::CopyToFolder,
                None,
                folder_fonts_for_collector(),
                None,
            )
            .expect("prepare");
        assert!(folder_review.complete());
        assert_eq!(folder_review.files.len(), 3);

        let folder = env().root.join("cancel-mid-copy");
        let _ = fs::remove_dir_all(&folder);
        let cancel = AtomicBool::new(false);
        let mut real = FolderCollectorOutput::new(&folder);
        let mut wrapped = CancelAfterFirstPut {
            inner: &mut real,
            cancel: &cancel,
        };
        let r = collector.apply(&folder_review, &mut wrapped, false, Some(&cancel));
        assert!(r.cancelled);
        assert!(!r.complete);
        assert!(r.labelled);
        assert_eq!(r.found_count, 1);
        assert!(
            fs::read_to_string(folder.join(INCOMPLETE_LABEL))
                .expect("label")
                .contains("Writing was cancelled.")
        );

        cancel.store(false, Ordering::Relaxed);
        let zip_review = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::Zip,
                None,
                folder_fonts_for_collector(),
                None,
            )
            .expect("zip prepare");
        let archive = env().root.join("cancel-mid-zip/fonts.zip");
        fs::create_dir_all(archive.parent().expect("parent")).expect("mkdir");
        fs::write(&archive, b"previous").expect("write previous");
        let mut real_zip = ZipCollectorOutput::new(&archive);
        let mut wrapped_zip = CancelAfterFirstPut {
            inner: &mut real_zip,
            cancel: &cancel,
        };
        let rz = collector.apply(&zip_review, &mut wrapped_zip, false, Some(&cancel));
        assert!(rz.cancelled);
        assert!(!rz.written);
        assert_eq!(rz.found_count, 1);
        assert_eq!(fs::read(&archive).expect("read prev"), b"previous");
    }

    #[test]
    fn cancellation_leaves_nothing_unlabelled() {
        let _guard = env().fc_lock.lock().expect("lock");
        let doc = OwnedDoc::new(0, &["A,HikariProbeBase,0,0"], &["A,Plain"]);
        let service = LibassFontService::new();
        let mut collector = FontCollector::new(&service, None);
        let zip_review = collector
            .prepare(
                &[doc.as_doc()],
                CollectorAction::Zip,
                None,
                folder_fonts_for_collector(),
                None,
            )
            .expect("prepare");
        assert!(zip_review.complete());

        let archive = env().root.join("cancel-before-zip/fonts.zip");
        fs::create_dir_all(archive.parent().expect("parent")).expect("mkdir");
        fs::write(&archive, b"previous").expect("write previous");
        let cancel = AtomicBool::new(true);
        let mut zip_out = ZipCollectorOutput::new(&archive);
        let r = collector.apply(&zip_review, &mut zip_out, false, Some(&cancel));
        assert!(r.cancelled);
        assert!(!r.written);
        assert_eq!(fs::read(&archive).expect("read prev"), b"previous");
    }
}
