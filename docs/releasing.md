# Releasing

Run from the repository root:

```console
cargo fmt --all --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo build --locked --bins
cargo package --locked
cargo test --test installed_package -- --ignored --nocapture
```

The installation test builds the package, installs both commands into an isolated directory, removes the extracted tool sources, and builds and runs copies of all four examples outside the checkout on Win32 and Win64.

Run the [architecture gates](technical.md#proof-driver) and [other SDK-dependent checks](../tests/PORTING.md) for runtime or object-processing changes.

Inspect and publish the package:

```console
cargo package --list --locked
cargo publish --dry-run --locked
cargo publish --locked
```
