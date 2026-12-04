# Link a Rust crate into Delphi

This example builds a Rust function into a Win32 or Win64 Delphi EXE. The exported function can call Rust APIs and dependencies. Delphi calls the C ABI export. The [zlib-rs example](../examples/zlib-rs/) demonstrates both zlib's C API and its direct Rust API.

For a complete project you can run immediately, see the [starter example](../examples/starter/).

Install Rust 1.97.0 with the target you need, Delphi, PowerShell 7, and MSVC Build Tools. Win32 uses `i686-pc-windows-msvc`; Win64 uses `x86_64-pc-windows-msvc`. The Python tool path requires Python 3. The compiled Rust tool path builds its tools automatically.

Create these files in your project:

```text
my-project/
  rust/Cargo.toml
  rust/src/lib.rs
  delphi/HelloRust.dpr
```

## Rust library

`rust/Cargo.toml`:

```toml
[package]
name = "hello_rust"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["staticlib"]

[lints.rust]
unexpected_cfgs = { level = "warn", check-cfg = ["cfg(delphi_allocator)"] }
```

`rust/src/lib.rs`:

```rust
#[unsafe(no_mangle)]
pub extern "C" fn rust_add(left: i32, right: i32) -> i32 {
    left + right
}
```

Keep Rust-owned `String`, `Vec`, and other Rust layouts behind handles or copy data into caller-owned buffers. [interoptopus-delphi](https://github.com/AccredoNZ/interoptopus-delphi) can generate Delphi declarations for larger APIs.

## Delphi caller

`delphi/HelloRust.dpr`:

```pascal
program HelloRust;
{$APPTYPE CONSOLE}

uses Winapi.Windows, System.SysUtils;

{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
{$I startup.inc}

function RustAdd(Left, Right: Integer): Integer; cdecl;
  external name {$IFDEF WIN64}'rust_add'{$ELSE}'_rust_add'{$ENDIF};

begin
  DelphiRustInitialize;
  try
    Writeln(RustAdd(20, 22));
  finally
    DelphiRustFinalize;
  end;
end.
```

The staged `startup.inc` provides the initialization helpers. Generated binding units that already manage runtime initialization use their own startup code instead. Initialize the runtime before starting threads that call Rust. Finalize it after those threads and all Rust calls have finished. The generated `runtime.inc` contains the common runtime bindings and any additional verified native imports found in your crate. It also retains the Win64 unwind table for the post-link merge.

## Build and run

From the kit checkout, with `my-project` beside it, build and run in one command:

```powershell
pwsh -NoProfile -File .\build.ps1 -Arch win64 -CrateManifest ..\my-project\rust\Cargo.toml -DelphiProject ..\my-project\delphi\HelloRust.dpr -EntrySymbol rust_add -Run -Tool Rust
```

The program prints `42`. Use `-Arch win32` for Win32. `-Run` runs the finished application; omit it to build only. The compiled Rust tools are the default. Use `-Tool Python` for the interpreted tools. Use the Win64 `-linked.exe` as your application.

The build writes a readable `.map` and a `.symbols.json` beside the application for stack-symbol lookup. Its `.linker.map` retains the names used during linking and validation.

`-Studio`, `-MsvcTools`, and `-Python` select installed tool paths. Defaults match Delphi 37.0, MSVC 14.29 under Visual Studio 2019 Build Tools, and `C:/Python314/python.exe`. `-BuildRoot` selects the output directory. The script derives the library name from Cargo metadata; `-LibraryName` overrides it.

For an existing `.dproj`, follow the [project integration guide](existing-project.md) to retain its settings and build events. A `.dpr` with a sibling `.dproj` uses that project automatically.

For your crate, replace the Rust function and Delphi declaration, then pass your manifest, Delphi project, and exported entry symbol. The build script supplies the tested compiler flags and generates the runtime imports. The [technical details](technical.md) describe the lower-level helpers for build systems that already control the Cargo and Delphi steps.

The driver follows unresolved symbols to select additional members from the Rust
staticlib. It also reads Cargo's native-library search paths and static-library
names to find dependencies left outside that archive. Windows DLL imports are
resolved against installed exports and included in the generated runtime bindings.
You do not need to list archive members or maintain a DLL-provider list.

## Use Delphi's memory manager for Rust allocations

The [shared-allocation example](../examples/shared-allocator/) is a complete runnable project.

Add this module to your Rust library:

```rust
#[cfg(delphi_allocator)]
mod delphi_allocator {
    include!(concat!(env!("RUST4DELPHI_ROOT"), "/src/allocator.rs"));
}
```

Build with `-DelphiAllocator`. The script supplies the include root and sets the Rust and Delphi configuration flags together. Ordinary Cargo checks and tests leave this adapter disabled. Rust `Vec`, `String`, and `Box` allocations then use Delphi's memory manager through the supplied aligned allocator adapter. Rust still owns those values and runs their destructors. Sharing the allocator does not make their internal layouts compatible with Delphi types.

For [caught Rust panics](panic-unwind.md), use `-PanicUnwind` with a Rust export that catches the panic before returning to Delphi.
