# Delphi project-settings regression

Used by `tests/test_delphi_project.ps1` and `tests/test_project_packages.ps1`.
The fixture checks imported properties, configuration defines, compiler checks,
unit/include paths, EXE/DCU output directories, and post-build execution.

From the kit root:

```powershell
pwsh -NoProfile -File .\tests\test_delphi_project.ps1 -Arch win64
```

Use `-Arch win32`, `-Configuration Debug`, `-Tool Python`, `-DebugSymbols`, or
`-DprPath` to check those build paths. The Win64 unmerged-image control must fail
the unwind-entry assertion that passes in the final executable.
