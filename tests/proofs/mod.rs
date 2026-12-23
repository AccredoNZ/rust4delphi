use super::{Arch, Inputs, Options, archive, process};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

mod mixed_stack;
mod recovery;
mod runtime;
mod symbols;
mod zlib;

const STUDIO: &str = r"C:\Program Files (x86)\Embarcadero\Studio\37.0";
const MSVC: &str =
    r"C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133";
const FATAL_PANIC: i32 = 0xc0000409u32 as i32;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn tool() -> PathBuf {
    std::env::var_os("RUST4DELPHI_TEST_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::current_exe()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("rust4delphi.exe")
        })
}

fn read(file: &Path) -> String {
    fs::read_to_string(file).unwrap()
}

fn contains(text: &str, expected: &[&str]) {
    for expected in expected {
        assert!(text.contains(expected), "Missing {expected:?}:\n{text}");
    }
}

fn child(command: &mut Command, results: &Path, name: &str, expected: i32) -> String {
    child_with_timeout(command, results, name, expected, Duration::from_secs(60))
}

fn build(command: &mut Command, results: &Path, name: &str) {
    child_with_timeout(command, results, name, 0, Duration::from_secs(180));
}

fn child_with_timeout(
    command: &mut Command,
    results: &Path,
    name: &str,
    expected: i32,
    timeout: Duration,
) -> String {
    fs::create_dir_all(results).unwrap();
    let stdout = results.join(format!("{name}.stdout.log"));
    let stderr = results.join(format!("{name}.stderr.log"));
    command
        .creation_flags(0x08000000)
        .stdout(Stdio::from(fs::File::create(&stdout).unwrap()))
        .stderr(Stdio::from(fs::File::create(&stderr).unwrap()));
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(results.join("commands.log"))
        .unwrap();
    writeln!(log, "COMMAND {name}: {command:?}").unwrap();
    let mut process = command.spawn().unwrap();
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = process.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            process.kill().unwrap();
            process.wait().unwrap();
            panic!("{name} timed out");
        }
        thread::sleep(Duration::from_millis(20));
    };
    writeln!(log, "EXIT {name}: {:?}", status.code()).unwrap();
    let text = format!("{}{}", read(&stdout), read(&stderr));
    assert_eq!(status.code(), Some(expected), "{name}:\n{text}");
    text
}

fn source_hashes(root: &Path) {
    let mut hashes = String::new();
    for file in [
        "tests/stack.rs",
        "tests/useful.rs",
        "tests/unwind.rs",
        "tests/extendedprobe.dpr",
        "tests/stackprobe.dpr",
        "tests/unwindprobe.dpr",
        "src/runtime.inc",
        "tests/proofs/mod.rs",
        "tests/proofs/runtime.rs",
        "tests/proofs/recovery.rs",
        "tests/proofs/raw_object.rs",
        "tests/proofs/zlib.rs",
        "tests/proofs/mixed_stack.rs",
        "tests/proofs/symbols.rs",
        "tests/typeinfo.inc",
        "tests/unwind_runtime.inc",
        "src/bindings.inc",
    ] {
        hashes.push_str(&format!(
            "{:x} {file}\n",
            Sha256::digest(fs::read(repo().join(file)).unwrap())
        ));
    }
    fs::write(root.join("source-hashes.txt"), hashes).unwrap();
}

fn cleanup_generated(root: &Path) {
    assert!(
        root.starts_with(repo().join("build")),
        "Unexpected proof output path"
    );
    let mut removed = 0;
    fn clean(root: &Path, removed: &mut u64) {
        for entry in fs::read_dir(root).unwrap() {
            let entry = entry.unwrap();
            let file = entry.path();
            if entry.file_type().unwrap().is_dir() {
                clean(&file, removed);
            } else if file.extension().is_some_and(|ext| {
                ["lib", "obj", "o", "exe", "pdb", "dcu", "rsm", "tds"]
                    .iter()
                    .any(|suffix| ext.eq_ignore_ascii_case(suffix))
            }) {
                *removed += entry.metadata().unwrap().len();
                fs::remove_file(file).unwrap();
            }
        }
    }
    clean(root, &mut removed);
    fs::write(
        root.join("cleanup.txt"),
        format!("Removed disposable proof binaries and objects: {removed} bytes\n"),
    )
    .unwrap();
}

#[test]
#[ignore = "Requires RAD Studio 37, MSVC 2019, Rust 1.99.1 or later with the Windows targets and x86 CDB"]
fn runtime_proofs_win32() {
    runtime::matrix(Arch::Win32);
}

#[test]
#[ignore = "Requires RAD Studio 37, MSVC 2019 and Rust 1.99.1 or later with the Windows targets"]
fn runtime_proofs_win64() {
    runtime::matrix(Arch::Win64);
}

#[test]
#[ignore = "Requires RAD Studio 37, MSVC 2019 and Rust 1.99.1 or later with the Windows targets"]
fn zlib_comparison_win32_and_win64() {
    zlib::matrix();
}

#[test]
#[ignore = "Requires RAD Studio 37, MSVC 2019, Rust 1.99.1 or later with the Windows targets and native CDB"]
fn bound_pdb_mixed_stacks_win32_and_win64() {
    mixed_stack::matrix();
}

#[test]
#[ignore = "Requires RAD Studio 37 and MSVC 2019"]
fn delphi_symbol_limit_win32_and_win64() {
    symbols::matrix();
}
