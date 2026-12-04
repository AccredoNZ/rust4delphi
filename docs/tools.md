# Object preparation and validation tools

The Rust and Python implementations support the same build operations. Rust is the default. Select Python with `-Tool Python`.

| Operation | Rust command | Python command |
| --- | --- | --- |
| Combine COFF objects | `rust4delphi combine` | `prepare_rust.py combine` |
| Prepare Win64 unwind metadata | `rust4delphi object` | `prepare_rust.py object` |
| Merge the Win64 exception directory | `rust4delphi exe` | `prepare_rust.py exe` |
| Extract CRT type-info support | `rust4delphi extract-typeinfo` | `extract_typeinfo.py` |
| Merge Win32 xdata | `rust4delphi merge-xdata` | `merge_xdata.py` |
| Validate Win32 xdata | `rust4delphi validate-xdata` | `check_xdata_merge.py` |
| Validate imported bindings | `rust4delphi validate-bindings` | `validate_bindings.py` |
| Validate rdata references | `rust4delphi validate-rdata` | `check_distinct_rdata_refs.py` |
| Validate exception metadata | `rust4delphi validate-metadata` | `independent_validate.py` |
| Validate unwind rdata references | `rust4delphi validate-unwind-rdata` | `check_unwind_rdata_refs.py` |
| Validate panic-unwind metadata | `rust4delphi validate-unwind` | `independent_validate_unwind.py` |

Python scripts are under `tools/python/` and run with Python 3. Use `rust4delphi --help` for Rust command arguments. The application build driver supplies these arguments automatically.

The combiners preserve COFF symbols and relocations, resolve supported weak externals, and reject malformed or ambiguous objects. Output bytes and record counts match between implementations. Rust reports concise errors; Python reports tracebacks.

`combine --symbols report.json` records original names and linker aliases. Names exceeding Delphi's 255-byte limit receive aliases; LLVM supplies standard-demangled display names. JSON formatting and absolute-path spelling can differ between implementations.

## Differential checks

Build the Rust executable with `cargo build --release` from the repository root.

- `tests/check_rust_tool_parity.py` compares COFF/PE output and malformed-input rejection, including the COFF compatibility suite.
- `tests/check_rust_validators.py` compares valid images, missing bindings and corrupted exception metadata, handler thunks and rdata references.
- `tests/check_rust_unwind_tools.py` compares CRT extraction and Win32 xdata merging, including overwrite and corruption rejection.
- `tests/check_rust_unwind_validators.py` compares panic-unwind images and corrupted pdata, xdata, data relocations, initialized-data size, handlers and rdata references.

Metadata validators support `--corrupt-demo`. `--require-data-relocation` requires a writable-data reference in the panic-unwind fixture. The validators check COFF relocations against independently located image sections.

## Benchmarks

`tests/benchmark_rust_tool.py` measures object preparation and `tests/benchmark_rust_validators.py` measures validation. Both alternate implementations, include process startup and file I/O, and compare results between runs.
