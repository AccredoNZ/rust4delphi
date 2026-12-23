use super::process::{from_json, mkdir, path, write};
use super::{Arch, Inputs};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
};

#[cfg(all(test, windows))]
#[path = "../../../../tests/windows_exports.rs"]
mod windows_tests;

const PREFERRED: &[&str] = &[
    "kernel32.dll",
    "ws2_32.dll",
    "kernelbase.dll",
    "ntdll.dll",
    "ucrtbase.dll",
    "msvcrt.dll",
    "oleaut32.dll",
    "user32.dll",
    "advapi32.dll",
    "bcryptprimitives.dll",
];
const DIRECT: &[&str] = &[
    "ucrtbase.dll",
    "msvcrt.dll",
    "kernel32.dll",
    "ws2_32.dll",
    "kernelbase.dll",
    "ntdll.dll",
    "oleaut32.dll",
    "user32.dll",
    "advapi32.dll",
    "bcryptprimitives.dll",
];
#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
struct Export {
    dll: String,
    name: String,
    forwarder: Option<String>,
}
#[derive(Debug, Deserialize, Serialize)]
struct Cache {
    fingerprint: String,
    exports: Vec<Export>,
}
fn parse_exports(text: &str, default_dll: &str) -> Result<Vec<Export>, String> {
    let pattern = Regex::new(
        r"^\s*\d+\s+\S+\s+(?:[0-9A-Fa-f]{6,8}\s+)?(\S+?)(?:\s+\(forwarded to (.+)\))?\s*$",
    )
    .map_err(|e| e.to_string())?;
    let mut dll = default_dll.to_owned();
    let mut exports = Vec::new();
    for line in text.lines() {
        if let Some(file) = line.strip_prefix("Dump of file ") {
            dll = file
                .trim()
                .rsplit(['\\', '/'])
                .next()
                .filter(|name| !name.is_empty())
                .ok_or("Export DLL has no filename")?
                .to_ascii_lowercase();
        } else if let Some(c) = pattern.captures(line)
            && !dll.is_empty()
        {
            exports.push(Export {
                dll: dll.clone(),
                name: c[1].into(),
                forwarder: c.get(2).map(|m| m.as_str().to_owned()),
            });
        }
    }
    Ok(exports)
}
fn candidates(symbol: &str, arch: Arch) -> BTreeSet<String> {
    let mut names = BTreeSet::from([symbol.to_owned()]);
    if arch == Arch::Win32
        && let Some(name) = symbol.strip_prefix('_')
    {
        names.insert(name.into());
        if let Some((name, count)) = name.rsplit_once('@')
            && !count.is_empty()
            && count.bytes().all(|c| c.is_ascii_digit())
        {
            names.insert(name.into());
        }
    }
    names
}
fn reject_ambiguous(exports: &mut Vec<Export>, remaining: &BTreeSet<String>) -> Result<(), String> {
    for name in remaining {
        let providers = exports
            .iter()
            .filter(|e| &e.name == name)
            .cloned()
            .collect::<Vec<_>>();
        exports.retain(|e| {
            if &e.name != name {
                return true;
            }
            !e.forwarder
                .as_ref()
                .and_then(|f| f.rsplit_once('.'))
                .is_some_and(|(dll, target)| {
                    providers.iter().any(|p| {
                        p.dll.eq_ignore_ascii_case(&format!("{dll}.dll")) && p.name == target
                    })
                })
        });
        let dlls = exports
            .iter()
            .filter(|e| &e.name == name)
            .map(|e| e.dll.clone())
            .collect::<BTreeSet<_>>();
        if dlls.len() > 1 {
            return Err(format!(
                "Ambiguous native export {name} in {}",
                dlls.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    Ok(())
}
fn providers(
    inputs: &Inputs,
    dumpbin: &Path,
    wanted: &BTreeSet<String>,
) -> Result<Vec<Export>, String> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let system = PathBuf::from(env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into())).join(
        if inputs.arch == Arch::Win64 {
            "System32"
        } else {
            "SysWOW64"
        },
    );
    let mut found = Vec::new();
    for dll in PREFERRED {
        let file = system.join(dll);
        if !file.is_file() {
            return Err(format!(
                "Windows import DLL missing for {}: {}",
                inputs.arch.name(),
                file.display()
            ));
        }
        let text = inputs.runner.run(
            "Inspect Windows exports",
            dumpbin,
            &["/nologo".into(), "/exports".into(), path(&file)],
        )?;
        found.extend(
            parse_exports(&text, dll)?
                .into_iter()
                .filter(|e| wanted.contains(&e.name)),
        );
    }
    let remaining = wanted
        .iter()
        .filter(|name| {
            !found
                .iter()
                .any(|e| candidates(name, inputs.arch).contains(&e.name))
        })
        .cloned()
        .collect::<BTreeSet<_>>();
    if remaining.is_empty() {
        return Ok(found);
    }
    let mut files = fs::read_dir(&system)
        .map_err(|e| e.to_string())?
        .map(|entry| entry.map(|e| e.path()).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    files.retain(|file| {
        file.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
            && !PREFERRED.iter().any(|dll| {
                file.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case(dll))
            })
    });
    files.sort();
    let mut hash = Sha256::new();
    hash.update(path(&system));
    for file in std::iter::once(dumpbin).chain(files.iter().map(PathBuf::as_path)) {
        let metadata = file
            .metadata()
            .map_err(|e| format!("Could not inspect {}: {e}", file.display()))?;
        hash.update(path(file));
        hash.update(metadata.len().to_le_bytes());
        hash.update(format!(
            "{:?}",
            metadata.modified().map_err(|e| e.to_string())?
        ));
    }
    let fingerprint = format!("{:x}", hash.finalize());
    let cache_dir = super::symbols::cache_root()?.join("windows-exports");
    mkdir(&cache_dir)?;
    let system_hash = format!("{:x}", Sha256::digest(path(&system).as_bytes()));
    let cache_file = cache_dir.join(format!(
        "{}-{}.json",
        inputs.arch.name(),
        &system_hash[..16]
    ));
    let cached = from_json::<Cache>(&cache_file)
        .ok()
        .filter(|c| c.fingerprint == fingerprint);
    let additional = if let Some(cache) = cached {
        cache.exports
    } else {
        let mut exports = Vec::new();
        for batch in files.chunks(64) {
            let args = [
                vec!["/nologo".into(), "/exports".into()],
                batch.iter().map(|p| path(p)).collect(),
            ]
            .concat();
            let text = inputs
                .runner
                .run("Discover Windows exports", dumpbin, &args)?;
            exports.extend(parse_exports(&text, "")?);
        }
        super::symbols::atomic_json(
            &cache_file,
            &Cache {
                fingerprint,
                exports: exports.clone(),
            },
        )?;
        exports
    };
    found.extend(
        additional
            .into_iter()
            .filter(|e| remaining.contains(&e.name)),
    );
    reject_ambiguous(&mut found, &remaining)?;
    Ok(found)
}
fn provider<'a>(
    exports: &'a [Export],
    names: &BTreeSet<String>,
    order: &[&str],
) -> Option<&'a Export> {
    exports
        .iter()
        .filter(|e| names.contains(&e.name))
        .min_by_key(|e| {
            (
                order.iter().position(|dll| *dll == e.dll).unwrap_or(100),
                &e.dll,
                &e.name,
            )
        })
}
/// Rust frees the values of a thread in FLS callbacks. Windows runs those of the
/// main thread after Delphi stops its memory manager, so an exit procedure runs
/// them first.
const THREAD_DESTRUCTORS: &str = r"var
  DelphiRustFlsCallbacks: array[0..4095] of Pointer;
  DelphiRustNextExit: Pointer;
  DelphiRustExitHooked: Boolean;
function DelphiRustSystemFlsAlloc(Callback: Pointer): DWORD; stdcall; external 'kernel32.dll' name 'FlsAlloc';
function DelphiRustFlsAlloc(Callback: Pointer): DWORD; stdcall;
begin
  Result := DelphiRustSystemFlsAlloc(Callback);
  if Result <= High(DelphiRustFlsCallbacks) then DelphiRustFlsCallbacks[Result] := Callback;
end;
function DelphiRustFlsFree(Index: DWORD): BOOL; stdcall;
begin
  if Index <= High(DelphiRustFlsCallbacks) then DelphiRustFlsCallbacks[Index] := nil;
  Result := FlsFree(Index);
end;
procedure DelphiRustRunThreadDestructors;
type
  TCallback = procedure(Value: Pointer); stdcall;
var
  Index: DWORD;
  Value: Pointer;
begin
  ExitProc := DelphiRustNextExit;
  for Index := 0 to High(DelphiRustFlsCallbacks) do
    if DelphiRustFlsCallbacks[Index] <> nil then
    begin
      Value := FlsGetValue(Index);
      if Value <> nil then
      begin
        FlsSetValue(Index, nil);
        TCallback(DelphiRustFlsCallbacks[Index])(Value);
      end;
    end;
end;
";
pub(super) fn prepare(
    inputs: &Inputs,
    dumpbin: &Path,
    undefined: &BTreeSet<String>,
    direct_map: &Path,
    declarations: &Path,
    bindings: &Path,
) -> Result<(), String> {
    let skip = Regex::new(r"^_*(?:R[NICMX]|ZN[0-9]|DelphiRust|chkstk|fltused)")
        .map_err(|e| e.to_string())?;
    let native=Regex::new(r"^(?:_*(?:Nt|Rtl|CxxFrameHandler|Reg|Create|Open|Close|Delete|Find|Get|Set|Read|Write|Query|Virtual|Heap|Fls|Tls|LoadLibrary|FreeLibrary|Wait|Sleep|Switch|Convert|Move|Remove|Process|BCrypt)|_*(?:floor|ceil|fmod|fma|pow|wcslen|atexit|all(div|rem)))").map_err(|e|e.to_string())?;
    let direct = undefined
        .iter()
        .filter(|s| {
            !s.starts_with("__imp_")
                && !skip.is_match(s)
                // An abort build imports the frame handler directly.
                && (!super::archive::RUNTIME.contains(&s.as_str())
                    || (!inputs.unwind && s.as_str() == "__CxxFrameHandler3"))
        })
        .collect::<Vec<_>>();
    let slots = undefined
        .iter()
        .filter_map(|s| s.strip_prefix("__imp_"))
        .collect::<BTreeSet<_>>();
    let wanted = direct
        .iter()
        .flat_map(|s| candidates(s, inputs.arch))
        .chain(slots.iter().map(|s| (*s).to_owned()))
        .collect();
    let exports = providers(inputs, dumpbin, &wanted)?;
    let (mut maps, mut decls) = (String::new(), String::new());
    let mut index = 0;
    for symbol in direct {
        if let Some(export) = provider(&exports, &candidates(symbol, inputs.arch), DIRECT) {
            let alias = loop {
                index += 1;
                let name = format!("RustNativeImport{index:04}");
                if !undefined.contains(&name) {
                    break name;
                }
            };
            maps.push_str(&format!("{symbol} {alias}\n"));
            decls.push_str(&format!(
                "procedure {alias}; cdecl; external '{}' name '{}';\n",
                export.dll, export.name
            ));
        } else if symbol.starts_with("??")
            || candidates(symbol, inputs.arch)
                .iter()
                .any(|s| native.is_match(s))
        {
            return Err(format!(
                "Native-looking undefined symbol {symbol} has no verified export provider for {}",
                inputs.arch.name()
            ));
        }
    }
    write(direct_map, maps)?;
    write(declarations, decls)?;
    let mut imports = if slots.is_empty() {
        "procedure BindImports;\nbegin\nend;\n".to_owned()
    } else {
        "var\n".to_owned()
    };
    if !slots.is_empty() {
        for api in &slots {
            imports.push_str(&format!("  __imp_{api}: Pointer;\n"));
        }
        let destructors = slots.contains("FlsAlloc");
        if destructors {
            imports.push_str(THREAD_DESTRUCTORS);
        }
        imports.push_str("procedure BindImports;\nvar\n  Module: HMODULE;\nbegin\n");
        for api in slots {
            if destructors && api == "FlsAlloc" {
                imports.push_str("  __imp_FlsAlloc := @DelphiRustFlsAlloc;\n");
                continue;
            }
            if destructors && api == "FlsFree" {
                imports.push_str("  __imp_FlsFree := @DelphiRustFlsFree;\n");
                continue;
            }
            let export = provider(&exports, &BTreeSet::from([api.to_owned()]), PREFERRED)
                .ok_or_else(|| {
                    format!(
                        "Windows import slot absent from actual {} exports: {api}",
                        inputs.arch.name()
                    )
                })?;
            let dll = &export.dll;
            imports.push_str(&format!("  Module := LoadLibraryA('{dll}');\n  if Module = 0 then begin Writeln('Missing module: {dll}'); Flush(Output); ExitProcess(70); end;\n  __imp_{api} := GetProcAddress(Module, '{api}');\n  if __imp_{api} = nil then begin Writeln('Missing import: {dll}!{api}'); Flush(Output); ExitProcess(70); end;\n"));
        }
        if destructors {
            imports.push_str(
                "  if not DelphiRustExitHooked then begin DelphiRustExitHooked := True; \
                 DelphiRustNextExit := ExitProc; ExitProc := @DelphiRustRunThreadDestructors; end;\n",
            );
        }
        imports.push_str("end;\n");
    }
    write(bindings, imports)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_export_forwarders_and_batch_dll_headers() {
        for file in [
            r"C:\Windows\System32\example.dll",
            "C:/Windows/System32/example.dll",
            r"C:\Windows/System32\example.dll",
            r"\\server\share\EXAMPLE.DLL",
            "example.dll",
        ] {
            let text = format!(
                "Dump of file {file}\n  1 0 00001000 Ordinary\n  2 1 Forwarded (forwarded to TARGET.Forwarded)\n"
            );
            let exports = parse_exports(&text, "").unwrap();
            assert_eq!(
                exports,
                vec![
                    Export {
                        dll: "example.dll".into(),
                        name: "Ordinary".into(),
                        forwarder: None
                    },
                    Export {
                        dll: "example.dll".into(),
                        name: "Forwarded".into(),
                        forwarder: Some("TARGET.Forwarded".into())
                    },
                ],
                "input {file}"
            );
        }
        let text = "Dump of file C:\\Windows\\first.dll\n  1 0 00001000 First\nDump of file C:/Windows/second.dll\n  2 0 00001000 Second\n";
        let exports = parse_exports(text, "").unwrap();
        assert_eq!(exports[0].dll, "first.dll");
        assert_eq!(exports[1].dll, "second.dll");
    }
    #[test]
    fn forwarding_is_resolved_but_unrelated_providers_are_rejected() {
        let wanted = BTreeSet::from(["Function".into()]);
        let mut exports = vec![
            Export {
                dll: "wrapper.dll".into(),
                name: "Function".into(),
                forwarder: Some("real.Function".into()),
            },
            Export {
                dll: "real.dll".into(),
                name: "Function".into(),
                forwarder: None,
            },
        ];
        reject_ambiguous(&mut exports, &wanted).unwrap();
        assert_eq!(exports.len(), 1);
        assert_eq!(exports[0].dll, "real.dll");
        exports.push(Export {
            dll: "other.dll".into(),
            name: "Function".into(),
            forwarder: None,
        });
        assert!(
            reject_ambiguous(&mut exports, &wanted)
                .unwrap_err()
                .contains("Ambiguous")
        );
    }
    #[test]
    fn win32_candidates_keep_the_original_decoration() {
        assert_eq!(
            candidates("_Function@4", Arch::Win32),
            BTreeSet::from(["_Function@4".into(), "Function@4".into(), "Function".into()])
        );
    }
}
