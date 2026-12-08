use flate2::read::GzDecoder;
use serde::Deserialize;
use std::{fs, io::Read, path::PathBuf, process::Command};

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    command: String,
    inputs: Vec<Vec<u8>>,
    expected: Option<Vec<u8>>,
    count: Option<usize>,
    aliases: Option<serde_json::Value>,
    report: Option<serde_json::Value>,
}

#[test]
fn coff_compatibility_outputs_and_rejections() {
    let mut expanded = Vec::new();
    GzDecoder::new(&include_bytes!("fixtures/coff/regressions.json.gz")[..])
        .read_to_end(&mut expanded)
        .unwrap();
    let cases: Vec<Case> = serde_json::from_slice(&expanded).unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("build/coff-regressions");
    fs::create_dir_all(&root).unwrap();
    for (index, case) in cases.iter().enumerate() {
        let mut args = vec![case.command.clone()];
        for (n, bytes) in case.inputs.iter().enumerate() {
            let file = root.join(format!("input-{n}.obj"));
            fs::write(&file, bytes).unwrap();
            args.push(file.to_string_lossy().into_owned());
        }
        let output = root.join("output.obj");
        if output.exists() {
            fs::remove_file(&output).unwrap();
        }
        args.push(output.to_string_lossy().into_owned());
        let result = Command::new(env!("CARGO_BIN_EXE_rust4delphi"))
            .args(&args)
            .output()
            .unwrap();
        let context = format!(
            "case {index} {}: {}",
            case.name,
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(
            !String::from_utf8_lossy(&result.stderr).contains("panicked at"),
            "{context}"
        );
        if let Some(expected) = &case.expected {
            assert!(result.status.success(), "{context}");
            assert_eq!(&fs::read(&output).unwrap(), expected, "{context}");
            if let Some(count) = case.count {
                assert_eq!(
                    String::from_utf8_lossy(&result.stdout).trim(),
                    count.to_string(),
                    "{context}"
                );
            }
            if let Some(aliases) = &case.aliases {
                let report = root.join("symbols.json");
                let result = Command::new(env!("CARGO_BIN_EXE_rust4delphi"))
                    .arg("combine")
                    .arg("--symbols")
                    .arg(&report)
                    .args(&args[1..])
                    .output()
                    .unwrap();
                assert!(result.status.success(), "{context}");
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&fs::read(&report).unwrap())
                        .unwrap(),
                    *aliases,
                    "{context}: symbol correspondence"
                );
                assert_eq!(&fs::read(&output).unwrap(), expected, "{context}");
            }
            if let Some(report) = &case.report {
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap(),
                    *report,
                    "{context}: merge report"
                );
            }
            if case.command == "merge-xdata" {
                let result = Command::new(env!("CARGO_BIN_EXE_rust4delphi"))
                    .arg("validate-xdata")
                    .arg("--corrupt-demo")
                    .arg(root.join("input-0.obj"))
                    .arg(&output)
                    .output()
                    .unwrap();
                assert!(
                    result.status.success(),
                    "{context}: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
                for offset in [56, expected.len() - 1] {
                    let mut bad = expected.clone();
                    bad[offset] ^= 1;
                    fs::write(&output, bad).unwrap();
                    let result = Command::new(env!("CARGO_BIN_EXE_rust4delphi"))
                        .arg("validate-xdata")
                        .arg(root.join("input-0.obj"))
                        .arg(&output)
                        .output()
                        .unwrap();
                    assert!(
                        !result.status.success(),
                        "{context}: corrupt xdata accepted"
                    );
                }
            }
        } else {
            assert!(
                !result.status.success(),
                "{context}: invalid object accepted"
            );
            assert!(!output.exists(), "{context}: rejected input left output");
        }
    }
    println!("{} COFF compatibility cases passed", cases.len());
    for entry in fs::read_dir(&root).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
}
