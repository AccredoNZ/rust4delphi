use super::Inputs;
#[cfg(windows)]
use super::process::find;
#[cfg(any(windows, test))]
use super::process::mkdir;
use super::process::{copy, from_json, path, read, write};
use regex::Regex;
use serde::{Deserialize, Serialize};
#[cfg(any(windows, test))]
use serde_json::Value;
#[cfg(any(windows, test))]
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
fn temporary(destination: &Path) -> PathBuf {
    destination.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ))
}
fn atomic_write(destination: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = temporary(destination);
    let result = (|| {
        write(&temporary, bytes)?;
        fs::rename(&temporary, destination)
            .map_err(|e| format!("Could not replace {}: {e}", destination.display()))
    })();
    if temporary.exists() {
        fs::remove_file(&temporary)
            .map_err(|e| format!("Could not remove {}: {e}", temporary.display()))?;
    }
    result
}
pub(super) fn atomic_json<T: Serialize>(destination: &Path, value: &T) -> Result<(), String> {
    atomic_write(
        destination,
        &serde_json::to_vec(value).map_err(|e| e.to_string())?,
    )
}
pub(super) fn cache_root() -> Result<PathBuf, String> {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| env::var_os("XDG_CACHE_HOME").map(PathBuf::from))
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")))
        .map(|p| p.join("rust4delphi/tools"))
        .ok_or_else(|| "Could not locate the application cache directory".into())
}
#[cfg(any(windows, test))]
#[derive(Debug, Deserialize, Serialize)]
struct Release {
    version: String,
    url: String,
    sha256: String,
}
#[cfg(any(windows, test))]
fn release(value: Value) -> Result<Release, String> {
    let assets = value["assets"]
        .as_array()
        .ok_or("Latest map2pdb release has no assets")?;
    let assets = assets
        .iter()
        .filter(|a| a["name"] == "map2pdb-win64.exe")
        .collect::<Vec<_>>();
    if assets.len() != 1 {
        return Err("Latest map2pdb release has no unique Windows x64 executable".into());
    }
    let hash = assets[0]["digest"]
        .as_str()
        .and_then(|v| v.strip_prefix("sha256:"))
        .filter(|s| valid_hash(s))
        .ok_or("Latest map2pdb executable has no SHA-256 digest")?;
    Ok(Release {
        version: value["tag_name"]
            .as_str()
            .ok_or("map2pdb release has no tag")?
            .into(),
        url: assets[0]["browser_download_url"]
            .as_str()
            .ok_or("map2pdb asset has no URL")?
            .into(),
        sha256: hash.into(),
    })
}
#[cfg(any(windows, test))]
fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
#[cfg(any(windows, test))]
fn verified(file: &Path, hash: &str) -> bool {
    valid_hash(hash)
        && fs::read(file).is_ok_and(|bytes| format!("{:x}", Sha256::digest(&bytes)) == hash)
}
#[cfg(any(windows, test))]
fn resolve_with(
    cache: &Path,
    fetch: impl FnOnce() -> Result<Value, String>,
    download: impl FnOnce(&str) -> Result<Vec<u8>, String>,
) -> Result<PathBuf, String> {
    let metadata = cache.join("latest-verified.json");
    let latest = match fetch() {
        Ok(value) => release(value)?,
        Err(_) => {
            if let Ok(cached) = from_json::<Release>(&metadata) {
                let executable = cache.join(&cached.sha256).join("map2pdb.exe");
                if verified(&executable, &cached.sha256) {
                    eprintln!(
                        "Cannot check the latest map2pdb release; using verified cached {}",
                        cached.version
                    );
                    return Ok(executable);
                }
            }
            return Err(
                "Cannot check the latest map2pdb release and no verified cached copy is available"
                    .into(),
            );
        }
    };
    let directory = cache.join(&latest.sha256);
    mkdir(&directory)?;
    let executable = directory.join("map2pdb.exe");
    if !verified(&executable, &latest.sha256) {
        let bytes = download(&latest.url)?;
        if format!("{:x}", Sha256::digest(&bytes)) != latest.sha256 {
            return Err(format!("map2pdb SHA-256 mismatch for {}", latest.version));
        }
        if !verified(&executable, &latest.sha256)
            && let Err(error) = atomic_write(&executable, &bytes)
            && !verified(&executable, &latest.sha256)
        {
            return Err(error);
        }
    }
    atomic_json(&metadata, &latest)?;
    Ok(executable)
}
#[cfg(windows)]
pub(super) fn resolve(explicit: Option<&str>) -> Result<PathBuf, String> {
    use std::time::Duration;
    use ureq::tls::{TlsConfig, TlsProvider};
    if let Some(executable) = explicit {
        return find(executable);
    }
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .new_agent();
    let request = |url: &str| -> Result<Vec<u8>, String> {
        agent
            .get(url)
            .header("User-Agent", "rust4delphi")
            .call()
            .map_err(|e| e.to_string())?
            .body_mut()
            .read_to_vec()
            .map_err(|e| e.to_string())
    };
    resolve_with(
        &cache_root()?.join("map2pdb"),
        || {
            serde_json::from_slice(&request(
                "https://api.github.com/repos/AccredoNZ/map2pdb/releases/latest",
            )?)
            .map_err(|e| e.to_string())
        },
        request,
    )
}
#[cfg(not(windows))]
pub(super) fn resolve(_: Option<&str>) -> Result<PathBuf, String> {
    Err("PDB generation requires Windows".into())
}
fn rewrite_map(source: &str, names: &BTreeMap<String, String>) -> Result<String, String> {
    let pattern =
        Regex::new(r"^(\s*[0-9A-Fa-f]{4}:[0-9A-Fa-f]+\s+)(\S+)(.*)$").map_err(|e| e.to_string())?;
    let mut output = String::new();
    for line in source.lines() {
        if let Some(c) = pattern.captures(line) {
            let short = c[2]
                .rsplit_once("...")
                .map(|(_, s)| s)
                .or_else(|| c[2].rsplit_once('.').map(|(_, s)| s))
                .unwrap_or(&c[2]);
            if let Some(display) = names.get(&c[2]).or_else(|| names.get(short)) {
                output.push_str(&format!("{}{}{}", &c[1], display, &c[3]));
            } else {
                output.push_str(line);
            }
        } else {
            output.push_str(line);
        }
        output.push('\n');
    }
    Ok(output)
}
pub(super) fn publish(inputs: &Inputs, map: &Path, application: &Path) -> Result<(), String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Name {
        linked: String,
        display: String,
    }
    let rows: Vec<Name> = from_json(&inputs.prepared.symbol_names)?;
    let mut names = BTreeMap::new();
    for item in rows {
        if names
            .insert(item.linked.clone(), item.display.clone())
            .is_some_and(|old| old != item.display)
        {
            return Err(format!("Conflicting debug names for {}", item.linked));
        }
    }
    let original = read(map)?;
    copy(map, &map.with_extension("linker.map"))?;
    write(map, rewrite_map(&original, &names)?)?;
    let application_map = application.with_extension("map");
    if application_map != map {
        copy(map, &application_map)?;
    }
    copy(
        &inputs.prepared.symbol_names,
        &application.with_extension("symbols.json"),
    )?;
    if let Some(map2pdb) = &inputs.map2pdb {
        let pdb = application.with_extension("pdb");
        inputs.runner.run(
            "Bind mixed Delphi Rust PDB",
            map2pdb,
            &[
                format!("-pdb:{}", pdb.display()),
                format!("-bind:{}", application.display()),
                path(&application_map),
            ],
        )?;
        if !pdb.is_file() || pdb.metadata().map_err(|e| e.to_string())?.len() == 0 {
            return Err(format!(
                "MAP-to-PDB conversion did not create {}",
                pdb.display()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    struct TestCache(PathBuf);
    impl TestCache {
        fn new() -> Self {
            let root = env::temp_dir().join(format!(
                "rust4delphi-download-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            mkdir(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for TestCache {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn metadata(bytes: &[u8]) -> Value {
        json!({"tag_name":format!("test-{}",bytes.len()),"assets":[{"name":"map2pdb-win64.exe","digest":format!("sha256:{:x}",Sha256::digest(bytes)),"browser_download_url":"https://example.invalid/binary"}]})
    }
    fn offline() -> Result<Value, String> {
        Err("offline".into())
    }
    #[test]
    fn latest_discovery_upgrade_reuse_and_verified_offline_fallback() {
        let cache = TestCache::new();
        let first =
            resolve_with(&cache.0, || Ok(metadata(b"one")), |_| Ok(b"one".to_vec())).unwrap();
        assert_eq!(
            resolve_with(
                &cache.0,
                || Ok(metadata(b"one")),
                |_| panic!("cached binary must not download")
            )
            .unwrap(),
            first
        );
        let upgraded = resolve_with(
            &cache.0,
            || Ok(metadata(b"new version")),
            |_| Ok(b"new version".to_vec()),
        )
        .unwrap();
        assert_ne!(first, upgraded);
        assert_eq!(
            resolve_with(&cache.0, offline, |_| panic!("offline must not download")).unwrap(),
            upgraded
        );
        write(&upgraded, b"tampered").unwrap();
        assert!(
            resolve_with(&cache.0, offline, |_| panic!())
                .unwrap_err()
                .contains("no verified cached copy")
        );
        assert_eq!(
            resolve_with(
                &cache.0,
                || Ok(metadata(b"new version")),
                |_| Ok(b"new version".to_vec())
            )
            .unwrap(),
            upgraded
        );
        assert!(verified(
            &upgraded,
            &format!("{:x}", Sha256::digest(b"new version"))
        ));
    }
    #[test]
    fn corrupt_download_and_missing_digest_leave_no_executable() {
        let cache = TestCache::new();
        assert!(
            resolve_with(
                &cache.0,
                || Ok(metadata(b"expected")),
                |_| Ok(b"corrupt".to_vec())
            )
            .unwrap_err()
            .contains("SHA-256 mismatch")
        );
        assert!(!cache.0.join("latest-verified.json").exists());
        let mut value = metadata(b"valid");
        value["assets"][0]["digest"] = json!("invalid");
        assert!(
            resolve_with(&cache.0, || Ok(value), |_| panic!())
                .unwrap_err()
                .contains("no SHA-256 digest")
        );
        assert!(
            resolve_with(&cache.0, offline, |_| panic!())
                .unwrap_err()
                .contains("no verified cached copy")
        );
        for dir in fs::read_dir(&cache.0).unwrap() {
            assert_eq!(fs::read_dir(dir.unwrap().path()).unwrap().count(), 0);
        }
    }
    #[test]
    fn competing_install_reuses_verified_binary() {
        let cache = TestCache::new();
        let bytes = b"binary";
        let hash = format!("{:x}", Sha256::digest(bytes));
        let executable = cache.0.join(&hash).join("map2pdb.exe");
        let got = resolve_with(
            &cache.0,
            || Ok(metadata(bytes)),
            |_| {
                write(&executable, bytes)?;
                Ok(bytes.to_vec())
            },
        )
        .unwrap();
        assert_eq!(got, executable);
        assert_eq!(
            fs::read_dir(executable.parent().unwrap()).unwrap().count(),
            1
        );
    }
    #[test]
    #[cfg(windows)]
    fn explicit_converter_override_uses_the_supplied_file() {
        let cache = TestCache::new();
        let converter = cache.0.join("converter.exe");
        write(&converter, b"local converter").unwrap();
        assert_eq!(
            resolve(Some(converter.to_str().unwrap())).unwrap(),
            converter
        );
    }
    #[test]
    fn map_keeps_addresses_and_resolves_qualified_aliases() {
        let map = "header\n 0001:00000010 Host...__r123 rest\n 0001:00000020 Host.other\n";
        assert_eq!(
            rewrite_map(
                map,
                &BTreeMap::from([("__r123".into(), "crate::function::<u8>".into())])
            )
            .unwrap(),
            "header\n 0001:00000010 crate::function::<u8> rest\n 0001:00000020 Host.other\n"
        );
    }
}
