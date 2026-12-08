# Catch Rust panics before returning to Delphi

From the kit root:

```console
cargo rust4delphi build examples/panic-unwind --arch win64 --run
```

Use `--arch win32` for Win32. Rust uses its default allocator in this example.
The project configures `panic-unwind = true` so `std::panic::catch_unwind` can catch a panic
inside Rust.

[`src/lib.rs`](src/lib.rs) exports `rust_try_sum`. It allocates a vector, sums
its values, and returns a status plus the result. A request with `fail = 1`
panics; Rust unwinds to the catch, drops the vector and panic payload, and returns
status 1. The panic stays inside Rust.

[`delphi/CaughtPanic.dpr`](delphi/CaughtPanic.dpr) calls the export, translates
status 1 into `ERustPanic`, and calls Rust again after handling that exception.
It prints:

```text
Rust sum: 15
Delphi caught: Rust request failed; the panic was caught inside Rust
Rust call after panic: 15
```

Rust's default panic hook also prints a diagnostic to stderr for the caught panic.
Catching a panic does not undo earlier side effects; recovery belongs to the
Rust API.

Add `--debug-symbols` for a bound PDB. Output is under this crate's `target/rust4delphi/<arch>/` directory.

See [panic setup](../../docs/panic-unwind.md) to apply this to your API.
[Shared allocation](../shared-allocator/) is a separate option.
