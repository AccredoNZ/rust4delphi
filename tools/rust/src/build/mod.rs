mod archive;
mod config;
mod imports;
mod process;
mod project;
mod symbols;

#[cfg(all(test, windows))]
#[path = "../../../../tests/proofs/mod.rs"]
mod proof_tests;

use self::process::{Runner, absolute, copy, from_json, json, mkdir, path, write};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Arch {
    Win32,
    Win64,
}
impl Arch {
    fn name(self) -> &'static str {
        match self {
            Self::Win32 => "win32",
            Self::Win64 => "win64",
        }
    }
    fn platform(self) -> &'static str {
        match self {
            Self::Win32 => "Win32",
            Self::Win64 => "Win64",
        }
    }
    fn target(self) -> &'static str {
        match self {
            Self::Win32 => "i686-pc-windows-msvc",
            Self::Win64 => "x86_64-pc-windows-msvc",
        }
    }
    fn msvc(self) -> &'static str {
        match self {
            Self::Win32 => "x86",
            Self::Win64 => "x64",
        }
    }
}

#[derive(Debug)]
struct Options {
    arch: Arch,
    manifest: PathBuf,
    project: PathBuf,
    entry: String,
    library: Option<String>,
    configuration: String,
    allocator: bool,
    unwind: bool,
    debug: bool,
    run: bool,
    map2pdb: Option<String>,
    root: PathBuf,
    studio: PathBuf,
    msvc: PathBuf,
    cargo: PathBuf,
}

const HELP: &str =
    "Usage: rust4delphi build [project-directory|Cargo.toml] --arch win32|win64 [--run]
       cargo rust4delphi build [same options]

Reads package.metadata.rust4delphi from Cargo.toml. Paths in metadata are
relative to that manifest. Without a project path, finds Cargo.toml from the
current directory. A unique Delphi project beside it or in delphi/ is inferred.

--crate-manifest PATH  Select a manifest explicitly
--delphi-project PATH  Override the Delphi project
--entry-symbol NAME   Override the exported Rust entry symbol
--configuration NAME  Override the Delphi configuration
--library-name NAME   Override the staticlib target name
--build-root PATH     Override the generated-output directory
--delphi-allocator    Enable Delphi's memory manager
--no-delphi-allocator Disable configured shared allocation
--panic-unwind       Enable Rust panic recovery inside Rust
--no-panic-unwind    Override configured panic recovery with abort
--debug-symbols      Generate and bind a mixed Delphi/Rust PDB
--no-debug-symbols   Disable configured PDB generation
--map2pdb PATH        Override automatic map2pdb download
--run                Run the finished application
--studio PATH        RAD Studio installation
--msvc-tools PATH    MSVC tools installation
--cargo PATH         Cargo executable";

fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dproj"))
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Prepared {
    main_object: PathBuf,
    combined_object: PathBuf,
    final_object: PathBuf,
    undefined_symbols: PathBuf,
    direct_map: PathBuf,
    native_declarations: PathBuf,
    runtime_include: PathBuf,
    symbol_names: PathBuf,
    derived_pdata: usize,
}
#[derive(Debug, Deserialize, Serialize)]
struct Inputs {
    kit: PathBuf,
    arch: Arch,
    root: PathBuf,
    runner: Runner,
    prepared: Prepared,
    unwind: bool,
    map2pdb: Option<PathBuf>,
    executable: PathBuf,
}
impl Inputs {
    fn tool(&self, name: &str, command: &str, args: &[String]) -> Result<String, String> {
        self.runner.run(
            name,
            &self.executable,
            &[vec![command.to_owned()], args.to_vec()].concat(),
        )
    }
}

pub(crate) fn run(arguments: &[String], kit: PathBuf) -> Result<(), String> {
    if arguments
        .iter()
        .any(|arg| ["--help", "-h", "-?"].contains(&arg.as_str()))
    {
        println!("{HELP}");
        return Ok(());
    }
    let resolved = config::load(arguments)?;
    let options = resolved.options;
    process::check_space(&options.root)?;
    let results = options.root.join("results");
    mkdir(&results)?;
    let runner = Runner {
        cwd: options.root.clone(),
        commands: results.join("commands.log"),
        results,
    };
    write(&runner.commands, b"")?;
    let cargo_runner = Runner {
        cwd: options
            .manifest
            .parent()
            .ok_or("Manifest has no directory")?
            .to_path_buf(),
        ..runner.clone()
    };
    let cargo_text = resolved.metadata;
    write(&runner.results.join("read-cargo-metadata.log"), &cargo_text)?;
    write(
        &runner.commands,
        format!(
            "METADATA manifest={} cargo={}\n",
            path(&options.manifest),
            path(&options.cargo)
        ),
    )?;
    let library = match &options.library {
        Some(name) => name.clone(),
        None => library_name(&cargo_text, &options.manifest)?,
    };
    let mut environment = BTreeMap::<OsString, OsString>::new();
    let mut flags = "-C target-feature=+crt-static -Z tls-model=emulated".to_owned();
    if options.arch == Arch::Win32 {
        flags.push_str(" -C force-frame-pointers=yes");
    }
    if options.allocator {
        flags.push_str(" --cfg delphi_allocator");
    }
    for (key, value) in [
        ("RUSTC_BOOTSTRAP", "1"),
        ("RUSTFLAGS", &flags),
        (
            "CARGO_PROFILE_RELEASE_PANIC",
            if options.unwind { "unwind" } else { "abort" },
        ),
        ("CARGO_PROFILE_RELEASE_LTO", "fat"),
        ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1"),
        ("CARGO_PROFILE_RELEASE_OPT_LEVEL", "2"),
        ("RUST4DELPHI_ROOT", &path(&kit).replace('\\', "/")),
    ] {
        environment.insert(key.into(), value.into());
    }
    let target = options.root.join("target");
    let output = cargo_runner.run_env(
        "Build Rust crate",
        &options.cargo,
        &[
            "+1.97.0".into(),
            "rustc".into(),
            "--crate-type".into(),
            "staticlib".into(),
            "--message-format=json-render-diagnostics".into(),
            "--lib".into(),
            "--release".into(),
            "--manifest-path".into(),
            path(&options.manifest),
            "--target".into(),
            options.arch.target().into(),
            "--target-dir".into(),
            path(&target),
        ],
        &environment,
    )?;
    copy(
        &kit.join("src/startup.inc"),
        &options.root.join("startup.inc"),
    )?;
    let executable = env::current_exe().map_err(|e| e.to_string())?;
    let mut inputs = Inputs {
        kit,
        arch: options.arch,
        root: options.root.clone(),
        runner,
        prepared: archive::empty(),
        unwind: options.unwind,
        map2pdb: None,
        executable,
    };
    if options.debug {
        inputs.map2pdb = Some(symbols::resolve(options.map2pdb.as_deref())?);
    }
    inputs.prepared = archive::prepare(
        &inputs,
        &options,
        &target
            .join(options.arch.target())
            .join("release")
            .join(format!("{library}.lib")),
        &native_archives(&output)?,
    )?;
    let build_inputs = inputs.runner.results.join("delphi-build-inputs.json");
    json(&build_inputs, &inputs)?;
    let delphi_env = process::delphi_environment(&options.studio, options.arch)?;
    if is_project(&options.project) {
        project::build(&inputs, &options, &build_inputs, &delphi_env)?;
    } else {
        let directory = options.project.parent().expect("absolute project parent");
        let mut args = vec![
            "--no-config".into(),
            "-B".into(),
            format!(
                "-U{};{}",
                options
                    .studio
                    .join("lib")
                    .join(options.arch.name())
                    .join("release")
                    .display(),
                directory.display()
            ),
            format!("-I{}", options.root.display()),
            format!("-O{}", options.root.display()),
            format!("-E{}", options.root.display()),
            format!("-N0{}", options.root.display()),
            "-GD".into(),
        ];
        if options.allocator {
            args.push("-DDELPHI_RUST_ALLOCATOR".into());
        }
        args.push(path(&options.project));
        inputs.runner.run_env(
            "Link Delphi project",
            &options.studio.join(format!(
                "bin/dcc{}.exe",
                if options.arch == Arch::Win32 { 32 } else { 64 }
            )),
            &args,
            &delphi_env,
        )?;
        let application = options
            .root
            .join(
                options
                    .project
                    .file_stem()
                    .ok_or("Delphi project has no name")?,
            )
            .with_extension("exe");
        project::complete(&inputs, &application, false)?;
    }
    let completed: project::Output =
        from_json(&inputs.runner.results.join("application-output.json"))?;
    if options.run {
        let run = Runner {
            cwd: completed
                .application
                .parent()
                .ok_or("Application has no directory")?
                .to_path_buf(),
            ..inputs.runner.clone()
        };
        run.run_env("Application", &completed.application, &[], &delphi_env)?;
        print!("{}", process::read(&run.results.join("application.log"))?);
    }
    println!("{}", completed.application.display());
    Ok(())
}

fn library_name(text: &str, manifest: &Path) -> Result<String, String> {
    let data: Value =
        serde_json::from_str(text).map_err(|e| format!("Invalid Cargo metadata: {e}"))?;
    let packages = data["packages"]
        .as_array()
        .ok_or("Cargo metadata has no packages")?;
    let manifest = manifest
        .canonicalize()
        .map_err(|e| format!("Could not resolve crate manifest: {e}"))?;
    let package = packages
        .iter()
        .find(|p| {
            p["manifest_path"].as_str().is_some_and(|p| {
                Path::new(p)
                    .canonicalize()
                    .is_ok_and(|path| path == manifest)
            })
        })
        .ok_or("Crate manifest not found in Cargo metadata")?;
    let targets = package["targets"]
        .as_array()
        .ok_or("Cargo package has no targets")?;
    let targets = targets
        .iter()
        .filter(|t| {
            t["crate_types"]
                .as_array()
                .is_some_and(|types| types.iter().any(|v| v == "staticlib"))
        })
        .collect::<Vec<_>>();
    if targets.len() != 1 {
        return Err("Expected one staticlib target in the crate manifest".into());
    }
    targets[0]["name"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "Staticlib target has no name".into())
}
fn native_archives(output: &str) -> Result<Vec<PathBuf>, String> {
    let mut directories = Vec::new();
    let mut libraries = BTreeSet::new();
    for line in output.lines().filter(|line| line.starts_with('{')) {
        let message: Value =
            serde_json::from_str(line).map_err(|e| format!("Invalid Cargo build message: {e}"))?;
        if message["reason"] != "build-script-executed" {
            continue;
        }
        if let Some(paths) = message["linked_paths"].as_array() {
            for p in paths.iter().filter_map(Value::as_str) {
                directories.push(PathBuf::from(p.split_once('=').map_or(p, |(_, v)| v)));
            }
        }
        if let Some(libs) = message["linked_libs"].as_array() {
            for lib in libs.iter().filter_map(Value::as_str) {
                if let Some((kind, name)) = lib.split_once('=')
                    && kind.split(':').next() == Some("static")
                {
                    libraries.insert(name.split(':').next().unwrap_or(name).to_owned());
                }
            }
        }
    }
    let mut archives = Vec::new();
    for name in libraries {
        if let Some(file) = directories
            .iter()
            .flat_map(|dir| {
                [
                    dir.join(format!("{name}.lib")),
                    dir.join(format!("lib{name}.a")),
                    dir.join(format!("{name}.a")),
                ]
            })
            .find(|p| p.is_file())
        {
            archives.push(absolute(&file)?);
        }
    }
    Ok(archives)
}

pub(crate) fn complete(arguments: &[String]) -> Result<(), String> {
    if arguments.len() != 2 {
        return Err("Expected build inputs and application paths".into());
    }
    let inputs: Inputs = from_json(Path::new(&arguments[0]))?;
    project::complete(&inputs, &absolute(Path::new(&arguments[1]))?, true)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn staticlib_selection_uses_windows_manifest_identity() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let metadata = serde_json::json!({"packages":[{"manifest_path":path(&manifest).to_ascii_lowercase(),"targets":[{"name":"fixture","crate_types":["staticlib"]}]}]});
        assert_eq!(
            library_name(&metadata.to_string(), &manifest).unwrap(),
            "fixture"
        );
    }
}
