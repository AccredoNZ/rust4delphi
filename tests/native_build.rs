#![cfg(windows)]
use serde_json::Value;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn run(command: &mut Command, log: &Path) -> String {
    let output = command.output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    fs::write(log, &text).unwrap();
    assert!(output.status.success(), "{command:?}: {text}");
    text
}
fn json(path: &Path) -> Value {
    serde_json::from_str(
        fs::read_to_string(path)
            .unwrap()
            .trim_start_matches('\u{feff}'),
    )
    .unwrap()
}
fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for item in fs::read_dir(source).unwrap() {
        let item = item.unwrap();
        let to = destination.join(item.file_name());
        if item.file_type().unwrap().is_dir() {
            copy_tree(&item.path(), &to);
        } else {
            fs::copy(item.path(), to).unwrap();
        }
    }
}
struct Suite {
    repo: PathBuf,
    root: PathBuf,
    tool: PathBuf,
    bin: PathBuf,
    path: std::ffi::OsString,
    cache: PathBuf,
}
impl Suite {
    fn example(&self, name: &str, arch: &str, options: &[&str]) -> PathBuf {
        let target = self.root.join(name).join("cargo-target");
        let generated = target.join("rust4delphi").join(arch);
        fs::create_dir_all(&generated).unwrap();
        let mut command = if name == "starter" {
            let mut command = Command::new("cargo");
            command.arg("rust4delphi");
            command
        } else {
            Command::new(&self.tool)
        };
        command
            .current_dir(&self.repo)
            .env("PATH", &self.path)
            .env("LOCALAPPDATA", &self.cache)
            .env("CARGO_TARGET_DIR", &target)
            .arg("build")
            .arg(format!("examples/{name}"))
            .args(["--arch", arch, "--run"])
            .args(options);
        run(&mut command, &generated.join("test-build.log"));
        assert!(!self.bin.join("powershell-called").exists());
        let commands = fs::read_to_string(generated.join("results/commands.log"))
            .unwrap()
            .to_ascii_lowercase();
        for denied in ["powershell", "pwsh", "python", ".ps1"] {
            assert!(!commands.contains(denied), "example invoked {denied}");
        }
        let inputs = json(&generated.join("results/delphi-build-inputs.json"));
        assert_eq!(
            inputs["unwind"],
            name == "panic-unwind",
            "panic mode must come from project configuration"
        );
        assert_eq!(
            commands.contains("-ddelphi_rust_allocator"),
            name == "shared-allocator",
            "allocator must come from project configuration"
        );
        generated
    }

    fn build(
        &self,
        name: &str,
        arch: &str,
        manifest: &Path,
        project: &Path,
        entry: &str,
        options: &[&str],
    ) -> PathBuf {
        let generated = self.root.join(name).join(arch);
        fs::create_dir_all(&generated).unwrap();
        let mut command = if name == "starter" {
            let mut c = Command::new("cargo");
            c.arg("rust4delphi");
            c
        } else {
            Command::new(&self.tool)
        };
        command
            .current_dir(&self.root)
            .env("PATH", &self.path)
            .env("LOCALAPPDATA", &self.cache)
            .args(["build", "--arch", arch, "--crate-manifest"])
            .arg(manifest)
            .arg("--delphi-project")
            .arg(project)
            .args(["--entry-symbol", entry, "--build-root"])
            .arg(&generated)
            .arg("--run")
            .args(options);
        if name == "archive-dependencies" {
            command.env("RUST4DELPHI_TEST_NATIVE", generated.join("native"));
        }
        run(&mut command, &generated.join("test-build.log"));
        assert!(
            !self.bin.join("powershell-called").exists(),
            "build invoked PowerShell"
        );
        let log = fs::read_to_string(generated.join("results/commands.log"))
            .unwrap()
            .to_ascii_lowercase();
        for denied in ["pwsh", "powershell", ".ps1", "python", ".py\""] {
            assert!(!log.contains(denied), "build invoked {denied}: {log}");
        }
        let output = json(&generated.join("results/application-output.json"));
        let exe = PathBuf::from(output["Application"].as_str().unwrap());
        assert!(exe.is_file());
        generated
    }
}

#[test]
#[ignore = "Requires RAD Studio 37, MSVC Build Tools and Rust 1.99.1 or later with the Windows targets"]
fn win32_and_win64_builds_without_powershell() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = repo.join("build/native-build");
    fs::create_dir_all(&root).unwrap();
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let deny = bin.join("deny.cs");
    fs::write(&deny,"using System; using System.IO; class Deny { static int Main() { File.WriteAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, \"powershell-called\"), \"called\"); return 97; } }").unwrap();
    run(
        Command::new(r"C:\Windows\Microsoft.NET\Framework\v4.0.30319\csc.exe")
            .arg("/nologo")
            .arg(format!("/out:{}", bin.join("pwsh.exe").display()))
            .arg(&deny),
        &bin.join("compile.log"),
    );
    fs::copy(bin.join("pwsh.exe"), bin.join("powershell.exe")).unwrap();
    let tool = env::var_os("RUST4DELPHI_TEST_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_rust4delphi")));
    fs::copy(
        tool.parent().unwrap().join("cargo-rust4delphi.exe"),
        bin.join("cargo-rust4delphi.exe"),
    )
    .unwrap();
    let mut paths = vec![bin.clone()];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap()));
    let search = env::join_paths(paths).unwrap();
    let suite = Suite {
        repo: repo.clone(),
        root: root.clone(),
        tool,
        bin,
        path: search,
        cache: root.join("cache"),
    };
    let kit = run(
        Command::new(&suite.tool)
            .arg("kit-path")
            .env("LOCALAPPDATA", &suite.cache),
        &root.join("kit.log"),
    );
    let kit = PathBuf::from(kit.trim());
    assert!(!kit.join("build.ps1").exists());
    assert!(!kit.join("tools/python").exists());
    assert!(!kit.join("src/DelphiRustKit.psm1").exists());
    let fixture = repo.join("tests/fixtures/project-settings");
    let project = fixture.join("delphi/ExistingProject.dproj");
    let props = fixture.join("delphi/ProjectSettings.props");
    let original = fs::read(&project).unwrap();
    let original_props = fs::read(&props).unwrap();
    let env_before = env::vars_os().collect::<Vec<_>>();
    for arch in ["win32", "win64"] {
        for (name, flags, expected) in [
            ("starter", vec!["--debug-symbols"], vec!["20 + 22 = 42"]),
            ("zlib-rs", vec![], vec!["zlib"]),
            (
                "shared-allocator",
                vec![],
                vec![
                    "Rust sum: 15",
                    "Rust allocations through Delphi: 1; freed: 1",
                ],
            ),
            (
                "panic-unwind",
                vec![],
                vec![
                    "Rust sum: 15",
                    "Delphi caught: Rust request failed",
                    "Rust call after panic: 15",
                ],
            ),
        ] {
            let generated = suite.example(name, arch, &flags);
            let text = fs::read_to_string(generated.join("results/application.log")).unwrap();
            if name == "panic-unwind" {
                assert!(
                    fs::read_to_string(generated.join("test-build.log"))
                        .unwrap()
                        .contains("example request failed"),
                    "caught-panic diagnostics were hidden"
                );
            }
            for expected in expected {
                assert!(text.contains(expected), "{name} {arch}: {text}");
            }
        }
        for config in ["Release", "Debug"] {
            let input = if config == "Debug" {
                project.with_extension("dpr")
            } else {
                project.clone()
            };
            let generated = suite.build(
                "project",
                arch,
                &fixture.join("Cargo.toml"),
                &input,
                "rust_sum",
                &["--configuration", config, "--debug-symbols"],
            );
            assert_eq!(fs::read(&project).unwrap(), original);
            assert_eq!(fs::read(&props).unwrap(), original_props);
            let metadata = json(&generated.join("results/delphi-project.json"));
            assert_eq!(metadata["Config"], config);
            assert!(
                metadata["Platform"]
                    .as_str()
                    .unwrap()
                    .eq_ignore_ascii_case(arch)
            );
            let defines = metadata["DCC_Define"].as_str().unwrap();
            assert!(defines.contains("EXISTING_PROJECT"));
            assert!(defines.contains(&format!("PROJECT_{}", config.to_uppercase())));
            assert!(
                metadata["DCC_UnitSearchPath"]
                    .as_str()
                    .unwrap()
                    .contains("units;include")
            );
            let expected = repo
                .join("build/project-settings")
                .join(arch)
                .join(config)
                .join("bin/ExistingProject.exe");
            let completed = json(&generated.join("results/application-output.json"));
            assert_eq!(
                fs::canonicalize(completed["Application"].as_str().unwrap()).unwrap(),
                fs::canonicalize(&expected).unwrap(),
                "project output location changed"
            );
            assert!(expected.with_extension("pdb").is_file());
            let post =
                fs::read_to_string(expected.parent().unwrap().join("post-build.txt")).unwrap();
            assert!(post.contains(&format!("15 ({config})")));
            assert!(post.contains("Project post-build event passed"));
            assert!(
                expected
                    .parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join("dcu/ProjectOptions.dcu")
                    .is_file()
            );
            if arch == "win64" {
                let result = Command::new(generated.join("delphi-unmerged.exe"))
                    .arg("--post-build")
                    .output()
                    .unwrap();
                assert_eq!(result.status.code(), Some(1));
                assert!(
                    String::from_utf8_lossy(&result.stderr)
                        .contains("missing the rust4delphi step")
                );
            }
        }
        let combined = suite.build(
            "allocator-panic",
            arch,
            &repo.join("tests/fixtures/allocator-panic/Cargo.toml"),
            &repo.join("tests/fixtures/allocator-panic/delphi/AllocatorPanic.dproj"),
            "rust_try_sum",
            &["--delphi-allocator", "--panic-unwind"],
        );
        let metadata = json(&combined.join("results/delphi-project.json"));
        let defines = metadata["DCC_Define"].as_str().unwrap();
        assert!(defines.contains("EXISTING_ALLOCATOR_PROJECT"));
        assert!(defines.contains("DELPHI_RUST_ALLOCATOR"));
        let application = fs::read_to_string(combined.join("results/application.log")).unwrap();
        for expected in [
            "Rust allocations through Delphi: 1; freed: 1",
            "Delphi caught: Rust request failed",
            "Rust call after panic: 15",
        ] {
            assert!(application.contains(expected), "{arch}: {application}");
        }
        let source = root.join("packages").join(arch).join("source");
        copy_tree(&fixture.join("delphi"), &source);
        let packaged = source.join("ExistingProject.dproj");
        let text=fs::read_to_string(&packaged).unwrap().replace("<DCC_ExeOutput>..\\..\\..\\..\\build\\project-settings\\$(Platform)\\$(Config)\\bin</DCC_ExeOutput>","<DCC_ExeOutput>..\\bin</DCC_ExeOutput>").replace("<DCC_DcuOutput>..\\..\\..\\..\\build\\project-settings\\$(Platform)\\$(Config)\\dcu</DCC_DcuOutput>","<DCC_DcuOutput>..\\dcu</DCC_DcuOutput>").replacen("</PropertyGroup>","<DCC_UsePackage>rtl</DCC_UsePackage><DCC_EnabledPackages>true</DCC_EnabledPackages></PropertyGroup>",1);
        fs::write(&packaged, &text).unwrap();
        let generated = suite.build(
            "packages",
            arch,
            &fixture.join("Cargo.toml"),
            &packaged,
            "rust_sum",
            &[],
        );
        assert_eq!(fs::read_to_string(&packaged).unwrap(), text);
        assert_eq!(
            json(&generated.join("results/delphi-project.json"))["DCC_UsePackage"],
            "rtl"
        );
        assert!(
            fs::read_to_string(generated.join("results/build-delphi-project-settings.log"))
                .unwrap()
                .contains("-LUrtl")
        );
        assert!(
            fs::read_to_string(generated.join("bin/post-build.txt"))
                .unwrap()
                .contains("Project post-build event passed")
        );

        let fixture_c = repo.join("tests/fixtures/c-code");
        let generated = suite.build(
            "c-code",
            arch,
            &fixture_c.join("Cargo.toml"),
            &fixture_c.join("delphi/CCode.dpr"),
            "c_code_sum",
            &["--panic-unwind"],
        );
        let application = fs::read_to_string(generated.join("results/application.log")).unwrap();
        for expected in [
            "Delphi caught an exception from C",
            "C sum: 1056",
            "Thread-local destructors: 8 of 8",
            "Thread-local counts: 9 of 9 threads",
            "Main thread destructors at exit: 1",
        ] {
            assert!(application.contains(expected), "{arch}: {application}");
        }
        let output = json(&generated.join("results/application-output.json"));
        // The executable that Delphi links, without the step that follows.
        let unmerged = Command::new(generated.join(if arch == "win64" {
            "CCode.exe"
        } else {
            "delphi-unmerged.exe"
        }))
        .output()
        .unwrap();
        let text = String::from_utf8_lossy(&unmerged.stderr);
        assert!(
            !unmerged.status.success() && text.contains("missing the rust4delphi step"),
            "{arch}: {unmerged:?}"
        );
        // Only x64 checks the cookie of a C frame while an exception unwinds it.
        let mut smashes = vec!["--overflow"];
        if arch == "win64" {
            smashes.push("--raise-overflow");
        }
        for smash in smashes {
            let overflow = Command::new(output["Application"].as_str().unwrap())
                .arg(smash)
                .output()
                .unwrap();
            assert_eq!(
                overflow.status.code(),
                Some(0xC000_0409_u32 as i32),
                "{arch} {smash}: a smashed stack cookie must stop the process: {overflow:?}"
            );
        }

        let native = root.join("archive-dependencies").join(arch).join("native");
        fs::create_dir_all(&native).unwrap();
        let msvc = PathBuf::from(
            r"C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133",
        );
        let target = if arch == "win64" { "x64" } else { "x86" };
        let compiler = msvc.join("bin/Hostx64").join(target).join("cl.exe");
        let ar = PathBuf::from(r"C:\Program Files (x86)\Embarcadero\Studio\37.0\bin64\llvm-ar.exe");
        for name in ["first", "second", "leaf", "unused"] {
            run(
                Command::new(&compiler)
                    .args(["/nologo", "/c", "/Od", "/GS-", "/Zl"])
                    .arg(format!(
                        "/Fo{}",
                        native.join(format!("{name}.obj")).display()
                    ))
                    .arg(
                        repo.join("tests/fixtures/archive-dependencies")
                            .join(format!("{name}.c")),
                    ),
                &native.join(format!("compile-{name}.log")),
            );
        }
        for (name, objects) in [
            ("fixture_native.lib", vec!["first.obj"]),
            (
                "fixture_support.lib",
                vec!["second.obj", "leaf.obj", "unused.obj"],
            ),
        ] {
            let file = native.join(name);
            if file.exists() {
                fs::remove_file(&file).unwrap();
            }
            let mut command = Command::new(&ar);
            command.arg("rcs").arg(&file);
            for object in objects {
                command.arg(native.join(object));
            }
            run(&mut command, &native.join(format!("{name}.log")));
        }
        let generated = suite.build(
            "archive-dependencies",
            arch,
            &repo.join("tests/fixtures/archive-dependencies/Cargo.toml"),
            &repo.join("examples/starter/delphi/HelloRust.dpr"),
            "rust_add",
            &[],
        );
        let members = json(&generated.join("objects/archive-members.json"));
        let members = members.as_array().unwrap();
        for name in ["first.obj", "second.obj", "leaf.obj"] {
            assert!(
                members.iter().any(|m| m["Member"] == name),
                "required member {name} missing"
            );
        }
        assert!(!members.iter().any(|m| m["Member"] == "unused.obj"));
        for name in ["second.obj", "leaf.obj"] {
            let selected = members
                .iter()
                .filter(|m| m["Member"] == name)
                .collect::<Vec<_>>();
            assert_eq!(selected.len(), 1);
            assert!(
                selected[0]["Archive"]
                    .as_str()
                    .unwrap()
                    .ends_with("fixture_support.lib")
            );
        }
        let declarations = fs::read_to_string(generated.join("native-imports.inc")).unwrap();
        let slots = fs::read_to_string(generated.join("bindings.inc")).unwrap();
        assert!(declarations.contains("external 'ws2_32.dll' name 'htonl'"));
        assert!(slots.contains("LoadLibraryA('ws2_32.dll')"));
        assert!(slots.contains("GetProcAddress(Module, 'htons')"));
        assert!(
            fs::read_to_string(generated.join("results/application.log"))
                .unwrap()
                .contains("20 + 22 = 42")
        );
    }
    assert_eq!(
        env::vars_os().collect::<Vec<_>>(),
        env_before,
        "builds changed the calling environment"
    );
    fs::write(root.join("PASS.txt"),"Win32 and Win64: both command forms, starter, zlib, independent allocator and panic examples, Release/Debug projects and sidecar selection, unchanged project/props, output/DCU paths, post-build events, bound PDB, Win64 negative control, runtime packages, combined allocator/panic, no PowerShell or Python.\n").unwrap();
}
