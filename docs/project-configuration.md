# Project configuration

Put settings that stay with your Rust/Delphi application in its `Cargo.toml`:

```toml
[package.metadata.rust4delphi]
delphi-project = "../delphi/MyApp.dproj"
entry-symbol = "rust_add"
```

Paths here are relative to this `Cargo.toml`, regardless of where you run the
command. `entry-symbol` names an exported function in the Rust library.

From the Rust crate directory:

```console
cargo rust4delphi build --arch win64 --run
```

Or select that directory from elsewhere:

```console
cargo rust4delphi build path/to/rust-crate --arch win32 --run
```

`rust4delphi build` accepts the same arguments. Omit `--run` to build only.

## Settings

| Setting | Use |
| --- | --- |
| `delphi-project` | Delphi `.dproj` or `.dpr` path. Can be omitted when one project exists beside the manifest or in `delphi/`. |
| `entry-symbol` | An exported Rust function in your library. |
| `configuration` | Delphi configuration, such as `Release`. Omit to use the `.dproj` default. |
| `delphi-allocator` | Set `true` after adding the [allocator adapter](use-your-crate.md#use-delphis-memory-manager-for-rust-allocations). |
| `panic-unwind` | Set `true` for an API that [catches Rust panics](panic-unwind.md). |
| `debug-symbols` | Set `true` to generate bound PDBs by default. |

The boolean settings default to `false`. Existing `.dproj` settings, paths,
packages and build events are preserved. A `.dpr` with a sibling `.dproj` uses
that project. Multiple distinct Delphi projects require `delphi-project`.

The Rust manifest is found from the current directory or its parents. An explicit
project argument can name a directory or a `Cargo.toml` file. A virtual workspace
requires selecting a member crate.

The library name comes from Cargo. Generated files go under Cargo's target
directory in `rust4delphi/win32/` or `rust4delphi/win64/`; `CARGO_TARGET_DIR` and
Cargo's target-directory configuration are respected. The command prints the
finished EXE path. For a `.dproj`, the EXE stays in its configured output directory.

## Overrides

Command-line settings override the project configuration. Existing explicit
options, including `--crate-manifest`, `--delphi-project`, `--entry-symbol` and
`--build-root`, remain available.

`--delphi-allocator` and `--panic-unwind` enable their respective modes;
`--no-delphi-allocator` and `--no-panic-unwind` disable configured modes.
`--debug-symbols` and `--no-debug-symbols` similarly override PDB generation.

Use `cargo rust4delphi build --help` for all options.
