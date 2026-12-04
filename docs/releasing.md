# Releasing

Run from the repository root:

```powershell
cargo fmt --all --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo package --locked
pwsh -NoProfile -File .\tests\test_installed_package.ps1 -Package .\target\package\rust4delphi-0.1.0.crate -WorkDirectory $env:TEMP\rust4delphi-release-check
```

The installation test requires a new directory outside the checkout. It builds and runs the examples on Win32 and Win64 using the installed command.

Run the [architecture gates and differential checks](technical.md) for runtime or object-processing changes.

Inspect and publish the package:

```powershell
cargo package --list --locked
cargo publish --dry-run --locked
cargo publish --locked
```
