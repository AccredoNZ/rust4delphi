//! Native Windows TLS for Rust and C thread-local values.
//!
//! `dcc` rejects `.tls` sections, and it counts a `SECREL` relocation from the
//! start of `.text`. The object step moves the thread-local values to a data
//! section and lists each `SECREL` field. The image step runs after Delphi
//! links: it makes that section the TLS template and writes the fields.

use super::{range, u32_at, write_u16, write_u32};
use crate::coff::Coff;
use crate::object::{self, Relocation, Section};
use crate::verify_image::{Pe, raw_for_range};
use std::collections::HashMap;
use std::collections::hash_map::Entry;

/// The zero bytes before the thread-local values. The `threadvar` block of the
/// Delphi program takes the start of them.
const RESERVED: usize = 0x10000;
const MAGIC: &[u8; 16] = b"RUST4DELPHI-TLS1";
/// The table: magic, applied, count, size, alignment and the values pointer.
const HEADER: usize = 40;
/// A table entry: the field pointer and the offset of its value.
const ENTRY: usize = 16;
const SECREL: usize = 0xb;
/// `fs:[0x2c]` is the TLS array of an i686 thread. MSVC names it `__tls_array`.
const WIN32_TLS_ARRAY: usize = 0x2c;
const X64: usize = 0x8664;

/// Moves the thread-local values of an object to `.rtls` and adds the table of
/// the fields that refer to them.
pub fn prepare(data: &[u8]) -> Result<Vec<u8>, String> {
    let coff = Coff::parse(data)?;
    let mut sections = coff.sections.clone();
    let mut symbols = range(data, coff.symbol_pointer, coff.symbol_count * 18)?.to_vec();
    let mut strings = coff.strings.to_vec();

    for (index, section) in coff.sections.iter().enumerate() {
        let name = coff.name(index + 1)?;
        // The image step leaves the TLS callback list empty.
        if name.starts_with(b".CRT$XL") && u32_at(&section.header, 16)? > 0 {
            return Err(format!(
                "TLS callbacks are not supported: section {}",
                String::from_utf8_lossy(name)
            ));
        }
    }
    let mut templates = (1..=sections.len())
        .map(|number| Ok((coff.name(number)?, number)))
        .collect::<Result<Vec<_>, String>>()?;
    templates.retain(|(name, _)| *name == b".tls" || name.starts_with(b".tls$"));
    // The Microsoft linker orders the contributions by name.
    templates.sort_by_key(|(name, _)| *name);
    let mut values = vec![0; RESERVED];
    let mut relocations = Vec::new();
    let mut alignment = 16;
    let mut offsets = HashMap::new();
    for &(_, number) in &templates {
        let section = &sections[number - 1];
        let bits = (u32_at(&section.header, 36)? >> 20) & 15;
        let own = if bits == 0 { 1 } else { 1 << (bits - 1) };
        alignment = alignment.max(own);
        values.resize(values.len().next_multiple_of(own), 0);
        offsets.insert(number, values.len());
        relocations.extend(section.relocations.iter().map(|relocation| Relocation {
            offset: relocation.offset + values.len(),
            ..*relocation
        }));
        let size = u32_at(&section.header, 16)?;
        values.extend_from_slice(&section.raw);
        values.resize(values.len() + size - section.raw.len(), 0);
        // `dcc` rejects even an empty `.tls` section.
        sections[number - 1] = data_section(b".rtls", Vec::new(), Vec::new(), 1)?;
    }
    let size = values.len() - RESERVED;
    let values_number = sections.len() + 1;
    if size > 0 {
        sections.push(data_section(b".rtls", values, relocations, alignment)?);
    }

    for symbol in &coff.symbols {
        let at = symbol.index * 18;
        let moved = usize::try_from(symbol.section)
            .ok()
            .and_then(|number| offsets.get(&number));
        if let Some(offset) = moved {
            write_u32(&mut symbols, at + 8, symbol.value + offset)?;
            write_u16(&mut symbols, at + 12, values_number)?;
        } else if symbol.section == 0 && symbol.name == b"__tls_array" {
            write_u32(&mut symbols, at + 8, WIN32_TLS_ARRAY)?;
            write_u16(&mut symbols, at + 12, 0xffff)?;
            symbols[at + 16] = 3;
        }
    }

    // Copies of one external value share a name. The last definition wins, as
    // it does when `dcc` binds a name.
    let definitions = coff
        .symbols
        .iter()
        .filter(|symbol| symbol.storage == 2 && symbol.section > 0)
        .map(|symbol| (symbol.name.as_slice(), symbol))
        .collect::<HashMap<_, _>>();
    // The fields that refer to a thread-local value, and the value of each.
    let mut fields = Vec::new();
    for (index, section) in sections.iter_mut().enumerate() {
        let is_debug = index < coff.sections.len() && coff.name(index + 1)?.starts_with(b".debug");
        let mut kept = Vec::with_capacity(section.relocations.len());
        for relocation in std::mem::take(&mut section.relocations) {
            let target = coff.symbol(relocation.symbol)?;
            if target.section == 0 && target.name == b"__tls_array" {
                let addend = u32_at(&section.raw, relocation.offset)?;
                write_u32(
                    &mut section.raw,
                    relocation.offset,
                    WIN32_TLS_ARRAY + addend,
                )?;
                continue;
            }
            if relocation.kind == SECREL && !is_debug {
                let target = match target.storage {
                    2 => definitions
                        .get(target.name.as_slice())
                        .copied()
                        .unwrap_or(target),
                    _ => target,
                };
                let name = String::from_utf8_lossy(&target.name);
                let offset = usize::try_from(target.section)
                    .ok()
                    .and_then(|number| offsets.get(&number))
                    .ok_or_else(|| {
                        format!("SECREL relocation outside thread-local storage: {name}")
                    })?;
                let addend = u32_at(&section.raw, relocation.offset)
                    .map_err(|_| format!("SECREL field outside its section: {name}"))?;
                // The addend can be negative, as for `values[index - 1]`.
                let value = ((offset + target.value - RESERVED) as u32).wrapping_add(addend as u32);
                fields.push((index + 1, relocation.offset, value as usize));
            }
            kept.push(relocation);
        }
        section.relocations = kept;
    }

    let table_number = sections.len() + 1;
    let mut table = vec![0; HEADER + ENTRY * fields.len()];
    table[..16].copy_from_slice(MAGIC);
    write_u32(&mut table, 20, fields.len())?;
    write_u32(&mut table, 24, size)?;
    write_u32(&mut table, 28, alignment)?;
    let kind = if coff.machine == X64 { 1 } else { 6 };
    // The pointers use section symbols, so the map gets no new names.
    let mut bases = HashMap::new();
    let mut pointers = Vec::new();
    let mut point = |table: &mut [u8], at: usize, section: usize, value: usize| {
        let symbol = match bases.entry(section) {
            Entry::Occupied(known) => *known.get(),
            Entry::Vacant(free) => {
                let existing = coff.symbols.iter().find(|symbol| {
                    symbol.storage == 3
                        && symbol.value == 0
                        && symbol.auxiliary > 0
                        && usize::try_from(symbol.section) == Ok(section)
                });
                *free.insert(match existing {
                    Some(symbol) => symbol.index,
                    None => add_symbol(&mut symbols, &mut strings, ".rtlsdata", section, 0, 3)?,
                })
            }
        };
        // The addend of an image pointer relocation is in the field.
        write_u32(table, at, value)?;
        pointers.push(Relocation {
            offset: at,
            symbol,
            kind,
        });
        Ok::<_, String>(())
    };
    if size > 0 {
        point(&mut table, 32, values_number, RESERVED)?;
    }
    for (index, &(section, field, value)) in fields.iter().enumerate() {
        let at = HEADER + ENTRY * index;
        point(&mut table, at, section, field)?;
        write_u32(&mut table, at + 8, value)?;
    }
    sections.push(data_section(b".rtlsdir", table, pointers, 16)?);
    add_symbol(
        &mut symbols,
        &mut strings,
        "rust_tls_table",
        table_number,
        0,
        2,
    )?;
    object::write(data, sections, symbols, strings)
}

fn data_section(
    name: &[u8],
    raw: Vec<u8>,
    relocations: Vec<Relocation>,
    alignment: usize,
) -> Result<Section, String> {
    let mut header = [0; 40];
    header[..name.len()].copy_from_slice(name);
    write_u32(&mut header, 16, raw.len())?;
    // Initialized data that the program reads and writes.
    let align = (alignment.ilog2() as usize + 1) << 20;
    write_u32(&mut header, 36, 0xc000_0040 | align)?;
    Ok(Section {
        header,
        raw,
        relocations,
    })
}

/// Appends a symbol and returns its index.
fn add_symbol(
    symbols: &mut Vec<u8>,
    strings: &mut Vec<u8>,
    name: &str,
    section: usize,
    value: usize,
    storage: u8,
) -> Result<usize, String> {
    let index = symbols.len() / 18;
    let mut row = [0; 18];
    write_u32(&mut row, 4, strings.len())?;
    write_u32(&mut row, 8, value)?;
    write_u16(&mut row, 12, section)?;
    row[16] = storage;
    symbols.extend_from_slice(&row);
    strings.extend_from_slice(name.as_bytes());
    strings.push(0);
    Ok(index)
}

/// Makes the thread-local values the TLS template of a linked image, and marks
/// the table so that the program knows that this step ran.
pub fn apply(mut image: Vec<u8>) -> Result<Vec<u8>, String> {
    let Pe {
        optional,
        pointer,
        sections,
        ..
    } = Pe::parse_any(&image)?;
    let (base, directories) = if pointer == 4 {
        (u32_at(&image, optional + 28)?, 96)
    } else {
        (address(&image, optional + 24, 8)?, 112)
    };
    let file_offset = |address: usize, length: usize| {
        raw_for_range(&sections, address.checked_sub(base)?, length)
    };
    let tables = image
        .windows(MAGIC.len())
        .enumerate()
        .filter(|(_, bytes)| bytes == MAGIC)
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    let [table] = tables[..] else {
        return Err(format!(
            "expected one Rust thread-local table, found {}",
            tables.len()
        ));
    };
    if u32_at(&image, table + 16)? != 0 {
        return Err("the thread-local step already ran on this image".into());
    }
    let count = u32_at(&image, table + 20)?;
    let size = u32_at(&image, table + 24)?;
    let alignment = u32_at(&image, table + 28)?;
    if !alignment.is_power_of_two() {
        return Err(format!("invalid thread-local alignment {alignment}"));
    }
    write_u32(&mut image, table + 16, 1)?;
    if size == 0 {
        return Ok(image);
    }
    let directory = u32_at(&image, optional + directories + 9 * 8)?;
    if directory == 0 {
        return Err("the image has no TLS directory".into());
    }
    let directory = file_offset(base + directory, 4 * pointer + 8)
        .ok_or("the TLS directory is not in the file")?;
    let start = address(&image, directory, pointer)?;
    let end = address(&image, directory + pointer, pointer)?;
    let zero_fill = u32_at(&image, directory + 4 * pointer)?;
    // Delphi has no initialized `threadvar`, so its block is all zero.
    let delphi = end
        .checked_sub(start)
        .and_then(|length| length.checked_add(zero_fill))
        .ok_or("invalid TLS directory range")?;
    // The end of the reserved bytes stays free for the callback list.
    let at = delphi
        .checked_next_multiple_of(alignment)
        .filter(|&at| at <= RESERVED - pointer)
        .ok_or_else(|| {
            format!("the Delphi threadvar block has {delphi} bytes, more than {RESERVED}")
        })?;
    let values = address(&image, table + 32, pointer)?;
    let template_start = values
        .checked_sub(at)
        .ok_or("invalid thread-local values address")?;
    let template = file_offset(template_start, at + size)
        .ok_or("the thread-local values are not in the file")?;
    if range(&image, template, at)?.iter().any(|&byte| byte != 0) {
        return Err("the bytes before the thread-local values are not zero".into());
    }
    for index in 0..count {
        let entry = table + HEADER + ENTRY * index;
        let field = file_offset(address(&image, entry, pointer)?, 4)
            .ok_or("a thread-local field is not in the file")?;
        let value = (at as u32).wrapping_add(u32_at(&image, entry + 8)? as u32);
        write_u32(&mut image, field, value as usize)?;
    }
    // Delphi ends its empty callback list with the zero alignment field, which
    // this step writes. A reserved zero before the values ends the list instead.
    let callbacks = address(&image, directory + 3 * pointer, pointer)?;
    if let Some(list) = file_offset(callbacks, pointer)
        && address(&image, list, pointer)? == 0
    {
        write_address(
            &mut image,
            directory + 3 * pointer,
            pointer,
            values
                .checked_sub(pointer)
                .ok_or("invalid thread-local values address")?,
        )?;
    }
    write_address(&mut image, directory, pointer, template_start)?;
    let template_end = values
        .checked_add(size)
        .ok_or("invalid thread-local values address")?;
    write_address(&mut image, directory + pointer, pointer, template_end)?;
    write_u32(&mut image, directory + 4 * pointer, 0)?;
    let align = (alignment.ilog2() as usize + 1) << 20;
    write_u32(&mut image, directory + 4 * pointer + 4, align)?;
    // The checksum of the unchanged image no longer applies.
    write_u32(&mut image, optional + 64, 0)?;
    Ok(image)
}

fn address(data: &[u8], offset: usize, pointer: usize) -> Result<usize, String> {
    let mut bytes = [0; 8];
    bytes[..pointer].copy_from_slice(range(data, offset, pointer)?);
    usize::try_from(u64::from_le_bytes(bytes)).map_err(|_| "address overflow".into())
}

fn write_address(
    data: &mut [u8],
    offset: usize,
    pointer: usize,
    value: usize,
) -> Result<(), String> {
    range(data, offset, pointer)?;
    data[offset..offset + pointer].copy_from_slice(&(value as u64).to_le_bytes()[..pointer]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An x64 object with `.text` fields that refer to external symbols in
    /// `.tls$` sections. Each value is `(name, addend)`, one section each.
    fn object_with(values: &[(&str, i32)]) -> Vec<u8> {
        let mut source = vec![0; 20];
        source[..2].copy_from_slice(&(X64 as u16).to_le_bytes());
        let mut symbols = Vec::new();
        let mut strings = vec![0; 4];
        let mut sections = Vec::new();
        let mut code = Vec::new();
        let mut relocations = Vec::new();
        for (index, &(name, addend)) in values.iter().enumerate() {
            sections.push(data_section(b".tls$", vec![0; 16], Vec::new(), 16).unwrap());
            let symbol = add_symbol(&mut symbols, &mut strings, name, index + 2, 0, 2).unwrap();
            relocations.push(Relocation {
                offset: code.len(),
                symbol,
                kind: SECREL,
            });
            code.extend_from_slice(&addend.to_le_bytes());
        }
        let text = data_section(b".text", code, relocations, 1).unwrap();
        sections.insert(0, text);
        object::write(&source, sections, symbols, strings).unwrap()
    }

    fn table_values(object: &[u8]) -> Vec<usize> {
        let coff = Coff::parse(object).unwrap();
        let table = &coff.sections.last().unwrap().raw;
        (0..u32_at(table, 20).unwrap())
            .map(|index| u32_at(table, HEADER + ENTRY * index + 8).unwrap())
            .collect()
    }

    #[test]
    fn copies_of_one_value_share_the_last_definition() {
        let output = prepare(&object_with(&[("shared", 0), ("shared", 0)])).unwrap();
        assert_eq!(table_values(&output), [16, 16]);
    }

    #[test]
    fn an_addend_can_be_negative() {
        let output = prepare(&object_with(&[("values", -4)])).unwrap();
        assert_eq!(table_values(&output), [0xffff_fffc]);
    }

    #[test]
    fn tls_callbacks_are_rejected() {
        let mut source = vec![0; 20];
        source[..2].copy_from_slice(&(X64 as u16).to_le_bytes());
        let section = data_section(b".CRT$XLB", vec![0; 8], Vec::new(), 8).unwrap();
        let object = object::write(&source, vec![section], Vec::new(), vec![0; 4]).unwrap();
        let error = prepare(&object).unwrap_err();
        assert!(error.contains("TLS callbacks"), "{error}");
    }

    #[test]
    fn a_damaged_table_alignment_is_an_error() {
        let (pe, optional, headers, raw) = (0x40, 0x58, 0x58 + 240, 0x200);
        let mut image = vec![0; raw + HEADER];
        write_u32(&mut image, 60, pe).unwrap();
        image[pe..pe + 4].copy_from_slice(b"PE\0\0");
        write_u16(&mut image, pe + 6, 1).unwrap();
        write_u16(&mut image, pe + 20, 240).unwrap();
        write_u16(&mut image, optional, 0x20b).unwrap();
        write_u32(&mut image, headers + 16, HEADER).unwrap();
        write_u32(&mut image, headers + 20, raw).unwrap();
        image[raw..raw + 16].copy_from_slice(MAGIC);
        write_u32(&mut image, raw + 24, 8).unwrap();
        let error = apply(image).unwrap_err();
        assert!(error.contains("alignment 0"), "{error}");
    }
}
