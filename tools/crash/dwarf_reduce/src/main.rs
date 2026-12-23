//! dwarf-reduce ELF FOLDER
//! dwarf-reduce PDB NEW-PDB
//!
//! Module `pdb` makes the new PDB. For an ELF, writes the sections that can be smaller into FOLDER, each named after its
//! section. They keep what PostHog's symbolicator (cymbal, through symbolic's SymCacheConverter) reads: each unit's root
//! DIE, the subprogram and inlined-subroutine DIEs that have code, the DIEs those take their names from, and their
//! names, origins, ranges and call sites. The other DWARF sections stay valid against the result, except
//! `.debug_aranges`, `.debug_macro` and the name indexes, which hold offsets into the rewritten sections and must be
//! dropped. So must `.debug_ranges`: units become DWARF 5, with their range lists in `.debug_rnglists`.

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
fn is_linked(address: u64) -> bool {
    (1..u64::MAX - 1).contains(&address)
}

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
        let low = self.low.filter(|&low| is_linked(low));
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

fn smallest_constant(value: u64) -> (DwForm, Vec<u8>) {
    let bytes = value.to_le_bytes();
    let (form, size) = match value {
        0..=0xff => (DW_FORM_data1, 1),
        0x100..=0xffff => (DW_FORM_data2, 2),
        0x1_0000..=0xffff_ffff => (DW_FORM_data4, 4),
        _ => (DW_FORM_data8, 8),
    };
    (form, bytes[..size].to_vec())
}

/// The line programs, without the sequences of code the linker dropped.
struct Lines<'a> {
    old: &'a [u8],
    new: Vec<u8>,
    moved: HashMap<usize, u32>,
}

impl Lines<'_> {
    fn place(
        &mut self,
        header: &gimli::LineProgramHeader<Reader>,
        at: usize,
    ) -> Result<u32, Box<dyn Error>> {
        if let Some(&moved) = self.moved.get(&at) {
            return Ok(moved);
        }
        let program = header.raw_program_buf().slice();
        let end = at + 4 + header.unit_length();
        let start = end - program.len();
        let moved = offset32(self.new.len())?;
        self.new.extend_from_slice(
            self.old
                .get(at..start)
                .ok_or("a line program is outside its section")?,
        );
        for sequence in live_sequences(header, program).ok_or("a line program can't be read")? {
            self.new.extend_from_slice(sequence);
        }
        let length = offset32(self.new.len() - moved as usize - 4)?;
        self.new[moved as usize..][..4].copy_from_slice(&length.to_le_bytes());
        self.moved.insert(at, moved);
        Ok(moved)
    }
}

fn read_uleb(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..).step_by(7) {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= u64::from(byte & 0x7f).checked_shl(shift)?;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn live_sequences<'a>(
    header: &gimli::LineProgramHeader<Reader>,
    program: &'a [u8],
) -> Option<Vec<&'a [u8]>> {
    let lengths = header.standard_opcode_lengths().slice();
    let mut live = Vec::new();
    let (mut start, mut is_live) = (program, true);
    let mut rest = program;
    while let Some((&opcode, after)) = rest.split_first() {
        rest = after;
        if opcode >= header.opcode_base() {
            continue;
        }
        match DwLns(opcode) {
            DwLns(0) => {
                let size = usize::try_from(read_uleb(&mut rest)?).ok()?;
                let (operation, after) = rest.split_at_checked(size)?;
                rest = after;
                let (&code, operand) = operation.split_first()?;
                match DwLne(code) {
                    DW_LNE_set_address => {
                        let address = u64::from_le_bytes(operand.try_into().ok()?);
                        is_live &= is_linked(address);
                    }
                    DW_LNE_end_sequence => {
                        if is_live {
                            live.push(&start[..start.len() - rest.len()]);
                        }
                        (start, is_live) = (rest, true);
                    }
                    _ => {}
                }
            }
            DW_LNS_fixed_advance_pc => rest = rest.get(2..)?,
            _ => {
                for _ in 0..*lengths.get(usize::from(opcode) - 1)? {
                    read_uleb(&mut rest)?;
                }
            }
        }
    }
    Some(live)
}

/// Range lists of DWARF 4 as DWARF 5 has them, in about a third of the space.
struct RangeLists {
    new: Vec<u8>,
    moved: HashMap<(usize, u64), u32>,
    lists: HashMap<Vec<u8>, u32>,
}

impl RangeLists {
    fn after(old: &[u8]) -> Self {
        let mut new = old.to_vec();
        new.extend_from_slice(&[0; 4]);
        new.extend_from_slice(&[5, 0, 8, 0]);
        new.extend_from_slice(&[0; 4]);
        Self {
            new,
            moved: HashMap::new(),
            lists: HashMap::new(),
        }
    }

    fn place(&mut self, old: &[u8], at: usize, base: u64) -> Result<u32, Box<dyn Error>> {
        if let Some(&moved) = self.moved.get(&(at, base)) {
            return Ok(moved);
        }
        let list = old.get(at..).and_then(|old| read_ranges(old, base));
        let list = encoded_ranges(&list.ok_or("a range list has no end")?);
        let moved = match self.lists.get(&list) {
            Some(&moved) => moved,
            None => {
                let moved = offset32(self.new.len())?;
                self.new.extend_from_slice(&list);
                self.lists.insert(list, moved);
                moved
            }
        };
        self.moved.insert((at, base), moved);
        Ok(moved)
    }

    fn finish(mut self, old_size: usize) -> Result<Vec<u8>, Box<dyn Error>> {
        if self.lists.is_empty() {
            self.new.truncate(old_size);
        } else {
            let length = offset32(self.new.len() - old_size - 4)?;
            self.new[old_size..old_size + 4].copy_from_slice(&length.to_le_bytes());
        }
        Ok(self.new)
    }
}

fn read_ranges(old: &[u8], mut base: u64) -> Option<Vec<(u64, u64)>> {
    let mut ranges = Vec::new();
    for [begin, end] in old.as_chunks::<8>().0.as_chunks::<2>().0 {
        let (begin, end) = (u64::from_le_bytes(*begin), u64::from_le_bytes(*end));
        match (begin, end) {
            (0, 0) => return Some(ranges),
            (u64::MAX, address) => base = address,
            _ if begin < end => ranges.push((base.wrapping_add(begin), base.wrapping_add(end))),
            _ => {}
        }
    }
    None
}

fn encoded_ranges(ranges: &[(u64, u64)]) -> Vec<u8> {
    let mut out = Vec::new();
    if let &[(begin, end)] = ranges {
        out.push(DW_RLE_start_length.0);
        out.extend_from_slice(&begin.to_le_bytes());
        uleb(&mut out, end - begin);
    } else if let Some(base) = ranges.iter().map(|range| range.0).min() {
        out.push(DW_RLE_base_address.0);
        out.extend_from_slice(&base.to_le_bytes());
        for (begin, end) in ranges {
            out.push(DW_RLE_offset_pair.0);
            uleb(&mut out, begin - base);
            uleb(&mut out, end - base);
        }
    }
    out.push(DW_RLE_end_of_list.0);
    out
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

    fn place(&mut self, at: usize) -> Result<u32, Box<dyn Error>> {
        if let Some(&moved) = self.moved.get(&at) {
            return Ok(moved);
        }
        let rest = self
            .old
            .get(at..)
            .ok_or("an offset is outside its section")?;
        let part = &rest[..string_size(rest).ok_or("a string has no end")?];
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
    old_ranges: &[u8],
    ranges: &mut RangeLists,
    lines: &mut Lines,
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
        if header.encoding().address_size != 8 {
            return Err("only 64-bit addresses are supported".into());
        }
        let unit_data = dwarf.unit(header)?;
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
                    None if spec.name() == DW_AT_high_pc
                        && attribute.value().udata_value().is_some() =>
                    {
                        let size = attribute.value().udata_value().unwrap_or(0);
                        let (form, bytes) = smallest_constant(size);
                        node.abbreviation
                            .attributes
                            .push((spec.name().0, form.0, 0));
                        node.bytes.extend_from_slice(&bytes);
                    }
                    None => {
                        let constant = spec.implicit_const_value().unwrap_or(0);
                        node.abbreviation
                            .attributes
                            .push((spec.name().0, spec.form().0, constant));
                        let moved = match (attribute.raw_value(), strings.as_mut()) {
                            (AttributeValue::DebugStrRef(at), Some(strings)) => {
                                Some(strings.place(at.0)?)
                            }
                            (AttributeValue::SecOffset(at), _)
                                if spec.name() == DW_AT_ranges && header.version() < 5 =>
                            {
                                Some(ranges.place(old_ranges, at, unit_data.low_pc)?)
                            }
                            (AttributeValue::SecOffset(at), _)
                                if spec.name() == DW_AT_stmt_list && depth == 0 =>
                            {
                                match &unit_data.line_program {
                                    Some(program) => Some(lines.place(program.header(), at)?),
                                    None => None,
                                }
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
        if header.version() >= 5 {
            out.info
                .extend_from_slice(&info[start..start + header.header_size()]);
            out.info[unit + 8..unit + 12].fill(0);
        } else {
            let is_partial = nodes
                .first()
                .is_some_and(|root| root.abbreviation.tag == DW_TAG_partial_unit.0);
            let unit_type = if is_partial {
                DW_UT_partial
            } else {
                DW_UT_compile
            };
            out.info.extend_from_slice(&[0; 4]);
            out.info.extend_from_slice(&[5, 0, unit_type.0, 8]);
            out.info.extend_from_slice(&[0; 4]);
        }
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
    let data_of = |id: SectionId| {
        elf.section_by_name(id.name())
            .and_then(|section| section.data().ok())
            .unwrap_or(&[])
    };
    let old_ranges = data_of(SectionId::DebugRanges);
    let old_lists = data_of(SectionId::DebugRngLists);
    let mut ranges = RangeLists::after(old_lists);
    let mut lines = Lines {
        old: data_of(SectionId::DebugLine),
        new: Vec::new(),
        moved: HashMap::new(),
    };
    let out = reduce(
        &dwarf,
        info,
        &scan,
        &mut strings,
        old_ranges,
        &mut ranges,
        &mut lines,
    )?;
    let lists = ranges.finish(old_lists.len())?;
    let write = |id: SectionId, old: usize, new: &[u8]| -> std::io::Result<()> {
        if new.is_empty() {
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
    let ranges_size = old_ranges.len() + old_lists.len();
    write(SectionId::DebugRngLists, ranges_size, &lists)?;
    write(SectionId::DebugLine, lines.old.len(), &lines.new)?;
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
