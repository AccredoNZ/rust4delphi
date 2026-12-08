use super::*;

fn u16_at(bytes: &[u8], offset: usize) -> usize {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap()) as usize
}
fn u32_at(bytes: &[u8], offset: usize) -> usize {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize
}
fn codeview(bytes: &[u8]) -> usize {
    let pe = u32_at(bytes, 60);
    let optional = pe + 24;
    let directory = optional
        + if u16_at(bytes, optional) == 0x20b {
            112
        } else {
            96
        };
    let rva = u32_at(bytes, directory + 6 * 8);
    assert_ne!(rva, 0);
    assert_eq!(u32_at(bytes, directory + 6 * 8 + 4), 28);
    let sections = optional + u16_at(bytes, pe + 20);
    for index in 0..u16_at(bytes, pe + 6) {
        let at = sections + index * 40;
        let size = u32_at(bytes, at + 8).max(u32_at(bytes, at + 16));
        let address = u32_at(bytes, at + 12);
        if rva >= address && rva < address + size {
            let debug = u32_at(bytes, at + 20) + rva - address;
            assert_eq!(u32_at(bytes, debug + 12), 2);
            let record = u32_at(bytes, debug + 24);
            assert_eq!(&bytes[record..record + 4], b"RSDS");
            return record;
        }
    }
    panic!("Bound debug directory is not mapped");
}

fn capture(exe: &Path, folder: &Path, arch: Arch, name: &str) -> (String, String) {
    let script = folder.join(format!("{name}.cdb"));
    fs::write(&script, "lmvm MixedHost\nsxe -c \".echo ===MIXED_STACK===;k 20;lmvm MixedHost;.echo ===END_MIXED_STACK===;gc\" bpe\ng\n").unwrap();
    let debugger = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\Debuggers")
        .join(arch.msvc())
        .join("cdb.exe");
    let output = child(
        Command::new(debugger)
            .args(["-o", "-G", "-y"])
            .arg(folder)
            .arg("-cf")
            .arg(&script)
            .arg(exe)
            .arg("--debug"),
        folder,
        name,
        0,
    );
    contains(&output, &["MIXED_STACK_PASS"]);
    let frames = output
        .rsplit("===MIXED_STACK===")
        .next()
        .unwrap()
        .split("===END_MIXED_STACK===")
        .next()
        .unwrap()
        .to_owned();
    contains(&frames, &["Child"]);
    (output, frames)
}

pub(super) fn matrix() {
    for arch in [Arch::Win32, Arch::Win64] {
        let root = repo().join("build/mixed-stack").join(arch.name());
        fs::create_dir_all(&root).unwrap();
        build(
            Command::new(tool())
                .current_dir(repo())
                .args(["build", "--arch", arch.name(), "--crate-manifest"])
                .arg(repo().join("tests/mixed-stack/Cargo.toml"))
                .arg("--delphi-project")
                .arg(repo().join("tests/mixed-stack/MixedHost.dpr"))
                .args([
                    "--entry-symbol",
                    "rust_mixed_entry",
                    "--debug-symbols",
                    "--build-root",
                ])
                .arg(&root),
            &root,
            "build-proof",
        );
        let exe = root.join(if arch == Arch::Win64 {
            "MixedHost-linked.exe"
        } else {
            "MixedHost.exe"
        });
        let text = child(&mut Command::new(&exe), &root, "normal", 0);
        assert_eq!(text.trim(), "MIXED_STACK_PASS");
        let mut bytes = fs::read(&exe).unwrap();
        let cv = codeview(&bytes);
        let name = bytes[cv + 24..].split(|b| *b == 0).next().unwrap();
        let pdb = PathBuf::from(std::str::from_utf8(name).unwrap());
        assert_eq!(
            fs::canonicalize(&pdb).unwrap(),
            fs::canonicalize(exe.with_extension("pdb")).unwrap()
        );
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(&read(&exe.with_extension("symbols.json"))).unwrap();
        for row in &rows {
            if row["Linked"] != row["Original"] {
                assert!(row["Original"].as_str().unwrap().len() > 255, "{row}");
            }
        }
        let wanted = rows
            .iter()
            .filter(|row| {
                row["Display"]
                    .as_str()
                    .unwrap()
                    .contains("compression_pipeline::rust_")
            })
            .collect::<Vec<_>>();
        assert_eq!(wanted.len(), 2);
        assert!(
            wanted
                .iter()
                .all(|row| row["Original"].as_str().unwrap().len() > 255)
        );
        let (output, frames) = capture(&exe, &root, arch, "bound-stack");
        contains(&output, &["(pdb symbols)"]);
        assert!(
            output.to_lowercase().contains(
                &exe.with_extension("pdb")
                    .display()
                    .to_string()
                    .to_lowercase()
            )
        );
        for row in &wanted {
            contains(&frames, &[row["Display"].as_str().unwrap()]);
            assert!(!frames.contains(row["Linked"].as_str().unwrap()));
        }
        let positions = [
            "!DelphiCallback",
            "::rust_generic_frame::<",
            "::rust_outer_frame::<",
            "!DelphiCaller",
        ]
        .map(|name| frames.find(name).expect("Required mixed frame missing"));
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "{frames}"
        );
        let control = root.join("mismatch-control");
        fs::create_dir_all(&control).unwrap();
        bytes[cv + 4] ^= 1;
        let mutant = control.join(exe.file_name().unwrap());
        fs::write(&mutant, bytes).unwrap();
        fs::copy(exe.with_extension("pdb"), mutant.with_extension("pdb")).unwrap();
        let (output, frames) = capture(&mutant, &control, arch, "mismatched-pdb");
        assert!(!output.contains("(pdb symbols)"), "Mismatched PDB loaded");
        for row in &wanted {
            assert!(
                !frames.contains(row["Display"].as_str().unwrap()),
                "Mismatched PDB accepted"
            );
        }
        fs::write(root.join("proof.json"), serde_json::to_vec_pretty(&serde_json::json!({"architecture":arch.name(),"bound_pdb":pdb,"long_rust_names":wanted,"ordered_mixed_stack":true,"mismatched_pdb_rejected":true})).unwrap()).unwrap();
        cleanup_generated(&root);
    }
}
