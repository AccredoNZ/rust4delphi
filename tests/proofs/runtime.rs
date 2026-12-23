use super::*;

#[path = "raw_object.rs"]
mod raw_object;

struct Variant {
    inputs: Inputs,
    options: Options,
    allocator: bool,
    frame_pointers: bool,
}

impl Variant {
    fn new(arch: Arch, allocator: bool, unwind: bool, frame_pointers: bool) -> Self {
        let name = format!(
            "{}-{}-{}-{}",
            arch.name(),
            if allocator { "delphi" } else { "system" },
            if unwind { "unwind" } else { "abort" },
            if frame_pointers { "fp" } else { "no-fp" }
        );
        let root = repo().join("build/runtime-proofs").join(name);
        process::check_space(&root).unwrap();
        fs::create_dir_all(root.join("results")).unwrap();
        let pass = root.join("results/PASS.txt");
        if pass.exists() {
            fs::remove_file(pass).unwrap();
        }
        source_hashes(&root.join("results"));
        for file in [
            "stack.rs",
            "useful.rs",
            "unwind.rs",
            "extendedprobe.dpr",
            "stackprobe.dpr",
            "unwindprobe.dpr",
        ] {
            fs::copy(repo().join("tests").join(file), root.join(file)).unwrap();
        }
        let runner = process::Runner {
            cwd: root.clone(),
            results: root.join("results"),
            commands: root.join("results/commands.log"),
        };
        let inputs = Inputs {
            kit: repo(),
            arch,
            root: root.clone(),
            runner,
            prepared: archive::empty(),
            unwind,
            map2pdb: None,
            executable: tool(),
        };
        let options = Options {
            arch,
            manifest: root.join("Cargo.toml"),
            project: root.join("extendedprobe.dpr"),
            entry: "rust_add".into(),
            library: None,
            configuration: "Release".into(),
            allocator,
            unwind,
            debug: false,
            run: false,
            map2pdb: None,
            root,
            studio: PathBuf::from(STUDIO),
            msvc: PathBuf::from(MSVC),
            cargo: PathBuf::from("cargo"),
        };
        Self {
            inputs,
            options,
            allocator,
            frame_pointers,
        }
    }

    fn prepare(&mut self) {
        let root = self.inputs.root.clone();
        let archive_file = root.join("rust.lib");
        let mut args: Vec<String> = [
            if self.inputs.unwind {
                "unwind.rs"
            } else {
                "stack.rs"
            },
            "--crate-name",
            "rust",
            "--crate-type",
            "staticlib",
            "--edition",
            "2024",
            "--target",
            self.inputs.arch.target(),
            "-C",
            "opt-level=2",
            "-C",
            "target-feature=+crt-static",
            "-C",
            "lto=fat",
            "-C",
            "codegen-units=1",
            "--print",
            "native-static-libs",
            "-o",
            "rust.lib",
        ]
        .map(str::to_owned)
        .into();
        args.extend([
            "-C".into(),
            format!(
                "panic={}",
                if self.inputs.unwind {
                    "unwind"
                } else {
                    "abort"
                }
            ),
        ]);
        if self.inputs.arch == Arch::Win32 {
            args.extend([
                "-C".into(),
                format!(
                    "force-frame-pointers={}",
                    if self.frame_pointers { "yes" } else { "no" }
                ),
            ]);
        }
        if self.allocator {
            args.extend(["--cfg".into(), "delphi_allocator".into()]);
        }
        let environment = BTreeMap::new();
        self.inputs
            .runner
            .run_env(
                "Build proof staticlib",
                Path::new("rustc"),
                &args,
                &environment,
            )
            .unwrap();
        raw_object::prepare(self, &archive_file);
        if self.allocator {
            let source = read(&root.join("stack.rs"));
            contains(&source, &["#[global_allocator]"]);
            let runtime = read(&root.join("runtime.inc"));
            for forbidden in ["RustAllocLock", "LockRustAlloc", "UnlockRustAlloc"] {
                assert!(!runtime.contains(forbidden));
            }
            assert!(!Regex::new(r"\bGetMem\(").unwrap().is_match(&runtime));
            assert!(runtime.matches("System.IsMultiThread := True").count() >= 4);
            for host in ["extendedprobe.dpr", "stackprobe.dpr", "unwindprobe.dpr"] {
                contains(&read(&root.join(host)), &["System.IsMultiThread := True"]);
            }
        }
    }

    fn link(&self, host: &str) -> PathBuf {
        let mut args = vec![
            "--no-config".into(),
            "-B".into(),
            "-GD".into(),
            format!(
                "-U{}",
                self.options
                    .studio
                    .join("lib")
                    .join(self.inputs.arch.name())
                    .join("release")
                    .display()
            ),
        ];
        if self.allocator {
            args.push("-DDELPHI_RUST_ALLOCATOR".into());
        }
        if self.inputs.unwind {
            args.push("-DREAL_TYPE_INFO".into());
        }
        args.push(format!("{host}.dpr"));
        self.inputs
            .runner
            .run(
                &format!("Link {host}"),
                &self.options.studio.join(format!(
                    "bin/dcc{}.exe",
                    if self.inputs.arch == Arch::Win32 {
                        32
                    } else {
                        64
                    }
                )),
                &args,
            )
            .unwrap();
        let exe = self.inputs.root.join(format!("{host}.exe"));
        let application = if self.inputs.arch == Arch::Win64 {
            let merged = self.inputs.root.join(format!("{host}-linked.exe"));
            self.inputs
                .tool(
                    "Merge proof exception directory",
                    "exe",
                    &[
                        process::path(&exe),
                        process::path(&merged),
                        self.inputs.prepared.derived_pdata.to_string(),
                    ],
                )
                .unwrap();
            let map = exe.with_extension("map");
            self.inputs
                .tool(
                    "Rdata reference corruption control",
                    if self.inputs.unwind {
                        "validate-unwind-rdata"
                    } else {
                        "validate-rdata"
                    },
                    &[
                        "--corrupt-demo".into(),
                        process::path(&self.inputs.prepared.combined_object),
                        process::path(&merged),
                        process::path(&map),
                    ],
                )
                .unwrap();
            self.inputs
                .tool(
                    "Metadata corruption controls",
                    if self.inputs.unwind {
                        "validate-unwind"
                    } else {
                        "validate-metadata"
                    },
                    &[
                        "--corrupt-demo".into(),
                        process::path(&self.inputs.prepared.combined_object),
                        process::path(&merged),
                        process::path(&map),
                        process::path(&exe),
                    ],
                )
                .unwrap();
            merged
        } else {
            let unmerged = self.inputs.root.join(format!("{host}-unmerged.exe"));
            fs::copy(&exe, &unmerged).unwrap();
            self.inputs
                .tool(
                    "Apply proof thread-local template",
                    "exe",
                    &[process::path(&unmerged), process::path(&exe), "0".into()],
                )
                .unwrap();
            exe.clone()
        };
        if self.inputs.arch == Arch::Win64 && self.inputs.unwind {
            self.inputs
                .tool(
                    &format!("{host} required data relocation corruption control"),
                    "validate-unwind",
                    &[
                        "--require-data-relocation".into(),
                        "--corrupt-demo".into(),
                        process::path(&self.inputs.prepared.combined_object),
                        process::path(&application),
                        process::path(&exe.with_extension("map")),
                        process::path(&exe),
                    ],
                )
                .unwrap();
        }
        application
    }

    fn dependencies(&self, exe: &Path, registry: bool) {
        let text = self
            .inputs
            .runner
            .run(
                &format!(
                    "{} dependencies",
                    exe.file_stem().unwrap().to_string_lossy()
                ),
                &self
                    .options
                    .msvc
                    .join("bin/Hostx64")
                    .join(self.inputs.arch.msvc())
                    .join("dumpbin.exe"),
                &["/dependents".into(), process::path(exe)],
            )
            .unwrap();
        let pattern = Regex::new(r"(?im)^\s+([a-z0-9_.-]+\.(?:dll|bpl))\s*$").unwrap();
        let names = pattern
            .captures_iter(&text)
            .map(|c| c[1].to_ascii_lowercase())
            .collect::<Vec<_>>();
        assert!(names.iter().any(|n| n == "kernel32.dll"), "{text}");
        for name in names {
            assert!(
                [
                    "kernel32.dll",
                    "oleaut32.dll",
                    "msvcrt.dll",
                    "ntdll.dll",
                    "user32.dll"
                ]
                .contains(&name.as_str())
                    || (registry && name == "advapi32.dll"),
                "Unexpected dependency {name}"
            );
        }
        if self.inputs.arch == Arch::Win64 {
            self.inputs
                .runner
                .run(
                    "Dump unwind metadata",
                    &self.options.msvc.join("bin/Hostx64/x64/dumpbin.exe"),
                    &["/unwindinfo".into(), process::path(exe)],
                )
                .unwrap();
        }
    }

    fn panic(&self, exe: &Path) {
        let address_frames = Regex::new(r"(?m)^\s*\d+:\s+0x[0-9a-f]+").unwrap();
        let first_frame = Regex::new(r"(?m)^\s+0:\s+0x[0-9a-f]+").unwrap();
        for (name, backtrace) in [("short", "1"), ("full", "full")] {
            let text = child(
                Command::new(exe)
                    .arg("--panic")
                    .env("RUST_BACKTRACE", backtrace)
                    .current_dir(&self.inputs.root),
                &self.inputs.runner.results,
                &format!(
                    "{}-panic-{name}",
                    exe.file_stem().unwrap().to_string_lossy()
                ),
                FATAL_PANIC,
            );
            contains(
                &text,
                &["intentional Rust panic from Delphi integration test"],
            );
            if name == "full" {
                let count = address_frames.find_iter(&text).count();
                if self.inputs.arch == Arch::Win64 {
                    assert!(count >= 10, "Only {count} address-bearing frames:\n{text}");
                } else {
                    assert!(first_frame.is_match(&text), "{text}");
                }
            }
        }
    }

    fn stack32(&self, exe: &Path) {
        let walk = child(
            Command::new(exe).current_dir(&self.inputs.root),
            &self.inputs.runner.results,
            "stackwalk",
            0,
        );
        let address = |symbol: &str| -> u64 {
            let pattern = Regex::new(&format!(r"{symbol}=RVA 0x([0-9A-F]+)")).unwrap();
            let found = pattern.captures(&walk).unwrap();
            u64::from_str_radix(&found[1], 16).unwrap()
        };
        let inner = address("rust_stack_inner");
        let outer = address("rust_stack_outer");
        let (inner_extent, outer_extent) = if self.frame_pointers {
            (0x15, 0x1d)
        } else {
            (0x0f, 0x17)
        };
        let frames = Regex::new(r"frame\[\d+\]=RVA 0x([0-9A-F]+)")
            .unwrap()
            .captures_iter(&walk)
            .map(|c| u64::from_str_radix(&c[1], 16).unwrap())
            .collect::<Vec<_>>();
        let inner_index = frames
            .iter()
            .position(|pc| *pc > inner && *pc < inner + inner_extent)
            .expect("Inner Rust frame missing");
        let outer_index = frames
            .iter()
            .position(|pc| *pc > outer && *pc < outer + outer_extent);
        if self.frame_pointers {
            assert!(outer_index.expect("Outer Rust frame missing") > inner_index);
        } else {
            assert_eq!(outer_index, None, "Control must lose only the outer frame");
        }
    }

    fn disassembly(&self) -> String {
        let symbols = if self.inputs.arch == Arch::Win32 {
            "_rust_stack_inner,_rust_stack_outer"
        } else {
            "rust_stack_inner,rust_stack_outer"
        };
        self.inputs
            .runner
            .run(
                "Disassemble stack probes",
                &self.options.studio.join("bin64/llvm-objdump.exe"),
                &[
                    "-d".into(),
                    format!("--disassemble-symbols={symbols}"),
                    process::path(&self.inputs.prepared.combined_object),
                ],
            )
            .unwrap()
    }

    fn extended(&self, exe: &Path, disassembly: &str) {
        let text = child(
            Command::new(exe).current_dir(&self.inputs.root),
            &self.inputs.runner.results,
            "extended-normal",
            0,
        );
        contains(
            &text,
            &[
                &format!(
                    "Delphi {}-bit: 900 String/Vec cycles passed",
                    if self.inputs.arch == Arch::Win32 {
                        32
                    } else {
                        64
                    }
                ),
                "8 worker threads: TLS isolation and 64-byte alignment passed",
                "Float probe passed: scale=3 half=4.5 measure=12.5,37",
            ],
        );
        if self.allocator {
            contains(&text, &["Rust allocator failure: nil, ceiling: nil"]);
            let pattern = Regex::new(
                r"Rust global allocator via Delphi: allocs=(\d+) deallocs=(\d+) reallocs=(\d+)",
            )
            .unwrap();
            let counts = pattern
                .captures(&text)
                .expect("Missing Delphi allocator counts");
            assert!(counts[1].parse::<u64>().unwrap() > 0);
            assert_eq!(&counts[1], &counts[2]);
            assert!(counts[3].parse::<u64>().unwrap() > 0);
        }
        if self.inputs.arch == Arch::Win64 {
            contains(
                &text,
                &[
                    &format!(
                        "Static Rust unwind records={}",
                        self.inputs.prepared.derived_pdata
                    ),
                    "Static unwind stack walk passed:",
                ],
            );
            stack_offsets(disassembly, &text);
        }
    }

    fn cdb(&self, exe: &Path) {
        let commands = self.inputs.root.join("cdb-commands.txt");
        fs::write(
            &commands,
            "sxn bpe\ng\n.echo ===STACK===\nkb\n.echo ===EXCEPTION===\n!analyze -v\nq\n",
        )
        .unwrap();
        let text = child(
            Command::new(r"C:\Program Files (x86)\Windows Kits\10\Debuggers\x86\cdb.exe")
                .args(["-o", "-G", "-cf"])
                .arg(&commands)
                .arg(exe)
                .arg("--panic")
                .env("RUST_BACKTRACE", "full"),
            &self.inputs.runner.results,
            "cdb-fatal-panic",
            0,
        );
        contains(
            &text,
            &[
                "intentional Rust panic from Delphi integration test",
                "ExceptionCode: c0000409",
                "FAST_FAIL_FATAL_APP_EXIT",
                "Stack unwind information not available. Following frames may be wrong.",
            ],
        );
    }

    fn float_control(&self) {
        let runtime = self.inputs.root.join("runtime.inc");
        let original = read(&runtime);
        let symbol = if self.inputs.arch == Arch::Win64 {
            "_fltused"
        } else {
            "__fltused"
        };
        let pattern = Regex::new(&format!(r"\{{\$IFDEF CPUX{}\}}\r?\nvar\r?\n\s*{symbol}: Integer = \$9875;\r?\n\{{\$ENDIF\}}\r?\n?", if self.inputs.arch == Arch::Win64 { 64 } else { 86 })).unwrap();
        let changed = pattern.replace(&original, "");
        assert_ne!(changed, original, "Float marker not removed");
        let undefined = self
            .inputs
            .runner
            .run(
                "Inspect float undefined symbol",
                &self.options.studio.join("bin64/llvm-nm.exe"),
                &[
                    "-u".into(),
                    process::path(&self.inputs.prepared.main_object),
                ],
            )
            .unwrap();
        contains(&undefined, &[symbol]);
        fs::write(&runtime, changed.as_bytes()).unwrap();
        let mut command = Command::new(self.options.studio.join(format!(
            "bin/dcc{}.exe",
            if self.inputs.arch == Arch::Win32 {
                32
            } else {
                64
            }
        )));
        command
            .current_dir(&self.inputs.root)
            .args(["--no-config", "-B", "-GD"])
            .arg(format!(
                "-U{}",
                self.options
                    .studio
                    .join("lib")
                    .join(self.inputs.arch.name())
                    .join("release")
                    .display()
            ));
        if self.allocator {
            command.arg("-DDELPHI_RUST_ALLOCATOR");
        }
        let output = command.arg("extendedprobe.dpr").output().unwrap();
        fs::write(&runtime, original).unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        fs::write(
            self.inputs.runner.results.join("float-link-control.log"),
            &text,
        )
        .unwrap();
        assert!(!output.status.success(), "Missing float definition linked");
        contains(&text, &["E2065", symbol]);
    }

    fn run(&mut self) {
        self.prepare();
        let disassembly = self.disassembly();
        if self.inputs.arch == Arch::Win32 {
            contains(&disassembly, &["calll"]);
            for offset in if self.frame_pointers {
                ["14", "1c"]
            } else {
                ["e", "16"]
            } {
                assert!(
                    Regex::new(&format!(r"(?m)^\s+{offset}:\s+c3"))
                        .unwrap()
                        .is_match(&disassembly),
                    "Unexpected function extent: {disassembly}"
                );
            }
            if self.frame_pointers {
                assert!(Regex::new(r"pushl\s+%ebp").unwrap().is_match(&disassembly));
            }
            let exe = self.link("stackprobe");
            self.stack32(&exe);
            self.dependencies(&exe, true);
            self.panic(&exe);
            if self.frame_pointers {
                self.cdb(&exe);
            }
        }
        assert!(!read(&self.inputs.root.join("extendedprobe.dpr")).contains("RtlAddFunctionTable"));
        let exe = self.link("extendedprobe");
        self.extended(&exe, &disassembly);
        self.dependencies(&exe, false);
        self.panic(&exe);
        if !self.inputs.unwind && self.frame_pointers {
            self.float_control();
        }
        if self.inputs.unwind {
            let exe = self.link("unwindprobe");
            recovery::gate(
                &exe,
                &self.inputs.runner.results.join("recovery"),
                self.allocator,
            );
            self.dependencies(&exe, true);
            self.panic(&exe);
        }
        fs::write(self.inputs.runner.results.join("PASS.txt"), "PASS runtime, metadata corruption controls, stack walking, allocation, TLS, float, fatal panic and recovery controls\n").unwrap();
        cleanup_generated(&self.inputs.root);
    }
}

fn stack_offsets(disassembly: &str, probe: &str) {
    let return_after = |symbol: &str, call: &str| {
        let marker = format!("<{symbol}>:");
        let block = disassembly
            .split_once(&marker)
            .unwrap()
            .1
            .split("\n\nDisassembly")
            .next()
            .unwrap();
        let pattern = Regex::new(&format!(r"(?m)^\s*([0-9a-f]+):([^\n]*?{call}[^\n]*)")).unwrap();
        let row = pattern
            .captures(block)
            .expect("Missing expected stack probe call");
        let address = u64::from_str_radix(&row[1], 16).unwrap();
        let bytes = row[2].split('\t').next().unwrap();
        let size = Regex::new(r"\b[0-9a-f]{2}\b")
            .unwrap()
            .find_iter(bytes)
            .count();
        assert!(size > 0);
        address + size as u64
    };
    let expected = [
        return_after("rust_stack_inner", r"callq\s+\*%rax"),
        return_after("rust_stack_outer", r"callq\s+0x"),
    ];
    let line = probe
        .lines()
        .find(|line| line.starts_with("Static unwind stack walk passed:"))
        .unwrap();
    let actual = Regex::new(r"pc_rva=([0-9A-Fa-f]+)\s+start_rva=([0-9A-Fa-f]+)")
        .unwrap()
        .captures_iter(line)
        .map(|c| c[1].parse::<u64>().unwrap() - c[2].parse::<u64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
}

pub(super) fn matrix(arch: Arch) {
    for allocator in [false, true] {
        for unwind in [false, true] {
            for frame_pointers in if arch == Arch::Win32 {
                vec![true, false]
            } else {
                vec![true]
            } {
                Variant::new(arch, allocator, unwind, frame_pointers).run();
            }
        }
    }
}
