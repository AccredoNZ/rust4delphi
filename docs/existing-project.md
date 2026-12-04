# Add Rust to an existing Delphi application

Build your application's `.dproj` with the kit's driver. `-Configuration`
selects one of your project configurations; omitting it uses the project's
default. A `.dpr` with a sibling `.dproj` uses that project automatically.

## Add Rust calls

Create a Rust `staticlib` with the exports you want to call, as in the
[first-crate guide](use-your-crate.md). Add the object and runtime includes to
your Delphi host, together with the declarations matching those exports:

```delphi
{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
{$I startup.inc}

function RustAdd(Left, Right: Integer): Integer; cdecl;
  external name {$IFDEF WIN64}'rust_add'{$ELSE}'_rust_add'{$ENDIF};
```

Use `Winapi.Windows` and `System.SysUtils`. Call `DelphiRustInitialize` before
calling Rust and `DelphiRustFinalize` after all Rust calls and worker threads
have finished. The [Delphi caller](use-your-crate.md#delphi-caller) shows the
startup, call and shutdown sequence for `RustAdd(20, 22)`.

For APIs with generated Interoptopus bindings, add the generated unit to your
application. That unit supplies its runtime initialization.

## Build your application

From the kit checkout, with `my-project` beside it:

```powershell
pwsh -NoProfile -File .\build.ps1 -Arch win64 `
  -CrateManifest ..\my-project\rust\Cargo.toml `
  -DelphiProject ..\my-project\delphi\MyApp.dproj `
  -EntrySymbol rust_add -Configuration Release -Run
```

Use the exported Rust function name for `-EntrySymbol` and your project's
configuration name for `-Configuration`. Use `-Arch win32` for Win32. `-Run`
runs the finished application from its output directory; omit it to build only.

The finished EXE uses your project's output directory and name. On Win64 the
kit merges Rust's unwind metadata and validates the image before the project's
post-build command runs, so signing and deployment commands receive the finished
executable. Win32 needs no exception-table merge.

Add `-DebugSymbols` for a bound PDB beside the EXE. The [allocator setup](use-your-crate.md#use-delphis-memory-manager-for-rust-allocations)
and [panic setup](panic-unwind.md) also apply to existing projects.
