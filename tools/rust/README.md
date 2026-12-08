# Rust tools

`cargo install rust4delphi --locked` installs `rust4delphi` and `cargo-rust4delphi`,
together with the Delphi runtime and allocator adapter.

Use `rust4delphi build` or `cargo rust4delphi build` to compile and statically link
Rust into a Delphi application. Both commands use the same implementation.
PowerShell and Python are not required.

From this checkout, `cargo build --release --bins` builds both commands.
See the [tool reference](../../docs/tools.md) for object preparation and validation.
