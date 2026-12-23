# Runner coverage

Run ordinary unit and COFF compatibility tests with `cargo test --locked`.
Build both commands with `cargo build --locked --bins` before running the SDK-dependent tests below.

| Previous runner | Rust coverage |
| --- | --- |
| `build-and-test.ps1` | `runtime_proofs_win32`, `runtime_proofs_win64` in `proofs/` |
| `float-link-control.ps1` | Each architecture's abort runtime lane removes its floating-point marker and requires E2065 |
| `test_archive_dependencies.ps1` | `native_build`: recursive archive members, unused-member exclusion, direct/slotted Winsock imports |
| `test_delphi_project.ps1` | `native_build`: Release/Debug, sidecar selection, unchanged inputs, settings, DCUs, output paths, post-build execution and unmerged Win64 negative control |
| `test_project_packages.ps1` | `native_build`: runtime package settings, compiler arguments and post-build execution |
| `test_project_allocator.ps1` | `native_build`: combined allocator/panic fixture and preserved project defines |
| `test_independent_examples.ps1` | `native_build`: independent allocator and panic settings and outputs |
| `test_installed_package.ps1` | `installed_package`: package installation, removed tool sources, external application copies, both commands and eight architecture/example runs |
| `test_map2pdb_download.ps1` | `build::symbols::tests`: release discovery, upgrade, reuse, tamper repair, offline fallback, corruption, missing digest, competing installer and explicit override |
| `test_native_dependency_discovery.ps1`, `test_native_import_aliases.ps1` | `windows_exports.rs`: forwarders, additional providers, slots, cache reuse/invalidation/recovery, missing/ambiguous exports and alias collisions |
| `zlib-rs/build-and-test.ps1` | `zlib_comparison_win32_and_win64`: existing Delphi comparison host and corpus, including streaming checks |
| `check_stack_offsets.py` | Runtime proof compares captured PCs with disassembled call return addresses |
| `check_mixed_stack.py` | `bound_pdb_mixed_stacks_win32_and_win64`: full Rust names, ordered Delphi/Rust frames and mismatched-PDB rejection |
| `repro_delphi_symbols.py` | `delphi_symbol_limit_win32_and_win64`: 158 Delphi cases and six MSVC controls |

The low-level runtime proof retains explicit CRT bindings and codegen settings.
The native-build suite separately exercises automatic archive and DLL discovery.
Fatal panics and deliberate assertion failures run in child processes. Environment
overrides apply to child commands rather than the test process. Successful runtime,
zlib, debugger and symbol proofs remove their generated binaries and objects while
retaining logs, source identities and results under `build/`.

```text
cargo test --lib runtime_proofs_win32 -- --ignored --nocapture
cargo test --lib runtime_proofs_win64 -- --ignored --nocapture
cargo test --lib zlib_comparison_win32_and_win64 -- --ignored --nocapture
cargo test --lib bound_pdb_mixed_stacks_win32_and_win64 -- --ignored --nocapture
cargo test --lib delphi_symbol_limit_win32_and_win64 -- --ignored --nocapture
cargo test --test native_build -- --ignored --nocapture
cargo test --lib linked_metadata_rejects_all_corruption_controls -- --ignored --nocapture
cargo test --lib extraction_provenance_and_overwrite_rejection -- --ignored --nocapture
cargo test --test installed_package -- --ignored --nocapture
```

These commands require RAD Studio 37, MSVC 2019 and Rust 1.99.1 or later with the Windows targets.
The debugger checks additionally require the Windows SDK's x86/x64 CDB.
The linked-image and extraction controls use the preceding native-build outputs.
The isolated export fixture is launched by its ordinary unit test.
