use crate::{object, range, u16_at, u32_at};

pub struct Coff<'a> {
    pub data: &'a [u8],
    pub machine: usize,
    pub symbol_pointer: usize,
    pub symbol_count: usize,
    pub strings: &'a [u8],
    pub sections: Vec<object::Section>,
    pub symbols: Vec<Symbol>,
}

pub struct Symbol {
    pub index: usize,
    pub name: Vec<u8>,
    pub value: usize,
    pub section: i32,
    pub kind: usize,
    pub storage: u8,
    pub auxiliary: usize,
}

/// BSS has no bytes in the file, so its raw data pointer has no meaning.
/// `llvm-objcopy` writes one for i386.
pub fn is_bss(header: &[u8; 40]) -> Result<bool, String> {
    Ok(u32_at(header, 36)? & 0x80 != 0)
}

impl<'a> Coff<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, String> {
        let machine = u16_at(data, 0)?;
        let count = u16_at(data, 2)?;
        if !matches!(machine, 0x14c | 0x8664) || count == 0 || u16_at(data, 16)? != 0 {
            return Err("expected classic i686 or x64 COFF object".into());
        }
        range(data, 20, count * 40)?;
        let symbol_pointer = u32_at(data, 8)?;
        let symbol_count = u32_at(data, 12)?;
        if symbol_pointer < 20 + count * 40 {
            return Err("invalid COFF symbol pointer".into());
        }
        let strings_at = symbol_pointer
            .checked_add(
                symbol_count
                    .checked_mul(18)
                    .ok_or("symbol count overflow")?,
            )
            .ok_or("symbol offset overflow")?;
        let size = u32_at(data, strings_at)?;
        if size < 4 || strings_at.checked_add(size) != Some(data.len()) {
            return Err("invalid COFF string table".into());
        }
        let strings = range(data, strings_at, size)?;
        let mut sections = Vec::with_capacity(count);
        for n in 0..count {
            let header: [u8; 40] = range(data, 20 + n * 40, 40)?.try_into().unwrap();
            object::section_name(&header[..8], strings)?;
            let size = u32_at(&header, 16)?;
            let pointer = u32_at(&header, 20)?;
            let bss = is_bss(&header)?;
            if bss && u16_at(&header, 32)? != 0 {
                return Err("BSS has relocations".into());
            }
            if !bss
                && size > 0
                && (pointer == 0
                    || pointer
                        .checked_add(size)
                        .is_none_or(|end| end > symbol_pointer))
            {
                return Err("invalid COFF raw range".into());
            }
            let relocations = object::read_relocations(data, &header)?;
            let relocation_at = u32_at(&header, 24)?;
            if !relocations.is_empty()
                && relocation_at
                    .checked_add(relocations.len() * 10)
                    .is_none_or(|end| end > symbol_pointer)
            {
                return Err("invalid COFF relocation range".into());
            }
            sections.push(object::Section {
                header,
                raw: if bss || pointer == 0 {
                    Vec::new()
                } else {
                    range(data, pointer, size)?.to_vec()
                },
                relocations,
            });
        }
        let mut symbols = Vec::new();
        let mut index = 0;
        while index < symbol_count {
            let row = range(data, symbol_pointer + index * 18, 18)?;
            let auxiliary = row[17] as usize;
            if index + 1 + auxiliary > symbol_count {
                return Err("invalid COFF auxiliary count".into());
            }
            symbols.push(Symbol {
                index,
                name: object::symbol_name(&row[..8], strings)?.to_vec(),
                value: u32_at(row, 8)?,
                section: object::section_number(u16_at(row, 12)?),
                kind: u16_at(row, 14)?,
                storage: row[16],
                auxiliary,
            });
            index += 1 + auxiliary;
        }
        Ok(Self {
            data,
            machine,
            symbol_pointer,
            symbol_count,
            strings,
            sections,
            symbols,
        })
    }
    pub fn name(&self, n: usize) -> Result<&[u8], String> {
        object::section_name(
            &self
                .sections
                .get(n.checked_sub(1).ok_or("zero section")?)
                .ok_or("section out of bounds")?
                .header[..8],
            self.strings,
        )
    }
    pub fn symbol(&self, n: usize) -> Result<&Symbol, String> {
        self.symbols
            .iter()
            .find(|s| s.index == n)
            .ok_or_else(|| format!("invalid symbol index {n}"))
    }
    pub fn record(&self, s: &Symbol) -> Result<&[u8], String> {
        range(
            self.data,
            self.symbol_pointer + s.index * 18,
            (s.auxiliary + 1) * 18,
        )
    }
}
