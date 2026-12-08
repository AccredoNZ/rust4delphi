# Use Delphi's memory manager for Rust allocations

From the kit root:

```console
cargo rust4delphi build examples/shared-allocator --arch win64 --run
```

Use `--arch win32` for Win32. The Rust library allocates a `Vec`, sums its values,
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

The project configures `delphi-allocator = true`. Rust allocations then use Delphi's memory
manager. Rust retains ownership of its values and runs their destructors.
The [Delphi caller](delphi/SharedAllocator.dpr) calls `RustSum` and displays the
allocation/free counts. This example uses the default `panic=abort` setting.

Add `--debug-symbols` for a bound PDB. Output is under this crate's `target/rust4delphi/<arch>/` directory.

See [allocator setup](../../docs/use-your-crate.md#use-delphis-memory-manager-for-rust-allocations)
to apply this to your crate. [Caught panics](../panic-unwind/) are a separate option.
