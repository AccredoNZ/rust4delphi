# Rust tools

The primary compiled implementation lives in `src/`. The repository-root Cargo manifest packages it as the `rust4delphi` command together with the Delphi runtime and build scripts.

From the repository root, use `cargo build --release`. `cargo install rust4delphi --locked` installs the complete kit. The command also exposes the object-preparation and validation operations used by the build driver.

The [Python implementation](../python/) provides interpreted alternatives and independent comparison checks.
