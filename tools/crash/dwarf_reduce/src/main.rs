//! dwarf-reduce ELF FOLDER
//! dwarf-reduce PDB NEW-PDB
//!
//! Module `pdb` makes the new PDB. For an ELF, writes the sections that can be smaller into FOLDER, each named after its
//! section. They keep what PostHog's symbolicator (cymbal, through symbolic's SymCacheConverter) reads: each unit's root
//! DIE, the subprogram and inlined-subroutine DIEs that have code, the DIEs those take their names from, and their
//! names, origins, ranges and call sites. The other DWARF sections stay valid against the result, except
//! `.debug_aranges`, `.debug_macro` and the name indexes, which hold offsets into the rewritten sections and must be
//! dropped.

#![allow(non_upper_case_globals)]

use gimli::constants::*;
use gimli::{AttributeValue, EndianSlice, LittleEndian, Section, SectionId, UnitType};
use object::{Object, ObjectSection};
use std::collections::HashMap;
use std::error::Error;

mod pdb;

type Reader<'a> = EndianSlice<'a, LittleEndian>;
type Units<'a> = gimli::DebugInfoUnitHeadersIter<Reader<'a>>;

const FUNCTION_ATTRIBUTES: &[DwAt] = &[
    DW_AT_name,
    DW_AT_linkage_name,
    DW_AT_MIPS_linkage_name,
    DW_AT_abstract_origin,
    DW_AT_specification,
    DW_AT_low_pc,
    DW_AT_high_pc,
    DW_AT_ranges,
    DW_AT_call_file,
    DW_AT_call_line,
];

fn kept_tag(tag: DwTag, depth: isize) -> bool {
    depth == 0
        || tag == DW_TAG_subprogram
        || tag == DW_TAG_inlined_subroutine
        || tag == DW_TAG_imported_unit
}

fn kept_attribute(tag: DwTag, depth: isize, name: DwAt) -> bool {
    name != DW_AT_sibling
        && (depth == 0
            || FUNCTION_ATTRIBUTES.contains(&name)
            || (tag == DW_TAG_imported_unit && name == DW_AT_import))
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct Abbreviation {
    tag: u16,
    children: bool,
    attributes: Vec<(u16, u16, i64)>,
}

struct Node {
    depth: usize,
    old: u32,
    abbreviation: Abbreviation,
    bytes: Vec<u8>,
    references: Vec<(usize, u32, bool)>,
}

struct Output {
    info: Vec<u8>,
    abbreviations: HashMap<Abbreviation, u64>,
    order: Vec<Abbreviation>,
    old_offsets: Vec<u32>,
    new_offsets: Vec<u32>,
    fixups: Vec<(usize, u32, Option<u32>)>,
}

impl Output {
    fn code(&mut self, abbreviation: Abbreviation) -> u64 {
        if let Some(&code) = self.abbreviations.get(&abbreviation) {
            return code;
        }
        self.order.push(abbreviation.clone());
        let code = self.order.len() as u64;
        self.abbreviations.insert(abbreviation, code);
        code
    }

    fn abbrev_section(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (index, abbreviation) in self.order.iter().enumerate() {
            uleb(&mut out, index as u64 + 1);
            uleb(&mut out, abbreviation.tag.into());
            out.push(abbreviation.children.into());
            for &(name, form, value) in &abbreviation.attributes {
                uleb(&mut out, name.into());
                uleb(&mut out, form.into());
                if form == DW_FORM_implicit_const.0 {
                    sleb(&mut out, value);
                }
            }
            out.extend_from_slice(&[0, 0]);
        }
        out.push(0);
        out
    }
}

fn uleb(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn sleb(out: &mut Vec<u8>, mut value: i64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if (value == 0 && byte & 0x40 == 0) || (value == -1 && byte & 0x40 != 0) {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn offset32(value: usize) -> Result<u32, Box<dyn Error>> {
    u32::try_from(value).map_err(|_| "DWARF over 4 GiB".into())
}

#[derive(Default)]
struct Scan {
    offsets: Vec<u32>,
    has_code: Vec<bool>,
    kept: Vec<bool>,
    references: Vec<(u32, u32)>,
}

impl Scan {
    fn index(&self, offset: u32) -> Option<usize> {
        self.offsets.binary_search(&offset).ok()
    }

    fn is_kept(&self, offset: u32) -> bool {
        self.index(offset).is_some_and(|index| self.kept[index])
    }

    fn keep_what_is_referenced(&mut self) {
        let mut pending: Vec<usize> = (0..self.kept.len()).filter(|&i| self.kept[i]).collect();
        while let Some(index) = pending.pop() {
            let from = self.offsets[index];
            let first = self
                .references
                .partition_point(|&(source, _)| source < from);
            for at in first..self.references.len() {
                let (source, target) = self.references[at];
                if source != from {
                    break;
                }
                if let Some(target) = self.index(target).filter(|&target| !self.kept[target]) {
                    self.kept[target] = true;
                    pending.push(target);
                }
            }
        }
    }
}

fn is_skipped(header: &gimli::UnitHeader<Reader>) -> bool {
    matches!(
        header.type_(),
        UnitType::Type { .. } | UnitType::SplitType { .. }
    )
}

fn referenced_die(
    start: usize,
    value: &AttributeValue<Reader>,
) -> Result<Option<u32>, Box<dyn Error>> {
    Ok(match value {
        AttributeValue::UnitRef(offset) => Some(offset32(start + offset.0)?),
        AttributeValue::DebugInfoRef(offset) => Some(offset32(offset.0)?),
        _ => None,
    })
}

// A linker leaves 0, or the highest addresses, on code it dropped; symbolic ignores those.
#[derive(Default)]
struct Code {
    low: Option<u64>,
    high: Option<u64>,
    size: Option<u64>,
    in_ranges: bool,
}

impl Code {
    fn read(
        &mut self,
        dwarf: &gimli::Dwarf<Reader>,
        unit: &gimli::Unit<Reader>,
        name: DwAt,
        value: AttributeValue<Reader>,
    ) -> Result<(), Box<dyn Error>> {
        match name {
            DW_AT_low_pc => self.low = dwarf.attr_address(unit, value)?,
            DW_AT_high_pc => match value.udata_value() {
                Some(size) => self.size = Some(size),
                None => self.high = dwarf.attr_address(unit, value)?,
            },
            DW_AT_ranges => {
                if let Some(mut ranges) = dwarf.attr_ranges(unit, value)? {
                    while let Some(range) = ranges.next()? {
                        self.in_ranges |= range.begin > 0;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn exists(&self) -> bool {
        let low = self.low.filter(|low| (1..u64::MAX - 1).contains(low));
        self.in_ranges
            || low.is_some_and(|low| {
                self.high.is_some_and(|high| high != low) || self.size.is_some_and(|size| size != 0)
            })
    }
}

fn scan(dwarf: &gimli::Dwarf<Reader>) -> Result<Scan, Box<dyn Error>> {
    let mut scan = Scan::default();
    let mut units: Units = dwarf.debug_info.units();
    while let Some(header) = units.next()? {
        if is_skipped(&header) {
            continue;
        }
        let start = header.offset().0;
        let unit = dwarf.unit(header)?;
        let mut entries = unit.entries_raw(None)?;
        let mut functions: Vec<(isize, bool)> = Vec::new();
        while !entries.is_empty() {
            let at = entries.next_offset().0;
            let depth = entries.next_depth();
            let Some(abbreviation) = entries.read_abbreviation()? else {
                continue;
            };
            let tag = abbreviation.tag();
            while functions.last().is_some_and(|&(d, _)| d >= depth) {
                functions.pop();
            }
            if !kept_tag(tag, depth) {
                entries.skip_attributes(abbreviation.attributes())?;
                continue;
            }
            let offset = offset32(start + at)?;
            let mut code = Code::default();
            for spec in abbreviation.attributes() {
                let attribute = entries.read_attribute(*spec)?;
                let name = spec.name();
                code.read(dwarf, &unit, name, attribute.value())?;
                if FUNCTION_ATTRIBUTES.contains(&name) || name == DW_AT_import {
                    if let Some(target) = referenced_die(start, &attribute.raw_value())? {
                        scan.references.push((offset, target));
                    }
                }
            }
            let is_function = tag == DW_TAG_subprogram || tag == DW_TAG_inlined_subroutine;
            let has_code = is_function
                && code.exists()
                && (tag == DW_TAG_subprogram || functions.last().is_some_and(|&(_, live)| live));
            if is_function {
                functions.push((depth, has_code));
            }
            scan.offsets.push(offset);
            scan.has_code.push(has_code);
            scan.kept.push(has_code || !is_function);
        }
    }
    scan.references.sort_unstable();
    scan.keep_what_is_referenced();
    Ok(scan)
}

struct Compacted<'a> {
    old: &'a [u8],
    new: Vec<u8>,
    moved: HashMap<usize, u32>,
    parts: HashMap<&'a [u8], u32>,
}

impl<'a> Compacted<'a> {
    fn new(old: &'a [u8]) -> Self {
        Self {
            old,
            new: Vec::new(),
            moved: HashMap::new(),
            parts: HashMap::new(),
        }
    }

    fn place(
        &mut self,
        at: usize,
        size: impl Fn(&[u8]) -> Option<usize>,
    ) -> Result<u32, Box<dyn Error>> {
        if let Some(&moved) = self.moved.get(&at) {
            return Ok(moved);
        }
        let rest = self
            .old
            .get(at..)
            .ok_or("an offset is outside its section")?;
        let part = &rest[..size(rest).ok_or("a part has no end")?];
        let moved = match self.parts.get(part) {
            Some(&moved) => moved,
            None => {
                let moved = offset32(self.new.len())?;
                self.new.extend_from_slice(part);
                self.parts.insert(part, moved);
                moved
            }
        };
        self.moved.insert(at, moved);
        Ok(moved)
    }
}

fn string_size(rest: &[u8]) -> Option<usize> {
    rest.iter().position(|&byte| byte == 0).map(|end| end + 1)
}

fn range_list_size(rest: &[u8], address_size: usize) -> Option<usize> {
    let pair = 2 * address_size;
    let end = rest
        .chunks_exact(pair)
        .position(|p| p.iter().all(|&byte| byte == 0))?;
    Some((end + 1) * pair)
}

// Line programs and `.debug_str_offsets` can also point into `.debug_str`.
fn only_info_uses_strings(dwarf: &gimli::Dwarf<Reader>) -> Result<bool, Box<dyn Error>> {
    if !dwarf.debug_str_offsets.reader().is_empty() {
        return Ok(false);
    }
    let mut units: Units = dwarf.debug_info.units();
    while let Some(header) = units.next()? {
        if header.version() < 5 {
            continue;
        }
        if let Some(program) = dwarf.unit(header)?.line_program {
            let lines = program.header();
            let in_strings =
                |value: &AttributeValue<Reader>| matches!(value, AttributeValue::DebugStrRef(_));
            if lines.include_directories().iter().any(in_strings)
                || lines
                    .file_names()
                    .iter()
                    .any(|file| in_strings(&file.path_name()))
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn reduce(
    dwarf: &gimli::Dwarf<Reader>,
    info: &[u8],
    scan: &Scan,
    strings: &mut Option<Compacted>,
    ranges: &mut Compacted,
) -> Result<Output, Box<dyn Error>> {
    let mut out = Output {
        info: Vec::with_capacity(info.len() / 3),
        abbreviations: HashMap::new(),
        order: Vec::new(),
        old_offsets: Vec::new(),
        new_offsets: Vec::new(),
        fixups: Vec::new(),
    };
    let mut units = dwarf.debug_info.units();
    while let Some(header) = units.next()? {
        if header.format() != gimli::Format::Dwarf32 {
            return Err("64-bit DWARF is not supported".into());
        }
        if is_skipped(&header) {
            continue;
        }
        let start = header.offset().0;
        let address_size = usize::from(header.encoding().address_size);
        let abbreviations = header.abbreviations(&dwarf.debug_abbrev)?;
        let mut entries = header.entries_raw(&abbreviations, None)?;
        let mut nodes: Vec<Node> = Vec::new();
        let mut ancestors: Vec<isize> = Vec::new();
        while !entries.is_empty() {
            let at = entries.next_offset().0;
            let depth = entries.next_depth();
            let Some(abbreviation) = entries.read_abbreviation()? else {
                continue;
            };
            let tag = abbreviation.tag();
            while ancestors.last().is_some_and(|&d| d >= depth) {
                ancestors.pop();
            }
            let old = offset32(start + at)?;
            let Some(index) = scan.index(old).filter(|&index| scan.kept[index]) else {
                entries.skip_attributes(abbreviation.attributes())?;
                continue;
            };
            let has_linkage_name = abbreviation
                .attributes()
                .iter()
                .any(|spec| matches!(spec.name(), DW_AT_linkage_name | DW_AT_MIPS_linkage_name));
            let is_unread = |name: DwAt| {
                depth != 0
                    && match name {
                        DW_AT_name => has_linkage_name,
                        DW_AT_low_pc | DW_AT_high_pc | DW_AT_ranges | DW_AT_call_file
                        | DW_AT_call_line => !scan.has_code[index],
                        _ => false,
                    }
            };
            let mut node = Node {
                depth: ancestors.len(),
                old,
                abbreviation: Abbreviation {
                    tag: tag.0,
                    children: false,
                    attributes: Vec::new(),
                },
                bytes: Vec::new(),
                references: Vec::new(),
            };
            ancestors.push(depth);
            for spec in abbreviation.attributes() {
                let from = entries.next_offset().0;
                let attribute = entries.read_attribute(*spec)?;
                let to = entries.next_offset().0;
                if !kept_attribute(tag, depth, spec.name()) || is_unread(spec.name()) {
                    continue;
                }
                let (target, local) = match attribute.raw_value() {
                    AttributeValue::UnitRef(o) => (Some(offset32(start + o.0)?), true),
                    AttributeValue::DebugInfoRef(o) => (Some(offset32(o.0)?), false),
                    AttributeValue::DebugTypesRef(_) | AttributeValue::DebugInfoRefSup(_) => {
                        continue
                    }
                    _ => (None, false),
                };
                match target {
                    Some(target) if !scan.is_kept(target) => {}
                    Some(target) => {
                        let form = if local {
                            DW_FORM_ref4
                        } else {
                            DW_FORM_ref_addr
                        };
                        node.abbreviation
                            .attributes
                            .push((spec.name().0, form.0, 0));
                        node.references.push((node.bytes.len(), target, local));
                        node.bytes.extend_from_slice(&[0; 4]);
                    }
                    None => {
                        let constant = spec.implicit_const_value().unwrap_or(0);
                        node.abbreviation
                            .attributes
                            .push((spec.name().0, spec.form().0, constant));
                        let moved = match (attribute.raw_value(), strings.as_mut()) {
                            (AttributeValue::DebugStrRef(at), Some(strings)) => {
                                Some(strings.place(at.0, string_size)?)
                            }
                            (AttributeValue::SecOffset(at), _)
                                if spec.name() == DW_AT_ranges && header.version() < 5 =>
                            {
                                Some(ranges.place(at, |rest| range_list_size(rest, address_size))?)
                            }
                            _ => None,
                        };
                        match moved {
                            Some(moved) => node.bytes.extend_from_slice(&moved.to_le_bytes()),
                            None => node
                                .bytes
                                .extend_from_slice(&info[start + from..start + to]),
                        }
                    }
                }
            }
            nodes.push(node);
        }
        let unit = out.info.len();
        out.info
            .extend_from_slice(&info[start..start + header.header_size()]);
        let abbrev_offset = unit + if header.version() >= 5 { 8 } else { 6 };
        out.info[abbrev_offset..abbrev_offset + 4].copy_from_slice(&0u32.to_le_bytes());
        for i in 0..nodes.len() {
            let next_depth = nodes.get(i + 1).map_or(0, |n| n.depth);
            let node = &mut nodes[i];
            node.abbreviation.children = next_depth > node.depth;
            let code = out.code(node.abbreviation.clone());
            out.old_offsets.push(node.old);
            out.new_offsets.push(offset32(out.info.len())?);
            uleb(&mut out.info, code);
            let base = out.info.len();
            for &(at, target, local) in &node.references {
                out.fixups
                    .push((base + at, target, local.then_some(unit as u32)));
            }
            out.info.extend_from_slice(&node.bytes);
            if !node.abbreviation.children {
                out.info.extend(std::iter::repeat_n(
                    0u8,
                    node.depth - next_depth.min(node.depth),
                ));
            }
        }
        let length = offset32(out.info.len() - unit - 4)?;
        out.info[unit..unit + 4].copy_from_slice(&length.to_le_bytes());
    }
    for &(at, target, unit) in &out.fixups {
        let index = out
            .old_offsets
            .binary_search(&target)
            .map_err(|_| "a kept reference lost its target")?;
        let value = out.new_offsets[index] - unit.unwrap_or(0);
        out.info[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    Ok(out)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, output] = args.as_slice() else {
        return Err("usage: dwarf-reduce ELF FOLDER, or dwarf-reduce PDB NEW-PDB".into());
    };
    let file = std::fs::File::open(input)?;
    // SAFETY: the input is a file this process only reads, and nothing else writes it while it runs.
    let map = unsafe { memmap2::Mmap::map(&file)? };
    if pdb::is_pdb(&map) {
        let reduced = pdb::reduce(&map)?;
        eprintln!("dwarf-reduce: {} -> {} bytes", map.len(), reduced.len());
        return Ok(std::fs::write(output, reduced)?);
    }
    let elf = object::File::parse(&*map)?;
    if elf.section_by_name(".debug_info").is_some_and(|s| {
        s.compressed_file_range()
            .is_ok_and(|r| r.format != object::CompressionFormat::None)
    }) {
        return Err("decompress the debug sections first".into());
    }
    let section = |id: SectionId| -> Result<Reader, gimli::Error> {
        let data = elf
            .section_by_name(id.name())
            .and_then(|s| s.data().ok())
            .unwrap_or(&[]);
        Ok(EndianSlice::new(data, LittleEndian))
    };
    let dwarf = gimli::Dwarf::load(section)?;
    let info = dwarf.debug_info.reader().slice();
    let scan = scan(&dwarf)?;
    let mut strings =
        only_info_uses_strings(&dwarf)?.then(|| Compacted::new(dwarf.debug_str.reader().slice()));
    let old_ranges = elf
        .section_by_name(SectionId::DebugRanges.name())
        .and_then(|section| section.data().ok())
        .unwrap_or(&[]);
    let mut ranges = Compacted::new(old_ranges);
    let out = reduce(&dwarf, info, &scan, &mut strings, &mut ranges)?;
    let write = |id: SectionId, old: usize, new: &[u8]| -> std::io::Result<()> {
        if old == 0 {
            return Ok(());
        }
        eprintln!("dwarf-reduce: {} {old} -> {} bytes", id.name(), new.len());
        std::fs::write(std::path::Path::new(output).join(id.name()), new)
    };
    write(SectionId::DebugInfo, info.len(), &out.info)?;
    let abbreviations = out.abbrev_section();
    write(
        SectionId::DebugAbbrev,
        dwarf.debug_abbrev.reader().len(),
        &abbreviations,
    )?;
    write(SectionId::DebugRanges, old_ranges.len(), &ranges.new)?;
    if let Some(strings) = &strings {
        write(SectionId::DebugStr, strings.old.len(), &strings.new)?;
    }
    eprintln!(
        "dwarf-reduce: {} of {} functions and inlined calls kept",
        scan.kept.iter().filter(|&&kept| kept).count(),
        scan.kept.len()
    );
    Ok(())
}
