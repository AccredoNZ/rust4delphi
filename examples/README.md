# Examples

Run these commands from the kit root. Use `-Arch win32` or `-Arch win64` to select
the executable architecture. Each command builds and runs the application.

| Example | Demonstrates | Command |
| --- | --- | --- |
| [Starter](starter/) | A Rust function called from Delphi | `pwsh -NoProfile -File .\examples\starter\build.ps1 -Arch win64` |
| [zlib-rs](zlib-rs/) | Compression using a statically linked Rust crate | `pwsh -NoProfile -File .\examples\zlib-rs\build.ps1 -Arch win64` |
| [Shared allocation](shared-allocator/) | Rust allocations through Delphi's memory manager | `pwsh -NoProfile -File .\examples\shared-allocator\build.ps1 -Arch win64` |
| [Caught Rust panics](panic-unwind/) | Handle a panic inside Rust and report it to Delphi | `pwsh -NoProfile -File .\examples\panic-unwind\build.ps1 -Arch win64` |

The compiled Rust tools are built automatically. `-Tool Python` selects the
interpreted versions. Add `-DebugSymbols` for bound PDBs; the kit obtains and
verifies map2pdb automatically. All build output stays under `build/examples/`.
