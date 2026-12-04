# Catch Rust panics before returning to Delphi

From the kit root:

```powershell
pwsh -NoProfile -File .\examples\panic-unwind\build.ps1 -Arch win64
```

Use `-Arch win32` for Win32. Rust uses its default allocator in this example.
The build enables `-PanicUnwind` so `std::panic::catch_unwind` can catch a panic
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

Add `-Tool Python` for the interpreted tools or `-DebugSymbols` for a bound PDB.
`-Studio`, `-MsvcTools`, `-Python` and `-Cargo` override tool paths. Output is under
`build/examples/panic-unwind/<arch>/`.

See [panic setup](../../docs/panic-unwind.md) to apply this to your API.
[Shared allocation](../shared-allocator/) is a separate option.
