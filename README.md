# rust4delphi

Use Rust crates from Win32 and Win64 Delphi, including their native Rust APIs and C APIs, with the Rust code and its dependencies statically linked into your executable. There is no Rust DLL to ship.

The kit also supports shared allocation through Delphi's memory manager and catching Rust panics inside Rust before returning an error to Delphi.

Use [interoptopus-delphi](https://github.com/AccredoNZ/interoptopus-delphi) to generate Delphi bindings for your Rust API. rust4delphi handles static linking and runtime support.

## Install and build

```console
cargo install rust4delphi --locked
```

Add the stable settings to your Rust crate's `Cargo.toml`:

```toml
[package.metadata.rust4delphi]
delphi-project = "../delphi/MyApp.dproj"
entry-symbol = "rust_add"
```

From that crate's directory:

```console
cargo rust4delphi build --arch win64 --run
```

Use `--arch win32` for Win32. `rust4delphi build` accepts the same arguments.
The kit is installed with the commands; no kit checkout, PowerShell or Python is
required. Builds require Rust 1.99.1 or later with the selected Windows target, Delphi and
MSVC Build Tools. See [project configuration](docs/project-configuration.md) for
settings and overrides.

## Run an example

Run these from the repository root. Each example is already configured.

[Starter: call Rust from Delphi](examples/starter/)

```console
cargo rust4delphi build examples/starter --arch win64 --run
```

[zlib-rs compression](examples/zlib-rs/)

```console
cargo rust4delphi build examples/zlib-rs --arch win64 --run
```

[Shared allocation](examples/shared-allocator/)

```console
cargo rust4delphi build examples/shared-allocator --arch win64 --run
```

[Caught Rust panics](examples/panic-unwind/)

```console
cargo rust4delphi build examples/panic-unwind --arch win64 --run
```

[SSH and SFTP with puressh](examples/puressh/) (the demo needs an SSH server)

```console
cargo rust4delphi build examples/puressh --arch win64
```

Use `--arch win32` for Win32. Add `--debug-symbols` for a bound PDB.

## Link your own crate

The [first-crate guide](docs/use-your-crate.md) shows how to add a Rust library to your Delphi application. [interoptopus-delphi](https://github.com/AccredoNZ/interoptopus-delphi) can generate the Delphi bindings for your API.

For an existing application, set `delphi-project` to its `.dproj` to preserve its configuration,
compiler settings, paths, packages and build events. The [existing-project guide](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/existing-project.md)
shows how to add Rust calls and build your application.

The [zlib-rs example](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/zlib-rs/) calls both zlib-rs's C API and its direct Rust API through a Rust wrapper.

Add `--debug-symbols` for a PDB with full Rust function names in debugger stack traces. See [symbol support](docs/technical.md#symbols-and-stack-traces).

## Shared allocation

Rust uses its own allocator by default. Set `delphi-allocator = true` in project configuration with the
[allocator adapter](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/use-your-crate.md#use-delphis-memory-manager-for-rust-allocations)
to allocate Rust values through Delphi's memory manager. The
[shared-allocation example](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/shared-allocator/) shows the setup.

## Caught Rust panics

The default panic mode is `abort`. Set `panic-unwind = true` in project configuration for a Rust export that
catches the panic before returning to Delphi. The [panic guide](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/panic-unwind.md)
and [caught-panic example](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/panic-unwind/) show how to return a status and
raise a Delphi exception after the call. A Rust panic must not unwind through a
Delphi frame. Shared allocation can be enabled separately.

## Repository layout

| Path | Contents |
| --- | --- |
| [`src/`](https://github.com/AccredoNZ/rust4delphi/tree/main/src/) | Delphi runtime and Rust allocator adapter |
| [`tools/rust/`](https://github.com/AccredoNZ/rust4delphi/tree/main/tools/rust/) | Primary compiled build tools and installed command |
| [`examples/`](https://github.com/AccredoNZ/rust4delphi/tree/main/examples/) | Starter, zlib-rs, shared allocation, and caught-panic applications |
| [`tests/`](https://github.com/AccredoNZ/rust4delphi/tree/main/tests/) | Win32/Win64 integration and unwind proofs |
| [`docs/technical.md`](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/technical.md) | Build flags, validation, and proof details |
| [`docs/use-your-crate.md`](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/use-your-crate.md) | Worked crate-to-Delphi build |
| [`docs/panic-unwind.md`](https://github.com/AccredoNZ/rust4delphi/blob/main/docs/panic-unwind.md) | Application setup for caught Rust panics |

**Disclosure:** This project was developed with substantial AI assistance. AI-assisted contributions are accepted, but adherence to [Rust's LLM usage policy](https://forge.rust-lang.org/policies/llm-usage.html) is expected. Contributors must disclose AI use, understand and take responsibility for their changes, and communicate with maintainers in their own words.

Licensed under either [MIT](https://github.com/AccredoNZ/rust4delphi/blob/main/LICENSE-MIT) or [Apache 2.0](https://github.com/AccredoNZ/rust4delphi/blob/main/LICENSE-APACHE), at your option.
