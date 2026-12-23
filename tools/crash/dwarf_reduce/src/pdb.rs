//! Writes a copy of a PDB with only what symbolic's PDB reader uses for a symcache. Stream numbers, type and id
//! indices, the GUID and the age stay. Fields that reader skips are zero, and symbol records have no padding.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::error::Error;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const MAGIC: &[u8] = b"Microsoft C/C++ MSF 7.00\r\n\x1a\x44\x53\0\0\0";
const NO_SIZE: u32 = u32::MAX;

const PDB_STREAM: usize = 1;
const TPI_STREAM: usize = 2;
const DBI_STREAM: usize = 3;
const IPI_STREAM: usize = 4;
const NO_STREAM: u16 = 0xffff;
const NAMED_STREAMS: &[&[u8]] = &[b"/names", b"srcsrv"];

const DBI_HEADER_SIZE: usize = 64;
const SECTION_HEADERS: usize = 5;
const OMAPS_AND_ORIGINAL_SECTION_HEADERS: &[usize] = &[3, 4, 10];
const SECTION_HEADER_SIZE: usize = 40;
const EXECUTABLE: u32 = 0x2000_0020;
const MODULE_INFO_SIZE: usize = 64;

const SYMBOLS_SIGNATURE: u32 = 4;
const S_END: u16 = 0x0006;
const S_ALIGN: u16 = 0x0402;
const S_PUB32_ST: u16 = 0x1009;
const S_PUB32: u16 = 0x110e;
const S_LPROC32: u16 = 0x110f;
const S_GPROC32: u16 = 0x1110;
const S_LPROC32_ID: u16 = 0x1146;
const S_GPROC32_ID: u16 = 0x1147;
const S_INLINESITE: u16 = 0x114d;
const S_INLINESITE_END: u16 = 0x114e;
const S_PROC_ID_END: u16 = 0x114f;
const S_LPROC32_DPC: u16 = 0x1155;
const S_LPROC32_DPC_ID: u16 = 0x1156;
const S_INLINESITE2: u16 = 0x115d;
const OTHER_SCOPES: &[u16] = &[
    0x0104, 0x0105, 0x0106, 0x0107, 0x0108, 0x0206, 0x0207, 0x0208, 0x100a, 0x100b, 0x1010, 0x1011,
    0x1015, 0x1016, 0x101a, 0x101b, 0x1102, 0x1103, 0x1104, 0x1114, 0x1115, 0x1118, 0x1119, 0x112a,
    0x112b, 0x1132, 0x1149, 0x114b,
];

const DEBUG_S_LINES: u32 = 0xf2;
const DEBUG_S_FILECHKSMS: u32 = 0xf4;
const DEBUG_S_INLINEELINES: u32 = 0xf6;
const DEBUG_S_CROSSSCOPEIMPORTS: u32 = 0xf7;
const DEBUG_S_CROSSSCOPEEXPORTS: u32 = 0xf8;
const DEBUG_S_IGNORE: u32 = 0x8000_0000;
const LINES_HAVE_COLUMNS: u16 = 1;

const LF_FIELDLIST: u16 = 0x1203;
const LF_METHODLIST: u16 = 0x1206;
const LF_BUILDINFO: u16 = 0x1603;
const LF_UDT_SRC_LINE: u16 = 0x1606;
const LF_UDT_MOD_SRC_LINE: u16 = 0x1607;

struct Reader<'a> {
    rest: &'a [u8],
    what: &'static str,
}

impl<'a> Reader<'a> {
    fn new(rest: &'a [u8], what: &'static str) -> Self {
        Self { rest, what }
    }

    fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self
            .rest
            .split_at_checked(size)
            .ok_or_else(|| format!("{} ends early", self.what))?;
        self.rest = rest;
        Ok(taken)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into()?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }

    fn u32s(&mut self, count: usize) -> Result<Vec<u32>> {
        (0..count).map(|_| self.u32()).collect()
    }

    fn name(&mut self) -> Result<&'a [u8]> {
        let end = self.rest.iter().position(|&byte| byte == 0);
        let end = end.ok_or_else(|| format!("{} has an unfinished name", self.what))?;
        self.take(end + 1)
    }

    fn record(&mut self) -> Result<Option<(u16, &'a [u8])>> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        let size = usize::from(self.u16()?);
        let mut record = Reader::new(self.take(size)?, self.what);
        Ok(Some((record.u16()?, record.rest)))
    }
}

fn put_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_record(out: &mut Vec<u8>, kind: u16, parts: &[&[u8]]) -> Result<()> {
    let size = 2 + parts.iter().map(|part| part.len()).sum::<usize>();
    put_u16(out, u16::try_from(size)?);
    put_u16(out, kind);
    parts.iter().for_each(|part| out.extend_from_slice(part));
    Ok(())
}

fn put_subsection(out: &mut Vec<u8>, kind: u32, data: &[u8]) -> Result<()> {
    put_u32(out, kind);
    put_u32(out, u32::try_from(data.len())?);
    out.extend_from_slice(data);
    Ok(())
}

struct Msf<'a> {
    data: &'a [u8],
    block_size: usize,
    streams: Vec<(usize, Vec<u32>)>,
}

impl<'a> Msf<'a> {
    fn parse(data: &'a [u8]) -> Result<Self> {
        let mut header = Reader::new(data, "the superblock");
        if header.take(MAGIC.len())? != MAGIC {
            return Err("not an MSF 7.00 PDB".into());
        }
        let block_size = header.u32()? as usize;
        if !block_size.is_power_of_two() || !(512..=65536).contains(&block_size) {
            return Err(format!("a block size of {block_size}").into());
        }
        let (_free_map, _blocks) = (header.u32()?, header.u32()?);
        let directory_size = header.u32()? as usize;
        header.u32()?;
        let directory_blocks = directory_size.div_ceil(block_size);
        let map_blocks = header.u32s((directory_blocks * 4).div_ceil(block_size))?;
        let mut msf = Self {
            data,
            block_size,
            streams: Vec::new(),
        };
        let map = msf.read(directory_blocks * 4, &map_blocks)?;
        let blocks = Reader::new(&map, "the directory's block map").u32s(directory_blocks)?;
        let directory = msf.read(directory_size, &blocks)?;
        let mut directory = Reader::new(&directory, "the stream directory");
        let count = directory.u32()? as usize;
        for size in directory.u32s(count)? {
            let size = if size == NO_SIZE { 0 } else { size as usize };
            msf.streams
                .push((size, directory.u32s(size.div_ceil(block_size))?));
        }
        Ok(msf)
    }

    fn read(&self, size: usize, blocks: &[u32]) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        for &block in blocks {
            let start = block as usize * self.block_size;
            let wanted = self.block_size.min(size - out.len());
            let bytes = self.data.get(start..start + wanted);
            out.extend_from_slice(bytes.ok_or("a block is outside the file")?);
        }
        Ok(out)
    }

    fn stream(&self, index: usize) -> Result<Vec<u8>> {
        let (size, blocks) = self
            .streams
            .get(index)
            .ok_or_else(|| format!("there is no stream {index}"))?;
        self.read(*size, blocks)
    }
}

struct MsfWriter {
    out: Vec<u8>,
    block_size: usize,
    streams: Vec<(usize, Vec<u32>)>,
}

impl MsfWriter {
    fn new(block_size: usize, stream_count: usize) -> Self {
        Self {
            out: vec![0; 3 * block_size],
            block_size,
            streams: vec![(0, Vec::new()); stream_count],
        }
    }

    fn set(&mut self, stream: usize, data: &[u8]) -> Result<()> {
        let blocks = self.put(data)?;
        let written = self.streams.get_mut(stream).ok_or("no such stream")?;
        if !written.1.is_empty() {
            return Err(format!("stream {stream} has two uses").into());
        }
        *written = (data.len(), blocks);
        Ok(())
    }

    fn put(&mut self, data: &[u8]) -> Result<Vec<u32>> {
        let mut blocks = Vec::new();
        for chunk in data.chunks(self.block_size) {
            while matches!((self.out.len() / self.block_size) % self.block_size, 1 | 2) {
                self.out.resize(self.out.len() + self.block_size, 0);
            }
            blocks.push(u32::try_from(self.out.len() / self.block_size)?);
            self.out.extend_from_slice(chunk);
            self.out
                .resize(self.out.len().next_multiple_of(self.block_size), 0);
        }
        Ok(blocks)
    }

    fn finish(mut self) -> Result<Vec<u8>> {
        let mut directory = Vec::new();
        put_u32(&mut directory, u32::try_from(self.streams.len())?);
        for (size, _) in &self.streams {
            put_u32(&mut directory, u32::try_from(*size)?);
        }
        let blocks = self.streams.iter().flat_map(|(_, blocks)| blocks);
        blocks.for_each(|&block| put_u32(&mut directory, block));
        let mut map = Vec::new();
        for block in self.put(&directory)? {
            put_u32(&mut map, block);
        }
        let map_blocks = self.put(&map)?;
        let mut superblock = MAGIC.to_vec();
        let blocks = self.out.len() / self.block_size;
        for field in [self.block_size, 1, blocks, directory.len(), 0] {
            put_u32(&mut superblock, u32::try_from(field)?);
        }
        map_blocks
            .iter()
            .for_each(|&block| put_u32(&mut superblock, block));
        if superblock.len() > self.block_size {
            return Err("the stream directory is too big".into());
        }
        self.out[..superblock.len()].copy_from_slice(&superblock);
        Ok(self.out)
    }
}

fn named_streams(info: &[u8]) -> Result<Vec<usize>> {
    let mut reader = Reader::new(info, "the PDB stream");
    reader.take(28)?;
    let size = reader.u32()? as usize;
    let names = reader.take(size)?;
    let count = reader.u32()? as usize;
    reader.u32()?;
    for _present_then_deleted in 0..2 {
        let words = reader.u32()? as usize;
        reader.take(words * 4)?;
    }
    let mut kept = Vec::new();
    for _ in 0..count {
        let (name, stream) = (reader.u32()? as usize, reader.u32()? as usize);
        let name = names.get(name..).ok_or("a stream name is out of range")?;
        let name = Reader::new(name, "a stream name").name()?;
        if NAMED_STREAMS.contains(&&name[..name.len() - 1]) {
            kept.push(stream);
        }
    }
    Ok(kept)
}

fn empty_unused_types(stream: &[u8]) -> Result<Vec<u8>> {
    let mut reader = Reader::new(stream, "a type stream");
    if stream.is_empty() {
        return Ok(Vec::new());
    }
    reader.u32()?;
    let header_size = reader.u32()? as usize;
    if header_size < 56 {
        return Err("a type stream's header is too short".into());
    }
    reader.take(header_size - 8)?;
    let mut out = stream[..header_size].to_vec();
    out[20..24].fill(0xff);
    out[32..56].fill(0);
    while let Some((kind, data)) = reader.record()? {
        let unused = matches!(
            kind,
            LF_FIELDLIST | LF_METHODLIST | LF_BUILDINFO | LF_UDT_SRC_LINE | LF_UDT_MOD_SRC_LINE
        );
        put_record(&mut out, kind, &[if unused { &[] } else { data }])?;
    }
    let records = u32::try_from(out.len() - header_size)?;
    out[16..20].copy_from_slice(&records.to_le_bytes());
    Ok(out)
}

fn executable_sections(headers: &[u8]) -> Result<Vec<bool>> {
    let mut reader = Reader::new(headers, "the section headers");
    let mut executable = Vec::new();
    while !reader.rest.is_empty() {
        let header = reader.take(SECTION_HEADER_SIZE)?;
        let flags = Reader::new(&header[36..], "a section header").u32()?;
        executable.push(flags & EXECUTABLE != 0);
    }
    Ok(executable)
}

fn reduce_global_symbols(stream: &[u8], executable: &[bool]) -> Result<Vec<u8>> {
    let mut reader = Reader::new(stream, "the global symbol stream");
    let mut out = Vec::new();
    while let Some((kind, data)) = reader.record()? {
        if !matches!(kind, S_PUB32 | S_PUB32_ST) {
            continue;
        }
        let mut fields = Reader::new(data, "a public symbol");
        let place = fields.take(8)?;
        let section = usize::from(fields.u16()?);
        let is_code = section
            .checked_sub(1)
            .and_then(|index| executable.get(index));
        if is_code == Some(&true) {
            let name = match kind {
                S_PUB32 => fields.name()?,
                _ => fields.rest,
            };
            put_record(
                &mut out,
                kind,
                &[place, &(section as u16).to_le_bytes(), name],
            )?;
        }
    }
    Ok(out)
}

struct Files<'a> {
    old: &'a [u8],
    new: Vec<u8>,
    moved: HashMap<u32, u32>,
}

impl Files<'_> {
    fn moved(&mut self, old: u32) -> Result<u32> {
        if let Some(&new) = self.moved.get(&old) {
            return Ok(new);
        }
        let entry = self.old.get(old as usize..);
        let mut entry = Reader::new(entry.unwrap_or_default(), "a file checksum");
        let name = entry.u32()?;
        let (size, kind) = (entry.u8()?, entry.u8()?);
        entry.take(usize::from(size))?;
        if kind > 3 {
            return Err(format!("a file checksum of kind {kind}").into());
        }
        let new = u32::try_from(self.new.len())?;
        put_u32(&mut self.new, name);
        put_u32(&mut self.new, 0);
        self.moved.insert(old, new);
        Ok(new)
    }
}

fn compressed(reader: &mut Reader) -> Result<u32> {
    let first = u32::from(reader.u8()?);
    if first & 0x80 == 0 {
        return Ok(first);
    }
    let second = u32::from(reader.u8()?);
    if first & 0x40 == 0 {
        return Ok((first & 0x3f) << 8 | second);
    }
    if first & 0x20 != 0 {
        return Err("a bad number in an inline site's annotations".into());
    }
    let low = u32::from(reader.u8()?) << 8 | u32::from(reader.u8()?);
    Ok((first & 0x1f) << 24 | second << 16 | low)
}

fn put_compressed(out: &mut Vec<u8>, value: u32) -> Result<()> {
    match value {
        0..=0x7f => out.push(value as u8),
        0x80..=0x3fff => out.extend_from_slice(&(value as u16 | 0x8000).to_be_bytes()),
        0x4000..=0x1fff_ffff => out.extend_from_slice(&(value | 0xc000_0000).to_be_bytes()),
        _ => return Err("a file index too big for an inline site".into()),
    }
    Ok(())
}

fn put_annotations(out: &mut Vec<u8>, annotations: &[u8], files: &mut Files) -> Result<()> {
    const END: u32 = 0;
    const CHANGE_FILE: u32 = 5;
    const LINE_END_DELTA: u32 = 7;
    const COLUMN_START: u32 = 9;
    const COLUMN_END_DELTA: u32 = 10;
    const LENGTH_AND_OFFSET: u32 = 12;
    const COLUMN_END: u32 = 13;
    const NO_FILE: u32 = 0x1fff_ffff;
    let mut reader = Reader::new(annotations, "an inline site");
    while !reader.rest.is_empty() {
        let start = reader.rest;
        match compressed(&mut reader)? {
            END => break,
            CHANGE_FILE => {
                let file = files.moved(compressed(&mut reader)?).unwrap_or(NO_FILE);
                put_compressed(out, CHANGE_FILE)?;
                put_compressed(out, file)?;
            }
            LINE_END_DELTA | COLUMN_START | COLUMN_END_DELTA | COLUMN_END => {
                compressed(&mut reader)?;
            }
            operation @ 1..LENGTH_AND_OFFSET | operation @ LENGTH_AND_OFFSET => {
                compressed(&mut reader)?;
                if operation == LENGTH_AND_OFFSET {
                    compressed(&mut reader)?;
                }
                out.extend_from_slice(&start[..start.len() - reader.rest.len()]);
            }
            operation => return Err(format!("unknown inline site annotation {operation}").into()),
        }
    }
    Ok(())
}

fn reduce_symbols(symbols: &[u8], files: &mut Files) -> Result<(Vec<u8>, bool)> {
    let mut reader = Reader::new(symbols, "a module's symbols");
    let mut out = Vec::new();
    let mut has_scopes = false;
    if symbols.is_empty() {
        return Ok((out, has_scopes));
    }
    let signature = reader.u32()?;
    if signature != SYMBOLS_SIGNATURE {
        return Err(format!("module symbols of format {signature}").into());
    }
    put_u32(&mut out, signature);
    let mut annotations = Vec::new();
    while let Some((kind, data)) = reader.record()? {
        let mut fields = Reader::new(data, "a symbol");
        match kind {
            S_LPROC32 | S_GPROC32 | S_LPROC32_ID | S_GPROC32_ID | S_LPROC32_DPC
            | S_LPROC32_DPC_ID => {
                let _parent_end_next = fields.take(12)?;
                let size = fields.take(4)?;
                let _debug_start_end = fields.take(8)?;
                let type_and_address = fields.take(10)?;
                let _flags = fields.u8()?;
                let parts = [
                    &[0; 12],
                    size,
                    &[0; 8],
                    type_and_address,
                    &[0],
                    fields.name()?,
                ];
                put_record(&mut out, kind, &parts)?;
            }
            S_INLINESITE | S_INLINESITE2 => {
                let _parent_end = fields.take(8)?;
                let inlinee = fields.take(4)?;
                let invocations = fields.take(if kind == S_INLINESITE2 { 4 } else { 0 })?;
                annotations.clear();
                put_annotations(&mut annotations, fields.rest, files)?;
                put_record(
                    &mut out,
                    kind,
                    &[&[0; 8], inlinee, invocations, &annotations],
                )?;
            }
            S_END | S_PROC_ID_END | S_INLINESITE_END => {
                put_record(&mut out, kind, &[])?;
                continue;
            }
            _ if OTHER_SCOPES.contains(&kind) => put_record(&mut out, kind, &[data])?,
            _ => continue,
        }
        has_scopes = true;
    }
    Ok((out, has_scopes))
}

fn reduce_lines(data: &[u8], files: &mut Files) -> Result<Vec<u8>> {
    let mut reader = Reader::new(data, "a line table");
    let address = reader.take(6)?;
    let has_columns = reader.u16()? & LINES_HAVE_COLUMNS != 0;
    let mut out = address.to_vec();
    put_u16(&mut out, 0);
    out.extend_from_slice(reader.take(4)?);
    while !reader.rest.is_empty() {
        let (file, count, size) = (reader.u32()?, reader.u32()?, reader.u32()?);
        let line_size = if has_columns { 12 } else { 8 };
        if u64::from(size) != 12 + u64::from(count) * line_size {
            return Err("a line table's block has the wrong size".into());
        }
        let mut block = Reader::new(reader.take(size as usize - 12)?, "a line table");
        let lines = block.take(count as usize * 8)?;
        put_u32(&mut out, files.moved(file)?);
        put_u32(&mut out, count);
        put_u32(&mut out, u32::try_from(12 + lines.len())?);
        out.extend_from_slice(lines);
    }
    Ok(out)
}

fn reduce_inlinees(data: &[u8], files: &mut Files) -> Result<Vec<u8>> {
    let mut reader = Reader::new(data, "an inlinee table");
    let has_extra_files = reader.u32()? == 1;
    let mut out = vec![0; 4];
    while !reader.rest.is_empty() {
        out.extend_from_slice(reader.take(4)?);
        put_u32(&mut out, files.moved(reader.u32()?)?);
        out.extend_from_slice(reader.take(4)?);
        if has_extra_files {
            let count = reader.u32()? as usize;
            reader.take(count * 4)?;
        }
    }
    Ok(out)
}

struct Module {
    data: Vec<u8>,
    symbols_size: usize,
    lines_size: usize,
}

fn reduce_module(stream: &[u8], symbols_size: usize, lines_size: usize) -> Result<Module> {
    let mut reader = Reader::new(stream, "a module stream");
    let symbols = reader.take(symbols_size)?;
    let mut subsections = Reader::new(reader.take(lines_size)?, "a module's line tables");
    let mut lines = Vec::new();
    let (mut checksums, mut inlinees, mut imports, mut exports) = (None, None, None, None);
    while !subsections.rest.is_empty() {
        let (kind, size) = (subsections.u32()?, subsections.u32()? as usize);
        let data = subsections.take(size)?;
        match kind {
            DEBUG_S_LINES => lines.push(data),
            DEBUG_S_FILECHKSMS => checksums = Some(data),
            DEBUG_S_INLINEELINES => inlinees = inlinees.or(Some(data)),
            DEBUG_S_CROSSSCOPEIMPORTS => imports = imports.or(Some(data)),
            DEBUG_S_CROSSSCOPEEXPORTS => exports = exports.or(Some(data)),
            0xf1..=0xfd | DEBUG_S_IGNORE => {}
            _ => return Err(format!("an unknown debug subsection {kind:#x}").into()),
        }
    }
    let mut files = Files {
        old: checksums.unwrap_or_default(),
        new: Vec::new(),
        moved: HashMap::new(),
    };
    let mut tables = Vec::new();
    let (mut data, has_scopes) = reduce_symbols(symbols, &mut files)?;
    if has_scopes {
        for table in lines {
            let table = reduce_lines(table, &mut files)?;
            put_subsection(&mut tables, DEBUG_S_LINES, &table)?;
        }
        if let Some(inlinees) = inlinees {
            let inlinees = reduce_inlinees(inlinees, &mut files)?;
            put_subsection(&mut tables, DEBUG_S_INLINEELINES, &inlinees)?;
        }
        put_subsection(&mut tables, DEBUG_S_FILECHKSMS, &files.new)?;
        if let Some(imports) = imports {
            put_subsection(&mut tables, DEBUG_S_CROSSSCOPEIMPORTS, imports)?;
        }
    } else {
        data.clear();
    }
    if let Some(exports) = exports {
        put_subsection(&mut tables, DEBUG_S_CROSSSCOPEEXPORTS, exports)?;
    }
    if !data.len().is_multiple_of(4) {
        let padding = data.len().next_multiple_of(4) - data.len();
        put_record(&mut data, S_ALIGN, &[&[0; 3][..padding]])?;
    }
    let symbols_size = data.len();
    data.extend_from_slice(&tables);
    Ok(Module {
        data,
        symbols_size,
        lines_size: tables.len(),
    })
}

fn reduce_modules(msf: &Msf, list: &[u8], writer: &mut MsfWriter) -> Result<Vec<u8>> {
    let mut reader = Reader::new(list, "the module list");
    let mut out = Vec::new();
    while !reader.rest.is_empty() {
        let before = reader.rest.len();
        let mut info = Reader::new(reader.take(MODULE_INFO_SIZE)?, "a module");
        info.take(34)?;
        let stream = info.u16()?;
        let (symbols, old_lines, lines) = (info.u32()?, info.u32()?, info.u32()?);
        let name = reader.name()?;
        let _object_file = reader.name()?;
        let used = before - reader.rest.len();
        reader.take(used.next_multiple_of(4) - used)?;
        if old_lines != 0 {
            return Err("a module has line tables older than C13".into());
        }
        let mut module = Module {
            data: Vec::new(),
            symbols_size: 0,
            lines_size: 0,
        };
        if stream != NO_STREAM {
            let old = msf.stream(usize::from(stream))?;
            module = reduce_module(&old, symbols as usize, lines as usize)
                .map_err(|error| format!("{}: {error}", String::from_utf8_lossy(name)))?;
        }
        let new_stream = if module.data.is_empty() {
            NO_STREAM
        } else {
            stream
        };
        out.extend_from_slice(&[0; 34]);
        put_u16(&mut out, new_stream);
        put_u32(&mut out, u32::try_from(module.symbols_size)?);
        put_u32(&mut out, 0);
        put_u32(&mut out, u32::try_from(module.lines_size)?);
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(name);
        out.push(0);
        out.resize(out.len().next_multiple_of(4), 0);
        if new_stream != NO_STREAM {
            writer.set(usize::from(stream), &module.data)?;
        }
    }
    Ok(out)
}

pub fn is_pdb(data: &[u8]) -> bool {
    data.starts_with(MAGIC)
}

pub fn reduce(data: &[u8]) -> Result<Vec<u8>> {
    let msf = Msf::parse(data)?;
    let mut writer = MsfWriter::new(msf.block_size, msf.streams.len());

    let info = msf.stream(PDB_STREAM)?;
    writer.set(PDB_STREAM, &info)?;
    for stream in named_streams(&info)? {
        writer.set(stream, &msf.stream(stream)?)?;
    }
    for stream in [TPI_STREAM, IPI_STREAM] {
        writer.set(stream, &empty_unused_types(&msf.stream(stream)?)?)?;
    }

    let dbi = msf.stream(DBI_STREAM)?;
    let mut reader = Reader::new(&dbi, "the DBI stream");
    let mut header = reader.take(DBI_HEADER_SIZE)?.to_vec();
    let mut fields = Reader::new(&header[20..], "the DBI header");
    let symbol_stream = fields.u16()?;
    fields.u16()?;
    let sizes = fields.u32s(8)?;
    let modules = reader.take(sizes[0] as usize)?;
    for unused in [sizes[1], sizes[2], sizes[3], sizes[4], sizes[7]] {
        reader.take(unused as usize)?;
    }
    let mut debug_streams = Reader::new(reader.take(sizes[6] as usize)?, "the debug header");
    let mut debug_header = Vec::new();
    let mut executable = Vec::new();
    for index in 0..debug_streams.rest.len() / 2 {
        let stream = debug_streams.u16()?;
        let is_kept =
            index == SECTION_HEADERS || OMAPS_AND_ORIGINAL_SECTION_HEADERS.contains(&index);
        if stream == NO_STREAM || !is_kept {
            put_u16(&mut debug_header, NO_STREAM);
            continue;
        }
        let data = msf.stream(usize::from(stream))?;
        if index == SECTION_HEADERS {
            executable = executable_sections(&data)?;
        }
        writer.set(usize::from(stream), &data)?;
        put_u16(&mut debug_header, stream);
    }
    if symbol_stream != NO_STREAM {
        let symbols = msf.stream(usize::from(symbol_stream))?;
        let symbols = reduce_global_symbols(&symbols, &executable)?;
        writer.set(usize::from(symbol_stream), &symbols)?;
    }
    let modules = reduce_modules(&msf, modules, &mut writer)?;

    header[12..14].copy_from_slice(&NO_STREAM.to_le_bytes());
    header[16..18].copy_from_slice(&NO_STREAM.to_le_bytes());
    header[24..56].fill(0);
    header[24..28].copy_from_slice(&u32::try_from(modules.len())?.to_le_bytes());
    header[48..52].copy_from_slice(&u32::try_from(debug_header.len())?.to_le_bytes());
    writer.set(DBI_STREAM, &[header, modules, debug_header].concat())?;
    writer.finish()
}
