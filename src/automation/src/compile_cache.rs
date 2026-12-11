use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAGIC: &[u8] = b"hikari compile cache 1\n";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompiledSource {
    pub code: String,
    pub lines: Vec<(f64, f64)>,
}

fn fnv1a(a: &[u8], b: &[u8]) -> u64 {
    let mut hash: u64 = 14_695_981_039_346_656_037;
    for part in [a, b"\0".as_slice(), b] {
        for &byte in part {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(1_099_511_628_211);
        }
    }
    hash
}

fn write_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_ne_bytes());
}

fn write_f64(out: &mut Vec<u8>, value: f64) {
    write_u64(out, value.to_bits());
}

fn write_str(out: &mut Vec<u8>, value: &str) {
    write_u64(out, value.len() as u64);
    out.extend_from_slice(value.as_bytes());
}

struct Cursor<'a> {
    data: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn prefix(&mut self, expected: &[u8]) -> bool {
        let Some(rest) = self.data.strip_prefix(expected) else {
            return false;
        };
        self.data = rest;
        true
    }

    fn u64(&mut self) -> Option<u64> {
        let (head, rest) = self.data.split_at_checked(8)?;
        self.data = rest;
        Some(u64::from_ne_bytes(head.try_into().ok()?))
    }

    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_bits(self.u64()?))
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = usize::try_from(self.u64()?).ok()?;
        let (head, rest) = self.data.split_at_checked(len)?;
        self.data = rest;
        Some(head)
    }

    fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct CompileCache {
    dir: PathBuf,
    compiler: String,
}

impl CompileCache {
    pub fn new(dir: impl Into<PathBuf>, compiler: impl Into<String>) -> Self {
        Self {
            dir: dir.into(),
            compiler: compiler.into(),
        }
    }

    pub fn compiler_id(compiler_source: &str) -> String {
        format!(
            "{}-{:016x}",
            compiler_source.len(),
            fnv1a(compiler_source.as_bytes(), b"")
        )
    }

    fn entry_path(&self, file: &str) -> PathBuf {
        self.dir.join(format!(
            "{:016x}.compiled",
            fnv1a(self.compiler.as_bytes(), file.as_bytes())
        ))
    }

    pub fn find(&self, file: &str, source: &str) -> Option<CompiledSource> {
        let data = fs::read(self.entry_path(file)).ok()?;
        let mut cursor = Cursor { data: &data };
        if !cursor.prefix(MAGIC)
            || cursor.bytes()? != self.compiler.as_bytes()
            || cursor.bytes()? != file.as_bytes()
            || cursor.bytes()? != source.as_bytes()
        {
            return None;
        }
        let line_count = usize::try_from(cursor.u64()?).ok()?;
        if line_count > data.len() / 16 {
            return None;
        }
        let mut lines = Vec::with_capacity(line_count);
        for _ in 0..line_count {
            let line = cursor.f64()?;
            let pos = cursor.f64()?;
            lines.push((line, pos));
        }
        let code = String::from_utf8(cursor.bytes()?.to_vec()).ok()?;
        cursor.is_empty().then_some(CompiledSource { code, lines })
    }

    pub fn store(&self, file: &str, source: &str, compiled: &CompiledSource) {
        let mut payload = Vec::with_capacity(
            MAGIC.len()
                + self.compiler.len()
                + file.len()
                + source.len()
                + compiled.code.len()
                + compiled.lines.len() * 16
                + 40,
        );
        payload.extend_from_slice(MAGIC);
        write_str(&mut payload, &self.compiler);
        write_str(&mut payload, file);
        write_str(&mut payload, source);
        write_u64(&mut payload, compiled.lines.len() as u64);
        for &(line, pos) in &compiled.lines {
            write_f64(&mut payload, line);
            write_f64(&mut payload, pos);
        }
        write_str(&mut payload, &compiled.code);

        if fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let target = self.entry_path(file);
        let nonce = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed) ^ u64::from(std::process::id());
        let temporary = PathBuf::from(format!("{}.{:08x}", target.display(), nonce as u32));
        if write_temp(&temporary, &payload).is_err() || fs::rename(&temporary, &target).is_err() {
            let _ = fs::remove_file(&temporary);
        }
    }
}

fn write_temp(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(data)?;
    file.flush()
}
