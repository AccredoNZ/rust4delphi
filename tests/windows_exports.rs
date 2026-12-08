use super::*;
use std::process::Command;

#[test]
fn export_discovery_preserves_cache_and_collision_controls() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("build/export-tests");
    fs::create_dir_all(&root).unwrap();
    let output = Command::new(env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "build::imports::windows_tests::export_fixture",
            "--nocapture",
        ])
        .env("RUST4DELPHI_EXPORT_FIXTURE", &root)
        .env("WINDIR", &root)
        .env("LOCALAPPDATA", root.join("cache"))
        .output()
        .unwrap();
    fs::write(root.join("fixture.stdout.log"), &output.stdout).unwrap();
    fs::write(root.join("fixture.stderr.log"), &output.stderr).unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "Runs export fixtures in an isolated child process"]
fn export_fixture() {
    let Some(root) = env::var_os("RUST4DELPHI_EXPORT_FIXTURE") else {
        export_discovery_preserves_cache_and_collision_controls();
        return;
    };
    let root = PathBuf::from(root);
    let system = root.join("System32");
    fs::create_dir_all(&system).unwrap();
    for dll in PREFERRED
        .iter()
        .copied()
        .chain(["uncommon.dll", "compat.dll"])
    {
        fs::write(system.join(dll), b"").unwrap();
    }
    let ambiguous = system.join("ambiguous.dll");
    if ambiguous.exists() {
        fs::remove_file(&ambiguous).unwrap();
    }
    let dumpbin = root.join("dumpbin.cmd");
    fs::write(
        &dumpbin,
        r#"@echo off
set "calllog=%~dp0calls.txt"
:next
if "%~1"=="" exit /b 0
if /I "%~x1"==".dll" (
echo Dump of file %~1
if /I "%~nx1"=="kernel32.dll" echo 1 0 00001234 NtAlpha
if /I "%~nx1"=="kernelbase.dll" echo 2 0 00005678 RegBeta
if /I "%~nx1"=="uncommon.dll" echo 1 0 00001234 GetAdditional
if /I "%~nx1"=="uncommon.dll" echo 2 1 00005678 OtherNative
if /I "%~nx1"=="uncommon.dll" echo 3 2 00006789 GetAmbiguous
if /I "%~nx1"=="ambiguous.dll" echo 3 2 00006789 GetAmbiguous
if /I "%~nx1"=="compat.dll" echo 1 0 GetAdditional ^(forwarded to uncommon.GetAdditional^)
echo %~nx1>>"%calllog%"
)
shift
goto next
"#,
    )
    .unwrap();
    let runner = super::super::process::Runner {
        cwd: root.clone(),
        results: root.clone(),
        commands: root.join("commands.log"),
    };
    let inputs = Inputs {
        kit: root.clone(),
        arch: Arch::Win64,
        root: root.clone(),
        runner,
        prepared: super::super::archive::empty(),
        unwind: false,
        map2pdb: None,
        executable: PathBuf::new(),
    };
    let map = root.join("native.map");
    let declarations = root.join("native.inc");
    let bindings = root.join("bindings.inc");
    let prepare_set = |symbols: &[&str]| {
        prepare(
            &inputs,
            &dumpbin,
            &symbols.iter().map(|s| (*s).to_owned()).collect(),
            &map,
            &declarations,
            &bindings,
        )
    };
    prepare_set(&["RustNativeImport0001", "NtAlpha", "RegBeta"]).unwrap();
    let rows = fs::read_to_string(&map).unwrap();
    let aliases = rows
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert_eq!(aliases.len(), 2);
    assert_ne!(aliases[0][1], aliases[1][1]);
    let text = fs::read_to_string(&declarations).unwrap();
    for row in aliases {
        assert_ne!(row[1], "RustNativeImport0001");
        let dll = match row[0] {
            "NtAlpha" => "kernel32.dll",
            "RegBeta" => "kernelbase.dll",
            other => panic!("Unexpected alias {other}"),
        };
        assert!(text.contains(&format!(
            "procedure {}; cdecl; external '{dll}' name '{}';",
            row[1], row[0]
        )));
    }
    prepare_set(&["GetAdditional"]).unwrap();
    assert!(
        fs::read_to_string(&declarations)
            .unwrap()
            .contains("external 'uncommon.dll' name 'GetAdditional'")
    );
    let cache = super::super::symbols::cache_root()
        .unwrap()
        .join("windows-exports");
    let cache = fs::read_dir(cache).unwrap().next().unwrap().unwrap().path();
    let calls = root.join("calls.txt");
    fs::write(&calls, "").unwrap();
    prepare_set(&["__imp_OtherNative"]).unwrap();
    assert!(
        fs::read_to_string(&bindings)
            .unwrap()
            .contains("LoadLibraryA('uncommon.dll')")
    );
    assert!(
        !fs::read_to_string(&calls).unwrap().contains("uncommon.dll"),
        "Cached DLL rescanned"
    );
    fs::write(system.join("uncommon.dll"), b"changed DLL").unwrap();
    fs::write(&calls, "").unwrap();
    prepare_set(&["__imp_OtherNative"]).unwrap();
    assert!(
        fs::read_to_string(&calls).unwrap().contains("uncommon.dll"),
        "Changed DLL did not invalidate cache"
    );
    fs::write(&cache, "{}").unwrap();
    fs::write(&calls, "").unwrap();
    prepare_set(&["__imp_OtherNative"]).unwrap();
    assert!(
        fs::read_to_string(&calls).unwrap().contains("uncommon.dll"),
        "Malformed cache was not regenerated"
    );
    assert!(
        prepare_set(&["__imp_MissingNative"])
            .unwrap_err()
            .contains("MissingNative")
    );
    fs::write(ambiguous, b"").unwrap();
    assert!(
        prepare_set(&["GetAmbiguous"])
            .unwrap_err()
            .contains("Ambiguous native export GetAmbiguous")
    );
}
