use super::process::{absolute, find};
use super::{Arch, Options};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    delphi_project: Option<PathBuf>,
    entry_symbol: Option<String>,
    configuration: Option<String>,
    delphi_allocator: bool,
    panic_unwind: bool,
    debug_symbols: bool,
}
#[derive(Debug, Default)]
struct Arguments {
    values: BTreeMap<String, String>,
    flags: BTreeSet<String>,
    directory: Option<PathBuf>,
}
impl Arguments {
    fn parse(arguments: &[String]) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut args = arguments.iter();
        while let Some(arg) = args.next() {
            if !arg.starts_with('-') {
                if parsed.directory.replace(PathBuf::from(arg)).is_some() {
                    return Err("Expected one project directory or manifest path".into());
                }
                continue;
            }
            let key = arg
                .trim_start_matches('-')
                .replace('-', "")
                .to_ascii_lowercase();
            match key.as_str() {
                "delphiallocator" | "panicunwind" | "debugsymbols" | "run"
                | "nodelphiallocator" | "nopanicunwind" | "nodebugsymbols" => {
                    parsed.flags.insert(key);
                }
                "arch" | "cratemanifest" | "manifestpath" | "delphiproject" | "entrysymbol"
                | "libraryname" | "configuration" | "map2pdb" | "buildroot" | "studio"
                | "msvctools" | "cargo" => {
                    let value = args
                        .next()
                        .ok_or_else(|| format!("Missing value for {arg}"))?;
                    let key = if key == "manifestpath" {
                        "cratemanifest".into()
                    } else {
                        key
                    };
                    if parsed.values.insert(key, value.clone()).is_some() {
                        return Err(format!("Duplicate option {arg}"));
                    }
                }
                _ => return Err(format!("Unknown build option {arg}")),
            }
        }
        if parsed.directory.is_some() && parsed.values.contains_key("cratemanifest") {
            return Err("Project path and --crate-manifest cannot be used together".into());
        }
        Ok(parsed)
    }
    fn flag(&self, key: &str, default: bool) -> Result<bool, String> {
        let yes = self.flags.contains(key);
        let no = self.flags.contains(&format!("no{key}"));
        if yes && no {
            return Err(format!("Conflicting options for {key}"));
        }
        Ok(if yes {
            true
        } else if no {
            false
        } else {
            default
        })
    }
}
fn manifest_at(selected: &Path) -> Result<PathBuf, String> {
    if selected.is_file() {
        return absolute(selected);
    }
    if !selected.is_dir() {
        return Err(format!(
            "Project directory not found: {}",
            selected.display()
        ));
    }
    for directory in selected.ancestors() {
        let manifest = directory.join("Cargo.toml");
        if manifest.is_file() {
            return absolute(&manifest);
        }
    }
    Err(format!(
        "Cargo.toml not found in {} or its parent directories",
        selected.display()
    ))
}
fn discover_project(directory: &Path) -> Result<PathBuf, String> {
    let mut projects = BTreeSet::new();
    for directory in [directory.to_path_buf(), directory.join("delphi")] {
        if !directory.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&directory)
            .map_err(|e| format!("Could not inspect {}: {e}", directory.display()))?
        {
            let file = entry.map_err(|e| e.to_string())?.path();
            if !file.is_file() {
                continue;
            }
            let is_project = file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("dproj"));
            let standalone = file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("dpr"))
                && !file.with_extension("dproj").is_file();
            if is_project || standalone {
                projects.insert(file);
            }
        }
    }
    match projects.len(){
        1=>Ok(projects.into_iter().next().expect("one discovered project")),
        0=>Err("No Delphi project found beside Cargo.toml or in delphi/. Set delphi-project in package.metadata.rust4delphi".into()),
        _=>Err("Multiple Delphi projects found. Set delphi-project in package.metadata.rust4delphi".into()),
    }
}
fn package<'a>(metadata: &'a Value, manifest: &Path) -> Result<&'a Value, String> {
    let manifest = manifest
        .canonicalize()
        .map_err(|e| format!("Could not resolve crate manifest: {e}"))?;
    metadata["packages"]
        .as_array()
        .ok_or("Cargo metadata has no packages")?
        .iter()
        .find(|p| {
            p["manifest_path"]
                .as_str()
                .is_some_and(|p| Path::new(p).canonicalize().is_ok_and(|p| p == manifest))
        })
        .ok_or_else(|| {
            "The selected Cargo.toml must identify a package, rather than a virtual workspace"
                .into()
        })
}
fn resolve(
    parsed: Arguments,
    manifest: PathBuf,
    metadata: &Value,
    cargo: PathBuf,
) -> Result<Options, String> {
    let package = package(metadata, &manifest)?;
    let config = package["metadata"]["rust4delphi"].clone();
    let settings = if config.is_null() {
        Settings::default()
    } else {
        serde_json::from_value::<Settings>(config)
            .map_err(|e| format!("Invalid package.metadata.rust4delphi: {e}"))?
    };
    let arch = match parsed.values.get("arch").map(String::as_str) {
        Some(value) if value.eq_ignore_ascii_case("win32") => Arch::Win32,
        Some(value) if value.eq_ignore_ascii_case("win64") => Arch::Win64,
        Some(_) => return Err("Arch must be win32 or win64".into()),
        None => return Err("Missing --arch win32 or win64".into()),
    };
    let directory = manifest.parent().ok_or("Manifest has no directory")?;
    let mut project = if let Some(explicit) = parsed.values.get("delphiproject") {
        absolute(Path::new(explicit))?
    } else if let Some(configured) = settings.delphi_project {
        absolute(&directory.join(configured))?
    } else {
        discover_project(directory)?
    };
    if project
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dpr"))
        && project.with_extension("dproj").is_file()
    {
        project.set_extension("dproj");
    }
    if !project.is_file() {
        return Err(format!("Delphi project missing: {}", project.display()));
    }
    if !project
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dpr") || e.eq_ignore_ascii_case("dproj"))
    {
        return Err("Delphi project must be a .dproj or .dpr file".into());
    }
    let entry = parsed
        .values
        .get("entrysymbol")
        .cloned()
        .or(settings.entry_symbol)
        .filter(|s| !s.trim().is_empty())
        .ok_or("Missing entry-symbol in package.metadata.rust4delphi or --entry-symbol")?;
    let configuration = parsed
        .values
        .get("configuration")
        .cloned()
        .or(settings.configuration)
        .unwrap_or_default();
    if !configuration.is_empty() && !super::is_project(&project) {
        return Err("Configuration requires a Delphi .dproj file".into());
    }
    let root = if let Some(root) = parsed.values.get("buildroot") {
        absolute(Path::new(root))?
    } else {
        PathBuf::from(
            metadata["target_directory"]
                .as_str()
                .ok_or("Cargo metadata has no target directory")?,
        )
        .join("rust4delphi")
        .join(arch.name())
    };
    Ok(Options {arch,manifest,project,entry,library:parsed.values.get("libraryname").cloned(),configuration,
        allocator:parsed.flag("delphiallocator",settings.delphi_allocator)?,unwind:parsed.flag("panicunwind",settings.panic_unwind)?,debug:parsed.flag("debugsymbols",settings.debug_symbols)?,run:parsed.flags.contains("run"),map2pdb:parsed.values.get("map2pdb").cloned(),root,
        studio:absolute(Path::new(parsed.values.get("studio").map_or(r"C:\Program Files (x86)\Embarcadero\Studio\37.0",String::as_str)))?,
        msvc:absolute(Path::new(parsed.values.get("msvctools").map_or(r"C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133",String::as_str)))?,cargo})
}

#[derive(Debug)]
pub(super) struct Resolved {
    pub options: Options,
    pub metadata: String,
}
pub(super) fn load(arguments: &[String]) -> Result<Resolved, String> {
    let parsed = Arguments::parse(arguments)?;
    let selected = if let Some(manifest) = parsed.values.get("cratemanifest") {
        absolute(Path::new(manifest))?
    } else {
        absolute(
            &parsed
                .directory
                .clone()
                .unwrap_or(env::current_dir().map_err(|e| e.to_string())?),
        )?
    };
    let manifest = manifest_at(&selected)?;
    let cargo = find(parsed.values.get("cargo").map_or("cargo", String::as_str))?;
    let output = Command::new(&cargo)
        .current_dir(manifest.parent().ok_or("Manifest has no directory")?)
        .args([
            "+1.97.0",
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(&manifest)
        .output()
        .map_err(|e| format!("Could not read Cargo metadata: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|e| format!("Cargo metadata is not UTF-8: {e}"))?;
    let metadata: Value =
        serde_json::from_str(&text).map_err(|e| format!("Invalid Cargo metadata: {e}"))?;
    Ok(Resolved {
        options: resolve(parsed, manifest, &metadata, cargo)?,
        metadata: text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("build/project-config/tests")
                .join(format!(
                    "{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
            fs::create_dir_all(root.join("delphi")).unwrap();
            fs::write(
                root.join("Cargo.toml"),
                "[package]\nname='fixture'\nversion='0.1.0'\n",
            )
            .unwrap();
            Self(root)
        }
        fn metadata(&self, settings: Value) -> Value {
            json!({"target_directory":self.0.join("target"),"packages":[{"manifest_path":self.0.join("Cargo.toml"),"metadata":{"rust4delphi":settings}}]})
        }
        fn resolve(&self, args: &[&str], settings: Value) -> Result<Options, String> {
            resolve(
                Arguments::parse(&args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())?,
                self.0.join("Cargo.toml"),
                &self.metadata(settings),
                PathBuf::from("cargo"),
            )
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn configuration_supplies_stable_settings_and_relative_paths() {
        let f = Fixture::new();
        fs::write(f.0.join("delphi/App.dproj"), "").unwrap();
        let o=f.resolve(&["--arch","win32"],json!({"delphi-project":"delphi/App.dproj","entry-symbol":"configured","delphi-allocator":true,"panic-unwind":true,"configuration":"Debug"})).unwrap();
        assert_eq!(o.project, f.0.join("delphi/App.dproj"));
        assert_eq!(o.entry, "configured");
        assert!(o.allocator && o.unwind);
        assert_eq!(o.configuration, "Debug");
        assert_eq!(o.root, f.0.join("target/rust4delphi/win32"));
    }
    #[test]
    fn unique_project_and_sidecar_are_inferred() {
        let f = Fixture::new();
        fs::write(f.0.join("delphi/App.dpr"), "").unwrap();
        fs::write(f.0.join("delphi/App.dproj"), "").unwrap();
        let o = f
            .resolve(&["--arch", "win64"], json!({"entry-symbol":"entry"}))
            .unwrap();
        assert_eq!(o.project, f.0.join("delphi/App.dproj"));
    }
    #[test]
    fn ambiguous_projects_are_not_guessed() {
        let f = Fixture::new();
        for name in ["One.dpr", "Two.dproj"] {
            fs::write(f.0.join("delphi").join(name), "").unwrap();
        }
        assert!(
            f.resolve(&["--arch", "win64"], json!({"entry-symbol":"entry"}))
                .unwrap_err()
                .contains("Multiple Delphi projects")
        );
    }
    #[test]
    fn explicit_options_override_configuration() {
        let f = Fixture::new();
        fs::write(f.0.join("delphi/App.dproj"), "").unwrap();
        let output = f.0.join("custom");
        let o=f.resolve(&["--arch","win32","--entry-symbol","explicit","--configuration","Release","--build-root",output.to_str().unwrap(),"--no-delphi-allocator","--no-panic-unwind","--no-debug-symbols"],json!({"entry-symbol":"configured","delphi-allocator":true,"panic-unwind":true,"debug-symbols":true,"configuration":"Debug"})).unwrap();
        assert_eq!(o.entry, "explicit");
        assert_eq!(o.configuration, "Release");
        assert_eq!(o.root, output);
        assert!(!o.allocator && !o.unwind && !o.debug);
    }
    #[test]
    fn misspelled_settings_and_conflicting_flags_fail() {
        let f = Fixture::new();
        fs::write(f.0.join("delphi/App.dpr"), "").unwrap();
        assert!(
            f.resolve(&["--arch", "win32"], json!({"entry-symbl":"wrong"}))
                .unwrap_err()
                .contains("unknown field")
        );
        assert!(
            f.resolve(
                &["--arch", "win32", "--panic-unwind", "--no-panic-unwind"],
                json!({"entry-symbol":"entry"})
            )
            .unwrap_err()
            .contains("Conflicting")
        );
    }
    #[test]
    fn manifest_search_supports_subdirectories_and_explicit_paths() {
        let f = Fixture::new();
        let nested = f.0.join("src/child");
        fs::create_dir_all(&nested).unwrap();
        assert_eq!(manifest_at(&nested).unwrap(), f.0.join("Cargo.toml"));
        assert_eq!(
            manifest_at(&f.0.join("Cargo.toml")).unwrap(),
            f.0.join("Cargo.toml")
        );
        assert!(
            Arguments::parse(&[
                "somewhere".into(),
                "--crate-manifest".into(),
                "elsewhere".into()
            ])
            .is_err()
        );
    }
}
