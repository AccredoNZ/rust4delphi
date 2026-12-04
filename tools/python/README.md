# Python tools

Interpreted alternatives to the [primary Rust tools](../rust/). They use Python 3 and are compared against the compiled implementation by the differential tests under `tests/`.

Python can prepare Windows COFF objects and PE metadata on other hosts in cross-compilation workflows, with the required target libraries and toolchain tools available. Final Delphi linking uses the Delphi toolchain.

Select these tools in an application build with `rust4delphi build ... -Tool Python`. Individual scripts also accept their documented command-line arguments.
