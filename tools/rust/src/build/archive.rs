use super::process::{self, copy, from_json, json, mkdir, path, read, write};
use super::{Arch, Inputs, Options, Prepared};
use regex::Regex;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
};

/// The names that `runtime.inc` supplies, so no import or archive member does.
pub(super) const RUNTIME: &[&str] = &[
    "memcpy",
    "memcmp",
    "memmove",
    "memset",
    "strlen",
    "__chkstk",
    "_chkstk",
    "__aulldiv",
    "__aullrem",
    "_fltused",
    "__fltused",
    "DelphiRustAlloc",
    "DelphiRustAllocZeroed",
    "DelphiRustDealloc",
    "DelphiRustRealloc",
    "__CxxFrameHandler3",
    // `/GS` support for C code.
    "__security_cookie",
    "__security_check_cookie",
    "_tls_index",
    "__tls_array",
];

pub(super) fn empty() -> Prepared {
    Prepared {
        main_object: PathBuf::new(),
        combined_object: PathBuf::new(),
        final_object: PathBuf::new(),
        undefined_symbols: PathBuf::new(),
        direct_map: PathBuf::new(),
        native_declarations: PathBuf::new(),
        runtime_include: PathBuf::new(),
        symbol_names: PathBuf::new(),
        derived_pdata: 0,
    }
}
struct Tools<'a> {
    inputs: &'a Inputs,
    ar: PathBuf,
    nm: PathBuf,
    objcopy: PathBuf,
}
impl Tools<'_> {
    fn nm(&self, args: &[&str], file: &Path) -> Result<String, String> {
        self.inputs.runner.run(
            "Inspect Rust symbols",
            &self.nm,
            &[
                args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
                vec![path(file)],
            ]
            .concat(),
        )
    }
    fn extract(&self, archive: &Path, member: &str, dir: &Path) -> Result<PathBuf, String> {
        mkdir(dir)?;
        let output = dir.join(
            Path::new(member)
                .file_name()
                .ok_or("Archive member has no filename")?,
        );
        if output.exists() {
            std::fs::remove_file(&output).map_err(|e| e.to_string())?;
        }
        let runner = process::Runner {
            cwd: dir.to_path_buf(),
            ..self.inputs.runner.clone()
        };
        runner.run(
            "Extract archive member",
            &self.ar,
            &["x".into(), path(archive), member.into()],
        )?;
        if !output.is_file() || output.metadata().map_err(|e| e.to_string())?.len() == 0 {
            return Err(format!(
                "Archive member was not extracted: {}",
                output.display()
            ));
        }
        Ok(output)
    }
    fn rename(&self, input: &Path, output: &Path, map: &Path) -> Result<(), String> {
        self.inputs.runner.run(
            "Normalize Rust symbols",
            &self.objcopy,
            &[
                format!("--redefine-syms={}", map.display()),
                path(input),
                path(output),
            ],
        )?;
        Ok(())
    }
}
#[derive(Debug, Default)]
struct Member {
    archive: PathBuf,
    name: String,
    import: bool,
    defined: Vec<String>,
    undefined: Vec<String>,
}
fn regex(pattern: &str) -> Result<Regex, String> {
    Regex::new(pattern).map_err(|e| e.to_string())
}
fn symbol_rows(text: &str) -> Vec<(char, String)> {
    text.lines()
        .filter_map(|line| {
            let fields = line.split_whitespace().collect::<Vec<_>>();
            let (kind, name) = match fields.as_slice() {
                [kind, name] => (*kind, *name),
                [_, kind, name] => (*kind, *name),
                _ => return None,
            };
            if kind.len() == 1 {
                Some((kind.chars().next()?, name.to_owned()))
            } else {
                None
            }
        })
        .collect()
}
fn defines(kind: char) -> bool {
    "TDRBSCGWVA".contains(kind)
}
fn resolve(
    tools: &Tools<'_>,
    archives: &[PathBuf],
    initial: &[PathBuf],
    directory: &Path,
) -> Result<Vec<PathBuf>, String> {
    let mut members = Vec::<Member>::new();
    let mut providers = BTreeMap::new();
    for archive in archives {
        let rows = tools.nm(&["--no-demangle", "-g", "-A"], archive)?;
        let pattern = regex(&format!(
            r"{}:(.+?):\s+(?:[0-9a-fA-F]+\s+)?([A-Za-z?])\s+(\S+)$",
            regex::escape(&path(archive))
        ))?;
        let mut indexes = BTreeMap::new();
        for row in rows.lines() {
            if let Some(c) = pattern.captures(row) {
                let name = &c[1];
                if name.to_ascii_lowercase().ends_with(".dll") {
                    continue;
                }
                let index = *indexes.entry(name.to_owned()).or_insert_with(|| {
                    members.push(Member {
                        archive: archive.clone(),
                        name: name.into(),
                        ..Member::default()
                    });
                    members.len() - 1
                });
                let kind = c[2].chars().next().ok_or("Empty nm symbol type")?;
                let symbol = c[3].to_owned();
                if kind == 'I' {
                    members[index].import = true;
                } else if kind == 'U' {
                    members[index].undefined.push(symbol);
                } else if defines(kind) {
                    members[index].defined.push(symbol.clone());
                    providers.entry(symbol).or_insert(index);
                }
            }
        }
    }
    let mut defined = BTreeSet::new();
    let mut needed = VecDeque::new();
    for file in initial {
        for (kind, name) in symbol_rows(&tools.nm(&["--no-demangle", "-g"], file)?) {
            if kind == 'U' {
                needed.push_back(name);
            } else if defines(kind) {
                defined.insert(name);
            }
        }
    }
    for name in RUNTIME {
        defined.insert((*name).to_owned());
        defined.insert(format!("_{name}"));
    }
    let mut selected = BTreeSet::new();
    let mut added = Vec::new();
    let mut report = Vec::new();
    while let Some(symbol) = needed.pop_front() {
        if defined.contains(&symbol) {
            continue;
        }
        let Some(index) = providers.get(&symbol) else {
            continue;
        };
        let entry = &members[*index];
        if entry.import || !selected.insert(*index) {
            continue;
        }
        let object = tools.extract(
            &entry.archive,
            &entry.name,
            &directory.join(format!("member-{:04}", selected.len())),
        )?;
        added.push(object);
        report.push(json!({"Archive":entry.archive,"Member":entry.name,"RequiredBy":symbol}));
        defined.extend(entry.defined.iter().cloned());
        needed.extend(entry.undefined.iter().cloned());
    }
    json(
        &directory
            .parent()
            .ok_or("Resolved archive directory has no parent")?
            .join("archive-members.json"),
        &report,
    )?;
    Ok(added)
}
fn win32_name(name: &str) -> String {
    // i386 passes the cookie in ECX, so MSVC decorates the name as fastcall.
    if name == "@__security_check_cookie@4" {
        return "__security_check_cookie".into();
    }
    if let Some(stem) = name.strip_prefix("__imp__")
        && let Some((api, count)) = stem.rsplit_once('@')
        && !count.is_empty()
        && count.bytes().all(|c| c.is_ascii_digit())
    {
        return format!("__imp_{api}");
    }
    if [
        "_DelphiRustAlloc",
        "_DelphiRustAllocZeroed",
        "_DelphiRustDealloc",
        "_DelphiRustRealloc",
        "_memcpy",
        "_memcmp",
        "_memset",
        "_memmove",
        "_strlen",
        "_wcslen",
        "___CxxFrameHandler3",
        "___security_cookie",
        "__tls_index",
    ]
    .contains(&name)
    {
        return name[1..].to_owned();
    }
    name.to_owned()
}

pub(super) fn prepare(
    inputs: &Inputs,
    options: &Options,
    archive: &Path,
    native: &[PathBuf],
) -> Result<Prepared, String> {
    let directory = inputs.root.join("objects");
    mkdir(&directory)?;
    let llvm = options.studio.join("bin64");
    let tools = Tools {
        inputs,
        ar: llvm.join("llvm-ar.exe"),
        nm: llvm.join("llvm-nm.exe"),
        objcopy: llvm.join("llvm-objcopy.exe"),
    };
    let text = tools.nm(&["--no-demangle", "--defined-only", "-A"], archive)?;
    let pattern = regex(r"\.lib:([^:]+):\s+[0-9A-Fa-f]+\s+T\s+(\S+)$")?;
    let candidates = text
        .lines()
        .filter_map(|line| pattern.captures(line))
        .filter(|c| {
            c[2] == options.entry
                || (inputs.arch == Arch::Win32 && c[2] == format!("_{}", options.entry))
        })
        .map(|c| c[1].to_owned())
        .collect::<BTreeSet<_>>();
    if candidates.len() != 1 {
        return Err(format!(
            "Expected one archive member defining {} in {}; found {}",
            options.entry,
            archive.display(),
            candidates.len()
        ));
    }
    let main = tools.extract(
        archive,
        candidates.first().ok_or("Missing Rust entry member")?,
        &directory,
    )?;
    let mut objects = vec![main.clone()];
    // A `panic=abort` crate can also reference the C++ `type_info` table.
    if inputs.unwind
        || tools
            .nm(&["--no-demangle", "-u"], &main)?
            .contains("??_7type_info@@6B@")
    {
        let typeinfo = directory.join("typeinfo");
        mkdir(&typeinfo)?;
        for name in [
            "typeinfo.obj",
            "typeinfo-original.obj",
            "sizeddelete.obj",
            "delete.obj",
            "typeinfo-provenance.json",
        ] {
            let file = typeinfo.join(name);
            if file.exists() {
                std::fs::remove_file(file).map_err(|e| e.to_string())?;
            }
        }
        inputs.tool(
            "Extract CRT unwind support",
            "extract-typeinfo",
            &[
                "--arch".into(),
                inputs.arch.name().into(),
                "--libcmt".into(),
                path(
                    &options
                        .msvc
                        .join("lib")
                        .join(inputs.arch.msvc())
                        .join("libcmt.lib"),
                ),
                "--llvm-ar".into(),
                path(&tools.ar),
                "--build-root".into(),
                path(&typeinfo),
            ],
        )?;
        objects.extend(
            ["typeinfo.obj", "sizeddelete.obj", "delete.obj"].map(|name| typeinfo.join(name)),
        );
    }
    let archives = [vec![archive.to_path_buf()], native.to_vec()].concat();
    objects.extend(resolve(
        &tools,
        &archives,
        &objects,
        &directory.join("resolved"),
    )?);
    // The CRT's own handlers check the cookie of a C frame during unwind.
    if inputs.arch == Arch::Win64 {
        let reference = regex(r"(?m)\bU\s+(__GSHandlerCheck\w*)\r?$")?;
        let mut handlers = BTreeSet::new();
        for object in &objects {
            let undefined = tools.nm(&["--no-demangle", "-u"], object)?;
            handlers.extend(
                reference
                    .captures_iter(&undefined)
                    .map(|found| found[1].to_owned()),
            );
        }
        if !handlers.is_empty() {
            // The other handlers call the plain one's common routine.
            handlers.insert("__GSHandlerCheck".into());
            let libcmt = options
                .msvc
                .join("lib")
                .join(inputs.arch.msvc())
                .join("libcmt.lib");
            let symbols = tools.nm(&["--no-demangle", "--defined-only", "-A"], &libcmt)?;
            for handler in handlers {
                // Member names are full paths, so they contain colons.
                let pattern = format!(r"(?m)\.lib:(.+):\s+[0-9A-Fa-f]+\s+T\s+{handler}\r?$");
                let member = regex(&pattern)?
                    .captures(&symbols)
                    .and_then(|found| found.get(1))
                    .ok_or_else(|| format!("libcmt.lib has no {handler}"))?;
                let extracted = directory.join(format!("gshandler{handler}"));
                objects.push(tools.extract(&libcmt, member.as_str(), &extracted)?);
            }
        }
    }
    if inputs.arch == Arch::Win32 {
        for (index, object) in objects.iter_mut().enumerate() {
            if inputs.unwind
                && tools
                    .nm(&["--no-demangle", "--format=just-symbols", "-a"], object)?
                    .lines()
                    .any(|s| s == ".xdata")
            {
                let merged = directory.join(format!("rust-xdata-{index}.obj"));
                inputs.tool(
                    "Merge Win32 xdata",
                    "merge-xdata",
                    &[path(object), path(&merged)],
                )?;
                inputs.tool(
                    "Validate Win32 xdata",
                    "validate-xdata",
                    &["--corrupt-demo".into(), path(object), path(&merged)],
                )?;
                *object = merged;
            }
            let names = symbol_rows(&tools.nm(&["-u"], object)?);
            let renames = names
                .iter()
                .filter_map(|(_, name)| {
                    let replacement = win32_name(name);
                    (replacement != *name).then(|| format!("{name} {replacement}\n"))
                })
                .collect::<String>();
            let map = directory.join(format!("normalize-{index}.txt"));
            write(&map, renames)?;
            let normalized = directory.join(format!("rust-normalized-{index}.obj"));
            tools.rename(object, &normalized, &map)?;
            *object = normalized;
        }
    }
    let mut originals = BTreeMap::<String, String>::new();
    let mut display = BTreeMap::<String, String>::new();
    for object in &objects {
        let raw = tools.nm(
            &["--no-demangle", "--no-sort", "--format=just-symbols", "-a"],
            object,
        )?;
        let readable = tools.nm(
            &["--demangle", "--no-sort", "--format=just-symbols", "-a"],
            object,
        )?;
        if raw.lines().count() != readable.lines().count() {
            return Err(format!(
                "LLVM demangled symbol rows differ: {}",
                object.display()
            ));
        }
        for (name, label) in raw.lines().zip(readable.lines()) {
            originals.insert(name.into(), name.into());
            display.insert(name.into(), label.into());
        }
    }
    let combined = directory.join("rust-combined.obj");
    let aliases = directory.join("combined-symbol-names.json");
    inputs.tool(
        "Combine Rust and static CRT objects",
        "combine",
        &[
            vec!["--symbols".into(), path(&aliases)],
            objects.iter().map(|p| path(p)).collect(),
            vec![path(&combined)],
        ]
        .concat(),
    )?;
    let aliases: BTreeMap<String, String> = from_json(&aliases)?;
    for (alias, original) in aliases {
        let label = display
            .get(&original)
            .cloned()
            .unwrap_or_else(|| original.clone());
        originals.insert(alias.clone(), original);
        display.insert(alias, label);
    }
    let names = tools
        .nm(
            &["--no-demangle", "--no-sort", "--format=just-symbols", "-a"],
            &combined,
        )?
        .lines()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    let mut renames = BTreeMap::new();
    let mut replacements = BTreeSet::new();
    for name in names.iter().filter(|name| name.len() > 255) {
        let digest = format!("{:x}", Sha256::digest(name.as_bytes()));
        let alias = format!("__r{}", &digest[..20]);
        if names.contains(&alias) || !replacements.insert(alias.clone()) {
            return Err(format!("Short-symbol collision for {name}"));
        }
        renames.insert(name.clone(), alias);
    }
    let map = directory.join("long-symbols.map");
    write(
        &map,
        renames
            .iter()
            .map(|(old, new)| format!("{old} {new}\n"))
            .collect::<String>(),
    )?;
    let short = directory.join("rust-short.obj");
    if renames.is_empty() {
        copy(&combined, &short)?;
    } else {
        tools.rename(&combined, &short, &map)?;
    }
    for (old, new) in renames {
        originals.insert(
            new.clone(),
            originals
                .get(&old)
                .cloned()
                .ok_or_else(|| format!("Missing original symbol {old}"))?,
        );
        display.insert(
            new,
            display
                .get(&old)
                .cloned()
                .ok_or_else(|| format!("Missing display symbol {old}"))?,
        );
    }
    let native = directory.join("rust-tls.obj");
    inputs.tool(
        "Prepare Rust thread-local values",
        "tls",
        &[path(&short), path(&native)],
    )?;
    let linked = tools
        .nm(
            &["--no-demangle", "--no-sort", "--format=just-symbols", "-a"],
            &native,
        )?
        .lines()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    if linked.iter().any(|name| name.len() > 255) {
        return Err("Long COFF names remain".into());
    }
    let mut debug = Vec::new();
    for name in linked {
        if let (Some(original), Some(label)) = (originals.get(&name), display.get(&name))
            && (original != &name || label != &name)
        {
            debug.push(json!({"Linked":name,"Original":original,"Display":label}));
        }
    }
    let symbol_names = directory.join("symbol-names.json");
    json(&symbol_names, &debug)?;
    let defined = symbol_rows(&tools.nm(&["--defined-only"], &native)?)
        .into_iter()
        .map(|(_, name)| name)
        .collect::<BTreeSet<_>>();
    let undefined = symbol_rows(&tools.nm(&["-u"], &native)?)
        .into_iter()
        .filter(|(kind, name)| *kind == 'U' && !defined.contains(name))
        .map(|(_, name)| name)
        .collect::<BTreeSet<_>>();
    let undefined_symbols = inputs.root.join("undefined.txt");
    write(
        &undefined_symbols,
        undefined
            .iter()
            .map(|s| format!(" U {s}\n"))
            .collect::<String>(),
    )?;
    let direct_map = directory.join("native-direct-symbols.map");
    let native_declarations = inputs.root.join("native-imports.inc");
    let bindings = inputs.root.join("bindings.inc");
    let dumpbin = options
        .msvc
        .join("bin/Hostx64")
        .join(inputs.arch.msvc())
        .join("dumpbin.exe");
    super::imports::prepare(
        inputs,
        &dumpbin,
        &undefined,
        &direct_map,
        &native_declarations,
        &bindings,
    )?;
    inputs.tool(
        "Validate generated imports",
        "validate-bindings",
        &[path(&undefined_symbols), path(&bindings)],
    )?;
    let runtime_include = inputs.root.join("runtime.inc");
    write(
        &runtime_include,
        format!(
            "{}\r\n{}",
            read(&inputs.kit.join("src/runtime.inc"))?,
            read(&native_declarations)?
        ),
    )?;
    let final_object = inputs.root.join("rust.obj");
    let derived_pdata = if inputs.arch == Arch::Win64 {
        let result = inputs.tool(
            "Prepare Win64 Rust exception metadata",
            "object",
            &[path(&native), path(&final_object)],
        )?;
        let count = result
            .trim()
            .parse::<usize>()
            .map_err(|e| format!("Invalid derived Win64 pdata count: {e}"))?;
        if count == 0 {
            return Err("Invalid derived Win64 pdata count: 0".into());
        }
        count
    } else {
        copy(&native, &final_object)?;
        0
    };
    if !read(&direct_map)?.trim().is_empty() {
        let mapped = directory.join("rust-native-mapped.obj");
        tools.rename(&final_object, &mapped, &direct_map)?;
        copy(&mapped, &final_object)?;
    }
    Ok(Prepared {
        main_object: main,
        combined_object: native,
        final_object,
        undefined_symbols,
        direct_map,
        native_declarations,
        runtime_include,
        symbol_names,
        derived_pdata,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn win32_normalization_preserves_rust_symbols() {
        for (raw, expected) in [
            ("__imp__GetModuleHandleW@4", "__imp_GetModuleHandleW"),
            ("__tls_index", "_tls_index"),
            ("_memcpy", "memcpy"),
            ("_rust_add", "_rust_add"),
            ("__imp_GetLastError", "__imp_GetLastError"),
        ] {
            assert_eq!(win32_name(raw), expected);
        }
    }
}
