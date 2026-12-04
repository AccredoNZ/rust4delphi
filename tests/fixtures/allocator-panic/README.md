# Shared allocator and caught-panic integration

Run from the kit root:

```powershell
pwsh -NoProfile -File .\tests\test_project_allocator.ps1 -Arch win64
```

Use `-Arch win32` for Win32. The fixture enables both capabilities and checks
Delphi-backed allocation/free counts, panic translation and a subsequent Rust
call. It also checks that the allocator define is appended to project defines.
