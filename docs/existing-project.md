# Add Rust to an existing Delphi application

Build your application's `.dproj` with the kit's driver. `--configuration`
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

Add its path to your Rust crate's `Cargo.toml`:

```toml
[package.metadata.rust4delphi]
delphi-project = "../delphi/MyApp.dproj"
entry-symbol = "rust_add"
configuration = "Release"
```

From the directory containing `my-project`:

```console
cargo rust4delphi build my-project/rust --arch win64 --run
```

Use your exported Rust function name for `entry-symbol`. Omit `configuration` to
use the Delphi project's default. `--arch win32` builds Win32; omit `--run` to
build only.

Build with the kit, not the IDE. The kit has a step that follows the Delphi
link, and `DelphiRustInitialize` stops a program without it.

The finished EXE uses your project's output directory and name. The kit completes
and validates it before your post-build event runs, so signing and deployment
commands receive the finished executable.

Add `--debug-symbols` for a bound PDB beside the EXE. The [allocator setup](use-your-crate.md#use-delphis-memory-manager-for-rust-allocations)
and [panic setup](panic-unwind.md) also apply to existing projects.
