# rust4delphi

Use Rust crates from Win32 and Win64 Delphi, including their native Rust APIs and C APIs, with the Rust code and its dependencies statically linked into your executable. There is no Rust DLL to ship.

The kit prepares Rust's COFF object for Delphi's linker, generates the Delphi `runtime.inc` from common bindings and verified imports needed by the object, and merges Win64 unwind metadata after the Delphi link. It also supports Delphi's memory manager as Rust's global allocator and catching a Rust panic inside Rust before returning an error to Delphi.

Use [interoptopus-delphi](https://github.com/AccredoNZ/interoptopus-delphi) to generate Delphi bindings for your Rust API. rust4delphi handles static linking and runtime support.

## Install and build

```powershell
cargo install rust4delphi --locked
rust4delphi build -Arch win64 -CrateManifest .\rust\Cargo.toml -DelphiProject .\delphi\MyApp.dproj -EntrySymbol rust_add -Run
```

The install command supplies the complete kit: the compiled tools, build scripts, Delphi runtime and allocator adapter. No kit checkout is needed. Use `-Arch win32` for Win32; `rust4delphi build -?` lists the build options. Rust 1.97, the selected Rust Windows target, Delphi, PowerShell 7 and MSVC Build Tools are prerequisites.

## Run an example

From a checkout of this repository:

| Example | Command |
| --- | --- |
| [Starter: call Rust from Delphi](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/starter/) | `pwsh -NoProfile -File .\examples\starter\build.ps1 -Arch win64` |
| [zlib-rs compression](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/zlib-rs/) | `pwsh -NoProfile -File .\examples\zlib-rs\build.ps1 -Arch win64` |
| [Shared allocation](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/shared-allocator/) | `pwsh -NoProfile -File .\examples\shared-allocator\build.ps1 -Arch win64` |
| [Caught Rust panics](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/panic-unwind/) | `pwsh -NoProfile -File .\examples\panic-unwind\build.ps1 -Arch win64` |

Use `-Arch win32` for a Win32 application. The scripts build and reuse the
compiled Rust tools automatically; `-Tool Python` selects
the interpreted tools and requires Python 3. Tool paths can be overridden with
`-Studio`, `-MsvcTools`, `-Python` and `-Cargo`.

## Link your own crate

The [first-crate guide](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/use-your-crate.md) gives a small Rust `staticlib`, a Delphi caller, and one build command for Win32 or Win64. It shows the C ABI at the Delphi boundary, the Rust and Delphi build settings, object preparation, and the Win64 post-link merge. Replace its Rust function and matching Delphi declaration with your own API. [interoptopus-delphi](https://github.com/AccredoNZ/interoptopus-delphi) can generate the Delphi declarations for a larger API.

For an existing application, pass its `.dproj` to preserve its configuration,
compiler settings, paths, packages and build events. The [existing-project guide](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/existing-project.md)
shows how to add Rust calls and build your application.

The [zlib-rs example](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/zlib-rs/) calls both zlib-rs's C API and its direct Rust API through a Rust wrapper.

The tested Delphi 37 compilers have a [255-byte COFF symbol-name limit](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/delphi-symbol-rejection.md). Rust's internal symbols can exceed it even when the exported API names are short.

Add `-DebugSymbols` to the application build command for a bound PDB with full Rust names. The kit discovers the latest map2pdb release from AccredoNZ/map2pdb, verifies its published SHA-256, and caches it automatically. No manual build or installation is needed. See [symbols and stack traces](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/technical.md#symbols-and-stack-traces).

## Shared allocation

Rust uses its own allocator by default. Use `-DelphiAllocator` with the
[allocator adapter](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/use-your-crate.md#use-delphis-memory-manager-for-rust-allocations)
to allocate Rust values through Delphi's memory manager. The
[shared-allocation example](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/shared-allocator/) shows the setup.

## Caught Rust panics

The default panic mode is `abort`. Use `-PanicUnwind` with a Rust export that
catches the panic before returning to Delphi. The [panic guide](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/panic-unwind.md)
and [caught-panic example](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/panic-unwind/) show how to return a status and
raise a Delphi exception after the call. A Rust panic must not unwind through a
Delphi frame. Shared allocation can be enabled separately.

## Repository layout

| Path | Contents |
| --- | --- |
| [`build.ps1`](https://github.com/AccredoNZ/rust4delphi/blob/main/build.ps1) | Build a Rust crate into a Delphi application |
| [`src/`](https://github.com/AccredoNZ/rust4delphi/tree/main/src/) | Kit module, Delphi runtime, and Rust allocator adapter |
| [`tools/rust/`](https://github.com/AccredoNZ/rust4delphi/tree/main/tools/rust/) | Primary compiled build tools and installed command |
| [`tools/python/`](https://github.com/AccredoNZ/rust4delphi/tree/main/tools/python/) | Interpreted preparation tools and independent validators |
| [`examples/`](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/) | Starter, zlib-rs, shared allocation, and caught-panic applications |
| [`tests/`](https://github.com/AccredoNZ/rust4delphi/tree/main/tests/) | Win32/Win64 integration and unwind proofs |
| [`docs/technical.md`](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/technical.md) | Build flags, validation, and proof details |
| [`docs/use-your-crate.md`](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/use-your-crate.md) | Worked crate-to-Delphi build |
| [`docs/panic-unwind.md`](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/panic-unwind.md) | Application setup for caught Rust panics |

## Rust and Python tools

Builds use the faster Rust tools by default. Python alternatives support object preparation on other platforms; select them with `-Tool Python`.

**Disclosure:** This project was developed with substantial AI assistance. AI-assisted contributions are accepted, but adherence to [Rust's LLM usage policy](https://forge.rust-lang.org/policies/llm-usage.html) is expected. Contributors must disclose AI use, understand and take responsibility for their changes, and communicate with maintainers in their own words.

Licensed under either [MIT](https://github.com/AccredoNZ/rust4delphi/blob/main/LICENSE-MIT) or [Apache 2.0](https://github.com/AccredoNZ/rust4delphi/blob/main/LICENSE-APACHE), at your option.
