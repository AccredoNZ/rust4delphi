# Bound-PDB mixed stack proof

The proof builds a statically linked Delphi executable with a Rust callback path,
binds a PDB using map2pdb, and captures a live stack in the matching native CDB.
It runs on Win32 and Win64 with either the Python or Rust preparation tools.

```powershell
python tests/check_mixed_stack.py
```

The build automatically discovers and verifies the latest map2pdb release from our fork.
`--map2pdb` is an optional explicit override for local tool development.
Add `--tool Python` to check the interpreted tool path. The default uses the Rust
tools. Python drives this test only; the Rust application build path does not
require Python.

The callback stack must contain, in order:

1. `MixedHost!DelphiCallback`
2. `mixed_stack::compression_pipeline::rust_generic_frame::<...>`
3. `mixed_stack::compression_pipeline::rust_outer_frame::<...>`
4. `MixedHost!DelphiCaller`

Both Rust functions have compiler-generated names exceeding 255 bytes. The checks
require their complete standard-demangled generic names in the debugger output,
not the abbreviated forms above or their linker aliases. The callback returns
normally and the application prints `MIXED_STACK_PASS`.

The test verifies the EXE's bound RSDS record, checks that CDB loads the expected
PDB, and changes the RSDS identity in a disposable control copy. That control must
reject the PDB and lose the Rust function names. No symbol-mismatch override or
manual address resolver is used. The build's existing Win64 metadata and rdata
validators also pass after PDB binding.

Win32 uses Rust frame pointers and Delphi stack frames. CDB may warn about missing
unwind information for the Windows startup frames below the application; the
required Delphi/Rust frames must resolve before that boundary. Win64 uses the
merged static unwind table. This proof covers native CDB function-name resolution
and mixed stack walking. Rust source lines, local variables and types, Delphi IDE
integration, and third-party exception reporters are not established by it.

The test writes results and source identities under
`build-evidence/symbol-debugging`. Generated proof builds use `build/mixed-stack`.

The downloader regression is `pwsh -NoProfile -File tests/test_map2pdb_download.ps1`.
It checks latest-release discovery, adoption of a newer release without manual
edits, cached/offline reuse, tamper recovery, missing or mismatched checksums,
network failures, competing installers and explicit overrides.
