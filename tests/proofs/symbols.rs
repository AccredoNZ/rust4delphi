use super::*;

struct Case {
    id: String,
    name: String,
    storage: u8,
    kind: u16,
    reference: bool,
    map: bool,
    declaration: bool,
}

impl Case {
    fn new(id: String, name: String) -> Self {
        Self {
            id,
            name,
            storage: 2,
            kind: 0x20,
            reference: true,
            map: true,
            declaration: false,
        }
    }
}

fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for length in [8, 64, 80, 180, 254, 255, 256, 257, 300, 512, 1024] {
        cases.push(Case::new(format!("plain-{length}"), "s".repeat(length)));
    }
    for length in [64, 255, 256, 300, 1024] {
        for storage in [2, 3] {
            for kind in [0, 0x20] {
                let mut case = Case::new(
                    format!("attr-{length}-{storage}-{kind}"),
                    "s".repeat(length),
                );
                case.storage = storage;
                case.kind = kind;
                cases.push(case);
            }
        }
    }
    let mut names: Vec<String> =
        serde_json::from_str(include_str!("../fixtures/rust-symbol-names.json")).unwrap();
    names.sort_by_key(String::len);
    names.dedup();
    assert_eq!(names.len(), 6);
    for (index, name) in names.iter().enumerate() {
        cases.push(Case::new(format!("real-{index}"), name.clone()));
        cases.push(Case::new(
            format!("plain-real-{index}"),
            "s".repeat(name.len()),
        ));
    }
    for (index, prefix) in [
        "_R",
        "_ZN",
        "?dtor$",
        "$cppxdata$",
        "$stateUnwindMap$",
        "$ip2state$",
        "switch.table.",
        ".weak.",
    ]
    .iter()
    .enumerate()
    {
        for length in [64, 256, 512] {
            cases.push(Case::new(
                format!("prefix-{index}-{length}"),
                format!("{prefix}{}", "s".repeat(length - prefix.len())),
            ));
        }
    }
    for length in [255, 256] {
        for storage in [2, 3] {
            let mut case = Case::new(format!("unused-{length}-{storage}"), "s".repeat(length));
            case.storage = storage;
            case.reference = false;
            cases.push(case);
        }
        let mut case = Case::new(format!("no-map-{length}"), "s".repeat(length));
        case.map = false;
        cases.push(case);
        let mut case = Case::new(format!("declared-{length}"), "s".repeat(length));
        case.declaration = true;
        cases.push(case);
    }
    let longest = names.last().unwrap();
    for length in [254, 255, 256, longest.len()] {
        cases.push(Case::new(
            format!("real-truncated-{length}"),
            longest[..length].to_owned(),
        ));
    }
    assert_eq!(cases.len(), 79);
    cases
}

fn append_symbol(
    bytes: &mut Vec<u8>,
    strings: &mut Vec<u8>,
    name: &str,
    value: u32,
    storage: u8,
    kind: u16,
) {
    if name.len() <= 8 {
        bytes.extend_from_slice(name.as_bytes());
        bytes.resize(bytes.len() + 8 - name.len(), 0);
    } else {
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&(strings.len() as u32).to_le_bytes());
        strings.extend_from_slice(name.as_bytes());
        strings.push(0);
    }
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&kind.to_le_bytes());
    bytes.extend([storage, 0]);
}

fn coff(case: &Case, arch: Arch) -> Vec<u8> {
    let mut code = if !case.reference {
        vec![0xb8, 42, 0, 0, 0, 0xc3]
    } else if arch == Arch::Win64 {
        vec![
            0x48, 0x83, 0xec, 0x28, 0xe8, 0, 0, 0, 0, 0x48, 0x83, 0xc4, 0x28, 0xc3,
        ]
    } else {
        vec![0xe8, 0, 0, 0, 0, 0xc3]
    };
    let target = code.len() as u32;
    code.extend([0xb8, 42, 0, 0, 0, 0xc3]);
    let mut relocation = Vec::new();
    if case.reference {
        relocation.extend_from_slice(&(if arch == Arch::Win64 { 5u32 } else { 1 }).to_le_bytes());
        relocation.extend_from_slice(&1u32.to_le_bytes());
        relocation
            .extend_from_slice(&(if arch == Arch::Win64 { 4u16 } else { 0x14 }).to_le_bytes());
    }
    let mut strings = vec![0; 4];
    let mut symbols = Vec::new();
    append_symbol(&mut symbols, &mut strings, "probe_entry", 0, 2, 0x20);
    append_symbol(
        &mut symbols,
        &mut strings,
        &case.name,
        target,
        case.storage,
        case.kind,
    );
    let length = strings.len() as u32;
    strings[..4].copy_from_slice(&length.to_le_bytes());
    let mut bytes = vec![0u8; 60];
    bytes[0..2].copy_from_slice(
        &(if arch == Arch::Win64 {
            0x8664u16
        } else {
            0x14c
        })
        .to_le_bytes(),
    );
    bytes[2..4].copy_from_slice(&1u16.to_le_bytes());
    bytes[8..12].copy_from_slice(&((60 + code.len() + relocation.len()) as u32).to_le_bytes());
    bytes[12..16].copy_from_slice(&2u32.to_le_bytes());
    bytes[20..25].copy_from_slice(b".text");
    bytes[36..40].copy_from_slice(&(code.len() as u32).to_le_bytes());
    bytes[40..44].copy_from_slice(&60u32.to_le_bytes());
    if case.reference {
        bytes[44..48].copy_from_slice(&((60 + code.len()) as u32).to_le_bytes());
    }
    bytes[52..54].copy_from_slice(&u16::from(case.reference).to_le_bytes());
    bytes[56..60].copy_from_slice(&0x60000020u32.to_le_bytes());
    bytes.extend(code);
    bytes.extend(relocation);
    bytes.extend(symbols);
    bytes.extend(strings);
    bytes
}

pub(super) fn matrix() {
    let root = repo().join("build/symbol-repro");
    fs::create_dir_all(&root).unwrap();
    source_hashes(&root);
    let mut tools = BTreeMap::new();
    for file in [
        Path::new(STUDIO).join("bin/dcc32.exe"),
        Path::new(STUDIO).join("bin/dcc64.exe"),
        Path::new(MSVC).join("bin/Hostx64/x86/link.exe"),
        Path::new(MSVC).join("bin/Hostx64/x64/link.exe"),
    ] {
        tools.insert(
            file.display().to_string(),
            format!("{:x}", Sha256::digest(fs::read(&file).unwrap())),
        );
    }
    fs::write(
        root.join("toolchain-hashes.json"),
        serde_json::to_vec_pretty(&tools).unwrap(),
    )
    .unwrap();
    let mut accepted = 0;
    let mut rejected = 0;
    for arch in [Arch::Win64, Arch::Win32] {
        for case in cases() {
            let folder = root.join(arch.name()).join(&case.id);
            fs::create_dir_all(&folder).unwrap();
            let object = coff(&case, arch);
            fs::write(folder.join("probe.obj"), &object).unwrap();
            let mut declaration =
                "function Probe: Integer; cdecl; external name 'probe_entry';".to_owned();
            if case.declaration {
                declaration.push_str(&format!(
                    "\nfunction Target: Integer; cdecl; external name '{}';",
                    case.name
                ));
            }
            fs::write(folder.join("SymbolProbe.dpr"), format!("program SymbolProbe;\n{{$APPTYPE CONSOLE}}\n{{$L probe.obj}}\n{declaration}\nbegin\n Writeln(Probe);\nend.\n")).unwrap();
            let mut command = Command::new(Path::new(STUDIO).join(format!(
                "bin/dcc{}.exe",
                if arch == Arch::Win64 { 64 } else { 32 }
            )));
            command
                .current_dir(&folder)
                .args(["--no-config", "-B"])
                .arg(format!(
                    "-U{}",
                    Path::new(STUDIO)
                        .join("lib")
                        .join(arch.name())
                        .join("release")
                        .display()
                ))
                .arg("SymbolProbe.dpr");
            if case.map {
                command.arg("-GD");
            }
            let output = command.output().unwrap();
            let diagnostics = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            fs::write(folder.join("compiler.txt"), &diagnostics).unwrap();
            let mut runtime = None;
            if case.name.len() <= 255 {
                assert!(
                    output.status.success(),
                    "{} {}: {diagnostics}",
                    arch.name(),
                    case.id
                );
                let text = child(
                    &mut Command::new(folder.join("SymbolProbe.exe")),
                    &folder,
                    "runtime",
                    0,
                );
                assert_eq!(text.trim(), "42");
                runtime = Some(text);
                accepted += 1;
            } else {
                assert!(!output.status.success(), "Long name accepted: {}", case.id);
                contains(&diagnostics, &["E1028"]);
                rejected += 1;
            }
            fs::write(folder.join("result.json"), serde_json::to_vec_pretty(&serde_json::json!({"arch":arch.name(),"id":case.id,"name":case.name,"name_bytes":case.name.len(),"compiler_exit":output.status.code(),"diagnostics":diagnostics,"runtime":runtime,"object_sha256":format!("{:x}",Sha256::digest(&object)),"command":format!("{command:?}")})).unwrap()).unwrap();
        }
        for length in [255, 256, 1024] {
            let folder = root.join(arch.name()).join(format!("plain-{length}"));
            child(
                Command::new(
                    Path::new(MSVC)
                        .join("bin/Hostx64")
                        .join(arch.msvc())
                        .join("link.exe"),
                )
                .current_dir(&folder)
                .args([
                    "/nologo",
                    "/entry:probe_entry",
                    "/subsystem:console",
                    "/nodefaultlib",
                    "/safeseh:no",
                    "/out:msvc.exe",
                    "probe.obj",
                ])
                .arg(format!("/machine:{}", arch.msvc())),
                &folder,
                "msvc-link",
                0,
            );
            child(
                &mut Command::new(folder.join("msvc.exe")),
                &folder,
                "msvc-runtime",
                42,
            );
        }
    }
    assert_eq!((accepted, rejected), (56, 102));
    fs::write(root.join("summary.json"), serde_json::to_vec_pretty(&serde_json::json!({"delphi_cases":158,"msvc_cases":6,"delphi_accepted":accepted,"delphi_rejected":rejected,"mismatches":[]})).unwrap()).unwrap();
    cleanup_generated(&root);
}
