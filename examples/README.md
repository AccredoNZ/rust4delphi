# Examples

Run these from the repository root. Each example is already configured.

[Starter: call Rust from Delphi](starter/)

```console
cargo rust4delphi build examples/starter --arch win64 --run
```

[zlib-rs compression](zlib-rs/)

```console
cargo rust4delphi build examples/zlib-rs --arch win64 --run
```

[Shared allocation](shared-allocator/)

```console
cargo rust4delphi build examples/shared-allocator --arch win64 --run
```

[Caught Rust panics](panic-unwind/)

```console
cargo rust4delphi build examples/panic-unwind --arch win64 --run
```

Use `--arch win32` for Win32. Add `--debug-symbols` for a bound PDB.
