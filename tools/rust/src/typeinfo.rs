use crate::{coff::Coff, range, u16_at, u32_at, write_u16, write_u32};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

fn hash(data: &[u8]) -> String {
    format!("{:X}", Sha256::digest(data))
}
fn run(tool: &Path, args: &[&std::ffi::OsStr]) -> Result<Vec<u8>, String> {
    let output = Command::new(tool)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "{} failed: {}",
            tool.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output.stdout)
}

pub fn normalize(data: &[u8], arch: &str) -> Result<(Vec<u8>, Value), String> {
    let coff = Coff::parse(data)?;
    let (alias_name, fallback_name) = match arch {
        "win32" => (
            b"??_Etype_info@@UAEPAXI@Z".as_slice(),
            b"??_Gtype_info@@UAEPAXI@Z".as_slice(),
        ),
        "win64" => (
            b"??_Etype_info@@UEAAPEAXI@Z".as_slice(),
            b"??_Gtype_info@@UEAAPEAXI@Z".as_slice(),
        ),
        _ => return Err("invalid architecture".into()),
    };
    let weak = coff
        .symbols
        .iter()
        .filter(|s| s.storage == 105)
        .collect::<Vec<_>>();
    if weak.len() != 1 || weak[0].name != alias_name || weak[0].auxiliary != 1 {
        return Err("expected only the known type_info weak alias".into());
    }
    let alias = weak[0];
    let record = coff.record(alias)?;
    let fallback_index = u32_at(record, 18)?;
    let characteristic = u32_at(record, 22)?;
    let fallback = coff.symbol(fallback_index)?;
    if characteristic != 1
        || fallback.name != fallback_name
        || fallback.storage != 2
        || fallback.section <= 0
        || fallback.section as usize > coff.sections.len()
    {
        return Err("type_info weak alias has an invalid same-object fallback".into());
    }
    let mut refs = Vec::new();
    for (i, s) in coff.sections.iter().enumerate() {
        for r in &s.relocations {
            if r.symbol == alias.index + 1 {
                return Err("weak auxiliary slot has relocation references".into());
            }
            if r.symbol == alias.index {
                refs.push(json!({"section":i+1,"offset":r.offset,"type":r.kind}));
            }
        }
        let pointer = u32_at(&s.header, 28)?;
        for n in 0..u16_at(&s.header, 34)? {
            let at = pointer + n * 6;
            if u16_at(data, at + 4)? == 0 && u32_at(data, at)? == alias.index + 1 {
                return Err("weak auxiliary slot has line references".into());
            }
        }
    }
    if refs.is_empty() {
        return Err("type_info weak alias has no relocations".into());
    }
    for s in &coff.symbols {
        if s.storage == 105 && s.auxiliary == 1 && u32_at(coff.record(s)?, 18)? == alias.index + 1 {
            return Err("weak fallback references auxiliary slot".into());
        }
    }
    let dummy = (1..0x1000)
        .map(|n| format!(".wf{n:04X}"))
        .find(|name| !coff.symbols.iter().any(|s| s.name == name.as_bytes()))
        .ok_or("no free placeholder name")?;
    let mut out = data.to_vec();
    let at = coff.symbol_pointer + alias.index * 18;
    let mut strong = [0; 18];
    strong[..8].copy_from_slice(&record[..8]);
    write_u32(&mut strong, 8, fallback.value)?;
    write_u16(&mut strong, 12, fallback.section as usize)?;
    write_u16(&mut strong, 14, fallback.kind)?;
    strong[16] = fallback.storage;
    out[at..at + 18].copy_from_slice(&strong);
    let mut placeholder = [0; 18];
    placeholder[..dummy.len()].copy_from_slice(dummy.as_bytes());
    write_u16(&mut placeholder, 12, 0xffff)?;
    placeholder[16] = 3;
    out[at + 18..at + 36].copy_from_slice(&placeholder);
    let end = coff.symbol_pointer + coff.symbol_count * 18;
    let after = Coff::parse(&out)?;
    if after.symbols.iter().any(|s| s.storage == 105)
        || out[..coff.symbol_pointer] != data[..coff.symbol_pointer]
        || out[end..] != data[end..]
    {
        return Err("type_info normalization changed protected bytes".into());
    }
    let details = json!({
        "operation":"promote-known-weak-external-to-same-object-strong-alias",
        "basis":"COFF weak external characteristic 1 uses its TagIndex fallback without library search; the fallback is the same-object defined destructor.",
        "original_alias":{"name":String::from_utf8_lossy(alias_name),"index":alias.index,"value":alias.value,"section":alias.section,"type":alias.kind,"storage":alias.storage,"auxiliary_count":alias.auxiliary},
        "default":{"name":String::from_utf8_lossy(fallback_name),"index":fallback_index,"value":fallback.value,"section":fallback.section,"type":fallback.kind,"storage":fallback.storage,"weak_characteristic":characteristic},
        "normalized_alias":{"name":String::from_utf8_lossy(alias_name),"index":alias.index,"value":fallback.value,"section":fallback.section,"type":fallback.kind,"storage":fallback.storage,"auxiliary_count":0},
        "replaced_auxiliary_slot":{"index":alias.index+1,"name":dummy,"value":0,"section":-1,"type":0,"storage":3,"relocation_or_line_references":0},
        "relocations_using_alias":refs,
        "section_and_relocation_bytes_sha256_before":hash(&data[..coff.symbol_pointer]),"section_and_relocation_bytes_sha256_after":hash(&out[..coff.symbol_pointer]),
        "string_table_sha256_before":hash(&data[end..]),"string_table_sha256_after":hash(&out[end..])
    });
    Ok((out, details))
}

pub fn extract(args: &[String]) -> Result<(), String> {
    if args.len() != 8 {
        return Err("usage: extract-typeinfo --arch win32|win64 --libcmt library --llvm-ar executable --build-root directory".into());
    }
    let value = |key: &str| -> Result<&str, String> {
        let mut pairs = args.as_chunks::<2>().0.iter().filter(|pair| pair[0] == key);
        let pair = pairs.next().ok_or_else(|| format!("missing {key}"))?;
        if pairs.next().is_some() {
            return Err(format!("duplicate {key}"));
        }
        Ok(&pair[1])
    };
    let arch = value("--arch")?;
    let machine = match arch {
        "win32" => 0x14c,
        "win64" => 0x8664,
        _ => return Err("invalid architecture".into()),
    };
    let archive = fs::canonicalize(value("--libcmt")?).map_err(|e| e.to_string())?;
    let tool = fs::canonicalize(value("--llvm-ar")?).map_err(|e| e.to_string())?;
    let directory = Path::new(value("--build-root")?);
    fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let outputs = [
        ("std_type_info_static.obj", "typeinfo.obj"),
        ("delete_scalar_size.obj", "sizeddelete.obj"),
        ("delete_scalar.obj", "delete.obj"),
    ];
    for name in outputs
        .iter()
        .map(|(_, name)| *name)
        .chain(["typeinfo-original.obj", "typeinfo-provenance.json"])
    {
        if directory.join(name).exists() {
            return Err(format!(
                "refusing to overwrite {}",
                directory.join(name).display()
            ));
        }
    }
    let listing = run(&tool, &["t".as_ref(), archive.as_os_str()])?;
    let listing = String::from_utf8_lossy(&listing);
    let archive_hash = hash(&fs::read(&archive).map_err(|e| e.to_string())?);
    let mut files = Vec::new();
    let mut objects = Vec::new();
    let mut normalization = Value::Null;
    for (basename, filename) in outputs {
        let matches = listing
            .lines()
            .filter(|name| name.trim().rsplit(['\\', '/']).next() == Some(basename))
            .collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err(format!("expected one archive member {basename}"));
        }
        let member = matches[0].trim();
        let source = run(&tool, &["p".as_ref(), archive.as_os_str(), member.as_ref()])?;
        range(&source, 0, 20)?;
        if u16_at(&source, 0)? != machine {
            return Err(format!("{member} has wrong architecture"));
        }
        let data = if filename == "typeinfo.obj" {
            let (data, details) = normalize(&source, arch)?;
            normalization = details;
            files.push(("typeinfo-original.obj", source.clone()));
            data
        } else {
            source.clone()
        };
        objects.push(json!({"archive":archive.to_string_lossy(),"archive_sha256":archive_hash,"member":member,"original_sha256":hash(&source),"output":filename,"output_sha256":hash(&data),"size":data.len(),"machine":format!("0x{machine:04x}")}));
        files.push((filename, data));
    }
    let version = run(&tool, &["--version".as_ref()])?;
    let version = String::from_utf8_lossy(&version)
        .lines()
        .next()
        .unwrap_or("")
        .to_owned();
    let provenance = json!({"architecture":arch,"llvm_ar":tool.to_string_lossy(),"llvm_ar_version":version,"weak_alias_normalization":normalization,"objects":objects});
    for (name, data) in files {
        fs::write(directory.join(name), data).map_err(|e| e.to_string())?;
    }
    fs::write(
        directory.join("typeinfo-provenance.json"),
        serde_json::to_string_pretty(&provenance).map_err(|e| e.to_string())? + "\n",
    )
    .map_err(|e| e.to_string())?;
    for item in provenance["objects"]
        .as_array()
        .ok_or("missing provenance objects")?
    {
        println!(
            "EXTRACTED {} -> {} sha256={} size={}",
            item["member"].as_str().unwrap(),
            item["output"].as_str().unwrap(),
            item["output_sha256"].as_str().unwrap(),
            item["size"]
        );
    }
    println!(
        "PROVENANCE {}",
        directory.join("typeinfo-provenance.json").display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_truncated_typeinfo() {
        assert!(super::normalize(&[0; 17], "win64").is_err());
    }
}

#[cfg(all(test, windows))]
mod installed_image_tests {
    use super::*;
    use std::path::PathBuf;
    #[test]
    #[ignore = "Requires CRT support objects from the native Win32/Win64 integration matrix"]
    fn extraction_provenance_and_overwrite_rejection() {
        let root =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("build/native-build/panic-unwind");
        for (arch, target) in [("win32", "x86"), ("win64", "x64")] {
            let directory = root
                .join("cargo-target/rust4delphi")
                .join(arch)
                .join("objects/typeinfo");
            let report = fs::read(directory.join("typeinfo-provenance.json")).unwrap();
            let provenance: Value = serde_json::from_slice(&report).unwrap();
            assert_eq!(provenance["architecture"], arch);
            let objects = provenance["objects"].as_array().unwrap();
            assert_eq!(objects.len(), 3);
            for item in objects {
                let output = directory.join(item["output"].as_str().unwrap());
                let bytes = fs::read(output).unwrap();
                assert_eq!(item["output_sha256"], hash(&bytes));
                assert_eq!(item["size"], bytes.len());
                let archive = fs::read(item["archive"].as_str().unwrap()).unwrap();
                assert_eq!(item["archive_sha256"], hash(&archive));
            }
            assert_eq!(
                objects[0]["original_sha256"],
                hash(&fs::read(directory.join("typeinfo-original.obj")).unwrap())
            );
            let error=extract(&["--arch".into(),arch.into(),"--libcmt".into(),format!(r"C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133\lib\{target}\libcmt.lib"),"--llvm-ar".into(),r"C:\Program Files (x86)\Embarcadero\Studio\37.0\bin64\llvm-ar.exe".into(),"--build-root".into(),directory.to_string_lossy().into_owned()]).unwrap_err();
            assert!(error.contains("refusing to overwrite"));
            assert_eq!(
                fs::read(directory.join("typeinfo-provenance.json")).unwrap(),
                report
            );
        }
    }
}
