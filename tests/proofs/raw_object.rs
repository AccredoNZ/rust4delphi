use super::*;

fn llvm(variant: &Variant, tool: &str, name: &str, args: &[String]) -> String {
    variant
        .inputs
        .runner
        .run(
            name,
            &variant
                .options
                .studio
                .join("bin64")
                .join(format!("llvm-{tool}.exe")),
            args,
        )
        .unwrap()
}

pub(super) fn prepare(variant: &mut Variant, archive_file: &Path) {
    let root = variant.inputs.root.clone();
    let listing = llvm(
        variant,
        "ar",
        "List proof archive",
        &["t".into(), process::path(archive_file)],
    );
    let pattern = Regex::new(r"^rust\.rust\..*-cgu\.0\.rcgu\.o$").unwrap();
    let members = listing
        .lines()
        .filter(|line| pattern.is_match(line))
        .collect::<Vec<_>>();
    assert_eq!(
        members.len(),
        1,
        "Expected exactly one Rust codegen member: {listing}"
    );
    llvm(
        variant,
        "ar",
        "Extract proof object",
        &["x".into(), process::path(archive_file), members[0].into()],
    );
    let original = root.join("rust-original.obj");
    fs::rename(root.join(members[0]), &original).unwrap();
    fs::copy(repo().join("src/runtime.inc"), root.join("runtime.inc")).unwrap();
    let mut input = original.clone();
    if variant.inputs.unwind {
        for name in [
            "typeinfo.obj",
            "typeinfo-original.obj",
            "sizeddelete.obj",
            "delete.obj",
            "typeinfo-provenance.json",
        ] {
            let file = root.join(name);
            if file.exists() {
                if name == "typeinfo-provenance.json" {
                    fs::copy(
                        &file,
                        variant
                            .inputs
                            .runner
                            .results
                            .join("previous-typeinfo-provenance.json"),
                    )
                    .unwrap();
                }
                fs::remove_file(file).unwrap();
            }
        }
        variant
            .inputs
            .tool(
                "Extract genuine CRT type info",
                "extract-typeinfo",
                &[
                    "--arch".into(),
                    variant.inputs.arch.name().into(),
                    "--libcmt".into(),
                    process::path(
                        &variant
                            .options
                            .msvc
                            .join("lib")
                            .join(variant.inputs.arch.msvc())
                            .join("libcmt.lib"),
                    ),
                    "--llvm-ar".into(),
                    process::path(&variant.options.studio.join("bin64/llvm-ar.exe")),
                    "--build-root".into(),
                    process::path(&root),
                ],
            )
            .unwrap();
        for file in ["typeinfo.inc", "unwind_runtime.inc"] {
            fs::copy(repo().join("tests").join(file), root.join(file)).unwrap();
        }
        for host in ["extendedprobe.dpr", "stackprobe.dpr"] {
            let file = root.join(host);
            let text = read(&file).replace("{$I runtime.inc}", "{$I runtime.inc}\n{$IFDEF REAL_TYPE_INFO}\n{$I unwind_runtime.inc}\n{$I typeinfo.inc}\n{$ENDIF}");
            fs::write(file, text).unwrap();
        }
        if variant.inputs.arch == Arch::Win32 {
            llvm(
                variant,
                "objcopy",
                "Normalize CRT free",
                &[
                    "--redefine-sym=_free=free".into(),
                    process::path(&root.join("delete.obj")),
                    process::path(&root.join("delete-normalized.obj")),
                ],
            );
            fs::copy(root.join("delete-normalized.obj"), root.join("delete.obj")).unwrap();
            let merged = root.join("rust-xdata-merged.obj");
            variant
                .inputs
                .tool(
                    "Merge Win32 xdata contributions",
                    "merge-xdata",
                    &[process::path(&original), process::path(&merged)],
                )
                .unwrap();
            variant
                .inputs
                .tool(
                    "Win32 xdata preservation and corruption controls",
                    "validate-xdata",
                    &[
                        "--corrupt-demo".into(),
                        process::path(&original),
                        process::path(&merged),
                    ],
                )
                .unwrap();
            input = root.join("rust-panic.obj");
            llvm(
                variant,
                "objcopy",
                "Rename Win32 panic runtime",
                &[
                    "--redefine-sym=__CxxThrowException@8=RustCxxThrowException".into(),
                    process::path(&merged),
                    process::path(&input),
                ],
            );
        }
    }
    let native = root.join("rust-tls.obj");
    variant
        .inputs
        .tool(
            "Prepare proof thread-local values",
            "tls",
            &[process::path(&input), process::path(&native)],
        )
        .unwrap();
    let input = native.clone();
    let object = root.join("rust.obj");
    if variant.inputs.arch == Arch::Win32 {
        let text = llvm(
            variant,
            "nm",
            "Inspect original proof imports",
            &["-u".into(), process::path(&input)],
        );
        let mut renames = String::new();
        for name in text
            .lines()
            .filter_map(|line| line.split_whitespace().last())
        {
            let new = if let Some(stem) = name
                .strip_prefix("__imp__")
                .and_then(|s| s.rsplit_once('@').map(|(stem, _)| stem))
            {
                format!("__imp_{stem}")
            } else if [
                "_memcpy",
                "_memcmp",
                "_memset",
                "_memmove",
                "_strlen",
                "_wcslen",
                "__tls_index",
                "___CxxFrameHandler3",
                "_DelphiRustAlloc",
                "_DelphiRustAllocZeroed",
                "_DelphiRustDealloc",
                "_DelphiRustRealloc",
            ]
            .contains(&name)
            {
                name[1..].to_owned()
            } else {
                name.to_owned()
            };
            if new != name {
                renames.push_str(&format!("{name} {new}\n"));
            }
        }
        let map = root.join("normalize.map");
        fs::write(&map, renames).unwrap();
        llvm(
            variant,
            "objcopy",
            "Normalize Win32 proof symbols",
            &[
                format!("--redefine-syms={}", map.display()),
                process::path(&input),
                process::path(&object),
            ],
        );
        let text = llvm(
            variant,
            "nm",
            "Inspect proof imports",
            &["-u".into(), process::path(&object)],
        );
        let imports = text
            .lines()
            .filter_map(|line| line.split_whitespace().last())
            .filter(|name| name.starts_with("__imp_"))
            .collect::<Vec<_>>();
        let mut bindings = "var\n".to_owned();
        for name in &imports {
            bindings.push_str(&format!("  {name}: Pointer;\n"));
        }
        bindings.push_str("procedure BindImports;\nvar Module: HMODULE;\nbegin\n");
        let api_pattern = Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").unwrap();
        for name in imports {
            let api = &name[6..];
            assert!(api_pattern.is_match(api));
            let dll = if api.starts_with("Nt") || api.starts_with("Rtl") {
                "ntdll.dll"
            } else if ["WaitOnAddress", "WakeByAddressAll", "WakeByAddressSingle"].contains(&api) {
                "kernelbase.dll"
            } else {
                "kernel32.dll"
            };
            bindings.push_str(&format!("  Module := GetModuleHandle('{dll}');\n  {name} := GetProcAddress(Module, '{api}');\n  if {name} = nil then begin Writeln('Missing import: {dll}!{api}'); Flush(Output); ExitProcess(70); end;\n"));
        }
        bindings.push_str("end;\n");
        fs::write(root.join("bindings.inc"), bindings).unwrap();
    } else {
        fs::copy(repo().join("src/bindings.inc"), root.join("bindings.inc")).unwrap();
        let text = llvm(
            variant,
            "nm",
            "Inspect proof imports",
            &["-u".into(), process::path(&original)],
        );
        fs::write(root.join("undefined.txt"), text).unwrap();
        variant
            .inputs
            .tool(
                "Validate proof bindings",
                "validate-bindings",
                &[
                    process::path(&root.join("undefined.txt")),
                    process::path(&root.join("bindings.inc")),
                ],
            )
            .unwrap();
        let count = variant
            .inputs
            .tool(
                "Prepare Win64 proof metadata",
                "object",
                &[process::path(&input), process::path(&object)],
            )
            .unwrap();
        variant.inputs.prepared.derived_pdata = count.trim().parse().unwrap();
        assert!(variant.inputs.prepared.derived_pdata > 0);
    }
    variant.inputs.prepared.main_object = original.clone();
    variant.inputs.prepared.combined_object = if variant.inputs.arch == Arch::Win64 {
        native
    } else {
        object.clone()
    };
    variant.inputs.prepared.final_object = object;
}
