# zlib comparison and regression checks

From the kit root:

```powershell
pwsh -NoProfile -File .\tests\zlib-rs\build-and-test.ps1 -Arch win64 -Tool Rust
```

Use `-Arch win32` for Win32, or `-Tool Python` for the interpreted preparation
and validation tools. The suite compares the native Rust API, zlib C API and
Delphi zlib for round trips, formats, compression levels, streams and damaged
inputs. Success ends with `RustZlibTest PASS`.

The small runnable [application example](../../examples/zlib-rs/) uses the same
Rust crate and Delphi wrapper. Comparison output stays under `build/zlib-<arch>`.
