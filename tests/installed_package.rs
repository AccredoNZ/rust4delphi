#![cfg(windows)]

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
    assert!(output.status.success(), "{command:?}:\n{text}");
    text
}

fn copy_sources(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for item in fs::read_dir(from).unwrap() {
        let item = item.unwrap();
        let path = item.path();
        let target = to.join(item.file_name());
        if item.file_type().unwrap().is_dir() {
            if item.file_name() != "target" {
                copy_sources(&path, &target);
            }
        } else if path.extension().is_some_and(|ext| {
            ["toml", "lock", "rs", "dpr", "pas", "inc"]
                .iter()
                .any(|s| ext.eq_ignore_ascii_case(s))
        }) {
            fs::copy(path, target).unwrap();
        }
    }
}

fn remove_inside(root: &Path, directory: &Path) {
    let root = fs::canonicalize(root).unwrap();
    let directory = fs::canonicalize(directory).unwrap();
    assert!(
        directory.starts_with(&root) && directory != root,
        "Unexpected installed-package cleanup path"
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
#[ignore = "Requires RAD Studio 37, MSVC 2019 and Rust 1.97 Windows targets"]
fn installed_package_builds_win32_and_win64_without_checkout() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = repo.join("build/installed-package");
    fs::create_dir_all(&root).unwrap();
    let target = repo.join("build/tools-target");
    run(
        Command::new("cargo")
            .current_dir(&repo)
            .args([
                "+1.97.0",
                "package",
                "--locked",
                "--allow-dirty",
                "--no-verify",
                "--target-dir",
            ])
            .arg(&target),
        &root.join("package.log"),
    );
    let package_name = format!("rust4delphi-{}", env!("CARGO_PKG_VERSION"));
    let package = target.join("package").join(format!("{package_name}.crate"));
    fs::copy(&package, root.join(format!("{package_name}.crate"))).unwrap();
    let extracted = root.join("source");
    if extracted.exists() {
        remove_inside(&root, &extracted);
    }
    fs::create_dir_all(&extracted).unwrap();
    run(
        Command::new("tar")
            .args(["-xzf"])
            .arg(&package)
            .arg("-C")
            .arg(&extracted),
        &root.join("extract.log"),
    );
    let install = root.join("install");
    run(
        Command::new("cargo")
            .args(["+1.97.0", "install", "--locked", "--force", "--path"])
            .arg(extracted.join(package_name))
            .arg("--root")
            .arg(&install)
            .arg("--target-dir")
            .arg(&target),
        &root.join("install.log"),
    );
    remove_inside(&root, &extracted);
    let apps = env::temp_dir().join(format!("rust4delphi-installed-{}", std::process::id()));
    assert!(!apps.starts_with(&repo));
    assert!(
        !apps.exists(),
        "Installed-package scratch directory already exists"
    );
    fs::create_dir_all(&apps).unwrap();
    let installed = install.join("bin/rust4delphi.exe");
    let mut paths = vec![install.join("bin")];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap()));
    let search = env::join_paths(paths).unwrap();
    let cache = root.join("cache");
    let kit = run(
        Command::new(&installed)
            .arg("kit-path")
            .env("LOCALAPPDATA", &cache),
        &root.join("kit.log"),
    );
    let kit = PathBuf::from(kit.trim());
    assert!(kit.join("src/allocator.rs").is_file());
    assert!(!kit.join("Cargo.toml").exists());
    let cargo_kit = run(
        Command::new("cargo")
            .args(["rust4delphi", "kit-path"])
            .current_dir(&apps)
            .env("PATH", &search)
            .env("LOCALAPPDATA", &cache),
        &root.join("cargo-kit.log"),
    );
    let cargo_kit = PathBuf::from(cargo_kit.trim());
    for asset in [
        "src/allocator.rs",
        "src/bindings.inc",
        "src/runtime.inc",
        "src/startup.inc",
        "LICENSE-MIT",
        "LICENSE-APACHE",
    ] {
        assert_eq!(
            fs::read(kit.join(asset)).unwrap(),
            fs::read(cargo_kit.join(asset)).unwrap(),
            "Command kit assets differ: {asset}"
        );
    }
    let cargo_installed = install.join("bin/cargo-rust4delphi.exe");
    assert_eq!(
        fs::read(kit.join("rust4delphi.exe")).unwrap(),
        fs::read(&installed).unwrap()
    );
    assert_eq!(
        fs::read(cargo_kit.join("rust4delphi.exe")).unwrap(),
        fs::read(&cargo_installed).unwrap()
    );
    for (example, expected) in [
        ("starter", vec!["20 + 22 = 42"]),
        ("zlib-rs", vec!["zlib"]),
        (
            "shared-allocator",
            vec![
                "Rust sum: 15",
                "Rust allocations through Delphi: 1; freed: 1",
            ],
        ),
        (
            "panic-unwind",
            vec![
                "Rust sum: 15",
                "Delphi caught: Rust request failed",
                "Rust call after panic: 15",
            ],
        ),
    ] {
        let application = apps.join(example);
        copy_sources(&repo.join("examples").join(example), &application);
        for arch in ["win32", "win64"] {
            let output = root.join("runs").join(example).join(arch);
            let mut command = if example == "starter" {
                let mut c = Command::new("cargo");
                c.arg("rust4delphi");
                c
            } else {
                Command::new(&installed)
            };
            command
                .current_dir(&application)
                .env("PATH", &search)
                .env("LOCALAPPDATA", &cache)
                .env("CARGO_TARGET_DIR", root.join("cargo-apps").join(example))
                .args(["build", "--arch", arch, "--build-root"])
                .arg(&output)
                .arg("--run");
            if example == "starter" {
                command.arg("--debug-symbols");
            }
            run(&mut command, &root.join(format!("{example}-{arch}.log")));
            let log = fs::read_to_string(output.join("results/application.log")).unwrap();
            for text in &expected {
                assert!(log.contains(text), "{example} {arch}: {log}");
            }
            let commands = fs::read_to_string(output.join("results/commands.log")).unwrap();
            assert!(
                !commands.contains(&repo.join("examples").display().to_string()),
                "Installed command used checkout example sources"
            );
            for forbidden in ["Build Rust tools", "powershell", "pwsh", ".ps1", ".psm1"] {
                assert!(
                    !commands.contains(forbidden),
                    "Installed command used {forbidden}"
                );
            }
            let input: serde_json::Value = serde_json::from_str(
                &fs::read_to_string(output.join("results/delphi-build-inputs.json")).unwrap(),
            )
            .unwrap();
            let (expected_kit, expected_executable) = if example == "starter" {
                (&cargo_kit, &cargo_installed)
            } else {
                (&kit, &installed)
            };
            assert_eq!(Path::new(input["kit"].as_str().unwrap()), expected_kit);
            assert_eq!(
                Path::new(input["executable"].as_str().unwrap()),
                expected_executable
            );
        }
    }
    let sources = fs::read_dir(&apps)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            format!("{}\n", entry.path().display())
        })
        .collect::<String>();
    fs::write(root.join("copied-sources.txt"), sources).unwrap();
    assert!(
        apps.starts_with(env::temp_dir())
            && apps
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("rust4delphi-installed-")
    );
    remove_inside(&env::temp_dir(), &apps);
    fs::write(root.join("PASS.txt"), "Installed package: eight example runs on Win32/Win64, both commands, extracted tool sources removed, applications outside checkout, no PowerShell.\n").unwrap();
}
