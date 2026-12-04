# Catch Rust panics before returning to Delphi

For a complete runnable application, use the [caught-panic example](../examples/panic-unwind/).

Start with the project in [Link a Rust crate into Delphi](use-your-crate.md). Add a Rust export that catches the panic and returns a status:

```rust
#[unsafe(no_mangle)]
pub extern "C" fn rust_try(input: i32) -> i32 {
    match std::panic::catch_unwind(|| {
        if input < 0 { panic!("negative input") }
        input
    }) {
        Ok(result) => result,
        Err(payload) => { drop(payload); -999 }
    }
}
```

Add the matching declaration to Delphi:

```pascal
function RustTry(Input: Integer): Integer; cdecl;
  external name {$IFDEF WIN64}'rust_try'{$ELSE}'_rust_try'{$ENDIF};
```

After `DelphiRustInitialize`, call `RustTry(-1)`. It returns `-999`; Delphi may raise its own exception after the call returns. Choose a status that cannot be confused with a successful result in your API. For APIs returning error text, see the [UTF-8 diagnostic protocol](technical.md#opt-in-panic-unwinding).

Build with the same command as before, adding `-PanicUnwind`:

```powershell
pwsh -NoProfile -File .\build.ps1 -Arch win64 -CrateManifest ..\my-project\rust\Cargo.toml -DelphiProject ..\my-project\delphi\HelloRust.dpr -EntrySymbol rust_add -PanicUnwind -Run -Tool Rust
```

Use `-Arch win32` for Win32. The compiled Rust tools are the default;
`-Tool Python` selects the interpreted tools.

The Win64 application is `delphi/build/win64/HelloRust-linked.exe`; Win32 uses
`delphi/build/win32/HelloRust.exe`. Rust uses its default allocator unless you
also enable [shared allocation](use-your-crate.md#use-delphis-memory-manager-for-rust-allocations).

Catch panics inside Rust. Do not allow a panic to unwind through a Delphi frame. Catching a panic does not undo changes made before it, and a panic while dropping the caught payload remains fatal. Rust's default panic hook can still print diagnostics even when the panic is caught.
