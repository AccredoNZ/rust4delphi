use super::{range, u16_at, u32_at, write_u16, write_u32};
use crate::object::{
    Relocation, Section, read_relocations, section_name, section_number, symbol_name,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};

const RELOCATION_OVERFLOW: usize = 0x01000000;
const MAX_RELOCATIONS: usize = 0xffff;
/// The section flag `IMAGE_SCN_CNT_UNINITIALIZED_DATA`.
const UNINITIALIZED: usize = 0x80;
/// The section flag `IMAGE_SCN_LNK_COMDAT`.
const COMDAT: usize = 0x1000;
/// The COMDAT selection `IMAGE_COMDAT_SELECT_ASSOCIATIVE`.
const ASSOCIATIVE: u8 = 5;
/// Uninitialized read-write data, 16-byte aligned.
const COMMON_SECTION_FLAGS: usize = 0xc050_0080;
/// The alignment of each common symbol, the value of `COMMON_SECTION_FLAGS`.
const COMMON_ALIGNMENT: usize = 16;

#[derive(Clone)]
struct Symbol {
    name: Vec<u8>,
    section: i32,
    storage: usize,
    auxiliary: usize,
    value: usize,
    kind: usize,
}

struct Parsed {
    data: Vec<u8>,
    machine: usize,
    stamp: usize,
    flags: usize,
    symbol_pointer: usize,
    symbol_count: usize,
    strings: Vec<u8>,
    headers: Vec<[u8; 40]>,
    symbols: HashMap<usize, Symbol>,
}

impl Parsed {
    fn new(data: Vec<u8>) -> Result<Self, String> {
        let machine = u16_at(&data, 0)?;
        let count = u16_at(&data, 2)?;
        if machine == 0 && count == 0xffff {
            return Err("BigObj input is not supported".into());
        }
        if !matches!(machine, 0x8664 | 0x014c) || u16_at(&data, 16)? != 0 {
            return Err("expected a valid x86-64 or i386 COFF object".into());
        }
        range(&data, 20, count * 40)?;
        let stamp = u32_at(&data, 4)?;
        let symbol_pointer = u32_at(&data, 8)?;
        let symbol_count = u32_at(&data, 12)?;
        let flags = u16_at(&data, 18)?;
        let string_start = symbol_pointer + symbol_count * 18;
        let string_size = u32_at(&data, string_start)?;
        if string_size < 4 {
            return Err("invalid COFF string table".into());
        }
        let strings = range(&data, string_start, string_size)?.to_vec();
        let mut headers = Vec::with_capacity(count);
        for index in 0..count {
            headers.push(range(&data, 20 + index * 40, 40)?.try_into().unwrap());
        }
        let mut symbols = HashMap::new();
        let mut index = 0;
        while index < symbol_count {
            let position = symbol_pointer + index * 18;
            let row = range(&data, position, 18)?;
            let auxiliary = row[17] as usize;
            if index + 1 + auxiliary > symbol_count {
                return Err("COFF auxiliary symbols exceed symbol table".into());
            }
            symbols.insert(
                index,
                Symbol {
                    name: symbol_name(&row[..8], &strings)?.to_vec(),
                    section: section_number(u16_at(row, 12)?),
                    storage: row[16] as usize,
                    auxiliary,
                    value: u32_at(row, 8)?,
                    kind: u16_at(row, 14)?,
                },
            );
            index += 1 + auxiliary;
        }
        Ok(Self {
            data,
            machine,
            stamp,
            flags,
            symbol_pointer,
            symbol_count,
            strings,
            headers,
            symbols,
        })
    }
}

fn private_alias(name: &[u8]) -> Vec<u8> {
    if name.len() > 255 {
        let digest = Sha256::digest(name);
        let mut alias = b"__r".to_vec();
        for byte in &digest[..10] {
            alias.extend_from_slice(format!("{byte:02x}").as_bytes());
        }
        alias
    } else {
        name.to_vec()
    }
}

fn weak_aliases(objects: &[Parsed]) -> Result<HashMap<Vec<u8>, Vec<u8>>, String> {
    let mut aliases = HashMap::new();
    let mut definitions = HashSet::new();
    for object in objects {
        for (&index, symbol) in &object.symbols {
            if symbol.storage == 2 && symbol.section > 0 {
                definitions.insert(symbol.name.clone());
            }
            if symbol.storage != 105 || symbol.auxiliary == 0 {
                continue;
            }
            let position = object.symbol_pointer + (index + 1) * 18;
            let target = u32_at(&object.data, position)?;
            let characteristics = u32_at(&object.data, position + 4)?;
            let Some(fallback) = object.symbols.get(&target) else {
                continue;
            };
            if !matches!(characteristics, 1..=3) || !matches!(fallback.storage, 2 | 105) {
                continue;
            }
            if let Some(prior) = aliases.insert(symbol.name.clone(), fallback.name.clone())
                && prior != fallback.name
            {
                return Err("conflicting COFF weak-external aliases".into());
            }
        }
    }
    let mut resolved = HashMap::new();
    for name in aliases.keys() {
        let mut seen = HashSet::new();
        let mut target = name.clone();
        while let Some(next) = aliases.get(&target) {
            if definitions.contains(&target) {
                break;
            }
            if !seen.insert(target.clone()) {
                return Err("cyclic COFF weak-external aliases".into());
            }
            target = next.clone();
        }
        if !definitions.contains(name) && definitions.contains(&target) {
            resolved.insert(name.clone(), target);
        }
    }
    Ok(resolved)
}

/// Storage for the C common symbols, undefined externals whose value is their
/// size. `dcc` gives them none.
#[derive(Default)]
struct Commons {
    /// The offset in the new BSS section, by the symbol index that defines it.
    offsets: HashMap<usize, usize>,
    size: usize,
}

/// The one-based numbers of the COMDAT `.text` sections of one object that only
/// unwind and debug data refer to. No code can reach them.
fn find_unreachable_sections(object: &Parsed) -> Result<HashSet<usize>, String> {
    let mut reachable = HashSet::new();
    for symbol in object.symbols.values() {
        if matches!(symbol.storage, 2 | 105) && symbol.section > 0 {
            reachable.insert(symbol.section as usize);
        }
    }
    let mut code = Vec::new();
    for (index, header) in object.headers.iter().enumerate() {
        let name = section_name(&header[..8], &object.strings)?;
        if name.starts_with(b".text") && u32_at(header, 36)? & COMDAT != 0 {
            code.push(index + 1);
        }
        if name.starts_with(b".pdata") || name.starts_with(b".debug") {
            continue;
        }
        for relocation in read_relocations(&object.data, header)? {
            let target = object.symbols.get(&relocation.symbol);
            if let Some(target) = target.filter(|target| target.section > 0)
                && target.section as usize != index + 1
            {
                reachable.insert(target.section as usize);
            }
        }
    }
    code.retain(|section| !reachable.contains(section));
    Ok(code.into_iter().collect())
}

/// The one-based numbers of the `.pdata` sections of code that `dcc` links but
/// never runs.
///
/// Objects that define one inline function each bring a COMDAT copy of it. The
/// Microsoft linker keeps one copy. `dcc` keeps every `.pdata` section, and each
/// one resolves to the last definition, so the exception records overlap. `dcc`
/// also keeps functions that nothing refers to, and identical ones cannot be told
/// apart in the linked image.
fn find_unused_unwind_sections(objects: &[Parsed]) -> Result<HashSet<usize>, String> {
    let mut copies: HashMap<&[u8], Vec<usize>> = HashMap::new();
    let mut section_base = 0;
    for object in objects {
        for symbol in object.symbols.values() {
            if symbol.storage != 2 || symbol.section <= 0 {
                continue;
            }
            let section = symbol.section as usize;
            let header = object
                .headers
                .get(section - 1)
                .ok_or("COFF symbol references an invalid section")?;
            if u32_at(header, 36)? & COMDAT != 0 {
                copies
                    .entry(&symbol.name)
                    .or_default()
                    .push(section_base + section);
            }
        }
        section_base += object.headers.len();
    }
    for sections in copies.values_mut() {
        sections.sort_unstable();
        sections.pop();
    }
    let mut unused: HashSet<usize> = copies.into_values().flatten().collect();
    section_base = 0;
    for object in objects {
        unused.extend(
            find_unreachable_sections(object)?
                .into_iter()
                .map(|section| section_base + section),
        );
        section_base += object.headers.len();
    }
    let mut found = HashSet::new();
    section_base = 0;
    for object in objects {
        for (&index, symbol) in &object.symbols {
            if symbol.storage != 3 || symbol.auxiliary == 0 || symbol.section <= 0 {
                continue;
            }
            let section = symbol.section as usize;
            let Some(header) = object.headers.get(section - 1) else {
                continue;
            };
            let name = section_name(&header[..8], &object.strings)?;
            if symbol.name != name || !name.starts_with(b".pdata") {
                continue;
            }
            // The section definition record: number at 12, selection at 14.
            let definition = range(&object.data, object.symbol_pointer + (index + 1) * 18, 18)?;
            if definition[14] == ASSOCIATIVE
                && unused.contains(&(section_base + u16_at(definition, 12)?))
            {
                found.insert(section_base + section);
            }
        }
        section_base += object.headers.len();
    }
    Ok(found)
}

fn append_name(strings: &mut Vec<u8>, name: &[u8]) -> usize {
    let offset = strings.len();
    strings.extend_from_slice(name);
    strings.push(0);
    offset
}

fn python_bytes_repr(name: &[u8]) -> String {
    let quote = if name.contains(&b'\'') && !name.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut value = format!("b{quote}");
    for &byte in name {
        match byte {
            b'\\' => value.push_str("\\\\"),
            b'\n' => value.push_str("\\n"),
            b'\r' => value.push_str("\\r"),
            b'\t' => value.push_str("\\t"),
            x if x == quote as u8 => {
                value.push('\\');
                value.push(quote);
            }
            32..=126 => value.push(byte as char),
            _ => value.push_str(&format!("\\x{byte:02x}")),
        }
    }
    value.push(quote);
    value
}

pub fn combine(inputs: Vec<Vec<u8>>) -> Result<Vec<u8>, String> {
    if inputs.is_empty() {
        return Err("at least one COFF object is required".into());
    }
    let objects = inputs
        .into_iter()
        .map(Parsed::new)
        .collect::<Result<Vec<_>, _>>()?;
    let machine = objects[0].machine;
    if objects.iter().any(|object| object.machine != machine) {
        return Err("cannot combine COFF objects for different machines".into());
    }
    let original_names: HashSet<&[u8]> = objects
        .iter()
        .flat_map(|object| object.symbols.values().map(|symbol| symbol.name.as_slice()))
        .collect();
    let weak = weak_aliases(&objects)?;
    let mut definitions: HashMap<Vec<u8>, Vec<usize>> = HashMap::new();
    let mut locations: HashMap<Vec<u8>, Vec<(usize, usize, usize)>> = HashMap::new();
    // The largest size and the first symbol index of each common name.
    let mut common_names: BTreeMap<Vec<u8>, (usize, usize)> = BTreeMap::new();
    // Names with a definition that is not a COMDAT copy.
    let mut single_definition = HashSet::new();
    let mut section_base = 0;
    let mut symbol_base = 0;
    for object in &objects {
        for (&index, symbol) in &object.symbols {
            if symbol.storage == 2 && symbol.section == 0 && symbol.value > 0 {
                let name = private_alias(weak.get(&symbol.name).unwrap_or(&symbol.name));
                let common = common_names.entry(name).or_insert((0, usize::MAX));
                common.0 = common.0.max(symbol.value);
                common.1 = common.1.min(symbol_base + index);
            }
            if symbol.storage == 2 && symbol.section > 0 {
                let name = weak.get(&symbol.name).unwrap_or(&symbol.name);
                let name = private_alias(name);
                let header = object
                    .headers
                    .get(symbol.section as usize - 1)
                    .ok_or("COFF symbol references an invalid section")?;
                if u32_at(header, 36)? & COMDAT == 0 {
                    single_definition.insert(name.clone());
                }
                definitions
                    .entry(name.clone())
                    .or_default()
                    .push(symbol_base + index);
                locations.entry(name).or_default().push((
                    section_base + symbol.section as usize,
                    symbol.value,
                    symbol.kind,
                ));
            }
        }
        section_base += object.headers.len();
        symbol_base += object.symbol_count;
    }
    let mut strong = definitions
        .iter()
        .filter(|(_, indexes)| indexes.len() == 1)
        .map(|(name, indexes)| (name.clone(), indexes[0]))
        .collect::<HashMap<_, _>>();
    // The definition that a name binds to: the only one, or one COMDAT copy.
    // Other duplicate definitions bind to nothing.
    let mut definition_indexes = definitions
        .iter()
        .filter(|(name, indexes)| indexes.len() == 1 || !single_definition.contains(*name))
        .filter_map(|(name, indexes)| Some((name.clone(), *indexes.iter().min()?)))
        .collect::<HashMap<_, _>>();
    let common_section = section_base + 1;
    let mut commons = Commons::default();
    for (name, (size, index)) in common_names {
        if definitions.contains_key(&name) {
            continue;
        }
        commons.offsets.insert(index, commons.size);
        commons.size += size.next_multiple_of(COMMON_ALIGNMENT);
        definition_indexes.insert(name.clone(), index);
        strong.insert(name, index);
    }
    // `dcc` takes the last symbol table entry for a name, so an undefined entry
    // after the definition hides the definition. Gives that definition.
    let find_hidden_definition = |symbol: &Symbol, index: usize| {
        if symbol.storage != 2 || symbol.section != 0 || commons.offsets.contains_key(&index) {
            return None;
        }
        let name = private_alias(weak.get(&symbol.name).unwrap_or(&symbol.name));
        definition_indexes
            .get(&name)
            .copied()
            .filter(|&definition| definition < index)
    };
    let unused_unwind = find_unused_unwind_sections(&objects)?;
    let strong_locations = locations
        .iter()
        .filter(|(_, found)| found.len() == 1)
        .map(|(name, found)| (name.clone(), found[0]))
        .collect::<HashMap<_, _>>();
    let mut sections = Vec::new();
    let mut symbols = Vec::new();
    let mut strings = vec![0u8; 4];
    let mut aliases = HashMap::new();
    section_base = 0;
    symbol_base = 0;
    for (input_index, object) in objects.iter().enumerate() {
        let string_base = strings.len();
        strings.extend_from_slice(&object.strings[4..]);
        let section_names = object
            .headers
            .iter()
            .map(|header| section_name(&header[..8], &object.strings).map(ToOwned::to_owned))
            .collect::<Result<Vec<_>, _>>()?;
        let text_sections = section_names
            .iter()
            .enumerate()
            .filter_map(|(index, name)| name.starts_with(b".text").then_some(index + 1))
            .collect::<Vec<_>>();
        let mut obj_symbols = range(
            &object.data,
            object.symbol_pointer,
            object.symbol_count * 18,
        )?
        .to_vec();
        let mut index = 0;
        while index < object.symbol_count {
            let position = index * 18;
            let raw_name = range(&obj_symbols, position, 8)?.to_vec();
            let source_name = symbol_name(&raw_name, &object.strings)?.to_vec();
            let mut value = u32_at(&obj_symbols, position + 8)?;
            let old_section = section_number(u16_at(&obj_symbols, position + 12)?);
            let mut section = old_section;
            let mut kind = u16_at(&obj_symbols, position + 14)?;
            let mut storage = obj_symbols[position + 16] as usize;
            let mut auxiliary = obj_symbols[position + 17] as usize;
            if index + 1 + auxiliary > object.symbol_count {
                return Err("COFF auxiliary symbols exceed symbol table".into());
            }
            let mut global = false;
            let mut resolved_name = None;
            if storage == 105 && auxiliary != 0 {
                let fallback_index = u32_at(&obj_symbols, position + 18)?;
                let characteristics = u32_at(&obj_symbols, position + 22)?;
                if let Some(fallback) = object.symbols.get(&fallback_index) {
                    let fallback_name = weak.get(&fallback.name).unwrap_or(&fallback.name);
                    let fallback_key = private_alias(fallback_name);
                    let target = if matches!(characteristics, 1..=3)
                        && fallback.storage == 2
                        && strong.contains_key(&fallback_key)
                    {
                        if fallback.section > 0 {
                            Some((
                                section_base + fallback.section as usize,
                                fallback.value,
                                fallback.kind,
                            ))
                        } else {
                            strong_locations.get(&fallback_key).copied()
                        }
                    } else {
                        None
                    };
                    if let Some((target_section, target_value, target_kind)) = target {
                        let hash_input =
                            format!("{input_index}:{index}:{}", python_bytes_repr(&source_name));
                        let digest = Sha256::digest(hash_input.as_bytes());
                        let mut local = b"__weak_local_".to_vec();
                        for byte in &digest[..6] {
                            local.extend_from_slice(format!("{byte:02x}").as_bytes());
                        }
                        let offset = append_name(&mut strings, &local);
                        section = target_section as i32;
                        value = target_value;
                        kind = target_kind;
                        storage = 3;
                        auxiliary = 0;
                        global = true;
                        resolved_name = Some(local);
                        obj_symbols[position..position + 18].fill(0);
                        write_u32(&mut obj_symbols, position + 4, offset)?;
                        write_u32(&mut obj_symbols, position + 8, value)?;
                        write_u16(&mut obj_symbols, position + 12, section as usize)?;
                        write_u16(&mut obj_symbols, position + 14, kind)?;
                        obj_symbols[position + 16] = 3;
                        obj_symbols[position + 18..position + 36].fill(0);
                        obj_symbols[position + 18..position + 26].copy_from_slice(b"WkPad000");
                        let pad = text_sections
                            .first()
                            .copied()
                            .or_else(|| (fallback.section > 0).then_some(fallback.section as usize))
                            .ok_or(
                                "weak-external member has no live section for its padding symbol",
                            )?;
                        write_u16(&mut obj_symbols, position + 18 + 12, pad)?;
                        obj_symbols[position + 18 + 16] = 3;
                    }
                }
            }
            if let Some(&offset) = commons.offsets.get(&(symbol_base + index)) {
                section = common_section as i32;
                if section > 0xfffd {
                    return Err("combined COFF section index exceeds classic COFF range".into());
                }
                global = true;
                write_u32(&mut obj_symbols, position + 8, offset)?;
                write_u16(&mut obj_symbols, position + 12, common_section)?;
            } else if object
                .symbols
                .get(&index)
                .and_then(|symbol| find_hidden_definition(symbol, symbol_base + index))
                .is_some()
            {
                // An absolute static symbol with a private name. Its table
                // index stays, so no other index changes.
                section = -1;
                storage = 3;
                global = true;
                resolved_name = Some(format!("__resolved_{}", symbol_base + index).into_bytes());
                write_u32(&mut obj_symbols, position + 8, 0)?;
                write_u16(&mut obj_symbols, position + 12, 0xffff)?;
                obj_symbols[position + 16] = 3;
            }
            if section > 0 && !global {
                section += section_base as i32;
                if section > 0xfffd {
                    return Err("combined COFF section index exceeds classic COFF range".into());
                }
                write_u16(&mut obj_symbols, position + 12, section as usize)?;
            }
            let current_name = resolved_name
                .unwrap_or_else(|| weak.get(&source_name).unwrap_or(&source_name).clone());
            if current_name != source_name {
                let offset = append_name(&mut strings, &current_name);
                obj_symbols[position..position + 4].fill(0);
                write_u32(&mut obj_symbols, position + 4, offset)?;
            } else if raw_name[..4] == [0; 4] {
                let old_offset = u32_at(&raw_name, 4)?;
                if old_offset < 4 || old_offset >= object.strings.len() {
                    return Err("invalid COFF symbol string offset".into());
                }
                write_u32(&mut obj_symbols, position + 4, string_base + old_offset - 4)?;
            }
            let alias = private_alias(&current_name);
            if alias != current_name {
                if original_names.contains(alias.as_slice()) {
                    return Err("Rust symbol alias collides with an existing symbol".into());
                }
                if let Some(previous) = aliases.insert(alias.clone(), current_name.clone())
                    && previous != current_name
                {
                    return Err("Rust symbol alias hash collision".into());
                }
                let offset = append_name(&mut strings, &alias);
                obj_symbols[position..position + 4].fill(0);
                write_u32(&mut obj_symbols, position + 4, offset)?;
            }
            if auxiliary != 0 && storage == 105 {
                let target = u32_at(&obj_symbols, position + 18)?;
                if target >= object.symbol_count {
                    return Err("invalid COFF weak-external target index".into());
                }
                let definition = object
                    .symbols
                    .get(&target)
                    .and_then(|fallback| find_hidden_definition(fallback, symbol_base + target));
                write_u32(
                    &mut obj_symbols,
                    position + 18,
                    definition.unwrap_or(target + symbol_base),
                )?;
            }
            if auxiliary != 0
                && storage == 3
                && old_section > 0
                && value == 0
                && kind == 0
                && current_name == section_names[old_section as usize - 1]
            {
                let associated = section_number(u16_at(&obj_symbols, position + 30)?);
                if associated > 0 {
                    let new_associated = associated as usize + section_base;
                    if new_associated > 0xfffd {
                        return Err(
                            "combined associative COMDAT section index exceeds classic COFF range"
                                .into(),
                        );
                    }
                    write_u16(&mut obj_symbols, position + 30, new_associated)?;
                }
            }
            index += 1 + auxiliary;
        }
        for (section_index, original) in object.headers.iter().enumerate() {
            let mut header = *original;
            let raw_name = &header[..8];
            let trimmed = raw_name
                .iter()
                .rposition(|byte| *byte != 0)
                .map_or(&raw_name[..0], |end| &raw_name[..=end]);
            if let Some(offset) = trimmed.strip_prefix(b"/")
                && offset.iter().all(|byte| byte.is_ascii_digit())
            {
                let old_offset = std::str::from_utf8(offset)
                    .map_err(|error| error.to_string())?
                    .parse::<usize>()
                    .map_err(|error| error.to_string())?;
                if old_offset < 4 || old_offset >= object.strings.len() {
                    return Err("invalid COFF section-name string offset".into());
                }
                let encoded = format!("/{}", string_base + old_offset - 4);
                if encoded.len() > 8 {
                    return Err(
                        "combined COFF section-name offset no longer fits its header".into(),
                    );
                }
                header[..8].fill(0);
                header[..encoded.len()].copy_from_slice(encoded.as_bytes());
            }
            let pointer = u32_at(&header, 20)?;
            let size = u32_at(&header, 16)?;
            let unused = unused_unwind.contains(&(section_base + section_index + 1));
            if unused {
                write_u32(&mut header, 16, 0)?;
            }
            // BSS has no bytes in the file, so its pointer has no meaning.
            let raw = if unused || pointer == 0 || u32_at(&header, 36)? & UNINITIALIZED != 0 {
                Vec::new()
            } else {
                range(&object.data, pointer, size)
                    .map_err(|_| {
                        format!(
                            "truncated COFF section data for section {}",
                            section_index + 1
                        )
                    })?
                    .to_vec()
            };
            let mut rebased = Vec::new();
            let relocations = if unused {
                Vec::new()
            } else {
                read_relocations(&object.data, original)?
            };
            for relocation in relocations {
                if relocation.symbol >= object.symbol_count {
                    return Err("COFF relocation references an invalid symbol index".into());
                }
                let target = object.symbols.get(&relocation.symbol);
                let replacement = target.and_then(|target| {
                    let target_name = weak.get(&target.name).unwrap_or(&target.name);
                    (target.section == 0 && matches!(target.storage, 2 | 105))
                        .then(|| strong.get(&private_alias(target_name)).copied())
                        .flatten()
                        .or_else(|| find_hidden_definition(target, symbol_base + relocation.symbol))
                });
                rebased.push(Relocation {
                    offset: relocation.offset,
                    symbol: replacement.unwrap_or(relocation.symbol + symbol_base),
                    kind: relocation.kind,
                });
            }
            sections.push(Section {
                header,
                raw,
                relocations: rebased,
            });
        }
        symbols.extend_from_slice(&obj_symbols);
        section_base += object.headers.len();
        symbol_base += object.symbol_count;
        if section_base > 0xfffd || symbol_base > 0xffff_ffff {
            return Err("combined COFF object exceeds classic header limits".into());
        }
    }
    if commons.size > 0 {
        let mut header = [0u8; 40];
        header[..4].copy_from_slice(b".bss");
        write_u32(&mut header, 16, commons.size)?;
        write_u32(&mut header, 36, COMMON_SECTION_FLAGS)?;
        sections.push(Section {
            header,
            raw: Vec::new(),
            relocations: Vec::new(),
        });
    }
    let string_size = strings.len();
    write_u32(&mut strings, 0, string_size)?;
    let mut output = vec![0u8; 20 + 40 * sections.len()];
    let section_count = sections.len();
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
    let pointer = output.len();
    output.extend_from_slice(&symbols);
    output.extend_from_slice(&strings);
    write_u16(&mut output, 0, machine)?;
    write_u16(&mut output, 2, section_count)?;
    write_u32(&mut output, 4, objects[0].stamp)?;
    write_u32(&mut output, 8, pointer)?;
    write_u32(&mut output, 12, symbol_base)?;
    write_u16(&mut output, 16, 0)?;
    write_u16(&mut output, 18, objects[0].flags)?;
    Ok(output)
}

pub fn symbol_aliases(
    inputs: &[Vec<u8>],
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut aliases = std::collections::BTreeMap::new();
    for input in inputs {
        let object = Parsed::new(input.clone())?;
        for symbol in object.symbols.values() {
            let alias = private_alias(&symbol.name);
            if alias == symbol.name {
                continue;
            }
            let alias = String::from_utf8(alias).map_err(|e| e.to_string())?;
            let original = String::from_utf8(symbol.name.clone()).map_err(|e| e.to_string())?;
            if aliases
                .insert(alias, original.clone())
                .is_some_and(|previous| previous != original)
            {
                return Err("Rust symbol alias hash collision".into());
            }
        }
    }
    Ok(aliases)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coff::{self, Coff};

    /// An x64 object with one `.text` section that has one relocation for each
    /// symbol. Each symbol is `(name, value, section)`.
    fn object(symbols: &[(&str, u32, u16)]) -> Vec<u8> {
        let relocations = 68;
        let table = relocations + symbols.len() * 10;
        let mut data = vec![0u8; relocations];
        data[..4].copy_from_slice(&[0x64, 0x86, 1, 0]);
        write_u32(&mut data, 8, table).unwrap();
        write_u32(&mut data, 12, symbols.len()).unwrap();
        data[20..25].copy_from_slice(b".text");
        write_u32(&mut data, 36, 8).unwrap();
        write_u32(&mut data, 40, 60).unwrap();
        write_u32(&mut data, 44, relocations).unwrap();
        write_u16(&mut data, 52, symbols.len()).unwrap();
        for index in 0..symbols.len() as u32 {
            data.extend_from_slice(&[0; 4]);
            data.extend_from_slice(&index.to_le_bytes());
            data.extend_from_slice(&4u16.to_le_bytes());
        }
        let mut strings = vec![0u8; 4];
        for &(name, value, section) in symbols {
            data.extend_from_slice(&[0; 4]);
            data.extend_from_slice(&(strings.len() as u32).to_le_bytes());
            data.extend_from_slice(&value.to_le_bytes());
            data.extend_from_slice(&section.to_le_bytes());
            data.extend_from_slice(&[0, 0, 2, 0]);
            append_name(&mut strings, name.as_bytes());
        }
        let size = strings.len();
        write_u32(&mut strings, 0, size).unwrap();
        data.extend_from_slice(&strings);
        data
    }

    fn named<'a>(coff: &'a Coff, name: &str) -> Vec<&'a coff::Symbol> {
        let name = name.as_bytes();
        coff.symbols.iter().filter(|s| s.name == name).collect()
    }

    #[test]
    fn a_later_undefined_entry_does_not_hide_the_definition() {
        let inputs = vec![object(&[("shared", 0, 1)]), object(&[("shared", 0, 0)])];
        let output = combine(inputs).unwrap();
        let coff = Coff::parse(&output).unwrap();
        let found = named(&coff, "shared");
        assert_eq!(found.len(), 1, "entries named shared");
        assert_eq!(found[0].section, 1);
        assert_eq!(coff.sections[1].relocations[0].symbol, found[0].index);
    }

    /// An x64 object with a COMDAT `.text` section, its associative `.pdata`
    /// section, and the symbol `name` with `storage` in the code section.
    fn function(name: &[u8; 8], storage: u8) -> Vec<u8> {
        let symbols = 20 + 2 * 40 + 1 + 12;
        let mut data = vec![0u8; symbols];
        data[..4].copy_from_slice(&[0x64, 0x86, 2, 0]);
        write_u32(&mut data, 8, symbols).unwrap();
        write_u32(&mut data, 12, 3).unwrap();
        for (at, name, size, pointer) in [(20, b".text\0", 1, 100), (60, b".pdata", 12, 101)] {
            data[at..at + 6].copy_from_slice(name);
            write_u32(&mut data, at + 16, size).unwrap();
            write_u32(&mut data, at + 20, pointer).unwrap();
            write_u32(&mut data, at + 36, COMDAT).unwrap();
        }
        for (name, section, storage, auxiliary) in
            [(name, 1u8, storage, 0), (b".pdata\0\0", 2, 3, 1)]
        {
            data.extend_from_slice(name);
            data.extend_from_slice(&[0, 0, 0, 0, section, 0, 0, 0, storage, auxiliary]);
        }
        // The section definition record: number at 12, selection at 14.
        let mut definition = [0u8; 18];
        definition[12] = 1;
        definition[14] = ASSOCIATIVE;
        data.extend_from_slice(&definition);
        data.extend_from_slice(&4u32.to_le_bytes());
        data
    }

    #[test]
    fn only_reachable_code_keeps_its_unwind_record() {
        for (storage, expected) in [(3, 0), (2, 12)] {
            let output = combine(vec![function(b"inline\0\0", storage)]).unwrap();
            let coff = Coff::parse(&output).unwrap();
            assert_eq!(coff.sections[1].raw.len(), expected, "storage {storage}");
        }
    }

    #[test]
    fn common_symbols_get_one_block_of_bss_each() {
        let inputs = vec![
            object(&[("first", 8, 0), ("second", 4, 0)]),
            object(&[("first", 24, 0)]),
        ];
        let output = combine(inputs).unwrap();
        let coff = Coff::parse(&output).unwrap();
        let (first, second) = (named(&coff, "first"), named(&coff, "second"));
        assert_eq!((first.len(), second.len()), (1, 1));
        assert_eq!((first[0].section, first[0].value), (3, 0));
        assert_eq!((second[0].section, second[0].value), (3, 32));
        assert_eq!(coff.name(3).unwrap(), b".bss");
        assert_eq!(u32_at(&coff.sections[2].header, 16).unwrap(), 48);
        assert_eq!(coff.sections[1].relocations[0].symbol, first[0].index);
    }
}
