use crate::{
    coff::Coff,
    object::{self, Relocation, Section},
    range, u16_at, u32_at, write_u16, write_u32,
};
use std::collections::HashMap;

fn alignment(header: &[u8; 40]) -> Result<usize, String> {
    let bits = (u32_at(header, 36)? >> 20) & 15;
    Ok(if bits == 0 { 1 } else { 1 << (bits - 1) })
}
fn rel_tuple(r: &Relocation) -> (usize, usize, usize) {
    (r.offset, r.symbol, r.kind)
}

pub fn merge(data: &[u8]) -> Result<Vec<u8>, String> {
    let coff = Coff::parse(data)?;
    if coff.machine != 0x14c {
        return Err("merge-xdata requires i686 COFF".into());
    }
    let mut offsets = HashMap::new();
    let mut remap = HashMap::new();
    let mut kept = Vec::new();
    let mut payload = Vec::new();
    let mut relocs = Vec::new();
    let mut max_align = 1;
    for (i, s) in coff.sections.iter().enumerate() {
        if coff.name(i + 1)? != b".xdata" {
            remap.insert(i + 1, kept.len() + 1);
            kept.push(s.clone());
            continue;
        }
        let align = alignment(&s.header)?;
        max_align = max_align.max(align);
        payload.resize(crate::aligned(payload.len(), align)?, 0);
        offsets.insert(i + 1, payload.len());
        for r in &s.relocations {
            relocs.push(Relocation {
                offset: r
                    .offset
                    .checked_add(payload.len())
                    .ok_or("relocation offset overflow")?,
                symbol: r.symbol,
                kind: r.kind,
            });
        }
        payload.extend_from_slice(&s.raw);
    }
    if offsets.is_empty() || relocs.len() > 0xffff || kept.len() + 1 > 0x7fff {
        return Err("missing or oversized merged xdata".into());
    }
    let new_number = kept.len() + 1;
    let mut symbols = range(data, coff.symbol_pointer, coff.symbol_count * 18)?.to_vec();
    let mut counts = HashMap::<usize, usize>::new();
    for s in &coff.symbols {
        let at = s.index * 18;
        if s.section > 0 {
            let old = s.section as usize;
            let mapped = if let Some(offset) = offsets.get(&old) {
                write_u32(
                    &mut symbols,
                    at + 8,
                    s.value
                        .checked_add(*offset)
                        .ok_or("symbol value overflow")?,
                )?;
                if s.storage == 3 && s.auxiliary > 0 && s.name == b".xdata" {
                    *counts.entry(old).or_default() += 1;
                    symbols[at + 18..at + 36].fill(0);
                    write_u32(&mut symbols, at + 18, payload.len())?;
                    write_u16(&mut symbols, at + 22, relocs.len())?;
                }
                new_number
            } else {
                let mapped = *remap.get(&old).ok_or("invalid symbol section")?;
                if s.storage == 3 && s.auxiliary > 0 && s.name == coff.name(old)? {
                    let associated = object::section_number(u16_at(&symbols, at + 30)?);
                    if associated > 0 {
                        let n = associated as usize;
                        let parent = if offsets.contains_key(&n) {
                            new_number
                        } else {
                            *remap.get(&n).ok_or("invalid COMDAT parent")?
                        };
                        write_u16(&mut symbols, at + 30, parent)?;
                    }
                }
                mapped
            };
            write_u16(&mut symbols, at + 12, mapped)?;
        }
    }
    if offsets.keys().any(|n| counts.get(n) != Some(&1)) {
        return Err("expected one section symbol per xdata contribution".into());
    }
    let mut header = [0; 40];
    header[..8].copy_from_slice(b".xdata\0\0");
    write_u32(&mut header, 16, payload.len())?;
    write_u32(
        &mut header,
        36,
        0x40000040 | ((max_align.ilog2() as usize + 1) << 20),
    )?;
    kept.push(Section {
        header,
        raw: payload,
        relocations: relocs,
    });
    let mut out = vec![0; 20 + kept.len() * 40];
    out[..20].copy_from_slice(&data[..20]);
    write_u16(&mut out, 2, kept.len())?;
    for (i, mut s) in kept.into_iter().enumerate() {
        out.resize(crate::aligned(out.len(), 4)?, 0);
        write_u32(
            &mut s.header,
            20,
            if s.raw.is_empty() { 0 } else { out.len() },
        )?;
        if u32_at(&s.header, 36)? & 0x80 == 0 {
            write_u32(&mut s.header, 16, s.raw.len())?;
        }
        out.extend_from_slice(&s.raw);
        write_u32(
            &mut s.header,
            24,
            if s.relocations.is_empty() {
                0
            } else {
                out.len()
            },
        )?;
        write_u16(&mut s.header, 32, s.relocations.len())?;
        for r in s.relocations {
            out.extend_from_slice(
                &u32::try_from(r.offset)
                    .map_err(|_| "relocation overflow")?
                    .to_le_bytes(),
            );
            out.extend_from_slice(
                &u32::try_from(r.symbol)
                    .map_err(|_| "symbol overflow")?
                    .to_le_bytes(),
            );
            out.extend_from_slice(
                &u16::try_from(r.kind)
                    .map_err(|_| "kind overflow")?
                    .to_le_bytes(),
            );
        }
        out[20 + i * 40..60 + i * 40].copy_from_slice(&s.header);
    }
    let pointer = out.len();
    write_u32(&mut out, 8, pointer)?;
    out.extend_from_slice(&symbols);
    out.extend_from_slice(coff.strings);
    Ok(out)
}

pub struct Sites {
    pub bytes: usize,
    pub flags: usize,
    pub bss: Option<usize>,
    pub relocation: usize,
    pub parent: Option<usize>,
}

pub fn validate(source: &[u8], candidate: &[u8]) -> Result<Sites, String> {
    let before = Coff::parse(source)?;
    let after = Coff::parse(candidate)?;
    if before.machine != 0x14c || after.machine != 0x14c {
        return Err("validate-xdata requires i686 COFF".into());
    }
    let target = after
        .sections
        .iter()
        .enumerate()
        .filter(|(i, _)| after.name(i + 1).is_ok_and(|n| n == b".xdata"))
        .collect::<Vec<_>>();
    if target.len() != 1 {
        return Err("expected one merged xdata section".into());
    }
    let (index, merged) = target[0];
    let merged_number = index + 1;
    let mut offsets = HashMap::new();
    let mut retained = HashMap::new();
    let mut expected = Vec::new();
    let mut relocations = Vec::new();
    let mut max_align = 1;
    let mut next = 0;
    for (i, s) in before.sections.iter().enumerate() {
        if before.name(i + 1)? == b".xdata" {
            let a = alignment(&s.header)?;
            max_align = max_align.max(a);
            expected.resize(crate::aligned(expected.len(), a)?, 0);
            offsets.insert(i + 1, expected.len());
            relocations.extend(
                s.relocations
                    .iter()
                    .map(|r| (r.offset + expected.len(), r.symbol, r.kind)),
            );
            expected.extend_from_slice(&s.raw);
        } else {
            next += 1;
            retained.insert(i + 1, next);
            let other = after
                .sections
                .get(next - 1)
                .ok_or("missing retained section")?;
            if after.name(next)? != before.name(i + 1)?
                || s.raw != other.raw
                || s.relocations
                    .iter()
                    .map(rel_tuple)
                    .ne(other.relocations.iter().map(rel_tuple))
                || u32_at(&s.header, 16)? != u32_at(&other.header, 16)?
                || u32_at(&s.header, 36)? != u32_at(&other.header, 36)?
                || u16_at(&s.header, 34)? != 0
            {
                return Err("retained section bytes, size, flags, or relocations changed".into());
            }
        }
    }
    if offsets.is_empty()
        || merged_number != next + 1
        || after.sections.len() != next + 1
        || merged.raw != expected
        || merged
            .relocations
            .iter()
            .map(rel_tuple)
            .ne(relocations.iter().copied())
        || u32_at(&merged.header, 36)? != 0x40000040 | ((max_align.ilog2() as usize + 1) << 20)
    {
        return Err("merged xdata bytes, alignment, flags, or relocations differ".into());
    }
    if before.symbols.len() != after.symbols.len()
        || before.symbol_count != after.symbol_count
        || before.strings != after.strings
    {
        return Err("symbol or string table changed".into());
    }
    let mut parent_site = None;
    for (s, t) in before.symbols.iter().zip(&after.symbols) {
        let mut expected = before.record(s)?.to_vec();
        if s.section > 0 {
            let old = s.section as usize;
            let mapped = if let Some(offset) = offsets.get(&old) {
                write_u32(
                    &mut expected,
                    8,
                    s.value
                        .checked_add(*offset)
                        .ok_or("symbol value overflow")?,
                )?;
                if s.storage == 3 && s.auxiliary > 0 && s.name == b".xdata" {
                    expected[18..36].fill(0);
                    write_u32(&mut expected, 18, merged.raw.len())?;
                    write_u16(&mut expected, 22, merged.relocations.len())?;
                }
                merged_number
            } else {
                if s.storage == 3 && s.auxiliary > 0 && s.name == before.name(old)? {
                    let parent = object::section_number(u16_at(&expected, 30)?);
                    if parent > 0 {
                        let n = parent as usize;
                        let mapped = if offsets.contains_key(&n) {
                            merged_number
                        } else {
                            *retained.get(&n).ok_or("invalid COMDAT parent")?
                        };
                        write_u16(&mut expected, 30, mapped)?;
                        parent_site.get_or_insert(after.symbol_pointer + t.index * 18 + 30);
                    }
                }
                *retained
                    .get(&old)
                    .ok_or("invalid retained symbol section")?
            };
            write_u16(&mut expected, 12, mapped)?;
        }
        if expected != after.record(t)? {
            return Err(format!("symbol or auxiliary record differs at {}", s.index));
        }
    }
    let bss = after
        .sections
        .iter()
        .enumerate()
        .find(|(_, s)| {
            u32_at(&s.header, 36).is_ok_and(|v| v & 0x80 != 0)
                && u32_at(&s.header, 16).is_ok_and(|v| v > 0)
        })
        .map(|(i, _)| 20 + i * 40 + 16);
    if merged.raw.is_empty() || merged.relocations.is_empty() {
        return Err("xdata controls require bytes and relocations".into());
    }
    println!(
        "OK xdata_contributions={} bytes={} relocations={} retained_sections={next}",
        offsets.len(),
        merged.raw.len(),
        merged.relocations.len()
    );
    Ok(Sites {
        bytes: u32_at(&merged.header, 20)?,
        flags: 20 + index * 40 + 36,
        bss,
        relocation: u32_at(&merged.header, 24)? + 4,
        parent: parent_site,
    })
}

pub fn corruption_demo(source: &[u8], candidate: &[u8]) -> Result<(), String> {
    let sites = validate(source, candidate)?;
    for (label, site) in [
        ("xdata byte", sites.bytes),
        ("xdata flags", sites.flags),
        ("BSS size", sites.bss.ok_or("no BSS control site")?),
        ("relocation symbol", sites.relocation),
        (
            "COMDAT parent",
            sites.parent.ok_or("no COMDAT control site")?,
        ),
    ] {
        let mut bad = candidate.to_vec();
        bad[site] ^= 1;
        if validate(source, &bad).is_ok() {
            return Err(format!("corruption unexpectedly accepted: {label}"));
        }
        println!("PASS corruption control rejected altered {label}");
    }
    Ok(())
}

pub fn report(source: &[u8], output: &[u8]) -> Result<serde_json::Value, String> {
    use sha2::{Digest, Sha256};
    let before = Coff::parse(source)?;
    let after = Coff::parse(output)?;
    let mut offsets = serde_json::Map::new();
    let mut offset = 0;
    for (i, section) in before.sections.iter().enumerate() {
        if before.name(i + 1)? == b".xdata" {
            offset = crate::aligned(offset, alignment(&section.header)?)?;
            offsets.insert((i + 1).to_string(), serde_json::json!(offset));
            offset += section.raw.len();
        }
    }
    let merged = after.sections.last().ok_or("missing merged xdata")?;
    Ok(
        serde_json::json!({"machine":format!("0x{:04X}",before.machine),"original_sections":before.sections.len(),"merged_xdata_sections":offsets.len(),"merged_section_number":after.sections.len(),"merged_xdata_bytes":merged.raw.len(),"merged_xdata_relocations":merged.relocations.len(),"section_offsets":offsets,"input_sha256":format!("{:x}",Sha256::digest(source)),"output_sha256":format!("{:x}",Sha256::digest(output))}),
    )
}
