# COFF regression fixtures

`regressions.json.gz` contains inputs and expected bytes for 78 COFF preparation,
combination and Win32 xdata cases. It covers both x86 architectures, weak symbols,
strong-definition precedence, 255-byte symbol boundaries, alias collisions,
associative COMDATs, undefined entries after their definitions, relocation overflow, high section indices and malformed inputs.

Run `cargo test --test coff_regressions`. The fixture is compressed to keep the
large relocation and section-boundary cases small in the repository.
