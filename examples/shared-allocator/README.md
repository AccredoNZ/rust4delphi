# Use Delphi's memory manager for Rust allocations

From the kit root:

```powershell
pwsh -NoProfile -File .\examples\shared-allocator\build.ps1 -Arch win64
```

Use `-Arch win32` for Win32. The Rust library allocates a `Vec`, sums its values,
and releases it. The application prints:

```text
Rust sum: 15
Rust allocations through Delphi: 1; freed: 1
```

[`src/lib.rs`](src/lib.rs) includes the kit's allocator adapter:

```rust
#[cfg(delphi_allocator)]
mod delphi_allocator {
    include!(concat!(env!("RUST4DELPHI_ROOT"), "/src/allocator.rs"));
}
```

The build enables `-DelphiAllocator`. Rust allocations then use Delphi's memory
manager. Rust retains ownership of its values and runs their destructors.
The [Delphi caller](delphi/SharedAllocator.dpr) calls `RustSum` and displays the
allocation/free counts. This example uses the default `panic=abort` setting.

Add `-Tool Python` for the interpreted tools or `-DebugSymbols` for a bound PDB.
`-Studio`, `-MsvcTools`, `-Python` and `-Cargo` override tool paths. Output is under
`build/examples/shared-allocator/<arch>/`.

See [allocator setup](../../docs/use-your-crate.md#use-delphis-memory-manager-for-rust-allocations)
to apply this to your crate. [Caught panics](../panic-unwind/) are a separate option.
