# Delphi project-settings regression

Used by the `native_build` Rust integration suite.
The fixture checks imported properties, configuration defines, compiler checks,
unit/include paths, EXE/DCU output directories, and post-build execution.

From the kit root:

```console
cargo test --test native_build -- --ignored --nocapture
```

The suite checks Win32 and Win64, Release and Debug, PDB binding and `.dpr`
sidecar selection. The Win64 unmerged-image control must fail
the unwind-entry assertion that passes in the final executable.
