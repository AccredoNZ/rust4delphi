# Object preparation and validation tools

`rust4delphi build` and `cargo rust4delphi build` supply the arguments for these
operations automatically. Use `rust4delphi --help` for individual command arguments.

| Operation | Command |
| --- | --- |
| Combine COFF objects | `rust4delphi combine` |
| Prepare thread-local values for the Delphi link | `rust4delphi tls` |
| Prepare Win64 unwind metadata | `rust4delphi object` |
| Merge the Win64 exception directory and complete TLS | `rust4delphi exe` |
| Extract CRT type-info support | `rust4delphi extract-typeinfo` |
| Merge Win32 xdata | `rust4delphi merge-xdata` |
| Validate Win32 xdata | `rust4delphi validate-xdata` |
| Validate imported bindings | `rust4delphi validate-bindings` |
| Validate rdata references | `rust4delphi validate-rdata` |
| Validate exception metadata | `rust4delphi validate-metadata` |
| Validate unwind rdata references | `rust4delphi validate-unwind-rdata` |
| Validate panic-unwind metadata | `rust4delphi validate-unwind` |

`combine --symbols report.json` records original names and linker aliases. Only
names exceeding Delphi's 255-byte limit receive aliases. LLVM supplies the
standard-demangled display names used in MAP and PDB files.

`combine` also repairs what `dcc32` and `dcc64` cannot link:

- `dcc` takes the last symbol table entry for a name. `combine` renames an
  undefined entry that follows the definition.
- `dcc` gives a C common symbol no storage. `combine` adds a `.bss` section.
- `dcc` keeps the `.pdata` of every COMDAT copy. `combine` keeps the last one.

Metadata validators support `--corrupt-demo`. `--require-data-relocation` requires
a writable-data reference in a panic-unwind fixture. Validation checks COFF
relocations against independently located image sections.

## Tests

`cargo test` runs COFF compatibility, malformed-input, symbol, binding, masked-search
and download/cache regressions. The compressed COFF fixture covers 78 cases.

On a machine with RAD Studio 37, MSVC Build Tools and both Rust Windows targets,
run `cargo test --test native_build -- --ignored --nocapture`. It checks both
command forms and Win32/Win64 applications while blocking PowerShell executables.
The project checks cover configuration, imported settings, output and search paths,
packages, build events, allocator setup and Win64 completion before post-build events.

The [runner coverage table](../tests/PORTING.md) lists the runtime, zlib,
debugger, symbol-limit and installed-package checks.
