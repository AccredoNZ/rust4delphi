# zlib comparison and regression checks

From the kit root:

```console
cargo build --locked --bins
cargo test --lib zlib_comparison_win32_and_win64 -- --ignored --nocapture
```

The suite runs on Win32 and Win64 and compares the native Rust API, zlib C API and
Delphi zlib for round trips, formats, compression levels, streams and damaged
inputs. Success ends with `RustZlibTest PASS`.

The small runnable [application example](../../examples/zlib-rs/) uses the same
Rust crate and Delphi wrapper. Comparison output stays under `build/zlib-comparison/<arch>`.
