#![forbid(unsafe_code)]

//! A payload is a run of fields: `u8`, `i32` and `i64` little-endian, `f64` as the bits of an `i64`, and `str` or
//! `bytes` as a `u32` length followed by that many bytes. Fields carry no tags; both sides know the order.

pub const U8_LEN: usize = 1;
pub const I32_LEN: usize = 4;
pub const I64_LEN: usize = 8;
pub const F64_LEN: usize = 8;
const LENGTH_PREFIX: usize = 4;

/// The bytes a `bytes` or `str` field holding `length` bytes takes.
pub fn bytes_len(length: usize) -> usize {
    LENGTH_PREFIX.saturating_add(length)
}

fn put(slot: &mut [u8], field: &[u8]) -> bool {
    if slot.len() != field.len() {
        return false;
    }
    slot.copy_from_slice(field);
    true
}

/// Each `put_*` writes one field into `slot`, which must be exactly the field's size; otherwise it writes nothing and
/// returns false.
pub fn put_u8(slot: &mut [u8], value: u8) -> bool {
    put(slot, &[value])
}

pub fn put_i32(slot: &mut [u8], value: i32) -> bool {
    put(slot, &value.to_le_bytes())
}

pub fn put_i64(slot: &mut [u8], value: i64) -> bool {
    put(slot, &value.to_le_bytes())
}

pub fn put_f64(slot: &mut [u8], value: f64) -> bool {
    put(slot, &value.to_bits().to_le_bytes())
}

/// The length prefix keeps only the low 32 bits of the length, as `Writer::bytes` does.
pub fn put_bytes(slot: &mut [u8], value: &[u8]) -> bool {
    if slot.len() != bytes_len(value.len()) {
        return false;
    }
    let (prefix, rest) = slot.split_at_mut(LENGTH_PREFIX);
    prefix.copy_from_slice(&(value.len() as u32).to_le_bytes());
    rest.copy_from_slice(value);
    true
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Writer {
    out: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            out: Vec::with_capacity(bytes),
        }
    }

    pub fn u8(&mut self, value: u8) -> &mut Self {
        self.out.push(value);
        self
    }

    pub fn i32(&mut self, value: i32) -> &mut Self {
        self.out.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn i64(&mut self, value: i64) -> &mut Self {
        self.out.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn f64(&mut self, value: f64) -> &mut Self {
        self.out.extend_from_slice(&value.to_bits().to_le_bytes());
        self
    }

    /// The length is written as a `u32`; a field over 4 GiB keeps only the low 32 bits of its length, as the C++
    /// writer did. Frames stop at 64 MiB, so no such payload is ever sent.
    pub fn bytes(&mut self, value: &[u8]) -> &mut Self {
        self.out
            .extend_from_slice(&(value.len() as u32).to_le_bytes());
        self.out.extend_from_slice(value);
        self
    }

    pub fn str(&mut self, value: &[u8]) -> &mut Self {
        self.bytes(value)
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.out
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.out
    }
}

/// Reads fields in order. A short or malformed payload makes `ok()` false, and every later read yields zero or an
/// empty field.
#[derive(Clone, Debug)]
pub struct Reader<'a> {
    input: &'a [u8],
    at: usize,
    ok: bool,
}

impl<'a> Reader<'a> {
    pub fn new(input: &'a [u8]) -> Self {
        Self::resume(input, 0, true)
    }

    /// Carries on where an earlier reader of `input` stopped. A position past the end fails the reader.
    pub fn resume(input: &'a [u8], at: usize, ok: bool) -> Self {
        Self {
            input,
            at,
            ok: ok && at <= input.len(),
        }
    }

    pub fn position(&self) -> usize {
        self.at
    }

    pub fn ok(&self) -> bool {
        self.ok
    }

    pub fn at_end(&self) -> bool {
        self.at == self.input.len()
    }

    fn take<const N: usize>(&mut self) -> [u8; N] {
        self.field(N)
            .and_then(|bytes| bytes.try_into().ok())
            .unwrap_or([0; N])
    }

    fn field(&mut self, length: usize) -> Option<&'a [u8]> {
        let field = self
            .at
            .checked_add(length)
            .filter(|_| self.ok)
            .and_then(|end| self.input.get(self.at..end));
        match field {
            Some(_) => self.at += length,
            None => self.ok = false,
        }
        field
    }

    pub fn u8(&mut self) -> u8 {
        self.take::<1>()[0]
    }

    pub fn i32(&mut self) -> i32 {
        i32::from_le_bytes(self.take())
    }

    pub fn i64(&mut self) -> i64 {
        i64::from_le_bytes(self.take())
    }

    pub fn f64(&mut self) -> f64 {
        f64::from_bits(u64::from_le_bytes(self.take()))
    }

    /// The field where it lies in the payload, without a copy.
    pub fn bytes(&mut self) -> &'a [u8] {
        let length = self.i32() as u32 as usize;
        self.field(length).unwrap_or_default()
    }

    pub fn str(&mut self) -> &'a [u8] {
        self.bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_hex(hex: &str) -> Vec<u8> {
        if hex == "-" {
            return Vec::new();
        }
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("golden hex"))
            .collect()
    }

    fn to_hex(bytes: &[u8]) -> String {
        if bytes.is_empty() {
            return "-".into();
        }
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn list(text: &str) -> Vec<&str> {
        if text == "-" {
            Vec::new()
        } else {
            text.split(',').collect()
        }
    }

    fn write_field(writer: &mut Writer, field: &str) {
        let (kind, value) = field.split_once(':').expect("type:value");
        match kind {
            "u8" => writer.u8(value.parse().expect("u8")),
            "i32" => writer.i32(value.parse().expect("i32")),
            "i64" => writer.i64(value.parse().expect("i64")),
            "f64" => writer.f64(f64::from_bits(
                u64::from_str_radix(value, 16).expect("f64 bits"),
            )),
            "str" => writer.str(&from_hex(value)),
            "bytes" => writer.bytes(&from_hex(value)),
            other => panic!("unknown field type {other}"),
        };
    }

    fn read_field(reader: &mut Reader, kind: &str) -> String {
        match kind {
            "u8" => reader.u8().to_string(),
            "i32" => reader.i32().to_string(),
            "i64" => reader.i64().to_string(),
            "f64" => format!("{:016x}", reader.f64().to_bits()),
            "str" => to_hex(reader.str()),
            "bytes" => to_hex(reader.bytes()),
            other => panic!("unknown field type {other}"),
        }
    }

    #[test]
    fn the_goldens_recorded_from_the_cpp_write_and_read_alike() {
        let (mut writes, mut reads) = (0, 0);
        for line in include_str!("../goldens.txt")
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            let fields: Vec<&str> = line.split(' ').collect();
            match fields[0] {
                "w" => {
                    let mut writer = Writer::new();
                    for field in list(fields[1]) {
                        write_field(&mut writer, field);
                    }
                    assert_eq!(to_hex(writer.as_slice()), fields[2], "{line}");
                    writes += 1;
                }
                "r" => {
                    let payload = from_hex(fields[1]);
                    let mut reader = Reader::new(&payload);
                    let values: Vec<String> = list(fields[2])
                        .into_iter()
                        .map(|kind| read_field(&mut reader, kind))
                        .collect();
                    let values = if values.is_empty() {
                        "-".to_string()
                    } else {
                        values.join(",")
                    };
                    assert_eq!(values, fields[3], "{line}");
                    assert_eq!(u8::from(reader.ok()).to_string(), fields[4], "{line}");
                    assert_eq!(u8::from(reader.at_end()).to_string(), fields[5], "{line}");
                    reads += 1;
                }
                other => panic!("unknown golden line {other}"),
            }
        }
        assert!(
            writes >= 300 && reads >= 300,
            "{writes} writes, {reads} reads"
        );
    }

    #[test]
    fn every_field_reads_back_as_written() {
        let mut writer = Writer::new();
        writer
            .u8(0xfe)
            .i32(-2)
            .i64(i64::MIN)
            .f64(-0.5)
            .str(b"name")
            .bytes(&[])
            .bytes(&[0, 1, 2]);
        let payload = writer.into_vec();
        let mut reader = Reader::new(&payload);
        assert_eq!(reader.u8(), 0xfe);
        assert_eq!(reader.i32(), -2);
        assert_eq!(reader.i64(), i64::MIN);
        assert_eq!(reader.f64(), -0.5);
        assert_eq!(reader.str(), b"name");
        assert_eq!(reader.bytes(), b"");
        assert_eq!(reader.bytes(), &[0, 1, 2]);
        assert!(reader.ok());
        assert!(reader.at_end());
    }

    #[test]
    fn a_short_payload_fails_and_stays_failed() {
        let mut reader = Reader::new(&[1, 2, 3]);
        assert_eq!(reader.i32(), 0);
        assert!(!reader.ok());
        assert_eq!(reader.u8(), 0);
        assert!(!reader.ok());
        assert!(!reader.at_end());
    }

    #[test]
    fn a_length_past_the_end_fails_without_reading() {
        let mut writer = Writer::new();
        writer.i32(10).u8(1).u8(2);
        let payload = writer.into_vec();
        let mut reader = Reader::new(&payload);
        assert_eq!(reader.bytes(), b"");
        assert!(!reader.ok());
    }

    #[test]
    fn a_negative_length_is_a_huge_one() {
        let mut writer = Writer::new();
        writer.i32(-1);
        let payload = writer.into_vec();
        let mut reader = Reader::new(&payload);
        assert_eq!(reader.bytes(), b"");
        assert!(!reader.ok());
    }

    #[test]
    fn a_resumed_reader_carries_on_or_stays_failed() {
        let mut writer = Writer::new();
        writer.i32(5).str(b"abc").u8(7);
        let payload = writer.into_vec();
        let mut first = Reader::new(&payload);
        assert_eq!(first.i32(), 5);
        let mut second = Reader::resume(&payload, first.position(), first.ok());
        assert_eq!(second.str(), b"abc");
        assert_eq!(second.u8(), 7);
        assert!(second.ok() && second.at_end());
        let mut failed = Reader::resume(&payload, 4, false);
        assert_eq!(failed.str(), b"");
        assert_eq!(failed.position(), 4);
        for at in [payload.len() + 1, usize::MAX] {
            let mut past = Reader::resume(&payload, at, true);
            assert!(!past.ok());
            assert_eq!(past.u8(), 0);
            assert_eq!(past.bytes(), b"");
            assert_eq!(past.position(), at);
        }
    }

    #[test]
    fn a_slot_takes_exactly_its_field() {
        let mut slot = [0xaa; 8];
        assert!(!put_i32(&mut slot, 1));
        assert_eq!(slot, [0xaa; 8]);
        assert!(put_i64(&mut slot, -2));
        assert_eq!(slot, (-2_i64).to_le_bytes());
        let mut field = vec![0; bytes_len(3)];
        assert!(!put_bytes(&mut field[..6], b"abc"));
        assert!(put_bytes(&mut field, b"abc"));
        let mut writer = Writer::new();
        writer.bytes(b"abc");
        assert_eq!(field, writer.into_vec());
        let mut one = [0];
        assert!(put_u8(&mut one, 9) && one == [9]);
        let mut wide = [0; F64_LEN];
        assert!(put_f64(&mut wide, 0.25));
        assert_eq!(wide, 0.25_f64.to_bits().to_le_bytes());
        assert_eq!((U8_LEN, I32_LEN, I64_LEN), (1, 4, 8));
    }

    #[test]
    fn bytes_borrow_the_payload() {
        let mut writer = Writer::new();
        writer.bytes(&[9; 32]);
        let payload = writer.into_vec();
        let mut reader = Reader::new(&payload);
        let field = reader.bytes();
        assert!(std::ptr::eq(field.as_ptr(), payload[4..].as_ptr()));
    }
}
