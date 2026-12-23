# Link a Rust crate into Delphi

This example builds a Rust function into a Win32 or Win64 Delphi EXE. The exported function can call Rust APIs and dependencies. Delphi calls the C ABI export. The [zlib-rs example](../examples/zlib-rs/) demonstrates both zlib's C API and its direct Rust API.

For a complete project you can run immediately, see the [starter example](../examples/starter/).

Install Rust 1.99.1 or later with the target you need, Delphi and MSVC Build Tools. Win32 uses `i686-pc-windows-msvc`; Win64 uses `x86_64-pc-windows-msvc`. Install the kit with `cargo install rust4delphi --locked`.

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

[package.metadata.rust4delphi]
delphi-project = "../delphi/HelloRust.dpr"
entry-symbol = "rust_add"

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

The staged `startup.inc` provides the initialization helpers. Generated binding units that already manage runtime initialization use their own startup code instead. Initialize the runtime before starting threads that call Rust. Finalize it after those threads and all Rust calls have finished.

## Build and run

From the directory containing `my-project`:

```console
cargo rust4delphi build my-project/rust --arch win64 --run
```

The program prints `42`. Use `--arch win32` for Win32. Omit `--run` to build only.
The command prints the finished EXE path.

For your own API, replace the Rust function and Delphi declaration, and update
`entry-symbol` in `Cargo.toml`. See [project configuration](project-configuration.md)
for optional settings and overrides. For an existing application, point
`delphi-project` at its `.dproj` as shown in the [existing-project guide](existing-project.md).

## Use Delphi's memory manager for Rust allocations

The [shared-allocation example](../examples/shared-allocator/) is a complete runnable project.

Add this module to your Rust library:

```rust
#[cfg(delphi_allocator)]
mod delphi_allocator {
    include!(concat!(env!("RUST4DELPHI_ROOT"), "/src/allocator.rs"));
}
```

Set `delphi-allocator = true` in `[package.metadata.rust4delphi]`. Rust allocations then use Delphi's memory manager. Rust retains ownership of its values and runs their destructors. Sharing the allocator does not make Rust layouts compatible with Delphi types.

For [caught Rust panics](panic-unwind.md), use `--panic-unwind` with a Rust export that catches the panic before returning to Delphi.
