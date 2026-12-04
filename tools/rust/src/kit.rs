use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const ASSETS: &[(&str, &[u8])] = &[
    (
        "build.ps1",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/build.ps1")),
    ),
    (
        "src/DelphiRustKit.psm1",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/DelphiRustKit.psm1"
        )),
    ),
    (
        "src/allocator.rs",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/allocator.rs")),
    ),
    (
        "src/bindings.inc",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/bindings.inc")),
    ),
    (
        "src/runtime.inc",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/runtime.inc")),
    ),
    (
        "src/startup.inc",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/startup.inc")),
    ),
    (
        "tools/build_delphi_project.ps1",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/build_delphi_project.ps1"
        )),
    ),
    (
        "tools/python/check_distinct_rdata_refs.py",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/python/check_distinct_rdata_refs.py"
        )),
    ),
    (
        "tools/python/check_unwind_rdata_refs.py",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/python/check_unwind_rdata_refs.py"
        )),
    ),
    (
        "tools/python/check_xdata_merge.py",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/python/check_xdata_merge.py"
        )),
    ),
    (
        "tools/complete_delphi_build.ps1",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/complete_delphi_build.ps1"
        )),
    ),
    (
        "tools/python/extract_typeinfo.py",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/python/extract_typeinfo.py"
        )),
    ),
    (
        "tools/python/independent_validate.py",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/python/independent_validate.py"
        )),
    ),
    (
        "tools/python/independent_validate_unwind.py",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/python/independent_validate_unwind.py"
        )),
    ),
    (
        "tools/python/merge_xdata.py",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/python/merge_xdata.py"
        )),
    ),
    (
        "tools/python/prepare_rust.py",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/python/prepare_rust.py"
        )),
    ),
    (
        "tools/python/validate_bindings.py",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/python/validate_bindings.py"
        )),
    ),
    (
        "LICENSE-MIT",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/LICENSE-MIT")),
    ),
    (
        "LICENSE-APACHE",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/LICENSE-APACHE")),
    ),
];

fn matches(directory: &Path, executable: &[u8]) -> bool {
    ASSETS
        .iter()
        .all(|(name, bytes)| fs::read(directory.join(name)).is_ok_and(|data| data == *bytes))
        && fs::read(directory.join("rust4delphi.exe")).is_ok_and(|data| data == executable)
}

fn cache_root() -> Result<PathBuf, String> {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| env::var_os("XDG_CACHE_HOME").map(PathBuf::from))
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .ok_or_else(|| "Could not locate the application cache directory".into())
}

fn extract(base: &Path, executable: &[u8]) -> Result<PathBuf, String> {
    let mut hash = Sha256::new();
    hash.update(executable);
    for (name, bytes) in ASSETS {
        hash.update(name.as_bytes());
        hash.update(bytes);
    }
    let parent = base.join("rust4delphi").join(env!("CARGO_PKG_VERSION"));
    let directory = parent.join(format!("{:x}", hash.finalize()));
    if matches(&directory, executable) {
        return Ok(directory);
    }
    fs::create_dir_all(&parent)
        .map_err(|error| format!("Could not create kit cache {}: {error}", parent.display()))?;
    let unique = format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    );
    let staging = parent.join(format!(".extract-{unique}"));
    fs::create_dir(&staging).map_err(|error| {
        format!(
            "Could not create kit staging directory {}: {error}",
            staging.display()
        )
    })?;
    let result = (|| {
        for (name, bytes) in ASSETS {
            let path = staging.join(name);
            fs::create_dir_all(path.parent().expect("asset parent")).map_err(|error| {
                format!(
                    "Could not create asset directory {}: {error}",
                    path.display()
                )
            })?;
            fs::write(&path, bytes).map_err(|error| {
                format!("Could not write kit asset {}: {error}", path.display())
            })?;
        }
        fs::write(staging.join("rust4delphi.exe"), executable).map_err(|error| {
            format!(
                "Could not write kit executable in {}: {error}",
                staging.display()
            )
        })?;
        if directory.exists() {
            if matches(&directory, executable) {
                return Ok(directory.clone());
            }
            let damaged = parent.join(format!(".replaced-{unique}"));
            fs::rename(&directory, &damaged).map_err(|error| {
                format!(
                    "Could not replace damaged kit cache {}: {error}",
                    directory.display()
                )
            })?;
            fs::remove_dir_all(&damaged).map_err(|error| {
                format!(
                    "Could not remove replaced kit cache {}: {error}",
                    damaged.display()
                )
            })?;
        }
        match fs::rename(&staging, &directory) {
            Ok(()) => Ok(directory.clone()),
            Err(_) if matches(&directory, executable) => Ok(directory.clone()),
            Err(error) => Err(format!(
                "Could not publish kit cache {}: {error}",
                directory.display()
            )),
        }
    })();
    if staging.exists()
        && let Err(error) = fs::remove_dir_all(&staging)
    {
        let cleanup = format!(
            "Could not remove kit staging directory {}: {error}",
            staging.display()
        );
        return Err(match result {
            Ok(_) => cleanup,
            Err(original) => format!("{original}; {cleanup}"),
        });
    }
    result
}

pub(crate) fn dispatch(arguments: &[String]) -> Result<bool, String> {
    let Some(command) = arguments.get(1) else {
        return Ok(false);
    };
    if command == "--version" {
        println!("rust4delphi {}", env!("CARGO_PKG_VERSION"));
        return Ok(true);
    }
    if command != "build" && command != "kit-path" {
        return Ok(false);
    }
    if command == "build" && !cfg!(windows) {
        return Err("Delphi application builds require Windows".into());
    }
    if command == "kit-path" && arguments.len() != 2 {
        return Err("usage: rust4delphi kit-path".into());
    }
    let executable = fs::read(env::current_exe().map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?;
    let kit = extract(&cache_root()?, &executable)?;
    if command == "kit-path" {
        println!("{}", kit.display());
        return Ok(true);
    }
    let status = Command::new("pwsh")
        .arg("-NoProfile")
        .arg("-File")
        .arg(kit.join("build.ps1"))
        .args(&arguments[2..])
        .status()
        .map_err(|error| format!("Could not start PowerShell 7: {error}"))?;
    if !status.success() {
        return Err(format!(
            "Delphi build failed with exit {}",
            status.code().unwrap_or(1)
        ));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_error_identifies_the_failing_path() {
        let base =
            env::temp_dir().join(format!("rust4delphi-blocked-cache-{}", std::process::id()));
        fs::write(&base, b"not a directory").expect("create blocked cache");
        let error = extract(&base, b"test executable").expect_err("cache path is a file");
        fs::remove_file(&base).expect("remove blocked cache");
        assert!(error.contains(base.to_str().expect("test path")));
    }

    #[test]
    fn cached_kit_is_complete_reused_and_repaired() {
        let base = env::temp_dir().join(format!("rust4delphi-assets-{}", std::process::id()));
        let result = (|| {
            let first = extract(&base, b"test executable")?;
            assert!(matches(&first, b"test executable"));
            assert_eq!(extract(&base, b"test executable")?, first);
            fs::write(first.join("src/allocator.rs"), b"damaged").map_err(|e| e.to_string())?;
            assert_eq!(extract(&base, b"test executable")?, first);
            assert!(matches(&first, b"test executable"));
            assert_ne!(extract(&base, b"other executable")?, first);
            Ok::<(), String>(())
        })();
        if base.exists() {
            fs::remove_dir_all(&base).expect("remove test cache");
        }
        result.expect("complete kit extraction");
    }
}
