use std::collections::BTreeMap;

// Synthetic TrueType/TTC fixture generator (CC0-1.0, ported from qt-final tests/support/fonts/font_fixture.cpp).
#[derive(Clone, Debug)]
pub struct FontSpec {
    pub family: String,
    pub postscript: String,
    pub typographic: String,
    pub width: i32,
    pub chars: Vec<u32>,
    pub weight: u16,
    pub width_class: u16,
    pub subfamily: String,
    pub variable: bool,
}

impl FontSpec {
    pub fn simple(family: &str, postscript: &str, width: i32) -> Self {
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

fn put32(buf: &mut [u8], at: usize, v: u32) {
    buf[at..at + 4].copy_from_slice(&v.to_be_bytes());
}

fn get32(buf: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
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

pub fn build_ttf(spec: &FontSpec) -> Vec<u8> {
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
        let axis_count = 2;
        let instance_count = 2;
        let mut fvar = Writer::default();
        fvar.u16(1)
            .u16(0)
            .u16(16)
            .u16(2)
            .u16(axis_count)
            .u16(20)
            .u16(instance_count)
            .u16(4 + 4 * axis_count + 2);
        fvar.bytes(b"wdth")
            .i32(fixed16(75))
            .i32(fixed16(100))
            .i32(fixed16(125))
            .u16(0)
            .u16(256);
        fvar.bytes(b"wght")
            .i32(fixed16(100))
            .i32(fixed16(100))
            .i32(fixed16(900))
            .u16(0)
            .u16(257);
        fvar.u16(258)
            .u16(0)
            .i32(fixed16(100))
            .i32(fixed16(400))
            .u16(260);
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
    put32(&mut result, head_offset + 8, adj);
    result
}

pub fn build_ttc(fonts: &[Vec<u8>]) -> Vec<u8> {
    let mut header = Writer::default();
    header.u32(0x74746366).u32(0x10000).u32(fonts.len() as u32);
    let mut result = header.out;
    result.resize(result.len() + 4 * fonts.len(), 0);
    for (i, font) in fonts.iter().enumerate() {
        let start = result.len();
        put32(&mut result, 12 + i * 4, start as u32);
        let mut face = font.clone();
        let n = ((face[4] as usize) << 8) | (face[5] as usize);
        for j in 0..n {
            let at = 12 + j * 16 + 8;
            let orig = get32(&face, at);
            put32(&mut face, at, orig.wrapping_add(start as u32));
        }
        result.extend_from_slice(&face);
        while !result.len().is_multiple_of(4) {
            result.push(0);
        }
    }
    result
}
