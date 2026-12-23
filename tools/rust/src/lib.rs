use std::{env, fs, process};

mod bindings;
mod build;
mod coff;
mod combine;
mod kit;
mod linked;
mod object;
mod tls;
mod typeinfo;
mod verify_image;
mod xdata;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
struct RuntimeFunction {
    begin: u32,
    end: u32,
    unwind: u32,
}

fn merge_exception_records(
    existing: &[RuntimeFunction],
    rust: &[RuntimeFunction],
) -> Result<Vec<RuntimeFunction>, String> {
    for (name, records) in [
        ("pre-existing exception directory", existing),
        ("Rust unwind table", rust),
    ] {
        let mut seen = std::collections::HashSet::new();
        if records.iter().any(|record| !seen.insert(*record)) {
            return Err(format!("{name} contains duplicate records"));
        }
    }
    let mut records = existing.iter().chain(rust).copied().collect::<Vec<_>>();
    records.sort_unstable();
    records.dedup();
    if records.windows(2).any(|pair| pair[0].end > pair[1].begin) {
        return Err("exception records overlap".into());
    }
    Ok(records)
}

#[derive(Clone, Copy)]
struct Section {
    virtual_address: usize,
    raw_size: usize,
    raw_pointer: usize,
    virtual_size: usize,
}

fn range(data: &[u8], offset: usize, length: usize) -> Result<&[u8], String> {
    let end = offset.checked_add(length).ok_or("file offset overflow")?;
    data.get(offset..end)
        .ok_or_else(|| "truncated PE image".into())
}

fn u16_at(data: &[u8], offset: usize) -> Result<usize, String> {
    Ok(u16::from_le_bytes(range(data, offset, 2)?.try_into().unwrap()) as usize)
}

fn u32_at(data: &[u8], offset: usize) -> Result<usize, String> {
    Ok(u32::from_le_bytes(range(data, offset, 4)?.try_into().unwrap()) as usize)
}

fn write_u16(data: &mut [u8], offset: usize, value: usize) -> Result<(), String> {
    let value = u16::try_from(value).map_err(|_| "PE section count overflow")?;
    range(data, offset, 2)?;
    data[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn write_u32(data: &mut [u8], offset: usize, value: usize) -> Result<(), String> {
    let value = u32::try_from(value).map_err(|_| "PE field overflow")?;
    range(data, offset, 4)?;
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn aligned(value: usize, alignment: usize) -> Result<usize, String> {
    if alignment == 0 {
        return Err("zero PE alignment".into());
    }
    let rounded = value
        .checked_add(alignment - 1)
        .ok_or("PE alignment overflow")?;
    Ok(rounded / alignment * alignment)
}

fn raw_for_rva(sections: &[Section], rva: usize) -> Result<usize, String> {
    sections
        .iter()
        .find(|section| {
            section.virtual_address <= rva && rva - section.virtual_address < section.raw_size
        })
        .map(|section| section.raw_pointer + rva - section.virtual_address)
        .ok_or_else(|| format!("RVA 0x{rva:x} is not backed by a PE section"))
}

fn read_record(data: &[u8], offset: usize) -> Result<RuntimeFunction, String> {
    Ok(RuntimeFunction {
        begin: u32_at(data, offset)?.try_into().unwrap(),
        end: u32_at(data, offset + 4)?.try_into().unwrap(),
        unwind: u32_at(data, offset + 8)?.try_into().unwrap(),
    })
}

fn finish(mut image: Vec<u8>, expected: usize) -> Result<Vec<u8>, String> {
    let pe = u32_at(&image, 60)?;
    if range(&image, pe, 4)? != b"PE\0\0" {
        return Err("invalid PE signature".into());
    }
    let optional = pe + 24;
    if u16_at(&image, optional)? != 0x20b {
        return Err("expected a PE32+ image".into());
    }
    let count = u16_at(&image, pe + 6)?;
    let section_headers = optional + u16_at(&image, pe + 20)?;
    let mut sections = Vec::with_capacity(count);
    for index in 0..count {
        let header = section_headers + index * 40;
        sections.push(Section {
            virtual_size: u32_at(&image, header + 8)?,
            virtual_address: u32_at(&image, header + 12)?,
            raw_size: u32_at(&image, header + 16)?,
            raw_pointer: u32_at(&image, header + 20)?,
        });
    }
    let directory = optional + 112 + 3 * 8;
    let directory_rva = u32_at(&image, directory)?;
    let directory_size = u32_at(&image, directory + 4)?;
    let mut existing = Vec::new();
    for offset in (0..directory_size).step_by(12) {
        existing.push(read_record(
            &image,
            raw_for_rva(&sections, directory_rva)? + offset,
        )?);
    }
    const MARKER: &[u8] = b"RUSTUNWINDTABLE1";
    let mapped = image
        .windows(MARKER.len())
        .enumerate()
        .filter(|(offset, bytes)| {
            *bytes == MARKER
                && sections.iter().any(|section| {
                    section.raw_pointer <= *offset
                        && *offset < section.raw_pointer + section.raw_size
                })
        })
        .map(|(offset, _)| offset)
        .collect::<Vec<_>>();
    let [marker] = mapped.as_slice() else {
        return Err(format!(
            "expected one mapped Rust unwind marker, found {}",
            mapped.len()
        ));
    };
    let mut rust = Vec::with_capacity(expected);
    for index in 0..expected {
        let record = read_record(&image, marker + 16 + 12 * index)?;
        if record.begin >= record.end {
            return Err("invalid Rust unwind range".into());
        }
        for rva in [record.begin, record.end - 1, record.unwind] {
            raw_for_rva(&sections, rva as usize)?;
        }
        rust.push(record);
    }
    let records = merge_exception_records(&existing, &rust)?;
    let mut payload = Vec::with_capacity(records.len() * 12);
    for record in records {
        payload.extend_from_slice(&record.begin.to_le_bytes());
        payload.extend_from_slice(&record.end.to_le_bytes());
        payload.extend_from_slice(&record.unwind.to_le_bytes());
    }
    let section_alignment = u32_at(&image, optional + 32)?;
    let file_alignment = u32_at(&image, optional + 36)?;
    let first_raw = sections
        .iter()
        .filter(|section| section.raw_pointer != 0)
        .map(|section| section.raw_pointer)
        .min()
        .ok_or("PE has no raw sections")?;
    if section_headers + (count + 1) * 40 > first_raw {
        return Err("no room for another PE section header".into());
    }
    let end_rva = sections
        .iter()
        .map(|section| section.virtual_address + section.virtual_size.max(section.raw_size))
        .max()
        .ok_or("PE has no sections")?;
    let new_rva = aligned(end_rva, section_alignment)?;
    let new_raw = aligned(image.len(), file_alignment)?;
    let new_raw_size = aligned(payload.len(), file_alignment)?;
    image.resize(new_raw, 0);
    image.extend_from_slice(&payload);
    image.resize(new_raw + new_raw_size, 0);
    let header = section_headers + count * 40;
    range(&image, header, 40)?;
    image[header..header + 40].fill(0);
    image[header..header + 8].copy_from_slice(b".runwind");
    write_u32(&mut image, header + 8, payload.len())?;
    write_u32(&mut image, header + 12, new_rva)?;
    write_u32(&mut image, header + 16, new_raw_size)?;
    write_u32(&mut image, header + 20, new_raw)?;
    write_u32(&mut image, header + 36, 0x40000040)?;
    write_u16(&mut image, pe + 6, count + 1)?;
    let size_of_code = u32_at(&image, optional + 8)?;
    write_u32(&mut image, optional + 8, size_of_code + new_raw_size)?;
    write_u32(
        &mut image,
        optional + 56,
        aligned(new_rva + payload.len(), section_alignment)?,
    )?;
    write_u32(&mut image, optional + 64, 0)?;
    write_u32(&mut image, directory, new_rva)?;
    write_u32(&mut image, directory + 4, payload.len())?;
    Ok(image)
}

fn run() -> Result<(), String> {
    let mut arguments = env::args().collect::<Vec<_>>();
    if arguments.get(1).is_some_and(|arg| arg == "rust4delphi") {
        arguments.remove(1);
    }
    if arguments.get(1).is_some_and(|arg| arg == "complete") {
        return build::complete(&arguments[2..]);
    }
    if kit::dispatch(&arguments)? {
        return Ok(());
    }
    if arguments
        .get(1)
        .is_some_and(|arg| arg == "--help" || arg == "-h")
    {
        println!(
            "rust4delphi\n  build [project-directory|Cargo.toml] --arch win32|win64 [--run]\n  kit-path\n  --version\n\nBuild options: rust4delphi build -?\nObject and validation commands:\n  combine [--symbols report.json] inputs... output.obj\n  tls input.obj output.obj\n  object input.obj output.obj\n  exe input.exe output.exe record-count\n  extract-typeinfo --arch win32|win64 --libcmt library --llvm-ar executable --build-root directory\n  merge-xdata input.obj output.obj\n  validate-xdata [--corrupt-demo] original.obj merged.obj\n  validate-bindings undefined.txt bindings.inc\n  validate-rdata [--corrupt-demo] object.obj image.exe host.map\n  validate-metadata [--corrupt-demo] object.obj image.exe host.map mapped.exe [direct-map declarations.inc]\n  validate-unwind-rdata [--corrupt-demo] object.obj image.exe host.map\n  validate-unwind [--corrupt-demo] [--require-data-relocation] object.obj image.exe host.map mapped.exe"
        );
        return Ok(());
    }
    if arguments.get(1).is_some_and(|c| c == "extract-typeinfo") {
        return typeinfo::extract(&arguments[2..]);
    }
    if arguments.len() == 4 && arguments[1] == "merge-xdata" {
        if std::path::Path::new(&arguments[2]).canonicalize().ok()
            == std::path::Path::new(&arguments[3]).canonicalize().ok()
            && std::path::Path::new(&arguments[3]).exists()
        {
            return Err("input and output must differ".into());
        }
        let input = fs::read(&arguments[2]).map_err(|e| e.to_string())?;
        let output = xdata::merge(&input)?;
        let report = xdata::report(&input, &output)?;
        fs::write(&arguments[3], output).map_err(|e| e.to_string())?;
        println!("{report}");
        return Ok(());
    }
    if arguments.get(1).is_some_and(|c| c == "validate-xdata") {
        let demo = arguments.get(2).is_some_and(|f| f == "--corrupt-demo");
        let at = if demo { 3 } else { 2 };
        if arguments.len() != at + 2 {
            return Err("usage: validate-xdata [--corrupt-demo] original.obj merged.obj".into());
        }
        let source = fs::read(&arguments[at]).map_err(|e| e.to_string())?;
        let candidate = fs::read(&arguments[at + 1]).map_err(|e| e.to_string())?;
        if demo {
            xdata::corruption_demo(&source, &candidate)?;
        } else {
            xdata::validate(&source, &candidate)?;
        }
        return Ok(());
    }
    if arguments.get(1).is_some_and(|c| c == "validate-unwind") {
        let mut args = arguments[2..]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let demo = args.contains(&"--corrupt-demo");
        let require = args.contains(&"--require-data-relocation");
        args.retain(|a| *a != "--corrupt-demo" && *a != "--require-data-relocation");
        if args.len() != 4 {
            return Err("usage: validate-unwind [--corrupt-demo] [--require-data-relocation] object image map mapped-image".into());
        }
        let object = fs::read(args[0]).map_err(|e| e.to_string())?;
        let image = fs::read(args[1]).map_err(|e| e.to_string())?;
        let map = fs::read_to_string(args[2]).map_err(|e| e.to_string())?;
        let mapped = fs::read(args[3]).map_err(|e| e.to_string())?;
        let sites = linked::validate_unwind(&object, &image, &map, &mapped, require)?;
        if demo {
            let mut cases = vec![("pdata", sites.pdata), ("xdata", sites.xdata)];
            if require {
                cases.push((
                    "data relocation",
                    sites.data.ok_or("no data relocation control site")?,
                ));
            }
            for (label, site) in cases {
                let mut bad = image.clone();
                bad[site] ^= 1;
                let error = linked::validate_unwind(&object, &bad, &map, &mapped, require)
                    .err()
                    .ok_or_else(|| format!("corrupt {label} unexpectedly passed"))?;
                if label == "data relocation" && !error.starts_with("xdata source") {
                    return Err(format!(
                        "data control failed outside relocation comparison: {error}"
                    ));
                }
                println!("CORRUPT-CONTROL rejected bad-{label}.exe: {error}");
            }
        }
        return Ok(());
    }
    if arguments.len() == 4 && arguments[1] == "validate-bindings" {
        return bindings::validate(&arguments[2], &arguments[3]);
    }
    if arguments
        .get(1)
        .is_some_and(|command| command == "validate-rdata" || command == "validate-unwind-rdata")
    {
        let demo = arguments
            .get(2)
            .is_some_and(|flag| flag == "--corrupt-demo");
        let at = if demo { 3 } else { 2 };
        if arguments.len() != at + 3 {
            return Err(
                "usage: validate-rdata [--corrupt-demo] object.obj image.exe host.map".into(),
            );
        }
        let object = fs::read(&arguments[at]).map_err(|error| error.to_string())?;
        let image = fs::read(&arguments[at + 1]).map_err(|error| error.to_string())?;
        let map = fs::read_to_string(&arguments[at + 2]).map_err(|error| error.to_string())?;
        let site = linked::validate_rdata(&object, &image, &map)?;
        if demo {
            let mut damaged = image;
            damaged[site] ^= 1;
            if linked::validate_rdata(&object, &damaged, &map).is_ok() {
                return Err("corrupt .rdata reference unexpectedly passed".into());
            }
            println!("CORRUPT-CONTROL rejected bad-rdata-reference.exe");
        }
        return Ok(());
    }
    if arguments
        .get(1)
        .is_some_and(|command| command == "validate-metadata")
    {
        let demo = arguments
            .get(2)
            .is_some_and(|flag| flag == "--corrupt-demo");
        let at = if demo { 3 } else { 2 };
        if arguments.len() != at + 4 && arguments.len() != at + 6 {
            return Err("usage: validate-metadata [--corrupt-demo] object.obj image.exe host.map mapped.exe [direct-map declarations.inc]".into());
        }
        let object = fs::read(&arguments[at]).map_err(|error| error.to_string())?;
        let image = fs::read(&arguments[at + 1]).map_err(|error| error.to_string())?;
        let map = fs::read_to_string(&arguments[at + 2]).map_err(|error| error.to_string())?;
        let mapped = fs::read(&arguments[at + 3]).map_err(|error| error.to_string())?;
        let direct = if arguments.len() == at + 6 {
            Some(fs::read_to_string(&arguments[at + 4]).map_err(|error| error.to_string())?)
        } else {
            None
        };
        let declarations = if arguments.len() == at + 6 {
            Some(fs::read_to_string(&arguments[at + 5]).map_err(|error| error.to_string())?)
        } else {
            None
        };
        let sites = linked::validate_metadata(
            &object,
            &image,
            &map,
            &mapped,
            direct.as_deref(),
            declarations.as_deref(),
        )?;
        if demo {
            for (label, site) in [("pdata", sites.pdata), ("xdata", sites.xdata)] {
                let mut damaged = image.clone();
                damaged[site] ^= 1;
                if linked::validate_metadata(
                    &object,
                    &damaged,
                    &map,
                    &mapped,
                    direct.as_deref(),
                    declarations.as_deref(),
                )
                .is_ok()
                {
                    return Err(format!("corrupt {label} unexpectedly passed"));
                }
                println!("CORRUPT-CONTROL rejected bad-{label}.exe");
            }
        }
        return Ok(());
    }
    if arguments.len() == 4 && arguments[1] == "object" {
        let data = fs::read(&arguments[2]).map_err(|error| error.to_string())?;
        let (result, records) = object::prepare(&data)?;
        fs::write(&arguments[3], result).map_err(|error| error.to_string())?;
        println!("{records}");
        return Ok(());
    }
    if arguments.len() == 4 && arguments[1] == "tls" {
        let data = fs::read(&arguments[2]).map_err(|error| error.to_string())?;
        let result = tls::prepare(&data)?;
        return fs::write(&arguments[3], result).map_err(|error| error.to_string());
    }
    if arguments.len() >= 4 && arguments[1] == "combine" {
        let report = arguments.get(2).is_some_and(|s| s == "--symbols");
        let start = if report { 4 } else { 2 };
        if arguments.len() < start + 2 {
            return Err(
                "usage: combine [--symbols report.json] main.obj extra.obj... output.obj".into(),
            );
        }
        let inputs = arguments[start..arguments.len() - 1]
            .iter()
            .map(|path| fs::read(path).map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        let count = inputs.len();
        let aliases = if report {
            Some(combine::symbol_aliases(&inputs)?)
        } else {
            None
        };
        let result = combine::combine(inputs)?;
        fs::write(arguments.last().unwrap(), result).map_err(|e| e.to_string())?;
        if let Some(aliases) = aliases {
            fs::write(
                &arguments[3],
                serde_json::to_string(&aliases).map_err(|e| e.to_string())? + "\n",
            )
            .map_err(|e| e.to_string())?;
        }
        println!("combined {count} COFF objects");
        return Ok(());
    }
    if arguments.len() != 5 || arguments[1] != "exe" {
        return Err("usage: rust4delphi combine main.obj extra.obj... output.obj | tls input.obj output.obj | object input.obj output.obj | exe input.exe output.exe record-count | validate-bindings undefined.txt bindings.inc | validate-rdata [--corrupt-demo] object.obj image.exe host.map | validate-metadata [--corrupt-demo] object.obj image.exe host.map mapped.exe [direct-map declarations.inc]".into());
    }
    let expected = arguments[4]
        .parse::<usize>()
        .map_err(|error| error.to_string())?;
    let image = fs::read(&arguments[2]).map_err(|error| error.to_string())?;
    // An i686 image has no exception directory to merge.
    let image = if verify_image::Pe::parse_any(&image)?.pointer == 8 {
        finish(image, expected)?
    } else if expected == 0 {
        image
    } else {
        return Err("an i686 image has no exception records".into());
    };
    let result = tls::apply(image)?;
    fs::write(&arguments[3], result).map_err(|error| error.to_string())
}

/// Executes the command line and exits with a nonzero status on failure.
pub fn entry() {
    if let Err(error) = run() {
        eprintln!("{error}");
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{RuntimeFunction, merge_exception_records};

    fn record(begin: u32, end: u32, unwind: u32) -> RuntimeFunction {
        RuntimeFunction { begin, end, unwind }
    }

    #[test]
    fn exception_union_deduplicates_only_cross_table_matches() {
        let same = record(10, 20, 30);
        let records =
            merge_exception_records(&[same, record(30, 40, 50)], &[same, record(50, 60, 70)])
                .unwrap();
        assert_eq!(records, [same, record(30, 40, 50), record(50, 60, 70)]);
        assert!(merge_exception_records(&[same, same], &[]).is_err());
        assert!(merge_exception_records(&[], &[same, same]).is_err());
        assert!(merge_exception_records(&[record(10, 30, 1)], &[record(20, 40, 2)]).is_err());
    }
}
