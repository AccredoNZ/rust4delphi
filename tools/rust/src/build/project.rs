use super::process::{Runner, absolute, copy, json, path, read, write};
use super::{Arch, Inputs, Options};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Output {
    pub application: PathBuf,
    pub map: PathBuf,
}
fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn escape(value: &str) -> String {
    let mut escaped = String::new();
    for ch in value.chars() {
        if "%$@();'?*".contains(ch) {
            escaped.push_str(&format!("%{:02X}", ch as u32));
        } else {
            escaped.push(ch);
        }
    }
    escaped
}
fn targets(inputs: &Inputs, options: &Options, build_inputs: &Path) -> String {
    let directory = xml(&escape(&path(&inputs.root)));
    let executable = escape(&path(&inputs.executable));
    let build_inputs = escape(&path(build_inputs));
    let command = xml(&format!(
        "\"{executable}\" complete \"{build_inputs}\" \"$(FinalOutput)\""
    ));
    let defines = if options.allocator {
        "<DCC_Define>$(DCC_Define);DELPHI_RUST_ALLOCATOR</DCC_Define>"
    } else {
        ""
    };
    format!(
        r#"<Project xmlns="http://schemas.microsoft.com/developer/msbuild/2003">
<Target Name="Rust4DelphiInputs" BeforeTargets="__RemoveLatestBackSlashFromPaths;_PasCoreCompile"><PropertyGroup>
<IncludePath>{directory};$(IncludePath)</IncludePath><_ObjectPath>{directory};$(_ObjectPath)</_ObjectPath><DCC_MapFile>3</DCC_MapFile>{defines}
</PropertyGroup></Target>
<Target Name="Rust4DelphiComplete" AfterTargets="_PasCoreCompile"><Exec WorkingDirectory="$(MSBuildProjectDirectory)" Command="{command}"/></Target>
</Project>"#
    )
}
pub(super) fn build(
    inputs: &Inputs,
    options: &Options,
    build_inputs: &Path,
    environment: &BTreeMap<OsString, OsString>,
) -> Result<(), String> {
    let framework = PathBuf::from(env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()))
        .join("Microsoft.NET/Framework/v4.0.30319");
    let host = inputs.root.join("msbuild-host.exe");
    let source = inputs.root.join("msbuild-host.cs");
    let adapter = include_str!("msbuild_host.cs");
    if !host.is_file() || read(&source).ok().as_deref() != Some(adapter) {
        if host.exists() {
            std::fs::remove_file(&host)
                .map_err(|e| format!("Could not replace {}: {e}", host.display()))?;
        }
        write(&source, adapter)?;
        let mut args = vec![
            "/nologo".into(),
            "/target:exe".into(),
            "/platform:x86".into(),
            format!("/out:{}", host.display()),
        ];
        for name in [
            "Microsoft.Build.dll",
            "Microsoft.Build.Framework.dll",
            "Microsoft.Build.Utilities.v4.0.dll",
            "System.Web.Extensions.dll",
        ] {
            args.push(format!("/reference:{}", framework.join(name).display()));
        }
        args.push(path(&source));
        inputs
            .runner
            .run("Compile MSBuild adapter", &framework.join("csc.exe"), &args)?;
    }
    let target_file = inputs.root.join("rust4delphi.targets");
    write(&target_file, targets(inputs, options, build_inputs))?;
    let runner = Runner {
        cwd: options
            .project
            .parent()
            .ok_or("Project has no directory")?
            .to_path_buf(),
        ..inputs.runner.clone()
    };
    runner.run_env(
        "Build Delphi project settings",
        &host,
        &[
            path(&options.project),
            inputs.arch.platform().into(),
            options.configuration.clone(),
            path(&target_file),
            path(&inputs.runner.results.join("delphi-project.json")),
        ],
        environment,
    )?;
    Ok(())
}
fn validate(
    inputs: &Inputs,
    exe: &Path,
    map: &Path,
    anchor: &Path,
    corrupt: bool,
) -> Result<(), String> {
    let mut prefix = Vec::new();
    if corrupt {
        prefix.push("--corrupt-demo".into());
    }
    let args = [
        prefix.clone(),
        vec![path(&inputs.prepared.combined_object), path(exe), path(map)],
    ]
    .concat();
    inputs.tool(
        if corrupt {
            "Rdata reference corruption control"
        } else {
            "Validate PDB bound rdata references"
        },
        if inputs.unwind {
            "validate-unwind-rdata"
        } else {
            "validate-rdata"
        },
        &args,
    )?;
    let mut args = [
        prefix,
        vec![
            path(&inputs.prepared.combined_object),
            path(exe),
            path(map),
            path(anchor),
        ],
    ]
    .concat();
    if !inputs.unwind {
        args.extend([
            path(&inputs.prepared.direct_map),
            path(&inputs.prepared.native_declarations),
        ]);
    }
    inputs.tool(
        if corrupt {
            "Metadata corruption controls"
        } else {
            "Validate PDB bound exception metadata"
        },
        if inputs.unwind {
            "validate-unwind"
        } else {
            "validate-metadata"
        },
        &args,
    )?;
    Ok(())
}
pub(super) fn complete(inputs: &Inputs, application: &Path, replace: bool) -> Result<(), String> {
    let mut exe = absolute(application)?;
    if !exe.is_file() {
        return Err(format!("Delphi output missing: {}", exe.display()));
    }
    let map = exe.with_extension("map");
    let linker_map = exe.with_extension("linker.map");
    let mut anchor = exe.clone();
    if replace && inputs.arch == Arch::Win64 {
        anchor = inputs.root.join("delphi-unmerged.exe");
        copy(&exe, &anchor)?;
    }
    if inputs.arch == Arch::Win64 {
        let merged = inputs.root.join(format!(
            "{}-linked.exe",
            exe.file_stem()
                .ok_or("Application has no name")?
                .to_string_lossy()
        ));
        inputs.tool(
            "Merge exception directory",
            "exe",
            &[
                path(&exe),
                path(&merged),
                inputs.prepared.derived_pdata.to_string(),
            ],
        )?;
        validate(inputs, &merged, &map, &exe, true)?;
        if replace {
            copy(&merged, &exe)?;
        } else {
            exe = merged;
        }
    } else {
        let unmerged = inputs.root.join("delphi-unmerged.exe");
        copy(&exe, &unmerged)?;
        inputs.tool(
            "Apply thread-local template",
            "exe",
            &[path(&unmerged), path(&exe), "0".into()],
        )?;
    }
    super::symbols::publish(inputs, &map, &exe)?;
    if inputs.map2pdb.is_some() && inputs.arch == Arch::Win64 {
        validate(inputs, &exe, &linker_map, &anchor, false)?;
    }
    json(
        &inputs.runner.results.join("application-output.json"),
        &Output {
            application: exe,
            map,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escaping_preserves_msbuild_and_xml_special_characters() {
        assert_eq!(
            xml(&escape("C:\\a & b;$(name)'\\files")),
            "C:\\a &amp; b%3B%24%28name%29%27\\files"
        );
    }
}
