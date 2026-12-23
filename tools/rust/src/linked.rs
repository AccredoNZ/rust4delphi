use crate::{
    range, u32_at,
    verify_image::{self, Coff, Pe},
};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

fn i32_at(data: &[u8], offset: usize) -> Result<i32, String> {
    Ok(i32::from_le_bytes(
        range(data, offset, 4)?.try_into().unwrap(),
    ))
}

fn unique(hits: Vec<usize>, label: &str) -> Result<usize, String> {
    let mut distinct = hits.into_iter().collect::<HashSet<_>>();
    if distinct.len() != 1 {
        return Err(format!(
            "{label}: expected one anchor, got {}",
            distinct.len()
        ));
    }
    Ok(distinct.drain().next().unwrap())
}

fn section_hits(
    pe: &Pe,
    pattern: &[u8],
    mask: &[bool],
    name: Option<&[u8]>,
    seed: usize,
) -> Result<Vec<usize>, String> {
    let mut hits = Vec::new();
    for section in &pe.sections {
        if name.is_some_and(|name| section.name != name) {
            continue;
        }
        hits.extend(
            verify_image::matches(pe.bytes(section)?, pattern, mask, seed)?
                .into_iter()
                .map(|offset| section.rva + offset),
        );
    }
    Ok(hits)
}

pub(super) fn validate_rdata(object: &[u8], image: &[u8], map: &str) -> Result<usize, String> {
    let coff = Coff::parse(object)?;
    let pe = Pe::parse(image)?;
    let text = pe.section(b".text")?;
    let text_bytes = pe.bytes(text)?;
    let map_index = verify_image::map_index(map, text.rva, false);
    let mut code_bases = HashMap::new();
    let mut relevant_sections = 0;
    for (index, section) in coff.sections.iter().enumerate() {
        if !section.name.starts_with(b".text") {
            continue;
        }
        let mut relevant = Vec::new();
        for relocation in &section.relocations {
            let target = coff.symbol(relocation.symbol)?.section;
            if matches!(relocation.kind, 4..=9)
                && target > 0
                && coff.section(target as usize)?.name == b".rdata"
            {
                relevant.push(relocation);
            }
        }
        if relevant.is_empty() {
            continue;
        }
        relevant_sections += 1;
        let mapped = verify_image::section_map_addresses(&map_index, &coff, index + 1);
        let mask = verify_image::mask(section, 0)?;
        let anchored = mapped
            .iter()
            .copied()
            .filter(|address| {
                *address >= text.rva
                    && verify_image::match_at(text_bytes, &section.raw, &mask, address - text.rva)
            })
            .collect::<Vec<_>>();
        let mut hits = if anchored.len() == 1 {
            anchored
        } else {
            section_hits(&pe, &section.raw, &mask, Some(b".text"), 8)?
        };
        if hits.len() != 1 {
            hits.retain(|address| mapped.contains(address));
        }
        if hits.len() == 1 {
            code_bases.insert(index + 1, (hits[0], relevant));
        }
    }
    let (rdata, rmask, offsets) = verify_image::joined(&coff, b".rdata", 8)?;
    let rdata_base = unique(section_hits(&pe, &rdata, &rmask, None, 8)?, ".rdata")?;
    let mut checked = 0;
    let mut first_site = None;
    let mut distinct = HashSet::new();
    for (number, (code_base, relocations)) in &code_bases {
        let section = coff.section(*number)?;
        for relocation in relocations {
            let symbol = coff.symbol(relocation.symbol)?;
            let target = usize::try_from(symbol.section).map_err(|_| "invalid .rdata target")?;
            let site_rva = code_base + relocation.offset;
            let site_raw = pe.raw_for_rva(site_rva)?;
            let displacement = i32_at(image, site_raw)? as i64;
            let addend = i32_at(&section.raw, relocation.offset)? as i64;
            let actual = site_rva as i64 + 4 + (relocation.kind - 4) as i64 + displacement;
            let expected =
                rdata_base as i64 + offsets[&target] as i64 + symbol.value as i64 + addend;
            if actual != expected {
                return Err(format!(
                    ".text section {number}+0x{:x} points to 0x{actual:x}, expected 0x{expected:x}",
                    relocation.offset
                ));
            }
            checked += 1;
            first_site.get_or_insert(site_raw);
            distinct.insert((target, expected));
        }
    }
    if checked < 4 || distinct.len() < 4 {
        return Err(format!(
            "insufficient independent .rdata references: {checked} / {}",
            distinct.len()
        ));
    }
    println!(
        "OK anchored_references={checked} distinct_targets={} relevant_code_sections={relevant_sections} anchored_code_sections={} rdata_base=0x{rdata_base:x}",
        distinct.len(),
        code_bases.len()
    );
    first_site.ok_or_else(|| "no checked .rdata reference".into())
}

pub(super) struct MetadataSites {
    pub pdata: usize,
    pub xdata: usize,
    pub data: Option<usize>,
}

pub(super) fn validate_metadata(
    object: &[u8],
    image: &[u8],
    map: &str,
    mapped: &[u8],
    direct_map: Option<&str>,
    declarations: Option<&str>,
) -> Result<MetadataSites, String> {
    // The anchor is what Delphi linked, so it gets the same thread-local step.
    let mapped = &super::tls::apply(mapped.to_vec())?;
    validate_metadata_mode(object, image, map, mapped, direct_map, declarations, None)
}

pub(super) fn validate_unwind(
    object: &[u8],
    image: &[u8],
    map: &str,
    mapped: &[u8],
    require_data: bool,
) -> Result<MetadataSites, String> {
    // The anchor is what Delphi linked, so it gets the same thread-local step.
    let mapped = &super::tls::apply(mapped.to_vec())?;
    validate_metadata_mode(object, image, map, mapped, None, None, Some(require_data))
}

fn validate_metadata_mode(
    object: &[u8],
    image: &[u8],
    map: &str,
    mapped: &[u8],
    direct_map: Option<&str>,
    declarations: Option<&str>,
    unwind: Option<bool>,
) -> Result<MetadataSites, String> {
    let coff = Coff::parse(object)?;
    let pe = Pe::parse(image)?;
    let anchor = Pe::parse(mapped)?;
    let text = pe.section(b".text")?;
    let anchor_text = anchor.section(b".text")?;
    if Sha256::digest(pe.bytes(text)?) != Sha256::digest(anchor.bytes(anchor_text)?) {
        return Err("candidate .text differs from mapped anchor image".into());
    }
    let initialized = pe
        .sections
        .iter()
        .filter(|section| section.chars & 0x40 != 0)
        .map(|section| section.size)
        .sum::<usize>();
    if u32_at(image, pe.optional + 8)? != initialized {
        return Err("SizeOfInitializedData does not match initialized sections".into());
    }
    let map_index = verify_image::map_index(map, text.rva, true);
    let mut required_code = HashSet::new();
    for section in &coff.sections {
        if section.name != b".pdata" && section.name != b".xdata" {
            continue;
        }
        for relocation in &section.relocations {
            let symbol = coff.symbol(relocation.symbol)?;
            if symbol.section > 0 {
                let target = coff.section(symbol.section as usize)?;
                if target.name.starts_with(b".text") {
                    required_code.insert(symbol.section as usize);
                }
            }
        }
    }
    let mut bases = HashMap::new();
    // Sections that bytes and map names cannot tell apart, such as copies of a
    // C `static inline` function.
    let mut ambiguous = HashMap::new();
    let anchor_bytes = anchor.bytes(anchor_text)?;
    for number in &required_code {
        let section = coff.section(*number)?;
        let mask = verify_image::mask(section, 0)?;
        let mapped_addresses = verify_image::section_map_addresses(&map_index, &coff, *number);
        let anchored = mapped_addresses
            .iter()
            .copied()
            .filter(|address| {
                *address >= anchor_text.rva
                    && verify_image::match_at(
                        anchor_bytes,
                        &section.raw,
                        &mask,
                        address - anchor_text.rva,
                    )
            })
            .collect::<Vec<_>>();
        let base = if anchored.len() == 1 {
            anchored[0]
        } else {
            let matches = verify_image::matches(anchor_bytes, &section.raw, &mask, 4)?
                .into_iter()
                .map(|offset| anchor_text.rva + offset)
                .collect::<Vec<_>>();
            let resolved = if matches.len() == 1 {
                matches
            } else {
                matches
                    .into_iter()
                    .filter(|address| mapped_addresses.contains(address))
                    .collect()
            };
            let candidates = resolved.iter().copied().collect::<HashSet<_>>();
            if candidates.len() > 1 {
                ambiguous.insert(*number, candidates);
                continue;
            }
            unique(resolved, &format!("code section {number}"))?
        };
        bases.insert(*number, base);
    }
    anchor_ambiguous_sections(&coff, &pe, &anchor, &ambiguous, &mut bases)?;
    let (xdata, xmask, xoffsets) = verify_image::joined(&coff, b".xdata", 4)?;
    let xbase = unique(section_hits(&pe, &xdata, &xmask, None, 4)?, ".xdata")?;
    for (section, offset) in xoffsets {
        bases.insert(section, xbase + offset);
    }
    // `dcc` does not keep `.data` contributions together, so each referenced
    // section has its own anchor.
    bases.extend(unwind_data_bases(&coff, &pe, map, unwind == Some(true))?);
    let source = coff
        .sections
        .iter()
        .filter(|section| section.name == b".pdata")
        .flat_map(|section| {
            (0..section.raw.len())
                .step_by(12)
                .map(move |offset| (section, offset))
        })
        .collect::<Vec<_>>();
    if source.is_empty()
        || source
            .iter()
            .any(|(section, _)| section.raw.len() % 12 != 0)
    {
        return Err("invalid source pdata records".into());
    }
    let marker = b"RUSTUNWINDTABLE1";
    let markers = image
        .windows(marker.len())
        .enumerate()
        .filter(|(at, bytes)| {
            *bytes == marker
                && pe
                    .sections
                    .iter()
                    .any(|section| section.raw <= *at && *at < section.raw + section.size)
        })
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    let marker_at = unique(markers, "Rust unwind marker")?;
    let records = (0..source.len())
        .map(|index| {
            let at = marker_at + marker.len() + index * 12;
            Ok([
                u32_at(image, at)?,
                u32_at(image, at + 4)?,
                u32_at(image, at + 8)?,
            ])
        })
        .collect::<Result<Vec<_>, String>>()?;
    let directory = pe.optional + 112 + 3 * 8;
    let directory_rva = u32_at(image, directory)?;
    let directory_size = u32_at(image, directory + 4)?;
    if directory_rva == 0 || directory_size == 0 || directory_size % 12 != 0 {
        return Err("missing or malformed PE exception directory".into());
    }
    let directory_at = pe.raw_for_rva(directory_rva)?;
    let directory_records = (0..directory_size)
        .step_by(12)
        .map(|offset| {
            let at = directory_at + offset;
            Ok([
                u32_at(image, at)?,
                u32_at(image, at + 4)?,
                u32_at(image, at + 8)?,
            ])
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut counts = HashMap::new();
    for record in &directory_records {
        *counts.entry(*record).or_insert(0usize) += 1;
    }
    for record in &records {
        let count = counts
            .get_mut(record)
            .ok_or("embedded Rust record absent from exception directory")?;
        if *count == 0 {
            return Err("duplicate Rust record absent from exception directory".into());
        }
        *count -= 1;
    }
    for pair in directory_records.windows(2) {
        if pair[0][0] >= pair[0][1] || pair[0][1] > pair[1][0] {
            return Err("exception directory is unsorted or overlapping".into());
        }
    }
    for record in &directory_records {
        for rva in [record[0], record[1].saturating_sub(1), record[2]] {
            pe.raw_for_rva(rva)?;
        }
        if !(text.rva <= record[0] && record[0] < record[1] && record[1] <= text.rva + text.size) {
            return Err("exception range is outside .text".into());
        }
    }
    let (handler_symbol, handler_name, handler_dll) = handler_binding(direct_map, declarations)?;
    let handler_rva = unique(
        map_index
            .iter()
            .filter(|(name, _)| {
                *name == &handler_symbol || name.ends_with(&format!(".{handler_symbol}"))
            })
            .flat_map(|(_, values)| values.iter().copied())
            .collect(),
        "handler map symbol",
    )?;
    verify_handler_import(
        &pe,
        handler_rva,
        handler_name.as_bytes(),
        handler_dll.as_bytes(),
    )?;
    let mut pdata_fields = 0;
    for ((section, entry), record) in source.iter().zip(&records) {
        for relocation in &section.relocations {
            if !(*entry <= relocation.offset && relocation.offset < *entry + 12) {
                continue;
            }
            if relocation.kind != 3 || relocation.offset % 4 != 0 {
                return Err("invalid pdata relocation".into());
            }
            let field = (relocation.offset - entry) / 4;
            let symbol = coff.symbol(relocation.symbol)?;
            let addend = u32_at(&section.raw, relocation.offset)?;
            let expected = if symbol.section > 0 {
                bases
                    .get(&(symbol.section as usize))
                    .ok_or("unanchored pdata target")?
                    + symbol.value
                    + addend
            } else {
                if symbol.name != b"__CxxFrameHandler3" {
                    return Err("unknown pdata external relocation".into());
                }
                handler_rva
            };
            if record[field] != expected {
                return Err("pdata relocation target mismatch".into());
            }
            pdata_fields += 1;
        }
    }
    let mut data_site = None;
    for (number, section) in coff.sections.iter().enumerate() {
        if section.name != b".xdata" {
            continue;
        }
        for relocation in &section.relocations {
            if relocation.kind != 3 {
                return Err("invalid xdata relocation".into());
            }
            let symbol = coff.symbol(relocation.symbol)?;
            let addend = u32_at(&section.raw, relocation.offset)?;
            let target_rva = bases[&(number + 1)] + relocation.offset;
            let actual = u32_at(image, pe.raw_for_rva(target_rva)?)?;
            let expected = if symbol.section > 0 {
                bases
                    .get(&(symbol.section as usize))
                    .ok_or("unanchored xdata target")?
                    + symbol.value
                    + addend
            } else {
                if symbol.name != b"__CxxFrameHandler3" {
                    return Err("unknown xdata external relocation".into());
                }
                handler_rva
            };
            if actual != expected {
                return Err(format!(
                    "xdata source section {}+0x{:x}: actual=0x{actual:x} expected=0x{expected:x}",
                    number + 1,
                    relocation.offset
                ));
            }
            if symbol.section > 0 && coff.section(symbol.section as usize)?.name == b".data" {
                data_site.get_or_insert(pe.raw_for_rva(target_rva)?);
            }
        }
    }
    println!(
        "OK records={} code_anchors={} xdata_base=0x{xbase:x} pdata_fields={pdata_fields}",
        records.len(),
        required_code.len()
    );
    let first_record = records.first().ok_or("no Rust unwind records")?;
    let first_index = directory_records
        .iter()
        .position(|record| record == first_record)
        .ok_or("first Rust record absent from exception directory")?;
    let first_fixed = xmask
        .iter()
        .position(|marked| !marked)
        .ok_or("xdata has no fixed bytes")?;
    Ok(MetadataSites {
        pdata: directory_at + first_index * 12,
        xdata: pe.raw_for_rva(xbase + first_fixed)?,
        data: data_site,
    })
}

/// Takes the address of each ambiguous section from the calls that target it.
///
/// A call from a section with a known address names one copy exactly.
fn anchor_ambiguous_sections(
    coff: &Coff,
    pe: &Pe,
    anchor: &Pe,
    ambiguous: &HashMap<usize, HashSet<usize>>,
    bases: &mut HashMap<usize, usize>,
) -> Result<(), String> {
    let text = anchor.section(b".text")?;
    let text_bytes = anchor.bytes(text)?;
    let mut progress = true;
    while progress {
        progress = false;
        for (index, section) in coff.sections.iter().enumerate() {
            if !section.name.starts_with(b".text") {
                continue;
            }
            let mut calls = Vec::new();
            for relocation in &section.relocations {
                let symbol = coff.symbol(relocation.symbol)?;
                let target = usize::try_from(symbol.section).unwrap_or(0);
                if matches!(relocation.kind, 4..=9) && ambiguous.contains_key(&target) {
                    calls.push((relocation, target, symbol.value));
                }
            }
            if calls.is_empty() {
                continue;
            }
            let caller = match bases.get(&(index + 1)) {
                Some(&base) => base,
                None => {
                    let mask = verify_image::mask(section, 0)?;
                    let hits = verify_image::matches(text_bytes, &section.raw, &mask, 4)?;
                    let [hit] = hits[..] else { continue };
                    text.rva + hit
                }
            };
            for (relocation, target, value) in calls {
                let site = caller + relocation.offset;
                let next = site + 4 + (relocation.kind - 4);
                let displacement = i32_at(pe.data, pe.raw_for_rva(site)?)?;
                let addend = i32_at(&section.raw, relocation.offset)?;
                let address = next as i64 + i64::from(displacement) - i64::from(addend);
                let base = usize::try_from(address - value as i64)
                    .ok()
                    .filter(|base| ambiguous[&target].contains(base))
                    .ok_or_else(|| {
                        format!("code section {target}: a call does not reach a copy of it")
                    })?;
                match bases.insert(target, base) {
                    Some(prior) if prior != base => {
                        return Err(format!("code section {target}: calls reach two copies"));
                    }
                    Some(_) => {}
                    None => progress = true,
                }
            }
        }
    }
    match ambiguous
        .iter()
        .find(|(number, _)| !bases.contains_key(number))
    {
        Some((number, candidates)) => Err(format!(
            "code section {number}: expected one anchor, got {}",
            candidates.len()
        )),
        None => Ok(()),
    }
}

fn unwind_data_bases(
    coff: &Coff,
    pe: &Pe,
    map: &str,
    require: bool,
) -> Result<HashMap<usize, usize>, String> {
    let mut referenced = HashSet::new();
    for section in &coff.sections {
        if section.name != b".xdata" {
            continue;
        }
        for relocation in &section.relocations {
            let symbol = coff.symbol(relocation.symbol)?;
            if symbol.section > 0 && coff.section(symbol.section as usize)?.name == b".data" {
                referenced.insert(symbol.section as usize);
            }
        }
    }
    if require && referenced.is_empty() {
        return Err("--require-data-relocation: no xdata relocation targets .data".into());
    }
    let data_sections = pe
        .sections
        .iter()
        .filter(|s| s.name == b".data" && s.chars & 0x80000040 == 0x80000040)
        .collect::<Vec<_>>();
    let mut segments = HashSet::new();
    let mut rows = Vec::new();
    for line in map.lines() {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        if fields.len() < 2 {
            continue;
        }
        let Some((seg, offset)) = fields[0].split_once(':') else {
            continue;
        };
        if seg.len() != 4
            || !seg.bytes().all(|b| b.is_ascii_hexdigit())
            || !offset.bytes().all(|b| b.is_ascii_hexdigit())
        {
            continue;
        }
        let (Ok(seg), Ok(offset_value)) = (
            usize::from_str_radix(seg, 16),
            usize::from_str_radix(offset, 16),
        ) else {
            continue;
        };
        let long = offset.len() == 16
            && fields.len() >= 4
            && fields[fields.len() - 2].eq_ignore_ascii_case(".data")
            && fields[fields.len() - 1].eq_ignore_ascii_case("DATA");
        let short = offset.len() == 8
            && fields.contains(&"C=DATA")
            && fields.iter().any(|f| f.eq_ignore_ascii_case("S=.data"));
        if long || short {
            segments.insert(seg);
        }
        rows.push((seg, offset_value, fields[1]));
    }
    let mut bases = HashMap::new();
    for number in referenced {
        let section = coff.section(number)?;
        let mask = verify_image::mask(section, 1)?;
        let mut hits = Vec::new();
        for data in &data_sections {
            hits.extend(
                verify_image::matches(pe.bytes(data)?, &section.raw, &mask, 1)?
                    .into_iter()
                    .map(|off| data.rva + off),
            );
        }
        hits.sort_unstable();
        hits.dedup();
        let base = if hits.len() == 1 {
            hits[0]
        } else {
            if segments.len() != 1 || data_sections.len() != 1 {
                return Err(format!(
                    "data section {number} has ambiguous byte and map anchors"
                ));
            }
            let segment = *segments.iter().next().unwrap();
            let data = data_sections[0];
            let mut mapped = HashSet::new();
            for symbol in coff
                .symbols
                .values()
                .filter(|s| s.section == number as i32 && !s.name.is_empty())
            {
                let name = String::from_utf8_lossy(&symbol.name);
                for (seg, offset, mapname) in &rows {
                    if *seg != segment
                        || (*mapname != name && !mapname.ends_with(&format!("...{name}")))
                    {
                        continue;
                    }
                    let Some(candidate) = data
                        .rva
                        .checked_add(*offset)
                        .and_then(|v| v.checked_sub(symbol.value))
                    else {
                        continue;
                    };
                    if candidate >= data.rva
                        && verify_image::match_at(
                            pe.bytes(data)?,
                            &section.raw,
                            &mask,
                            candidate - data.rva,
                        )
                    {
                        mapped.insert(candidate);
                    }
                }
            }
            if mapped.len() != 1 {
                return Err(format!(
                    "data section {number} has {} byte anchors and {} map anchors",
                    hits.len(),
                    mapped.len()
                ));
            }
            *mapped.iter().next().unwrap()
        };
        bases.insert(number, base);
    }
    Ok(bases)
}

fn handler_binding(
    direct_map: Option<&str>,
    declarations: Option<&str>,
) -> Result<(String, String, String), String> {
    match (direct_map, declarations) {
        (None, None) => Ok((
            "__CxxFrameHandler3".into(),
            "__CxxFrameHandler3".into(),
            "msvcrt.dll".into(),
        )),
        (Some(map), Some(declarations)) => {
            let aliases = map
                .lines()
                .filter_map(|line| {
                    let parts = line.split_whitespace().collect::<Vec<_>>();
                    (parts.len() == 2 && parts[0] == "__CxxFrameHandler3").then_some(parts[1])
                })
                .collect::<Vec<_>>();
            if aliases.len() != 1 {
                return Err("expected one __CxxFrameHandler3 direct alias".into());
            }
            let alias = aliases[0];
            let rows = declarations
                .lines()
                .filter_map(|line| {
                    let words = line.split_whitespace().collect::<Vec<_>>();
                    (words.len() == 7
                        && words[0].eq_ignore_ascii_case("procedure")
                        && words[1].trim_end_matches(';') == alias
                        && words[2].eq_ignore_ascii_case("cdecl;")
                        && words[3].eq_ignore_ascii_case("external")
                        && words[5].eq_ignore_ascii_case("name"))
                    .then(|| {
                        (
                            words[4].trim_matches(&['\'', ';'][..]).to_ascii_lowercase(),
                            words[6].trim_matches(&['\'', ';'][..]).to_owned(),
                        )
                    })
                })
                .collect::<Vec<_>>();
            if rows.len() != 1 || rows[0].1 != "__CxxFrameHandler3" {
                return Err("invalid Delphi handler declaration".into());
            }
            Ok((alias.to_owned(), rows[0].1.clone(), rows[0].0.clone()))
        }
        _ => Err("direct map and Delphi declarations must be supplied together".into()),
    }
}

fn c_string(data: &[u8], at: usize) -> Result<&[u8], String> {
    let tail = range(
        data,
        at,
        data.len().checked_sub(at).ok_or("invalid string offset")?,
    )?;
    let end = tail
        .iter()
        .position(|byte| *byte == 0)
        .ok_or("unterminated PE string")?;
    Ok(&tail[..end])
}

fn verify_handler_import(
    pe: &Pe,
    handler_rva: usize,
    expected_name: &[u8],
    expected_dll: &[u8],
) -> Result<(), String> {
    let raw = pe.raw_for_rva(handler_rva)?;
    if range(pe.data, raw, 2)? != b"\xff\x25" {
        return Err("handler is not an import thunk".into());
    }
    let iat_rva = (handler_rva as i64 + 6 + i32_at(pe.data, raw + 2)? as i64) as usize;
    let import_rva = u32_at(pe.data, pe.optional + 112 + 8)?;
    let import_size = u32_at(pe.data, pe.optional + 112 + 12)?;
    if import_rva == 0 || import_size == 0 {
        return Err("PE import directory missing".into());
    }
    let mut pos = pe.raw_for_rva(import_rva)?;
    let end = pos + import_size;
    while pos + 20 <= end {
        let oft = u32_at(pe.data, pos)?;
        let name_rva = u32_at(pe.data, pos + 12)?;
        let first_thunk = u32_at(pe.data, pos + 16)?;
        if oft == 0 && name_rva == 0 && first_thunk == 0 {
            break;
        }
        let dll = c_string(pe.data, pe.raw_for_rva(name_rva)?)?.to_ascii_lowercase();
        let lookup = if oft == 0 { first_thunk } else { oft };
        for index in 0..100_000 {
            let raw = pe.raw_for_rva(lookup + index * 8)?;
            let value = u64::from_le_bytes(range(pe.data, raw, 8)?.try_into().unwrap());
            if value == 0 {
                break;
            }
            if value >> 63 == 0 && iat_rva == first_thunk + index * 8 {
                let name = c_string(pe.data, pe.raw_for_rva(value as usize)? + 2)?;
                if name != expected_name || dll != expected_dll {
                    return Err("handler imports wrong function or DLL".into());
                }
                return Ok(());
            }
        }
        pos += 20;
    }
    Err("handler import not found".into())
}

#[cfg(test)]
mod tests {
    use super::handler_binding;

    #[test]
    fn direct_handler_alias_uses_matching_delphi_declaration() {
        let binding = handler_binding(
            Some("__CxxFrameHandler3 RustNativeImport0001\n"),
            Some("procedure RustNativeImport0001; cdecl; external 'msvcrt.dll' name '__CxxFrameHandler3';\n"),
        ).unwrap();
        assert_eq!(
            binding,
            (
                "RustNativeImport0001".into(),
                "__CxxFrameHandler3".into(),
                "msvcrt.dll".into()
            )
        );
    }
}

#[cfg(all(test, windows))]
mod image_regressions {
    use super::*;
    use std::{fs, path::PathBuf};
    #[test]
    #[ignore = "Requires images from the native Win32/Win64 integration matrix"]
    fn linked_metadata_rejects_all_corruption_controls() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("build/native-build");
        for (folder, unwind) in [("project", false), ("allocator-panic", true)] {
            let results = root.join(folder).join("win64/results");
            let inputs: serde_json::Value = serde_json::from_slice(
                &fs::read(results.join("delphi-build-inputs.json")).unwrap(),
            )
            .unwrap();
            let output: serde_json::Value =
                serde_json::from_slice(&fs::read(results.join("application-output.json")).unwrap())
                    .unwrap();
            let prepared = &inputs["prepared"];
            let object = fs::read(prepared["CombinedObject"].as_str().unwrap()).unwrap();
            let image = fs::read(output["Application"].as_str().unwrap()).unwrap();
            let map = fs::read_to_string(
                PathBuf::from(output["Map"].as_str().unwrap()).with_extension("linker.map"),
            )
            .unwrap();
            let anchor = fs::read(root.join(folder).join("win64/delphi-unmerged.exe")).unwrap();
            let direct = fs::read_to_string(prepared["DirectMap"].as_str().unwrap()).unwrap();
            let declarations =
                fs::read_to_string(prepared["NativeDeclarations"].as_str().unwrap()).unwrap();
            let check = |data: &[u8]| {
                if unwind {
                    validate_unwind(&object, data, &map, &anchor, false)
                } else {
                    validate_metadata(
                        &object,
                        data,
                        &map,
                        &anchor,
                        Some(&direct),
                        Some(&declarations),
                    )
                }
            };
            let sites = check(&image).unwrap();
            let pe = Pe::parse(&image).unwrap();
            let index = verify_image::map_index(&map, pe.section(b".text").unwrap().rva, true);
            let handler = handler_binding(
                (!unwind).then_some(direct.as_str()),
                (!unwind).then_some(declarations.as_str()),
            )
            .unwrap();
            let handler_address = unique(
                index
                    .get(&handler.0)
                    .into_iter()
                    .flatten()
                    .copied()
                    .collect(),
                "handler",
            )
            .unwrap();
            let mut mutations = vec![
                ("pdata", sites.pdata),
                ("xdata", sites.xdata),
                ("initialized-size", pe.optional + 8),
                ("handler", pe.raw_for_rva(handler_address).unwrap()),
            ];
            if let Some(site) = sites.data {
                mutations.push(("data-relocation", site));
            }
            for (label, site) in mutations {
                let mut bad = image.clone();
                bad[site] ^= 1;
                assert!(check(&bad).is_err(), "{folder} accepted corrupt {label}");
            }
            let site = validate_rdata(&object, &image, &map).unwrap();
            let mut bad = image.clone();
            bad[site] ^= 1;
            assert!(
                validate_rdata(&object, &bad, &map).is_err(),
                "{folder} accepted corrupt rdata"
            );
        }
    }
}
