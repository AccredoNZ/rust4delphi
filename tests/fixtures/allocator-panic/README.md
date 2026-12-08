# Shared allocator and caught-panic integration

Run from the kit root:

```console
cargo test --test native_build -- --ignored --nocapture
```

The suite runs Win32 and Win64. The fixture enables both capabilities and checks
Delphi-backed allocation/free counts, panic translation and a subsequent Rust
call. It also checks that the allocator define is appended to project defines.
