# Call Rust from Delphi

Build and run from the kit root:

```powershell
pwsh -NoProfile -File .\examples\starter\build.ps1 -Arch win64
```

Use `-Arch win32` for a Win32 executable. Both print:

```text
20 + 22 = 42
```

[`src/lib.rs`](src/lib.rs) exports `rust_add`. [`delphi/HelloRust.dpr`](delphi/HelloRust.dpr)
initializes the kit runtime, calls that function, and finalizes the runtime.
The Rust library is statically linked into the EXE. Edit these two files to try
your own function.

The command uses the kit's root build driver and compiles its Rust tools
automatically. Add `-Tool Python` for the interpreted tools, or `-DebugSymbols`
for a bound PDB. `-Studio`, `-MsvcTools`, `-Python` and `-Cargo` override installed
tool paths. Output is under `build/examples/starter/<arch>/`.

See [linking your own crate](../../docs/use-your-crate.md) for the Cargo, Delphi
and allocator setup. Separate examples show [shared allocation](../shared-allocator/)
and [caught Rust panics](../panic-unwind/).
