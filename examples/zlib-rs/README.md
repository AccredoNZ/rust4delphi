# zlib-rs from Delphi

Build and run the small compression demo from the kit root:

```console
cargo rust4delphi build examples/zlib-rs --arch win64 --run
```

Use `--arch win32` for Win32. The application compresses a Delphi byte array,
decompresses it, checks the restored text, and prints:

```text
Hello from Delphi and zlib-rs
Compressed 29 bytes into 37 bytes
Restored 29 bytes
```

The complete caller is [`delphi/ZlibDemo.dpr`](delphi/ZlibDemo.dpr):

```pascal
Source := TEncoding.UTF8.GetBytes('Hello from Delphi and zlib-rs');
if RustZlibCompress(Source, rzfZlib, 6, Compressed) <> 0 then
  raise Exception.Create('Rust compression failed');
if RustZlibDecompress(Compressed, rzfZlib, Restored) <> 0 then
  raise Exception.Create('Rust decompression failed');
Writeln(TEncoding.UTF8.GetString(Restored));
```

`Source`, `Compressed` and `Restored` are `TBytes`. [`RustZlib.pas`](delphi/RustZlib.pas)
provides these calls and Delphi stream classes. The wrapper in [`src/lib.rs`](src/lib.rs)
calls zlib-rs's native Rust API. The same static library also exports the
zlib-compatible C ABI from `libz-rs-sys` with the `rszng_` prefix; the Delphi unit
declares that interface too.

Add `--debug-symbols` for a bound PDB. Output is under this crate's `target/rust4delphi/<arch>/` directory.

The [comparison suite](../../tests/zlib-rs/) exercises the C API, native Rust API,
Delphi zlib, streams and damaged-input handling. See the
[first-crate guide](../../docs/use-your-crate.md) to link another Rust crate.
