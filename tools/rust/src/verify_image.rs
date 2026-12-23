use crate::{object, range, u16_at, u32_at};
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
pub(super) struct CoffSection {
    pub name: Vec<u8>,
    pub raw: Vec<u8>,
    pub relocations: Vec<object::Relocation>,
    pub chars: usize,
}

#[derive(Clone)]
pub(super) struct CoffSymbol {
    pub name: Vec<u8>,
    pub value: usize,
    pub section: i32,
    pub kind: usize,
}

pub(super) struct Coff {
    pub sections: Vec<CoffSection>,
    pub symbols: HashMap<usize, CoffSymbol>,
}

impl Coff {
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        let machine = u16_at(data, 0)?;
        let count = u16_at(data, 2)?;
        if machine != 0x8664 || u16_at(data, 16)? != 0 {
            return Err("expected x64 COFF object".into());
        }
        let symbol_pointer = u32_at(data, 8)?;
        let symbol_count = u32_at(data, 12)?;
        let string_start = symbol_pointer
            .checked_add(symbol_count * 18)
            .ok_or("COFF symbol table overflow")?;
        let string_length = u32_at(data, string_start)?;
        let strings = range(data, string_start, string_length)?;
        let mut sections = Vec::with_capacity(count);
        for index in 0..count {
            let header: [u8; 40] = range(data, 20 + index * 40, 40)?.try_into().unwrap();
            let size = u32_at(&header, 16)?;
            let pointer = u32_at(&header, 20)?;
            sections.push(CoffSection {
                name: object::section_name(&header[..8], strings)?.to_vec(),
                raw: if size == 0 {
                    Vec::new()
                } else {
                    range(data, pointer, size)?.to_vec()
                },
                relocations: object::read_relocations(data, &header)?,
                chars: u32_at(&header, 36)?,
            });
        }
        let mut symbols = HashMap::new();
        let mut index = 0;
        while index < symbol_count {
            let row = range(data, symbol_pointer + index * 18, 18)?;
            let auxiliary = row[17] as usize;
            if index + auxiliary >= symbol_count {
                return Err("COFF auxiliary symbols exceed table".into());
            }
            symbols.insert(
                index,
                CoffSymbol {
                    name: object::symbol_name(&row[..8], strings)?.to_vec(),
                    value: u32_at(row, 8)?,
                    section: object::section_number(u16_at(row, 12)?),
                    kind: u16_at(row, 14)?,
                },
            );
            index += 1 + auxiliary;
        }
        Ok(Self { sections, symbols })
    }

    pub fn section(&self, number: usize) -> Result<&CoffSection, String> {
        self.sections
            .get(number.checked_sub(1).ok_or("zero COFF section number")?)
            .ok_or_else(|| format!("invalid COFF section number {number}"))
    }

    pub fn symbol(&self, index: usize) -> Result<&CoffSymbol, String> {
        self.symbols
            .get(&index)
            .ok_or_else(|| format!("invalid COFF symbol index {index}"))
    }
}

pub(super) struct PeSection {
    pub name: Vec<u8>,
    pub rva: usize,
    pub raw: usize,
    pub size: usize,
    pub chars: usize,
}

type Joined = (Vec<u8>, Vec<bool>, HashMap<usize, usize>);

pub(super) struct Pe<'a> {
    pub data: &'a [u8],
    pub optional: usize,
    /// The size of an address in the image.
    pub pointer: usize,
    pub sections: Vec<PeSection>,
}

impl<'a> Pe<'a> {
    /// Parses a PE32+ image.
    pub fn parse(data: &'a [u8]) -> Result<Self, String> {
        let image = Self::parse_any(data)?;
        if image.pointer != 8 {
            return Err("expected PE32+ image".into());
        }
        Ok(image)
    }

    /// Parses a PE32 or PE32+ image.
    pub fn parse_any(data: &'a [u8]) -> Result<Self, String> {
        let pe = u32_at(data, 60)?;
        if range(data, pe, 4)? != b"PE\0\0" {
            return Err("invalid PE signature".into());
        }
        let optional = pe + 24;
        let pointer = match u16_at(data, optional)? {
            0x10b => 4,
            0x20b => 8,
            _ => return Err("expected a PE image".into()),
        };
        let count = u16_at(data, pe + 6)?;
        let headers = optional + u16_at(data, pe + 20)?;
        let mut sections = Vec::with_capacity(count);
        for index in 0..count {
            let header = range(data, headers + index * 40, 40)?;
            let size = u32_at(header, 16)?;
            let raw = u32_at(header, 20)?;
            range(data, raw, size)?;
            let name = header[..8].iter().position(|byte| *byte == 0).unwrap_or(8);
            sections.push(PeSection {
                name: header[..name].to_vec(),
                rva: u32_at(header, 12)?,
                raw,
                size,
                chars: u32_at(header, 36)?,
            });
        }
        Ok(Self {
            data,
            optional,
            pointer,
            sections,
        })
    }

    pub fn section(&self, name: &[u8]) -> Result<&PeSection, String> {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .ok_or_else(|| format!("PE section {} missing", String::from_utf8_lossy(name)))
    }

    pub fn raw_for_rva(&self, rva: usize) -> Result<usize, String> {
        raw_for_range(&self.sections, rva, 1)
            .ok_or_else(|| format!("RVA 0x{rva:x} is not backed by PE bytes"))
    }

    pub fn bytes(&self, section: &PeSection) -> Result<&[u8], String> {
        range(self.data, section.raw, section.size)
    }
}

/// The file offset of `length` bytes at `rva`, if one section holds them all.
pub(super) fn raw_for_range(sections: &[PeSection], rva: usize, length: usize) -> Option<usize> {
    sections.iter().find_map(|section| {
        let at = rva.checked_sub(section.rva)?;
        (at < section.size && length <= section.size - at).then_some(section.raw + at)
    })
}

pub(super) fn mask(section: &CoffSection, minimum_seed: usize) -> Result<Vec<bool>, String> {
    let mut mask = vec![false; section.raw.len()];
    for relocation in &section.relocations {
        let width = match relocation.kind {
            1 => 8,
            2..=9 | 11 | 13 => 4,
            10 => 2,
            12 => 1,
            kind => return Err(format!("unsupported x64 relocation kind {kind}")),
        };
        let end = relocation
            .offset
            .checked_add(width)
            .ok_or("relocation offset overflow")?;
        let bytes = mask
            .get_mut(relocation.offset..end)
            .ok_or("relocation exceeds section")?;
        bytes.fill(true);
    }
    if minimum_seed != 0 && longest_fixed(&mask).0 < minimum_seed {
        return Err(format!(
            "weak section anchor: fewer than {minimum_seed} fixed bytes"
        ));
    }
    Ok(mask)
}

fn longest_fixed(mask: &[bool]) -> (usize, usize) {
    let mut best = (0, 0);
    let mut start = 0;
    for index in 0..=mask.len() {
        if index == mask.len() || mask[index] {
            if index - start >= best.0 {
                best = (index - start, start);
            }
            start = index + 1;
        }
    }
    best
}

pub(super) fn matches(
    haystack: &[u8],
    pattern: &[u8],
    mask: &[bool],
    seed_min: usize,
) -> Result<Vec<usize>, String> {
    if pattern.len() != mask.len() {
        return Err("pattern and mask sizes differ".into());
    }
    let (length, offset) = longest_fixed(mask);
    if length < seed_min {
        return Ok(Vec::new());
    }
    if pattern.len() > haystack.len() {
        return Ok(Vec::new());
    }
    let seed = &pattern[offset..offset + length];
    let mut hits = Vec::new();
    for base in 0..=haystack.len() - pattern.len() {
        if &haystack[base + offset..base + offset + length] == seed
            && match_at(haystack, pattern, mask, base)
        {
            hits.push(base);
        }
    }
    Ok(hits)
}

pub(super) fn match_at(haystack: &[u8], pattern: &[u8], mask: &[bool], base: usize) -> bool {
    base.checked_add(pattern.len())
        .is_some_and(|end| end <= haystack.len())
        && pattern
            .iter()
            .enumerate()
            .all(|(index, byte)| mask[index] || haystack[base + index] == *byte)
}

pub(super) fn joined(coff: &Coff, name: &[u8], seed: usize) -> Result<Joined, String> {
    let mut data = Vec::new();
    let mut masks = Vec::new();
    let mut offsets = HashMap::new();
    for (index, section) in coff.sections.iter().enumerate() {
        if section.name != name {
            continue;
        }
        let bits = (section.chars >> 20) & 15;
        let alignment = if bits == 0 { 1 } else { 1 << (bits - 1) };
        let padding = (alignment - data.len() % alignment) % alignment;
        data.resize(data.len() + padding, 0);
        masks.resize(masks.len() + padding, true);
        offsets.insert(index + 1, data.len());
        data.extend_from_slice(&section.raw);
        masks.extend(mask(section, 0)?);
    }
    if offsets.is_empty() {
        return Err(format!(
            "COFF has no {} contributions",
            String::from_utf8_lossy(name)
        ));
    }
    if longest_fixed(&masks).0 < seed {
        return Err("joined section has too few fixed bytes".into());
    }
    Ok((data, masks, offsets))
}

pub(super) fn map_index(
    data: &str,
    text_rva: usize,
    unit_suffix: bool,
) -> HashMap<String, HashSet<usize>> {
    let mut index = HashMap::<String, HashSet<usize>>::new();
    for line in data.lines() {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        if fields.len() < 2 {
            continue;
        }
        let Some(offset) = fields[0].strip_prefix("0001:") else {
            continue;
        };
        if offset.is_empty() || !offset.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(offset) = usize::from_str_radix(offset, 16) else {
            continue;
        };
        let address = text_rva + offset;
        let name = fields[1];
        index.entry(name.to_owned()).or_default().insert(address);
        if let Some((_, suffix)) = name.rsplit_once("...") {
            index.entry(suffix.to_owned()).or_default().insert(address);
        } else if unit_suffix && let Some((_, suffix)) = name.rsplit_once('.') {
            index.entry(suffix.to_owned()).or_default().insert(address);
        }
    }
    index
}

pub(super) fn section_map_addresses(
    index: &HashMap<String, HashSet<usize>>,
    coff: &Coff,
    section: usize,
) -> HashSet<usize> {
    coff.symbols
        .values()
        .filter(|symbol| symbol.section == section as i32 && symbol.kind == 32)
        .filter_map(|symbol| {
            std::str::from_utf8(&symbol.name)
                .ok()
                .map(|name| (name, symbol.value))
        })
        .flat_map(|(name, value)| {
            index
                .get(name)
                .into_iter()
                .flatten()
                .filter_map(move |address| address.checked_sub(value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn masked_searches_match_bytewise_checks() {
        let mut state = 7281u64;
        let mut byte = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as u8
        };
        for length in 1..128 {
            let pattern = (0..length).map(|_| byte()).collect::<Vec<_>>();
            let mask = (0..length).map(|_| byte() % 2 != 0).collect::<Vec<_>>();
            let mut haystack = (0..256).map(|_| byte()).collect::<Vec<_>>();
            for (index, value) in pattern.iter().enumerate() {
                haystack[80 + index] = if mask[index] { byte() } else { *value };
            }
            let expected = (0..=haystack.len() - pattern.len())
                .filter(|&offset| {
                    pattern
                        .iter()
                        .enumerate()
                        .all(|(i, b)| mask[i] || haystack[offset + i] == *b)
                })
                .collect::<Vec<_>>();
            assert_eq!(matches(&haystack, &pattern, &mask, 0).unwrap(), expected);
            for offset in [0, 7, 80, 128, 256, 257, usize::MAX] {
                let expected = offset
                    .checked_add(length)
                    .is_some_and(|end| end <= haystack.len())
                    && pattern
                        .iter()
                        .enumerate()
                        .all(|(i, b)| mask[i] || haystack[offset + i] == *b);
                assert_eq!(match_at(&haystack, &pattern, &mask, offset), expected);
            }
        }
    }
    #[test]
    fn section_map_anchors_use_nonzero_symbol_offsets() {
        let index = map_index(
            "0001:00000010 Unit.function\n0001:00000130 Unit...?catch$0@function\n0001:00000150 Unit...?dtor$0@function",
            0x1000,
            true,
        );
        let symbol = |name: &[u8], value, section| CoffSymbol {
            name: name.to_vec(),
            value,
            section,
            kind: 32,
        };
        let coff = Coff {
            sections: Vec::new(),
            symbols: HashMap::from([
                (0, symbol(b"function", 0, 1)),
                (1, symbol(b"?catch$0@function", 0x30, 1)),
                (2, symbol(b"?dtor$0@function", 0x50, 1)),
                (3, symbol(b"?catch$0@function", 0x2000, 1)),
                (4, symbol(b"function", 0, 2)),
            ]),
        };
        assert_eq!(
            section_map_addresses(&index, &coff, 1),
            HashSet::from([0x1010, 0x1100])
        );
    }

    #[test]
    fn map_suffix_lookup_retains_distinct_addresses() {
        let index = map_index(
            "0001:00000010 Unit...rust_name\n0001:00000020 Unit.other\n0001:00000030 Unit...rust_name",
            0x1000,
            true,
        );
        assert_eq!(index["rust_name"], HashSet::from([0x1010, 0x1030]));
        assert_eq!(index["other"], HashSet::from([0x1020]));
    }
}
