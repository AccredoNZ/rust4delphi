# Call Rust from Delphi

Build and run from the kit root:

```console
cargo rust4delphi build examples/starter --arch win64 --run
```

Use `--arch win32` for a Win32 executable. Both print:

```text
20 + 22 = 42
```

[`src/lib.rs`](src/lib.rs) exports `rust_add`. [`delphi/HelloRust.dpr`](delphi/HelloRust.dpr)
initializes the kit runtime, calls that function, and finalizes the runtime.
The Rust library is statically linked into the EXE. Edit these two files to try
your own function.

Add `--debug-symbols` for a bound PDB. Output is under this crate's `target/rust4delphi/<arch>/` directory.

See [linking your own crate](../../docs/use-your-crate.md) for the Cargo, Delphi
and allocator setup. Separate examples show [shared allocation](../shared-allocator/)
and [caught Rust panics](../panic-unwind/).
