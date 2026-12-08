use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) fn path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(super) fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("Could not read {}: {e}", path.display()))
}

pub(super) fn write(path: &Path, data: impl AsRef<[u8]>) -> Result<(), String> {
    fs::write(path, data).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

pub(super) fn mkdir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| format!("Could not create {}: {e}", path.display()))
}

pub(super) fn copy(source: &Path, destination: &Path) -> Result<(), String> {
    fs::copy(source, destination).map(|_| ()).map_err(|e| {
        format!(
            "Could not copy {} to {}: {e}",
            source.display(),
            destination.display()
        )
    })
}

pub(super) fn json<T: Serialize>(destination: &Path, value: &T) -> Result<(), String> {
    write(
        destination,
        serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?,
    )
}

pub(super) fn from_json<T: for<'a> Deserialize<'a>>(source: &Path) -> Result<T, String> {
    serde_json::from_str(read(source)?.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("Invalid JSON in {}: {e}", source.display()))
}

pub(super) fn absolute(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|e| format!("Could not resolve {}: {e}", path.display()))
}

pub(super) fn find(executable: &str) -> Result<PathBuf, String> {
    let candidate = Path::new(executable);
    if candidate.is_file() {
        return absolute(candidate);
    }
    for directory in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        for suffix in ["", ".exe", ".cmd", ".bat"] {
            let candidate = directory.join(format!("{executable}{suffix}"));
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(format!("Executable not found: {executable}"))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Runner {
    pub cwd: PathBuf,
    pub results: PathBuf,
    pub commands: PathBuf,
}

impl Runner {
    pub fn run(&self, name: &str, executable: &Path, args: &[String]) -> Result<String, String> {
        self.run_env(name, executable, args, &BTreeMap::new())
    }

    pub fn run_env(
        &self,
        name: &str,
        executable: &Path,
        args: &[String],
        environment: &BTreeMap<OsString, OsString>,
    ) -> Result<String, String> {
        let slug = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect::<String>();
        let slug = slug
            .split('-')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        let log = self.results.join(format!("{slug}.log"));
        let mut commands = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.commands)
            .map_err(|e| format!("Could not open {}: {e}", self.commands.display()))?;
        writeln!(
            commands,
            "COMMAND {name}: exe={} args={}",
            serde_json::to_string(&path(executable)).map_err(|e| e.to_string())?,
            serde_json::to_string(args).map_err(|e| e.to_string())?
        )
        .map_err(|e| e.to_string())?;
        let output = Command::new(executable)
            .args(args)
            .envs(environment)
            .current_dir(&self.cwd)
            .output()
            .map_err(|e| format!("Could not start {name} ({}): {e}", executable.display()))?;
        let mut data = output.stdout.clone();
        data.extend_from_slice(&output.stderr);
        write(&log, &data)?;
        writeln!(commands, "EXIT {name}: {:?}", output.status.code()).map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "{name} failed with exit {:?} (log: {})",
                output.status.code(),
                log.display()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

#[cfg(windows)]
pub(super) fn delphi_environment(
    studio: &Path,
    arch: super::Arch,
) -> Result<BTreeMap<OsString, OsString>, String> {
    use std::os::windows::process::CommandExt;
    let batch = studio.join("bin/rsvars.bat");
    let command = env::var_os("ComSpec").unwrap_or_else(|| OsString::from("cmd.exe"));
    let output = Command::new(command)
        .args(["/d", "/s", "/c"])
        .raw_arg(format!("\"call \"{}\" >nul && set\"", batch.display()))
        .output()
        .map_err(|e| format!("Could not initialize Delphi: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Could not initialize Delphi with {}",
            batch.display()
        ));
    }
    let mut environment = BTreeMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some((key, value)) = line.split_once('=')
            && !key.is_empty()
        {
            environment.insert(OsString::from(key), OsString::from(value));
        }
    }
    let key = environment
        .keys()
        .find(|key| key.to_string_lossy().eq_ignore_ascii_case("path"))
        .cloned()
        .unwrap_or_else(|| OsString::from("PATH"));
    let old = environment.get(&key).cloned().unwrap_or_default();
    let mut directories = vec![studio.join(if arch == super::Arch::Win64 {
        "bin64"
    } else {
        "bin"
    })];
    directories.extend(env::split_paths(&old));
    environment.insert(
        key,
        env::join_paths(directories).map_err(|e| e.to_string())?,
    );
    Ok(environment)
}

#[cfg(not(windows))]
pub(super) fn delphi_environment(
    _: &Path,
    _: super::Arch,
) -> Result<BTreeMap<OsString, OsString>, String> {
    Err("Delphi application builds require Windows".into())
}

#[cfg(windows)]
pub(super) fn check_space(destination: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            path: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let existing = destination
        .ancestors()
        .find(|p| p.exists())
        .ok_or("Build volume not found")?;
    let wide = existing
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let (mut available, mut total, mut free) = (0, 0, 0);
    // SAFETY: The path is NUL-terminated and all output pointers refer to writable u64s.
    if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) } == 0 {
        return Err(format!(
            "Could not measure build volume: {}",
            std::io::Error::last_os_error()
        ));
    }
    let reserve = (50u64 << 30).max(total / 10);
    if available.saturating_sub(1 << 30) < reserve {
        return Err(format!(
            "Insufficient build space: free={available} reserve={reserve} estimate=1073741824"
        ));
    }
    Ok(())
}
#[cfg(not(windows))]
pub(super) fn check_space(_: &Path) -> Result<(), String> {
    Err("Delphi application builds require Windows".into())
}
