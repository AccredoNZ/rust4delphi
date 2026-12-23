use super::{range, u16_at, u32_at, write_u16, write_u32};
use std::collections::HashMap;

const RELOCATION_OVERFLOW: usize = 0x01000000;
const MAX_RELOCATIONS: usize = 0xffff;

#[derive(Clone)]
pub(super) struct Relocation {
    pub(super) offset: usize,
    pub(super) symbol: usize,
    pub(super) kind: usize,
}

#[derive(Clone)]
pub(super) struct Section {
    pub(super) header: [u8; 40],
    pub(super) raw: Vec<u8>,
    pub(super) relocations: Vec<Relocation>,
}

impl Section {
    pub(super) fn name(&self) -> &[u8] {
        self.header[..8].trim_ascii_end_matches_zero()
    }

    fn characteristics(&self) -> usize {
        u32_at(&self.header, 36).unwrap()
    }
}

trait TrimZero {
    fn trim_ascii_end_matches_zero(&self) -> &[u8];
}

impl TrimZero for [u8] {
    fn trim_ascii_end_matches_zero(&self) -> &[u8] {
        let end = self
            .iter()
            .rposition(|byte| *byte != 0)
            .map_or(0, |index| index + 1);
        &self[..end]
    }
}

pub(super) fn section_number(raw: usize) -> i32 {
    match raw {
        0xfffe => -2,
        0xffff => -1,
        _ => raw as i32,
    }
}

fn string_from_table(strings: &[u8], offset: usize) -> Result<&[u8], String> {
    if offset < 4 || offset >= strings.len() {
        return Err("invalid COFF string-table offset".into());
    }
    let length = strings[offset..]
        .iter()
        .position(|byte| *byte == 0)
        .ok_or("unterminated COFF string-table entry")?;
    Ok(&strings[offset..offset + length])
}

pub(super) fn symbol_name<'a>(raw: &'a [u8], strings: &'a [u8]) -> Result<&'a [u8], String> {
    if raw[..4] == [0; 4] {
        string_from_table(strings, u32_at(raw, 4)?)
    } else {
        Ok(raw.trim_ascii_end_matches_zero())
    }
}

pub(super) fn section_name<'a>(raw: &'a [u8], strings: &'a [u8]) -> Result<&'a [u8], String> {
    let name = raw.trim_ascii_end_matches_zero();
    if let Some(offset) = name.strip_prefix(b"/")
        && offset.iter().all(|byte| byte.is_ascii_digit())
    {
        let offset = std::str::from_utf8(offset)
            .map_err(|error| error.to_string())?
            .parse::<usize>()
            .map_err(|error| error.to_string())?;
        string_from_table(strings, offset)
    } else {
        Ok(name)
    }
}

pub(super) fn read_relocations(data: &[u8], header: &[u8; 40]) -> Result<Vec<Relocation>, String> {
    let mut pointer = u32_at(header, 24)?;
    let mut count = u16_at(header, 32)?;
    if u32_at(header, 36)? & RELOCATION_OVERFLOW != 0 {
        if count != MAX_RELOCATIONS || pointer == 0 {
            return Err("invalid COFF relocation-overflow header".into());
        }
        let encoded_count = u32_at(data, pointer)?;
        if u32_at(data, pointer + 4)? != 0 || u16_at(data, pointer + 8)? != 0 || encoded_count == 0
        {
            return Err("invalid COFF relocation-overflow record".into());
        }
        count = encoded_count - 1;
        pointer += 10;
    }
    if count != 0 && (pointer == 0 || range(data, pointer, count * 10).is_err()) {
        return Err("COFF relocation table extends beyond object data".into());
    }
    (0..count)
        .map(|index| {
            let at = pointer + index * 10;
            Ok(Relocation {
                offset: u32_at(data, at)?,
                symbol: u32_at(data, at + 4)?,
                kind: u16_at(data, at + 8)?,
            })
        })
        .collect()
}

fn merge(
    sections: &mut Vec<Section>,
    symbols: &mut [u8],
    strings: &[u8],
    name: &[u8],
) -> Result<(), String> {
    let old_sections = std::mem::take(sections);
    let mut offsets = HashMap::new();
    let mut remap = HashMap::new();
    let mut kept = Vec::new();
    let mut raw = Vec::new();
    let mut relocations = Vec::new();
    let mut max_alignment = 1usize;
    for (old_index, section) in old_sections.iter().enumerate() {
        let old_number = old_index + 1;
        if section.name() != name {
            remap.insert(old_number, kept.len() + 1);
            kept.push(section.clone());
            continue;
        }
        let bits = (section.characteristics() >> 20) & 15;
        let alignment = if bits == 0 { 1 } else { 1 << (bits - 1) };
        max_alignment = max_alignment.max(alignment);
        let padding = (alignment - raw.len() % alignment) % alignment;
        raw.resize(raw.len() + padding, 0);
        offsets.insert(old_number, raw.len());
        relocations.extend(section.relocations.iter().map(|relocation| Relocation {
            offset: relocation.offset + raw.len(),
            symbol: relocation.symbol,
            kind: relocation.kind,
        }));
        raw.extend_from_slice(&section.raw);
    }
    if offsets.is_empty() {
        return Err("required COFF section is absent".into());
    }
    let new_number = kept.len() + 1;
    let mut index = 0;
    while index * 18 < symbols.len() {
        let position = index * 18;
        let row = range(symbols, position, 18)?;
        let current_name = symbol_name(&row[..8], strings)?.to_vec();
        let value = u32_at(symbols, position + 8)?;
        let section_index = section_number(u16_at(symbols, position + 12)?);
        let storage = symbols[position + 16];
        let auxiliary = symbols[position + 17] as usize;
        if position + (1 + auxiliary) * 18 > symbols.len() {
            return Err("COFF auxiliary symbols exceed symbol table".into());
        }
        if section_index > 0 {
            let old_number = section_index as usize;
            if let Some(offset) = offsets.get(&old_number) {
                write_u32(symbols, position + 8, value + offset)?;
                write_u16(symbols, position + 12, new_number)?;
                if storage == 3 && auxiliary != 0 && current_name == name {
                    symbols[position..position + 8].copy_from_slice(b".rdata\0\0");
                    symbols[position + 18..position + 36].fill(0);
                    write_u32(symbols, position + 18, raw.len())?;
                    write_u16(
                        symbols,
                        position + 22,
                        relocations.len().min(MAX_RELOCATIONS),
                    )?;
                }
            } else {
                let mapped = remap
                    .get(&old_number)
                    .ok_or_else(|| format!("invalid COFF symbol section index {old_number}"))?;
                write_u16(symbols, position + 12, *mapped)?;
                if storage == 3
                    && auxiliary != 0
                    && current_name
                        == section_name(&old_sections[old_number - 1].header[..8], strings)?
                {
                    let associated = section_number(u16_at(symbols, position + 30)?);
                    if associated > 0 {
                        let associated = associated as usize;
                        let mapped = if offsets.contains_key(&associated) {
                            new_number
                        } else {
                            *remap.get(&associated).ok_or_else(|| {
                                format!("invalid associative COMDAT section index {associated}")
                            })?
                        };
                        write_u16(symbols, position + 30, mapped)?;
                    }
                }
            }
        }
        index += 1 + auxiliary;
    }
    if index * 18 != symbols.len() {
        return Err("COFF auxiliary symbols exceed symbol table".into());
    }
    let mut header = [0u8; 40];
    header[..8].copy_from_slice(b".rdata\0\0");
    write_u32(&mut header, 16, raw.len())?;
    write_u32(
        &mut header,
        36,
        0x40000040 | ((max_alignment.ilog2() as usize + 1) << 20),
    )?;
    kept.push(Section {
        header,
        raw,
        relocations,
    });
    *sections = kept;
    Ok(())
}

pub fn prepare(data: &[u8]) -> Result<(Vec<u8>, usize), String> {
    let machine = u16_at(data, 0)?;
    let count = u16_at(data, 2)?;
    if machine == 0 && count == 0xffff {
        return Err("BigObj input is not supported".into());
    }
    if machine != 0x8664 || u16_at(data, 16)? != 0 {
        return Err("expected an x86-64 COFF object without an optional header".into());
    }
    range(data, 20, count * 40)?;
    let symbol_pointer = u32_at(data, 8)?;
    let symbol_count = u32_at(data, 12)?;
    range(data, symbol_pointer, symbol_count * 18 + 4)?;
    let mut sections = Vec::with_capacity(count);
    for index in 0..count {
        let raw_header = range(data, 20 + index * 40, 40)?;
        let header: [u8; 40] = raw_header.try_into().unwrap();
        let raw_pointer = u32_at(&header, 20)?;
        let raw_size = u32_at(&header, 16)?;
        let raw = if raw_pointer == 0 {
            Vec::new()
        } else {
            range(data, raw_pointer, raw_size)?.to_vec()
        };
        sections.push(Section {
            relocations: read_relocations(data, &header)?,
            header,
            raw,
        });
    }
    let mut symbols = range(data, symbol_pointer, symbol_count * 18)?.to_vec();
    let mut strings = data[symbol_pointer + symbol_count * 18..].to_vec();
    let records = sections
        .iter()
        .filter(|section| section.name() == b".pdata")
        .map(|section| section.raw.len())
        .sum::<usize>()
        / 12;
    if records == 0 {
        return Err("COFF object has no pdata records".into());
    }
    merge(&mut sections, &mut symbols, &strings, b".xdata")?;
    merge(&mut sections, &mut symbols, &strings, b".rdata")?;
    let mut table = b"RUSTUNWINDTABLE1".to_vec();
    let mut relocations = Vec::new();
    for section in &sections {
        if section.name() == b".pdata" {
            if section.raw.len() % 12 != 0 {
                return Err("pdata section does not contain whole records".into());
            }
            relocations.extend(section.relocations.iter().map(|relocation| Relocation {
                offset: relocation.offset + table.len(),
                symbol: relocation.symbol,
                kind: relocation.kind,
            }));
            table.extend_from_slice(&section.raw);
        }
    }
    if (table.len() - 16) / 12 != records {
        return Err("pdata record count changed".into());
    }
    let mut header = [0u8; 40];
    header[..8].copy_from_slice(b".rdata\0\0");
    write_u32(&mut header, 16, table.len())?;
    write_u32(&mut header, 36, 0x40300040)?;
    sections.push(Section {
        header,
        raw: table.clone(),
        relocations,
    });
    for (name, value) in [
        (b"rust_unwind_start".as_slice(), 16),
        (b"rust_unwind_end".as_slice(), table.len()),
    ] {
        let offset = strings.len();
        strings.extend_from_slice(name);
        strings.push(0);
        let mut row = [0u8; 18];
        write_u32(&mut row, 4, offset)?;
        write_u32(&mut row, 8, value)?;
        write_u16(&mut row, 12, sections.len())?;
        row[16] = 2;
        symbols.extend_from_slice(&row);
    }
    let output = write(data, sections, symbols, strings)?;
    Ok((output, records))
}

/// Writes a COFF object with the machine, time stamp and flags of `source`.
pub(super) fn write(
    source: &[u8],
    sections: Vec<Section>,
    symbols: Vec<u8>,
    mut strings: Vec<u8>,
) -> Result<Vec<u8>, String> {
    let string_size = strings.len();
    write_u32(&mut strings, 0, string_size)?;
    // Classic COFF keeps the section numbers above this for special values.
    if sections.len() > 0xfeff {
        return Err("prepared COFF object exceeds the COFF section limit".into());
    }
    let section_count = sections.len();
    let mut output = vec![0u8; 20 + 40 * section_count];
    for (index, mut section) in sections.into_iter().enumerate() {
        output.resize((output.len() + 3) & !3, 0);
        write_u32(
            &mut section.header,
            20,
            if section.raw.is_empty() {
                0
            } else {
                output.len()
            },
        )?;
        output.extend_from_slice(&section.raw);
        let overflow = section.relocations.len() >= MAX_RELOCATIONS;
        if overflow && section.relocations.len() >= 0xffff_ffff {
            return Err("COFF relocation count exceeds overflow encoding".into());
        }
        write_u16(
            &mut section.header,
            32,
            if overflow {
                MAX_RELOCATIONS
            } else {
                section.relocations.len()
            },
        )?;
        let flags = u32_at(&section.header, 36)?;
        write_u32(
            &mut section.header,
            36,
            if overflow {
                flags | RELOCATION_OVERFLOW
            } else {
                flags & !RELOCATION_OVERFLOW
            },
        )?;
        write_u32(
            &mut section.header,
            24,
            if section.relocations.is_empty() && !overflow {
                0
            } else {
                output.len()
            },
        )?;
        if overflow {
            output.extend_from_slice(
                &u32::try_from(section.relocations.len() + 1)
                    .map_err(|_| "COFF relocation count overflow")?
                    .to_le_bytes(),
            );
            output.extend_from_slice(&[0u8; 6]);
        }
        for relocation in section.relocations {
            output.extend_from_slice(
                &u32::try_from(relocation.offset)
                    .map_err(|_| "COFF relocation offset overflow")?
                    .to_le_bytes(),
            );
            output.extend_from_slice(
                &u32::try_from(relocation.symbol)
                    .map_err(|_| "COFF symbol index overflow")?
                    .to_le_bytes(),
            );
            output.extend_from_slice(
                &u16::try_from(relocation.kind)
                    .map_err(|_| "COFF relocation kind overflow")?
                    .to_le_bytes(),
            );
        }
        output[20 + index * 40..20 + (index + 1) * 40].copy_from_slice(&section.header);
    }
    let new_symbol_pointer = output.len();
    output.extend_from_slice(&symbols);
    output.extend_from_slice(&strings);
    write_u16(&mut output, 0, u16_at(source, 0)?)?;
    write_u16(&mut output, 2, section_count)?;
    write_u32(&mut output, 4, u32_at(source, 4)?)?;
    write_u32(&mut output, 8, new_symbol_pointer)?;
    write_u32(&mut output, 12, symbols.len() / 18)?;
    write_u16(&mut output, 16, 0)?;
    write_u16(&mut output, 18, u16_at(source, 18)?)?;
    Ok(output)
}
