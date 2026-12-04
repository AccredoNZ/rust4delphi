# Technical details and proofs

## Application builds

Use the root `build.ps1` for application builds. It supplies the Rust compiler settings, prepares the static object and imports, links Delphi, and validates Win64 metadata. The [first-crate guide](use-your-crate.md) and [panic guide](panic-unwind.md) use this driver. `-Tool Python` and `-Tool Rust` select complete developer build paths. Add `-Run` to run the finished application after validation. The [runnable examples](../examples/) supply the project arguments and run their applications in one command.

## Symbols and stack traces

DCC32 and DCC64 version `37.0.57242.3601` accept 255-byte ASCII COFF symbol names and reject 256-byte names with `E1028 Bad global symbol definition`. The count excludes the terminating NUL. The rejection also occurs for unused symbols, with MAP generation disabled, and with an explicit Delphi external declaration. Rust's internal generic functions can exceed the limit even when all exported API names are short.

The [minimal reproducer and results](delphi-symbol-rejection.md) isolate the boundary without Rust or kit transformations. Microsoft's linker accepts the identical objects with names up to 1,024 bytes. Other Delphi versions and non-ASCII names were not tested.

The preparation tools leave Rust symbol names of at most 255 bytes unchanged. Only longer names receive collision-checked opaque linker aliases. The original compiler name and the display name from the installed `llvm-nm --demangle` remain in `.symbols.json`. The Python and Rust combiners use the same threshold and preserve the same correspondence.

After validation, the driver writes full LLVM-demangled names to the application's `.map`. The unmodified `.linker.map` remains available for validators. Add `-DebugSymbols` to the root build command to generate and bind a matching PDB. The PDB's identity and path are stored in the EXE's CodeView record. Win64 metadata and rdata references are independently checked again after binding.

Each debug build checks the [latest published release in AccredoNZ/map2pdb](https://github.com/AccredoNZ/map2pdb/releases/latest). It reads the Windows x64 asset's SHA-256 from GitHub release metadata, verifies the download, and caches it under `%LOCALAPPDATA%/rust4delphi/tools/map2pdb/<sha256>` for installed builds. Source checkouts use `build/tools/map2pdb/<sha256>`. A newer release is downloaded automatically. A cached binary is checked before reuse, and a corrupted copy is downloaded again.

If the release check fails, the kit can use its last verified cached release after checking that binary's hash again. It reports that fallback. A first build with no verified cache requires network access. Missing release checksums or mismatched downloads stop the build without running an unverified executable.

No manual map2pdb build, installation or `PATH` setup is required. `-Map2Pdb` remains an explicit override for testing a local tool build. The Windows x64 tool handles both Win32 and Win64 application images.

Append this option to the [first-crate build command](use-your-crate.md):

```powershell
-DebugSymbols
```

The [mixed-stack proof](mixed-stack-proof.md) verifies full Rust generic names and Delphi frames through bound PDBs in native CDB on Win32 and Win64, with a mismatched-PDB rejection control. It does not establish Delphi IDE or third-party exception-reporter compatibility, or Rust source lines, local variables, and types.

See the [Rust compiler's symbol documentation](https://doc.rust-lang.org/rustc/symbol-mangling/index.html) and [LLVM's symbol-renaming options](https://llvm.org/docs/CommandGuide/llvm-objcopy.html#cmdoption-llvm-objcopy-redefine-syms).

## Proof driver

The proof driver checks the kit across compiler settings. Run a proof variant
under PowerShell 7 from the repository root with a new or empty build root.
Rust 1.97.0 is pinned in `rust-toolchain.toml`.

```powershell
pwsh -NoProfile -File .\tests\build-and-test.ps1 -Arch win64 -BuildRoot .\build-win64
```

Use `-Arch win32` to check Win32. `-DelphiAllocator` passes `--cfg delphi_allocator`
to `rustc` and `-DDELPHI_RUST_ALLOCATOR` to `dcc32`/`dcc64`. The driver writes
`results\PASS.txt` and appends ` delphi_allocator=1` when the switch is on.

`Invoke-Win64HostGate` in `src/DelphiRustKit.psm1` runs the post-link merge and
both corruption validators. Generated hosts can call it with explicit paths.
Use `-AllowAdvapi32` for any host that imports the registry APIs through
`System.SysUtils`, including generated hosts.

The runtime defines the architecture-specific integer floating-point markers
(`$9875` for `_fltused` on Win64 and `__fltused` on Win32). The host probes
`rust_scale`, `rust_half`, and the natural-result `rust_measure_make` record on
both architectures. `tests/float-link-control.ps1` removes the matching marker in a
disposable control copy and records the expected Delphi E2065 link failure.

## Delphi-backed Rust global allocator

With `-DelphiAllocator`, a Rust `#[global_allocator]` calls Delphi
`GetMemory`/`FreeMem`. The Delphi host and every allocator export set
`System.IsMultiThread := True` before allocation. The Delphi memory manager (FastMM, Embarcadero edition) then supplies its
normal synchronization for raw `CreateThread` workers. Do not add a private
allocator spinlock.

The wrapper preserves Rust `Layout` alignment by overallocating, returning an
aligned address, and storing the original Delphi block pointer immediately
before it. Reallocation uses allocate, copy, then free. Rust retains ownership
of Rust values and runs their destructors.

On Win32 the driver also strips the leading underscore from `_DelphiRustAlloc`,
`_DelphiRustAllocZeroed`, `_DelphiRustDealloc` and `_DelphiRustRealloc`. The
driver checks the allocator sources and the Delphi-backed allocation counters:
allocations equal deallocations, and reallocations are above 0. The host also
checks that an allocation failure and a size above the address-space ceiling
return nil without raising.

On Win32 the driver strips the leading underscore from `_memcpy`, `_memcmp`,
`_memset`, `_memmove`, and `_strlen` so Delphi resolves the corresponding
`runtime.inc` imports from `msvcrt.dll`.

## Opt-in panic unwinding

The proof command above uses `panic=abort`. Add `-PanicUnwind` to check
`panic=unwind`. The proof driver checks an abort baseline and an unwind variant, then writes
`PASS.txt` when both pass.

```powershell
pwsh -NoProfile -File .\tests\build-and-test.ps1 -Arch win64 -PanicUnwind -BuildRoot .\build-win64-unwind
```

The unwind lane uses genuine MSVC type-info objects. Win32 merges its Rust
`.xdata` contributions into one non-COMDAT section and checks source bytes,
relocations, symbols, BSS sizes, section flags, and COMDAT parent indices.
Win64 independently checks pdata, xdata, rdata references, and writable `.data`
relocations after the Delphi link. Both architectures run the full stack,
String/Vec, TLS, alignment, allocation, and float probes, then a separate
20-call catch/cleanup probe with four assertion-failure controls. The fatal
`extern "C"` panic checks remain separate. Rust catches and drops the panic
payload before returning to Delphi. The gate also checks ordinary `ffi::Result` handling and callback exception
containment. It does not claim
that application services can resume after a panic.

The unwind recovery probe also exports `rust_diagnostic_probe` with the C ABI.
It catches the Rust panic, copies UTF-8 bytes into a caller-owned buffer, drops
the payload, writes `written` (`u32`) and `required` (`u64`, byte count), then
returns a status: 0 normal, 1 caught, 2 caught and truncated, 3 caught with a
generic opaque-payload message, or 4 invalid arguments. Truncation stops at a
UTF-8 character boundary and takes precedence over the opaque status. A null
buffer is valid only with zero capacity. The two output pointers must be valid,
distinct, and disjoint from the buffer; a nonzero-capacity buffer must point to
that many writable bytes. The caller owns all storage and must not pass
untrusted pointers.

The Delphi wrapper decodes exactly `written` bytes, including embedded NULs,
checks Rust panic state, then raises the dedicated `EDelphiRustPanic` only
after the C call has returned and Rust has dropped the payload. The child gate
covers static and owned strings, opaque payloads including truncation, Unicode and NUL text, exact,
small, zero, and UTF-8-boundary capacities, normal calls between diagnostics,
repeat calls, exception/finally/cleanup/state assertions, and Delphi allocator
balance. Controls require the corresponding assertion failures. A panic while
dropping a payload is still fatal; this path does not promise recovery from a
double panic.

## Win64

`prepare_rust.py object input.obj output.obj` reads and parses COFF once,
consolidates xdata then rdata in memory, embeds pdata, writes once, and prints
the derived record count. Consolidation gives one `.rdata` section: the original rdata contributions, then the former xdata block. The embedded unwind table is a second `.rdata` section. The rdata check reconstructs the original rdata contributions only.
After Delphi links, `prepare_rust.py exe input.exe output.exe count` reads and
writes the PE once to merge its static exception directory.

Keep the independent validators and their corruption controls. Each control
command validates the original before testing mutations. The rdata checker
reports its bounded coverage; it does not validate internal rdata relocations.
The driver also checks nonleaf stack walking, allocation, native-thread TLS,
alignment, cleanup, dependencies, and short/full panic payloads and exits.

## Win32

The script builds Rust twice from source. The frame-pointer build must capture
both controlled nonleaf Rust frames in order. The no-frame-pointer control must
capture the inner frame and lose the outer frame. Each build separately links
and runs the allocation/TLS probe, which must report 900 String/Vec
cycles, eight simultaneous worker threads, TLS isolation, 64-byte alignment,
and nine allocations and frees.

Both variants run short and full aborting panics through the stack probe and
the final allocation/TLS executable. Each requires `0xC0000409`, the exact Rust
panic text, and a numeric frame in full mode. The frame-pointer binary also
runs under the x86 CDB using a command file passed with `-cf`; the script
matches target/debugger bitness and does not use `-g`. Dependency logs must
contain `kernel32.dll`. The final allocation/TLS executable accepts only
`kernel32`, `user32`, `oleaut32`, `msvcrt`, and `ntdll`. The stack probe also
accepts `advapi32`; its `System.SysUtils` unit imports `RegOpenKeyExW`,
`RegQueryValueExW`, and `RegCloseKey`. The frame extents are fail-closed constants for
this pinned compiler configuration.

This proves controlled frame walking and `panic=abort` behavior. It does not
prove Rust panic unwinding through Delphi or foreign exceptions crossing
`extern "C"`.

## Reusing the COFF preparation and validation tools

The [tool reference](tools.md) provides `combine`, `object`, `exe`, `validate-bindings`, `validate-rdata`, and `validate-metadata`. The zlib-rs build accepts `-Tool Rust` (default) or `-Tool Python`. The installed command uses its bundled binary for the complete build path, including the Win64 corruption controls. A source checkout compiles and caches that binary under `build/tools-target/`. The Python tools remain available for direct use and independent differential tests.

`tools\python\prepare_rust.py combine main.obj support.obj ... combined.obj` combines classic i386 or x86-64 COFF objects. It preserves symbol indexes and relocations, rebases long section and symbol names, shortens linker-private Rust names while retaining public ABI names, resolves supported weak externals to unique strong definitions, and rejects malformed or ambiguous inputs. BigObj inputs are not supported. Use matching architecture inputs and keep all archive extraction and symbol selection explicit in the calling build.

For Win64, pass the combined object through `tools\python\prepare_rust.py object combined.obj rust.obj`; this prepares the unwind metadata for the Delphi link and prints the expected derived record count. After linking, `tools\python\prepare_rust.py exe input.exe merged.exe count` merges that metadata into the PE exception directory. Win32 uses `combine` but does not use the Win64 unwind preparation steps.

Run the independent Win64 metadata and RDATA checks against the original combined object and the linked image/map:

```powershell
python .\tools\python\independent_validate.py combined.obj merged.exe host.map mapped-anchor.exe
python .\tools\python\check_distinct_rdata_refs.py combined.obj merged.exe host.map
```

Each validator also has a `--corrupt-demo` mode that first validates its unmodified inputs, then confirms rejection of a deliberately corrupted copy. Preserve these checks when adapting the tools; they independently verify different properties.

The compiled equivalents are `rust4delphi validate-metadata --corrupt-demo combined.obj merged.exe host.map mapped-anchor.exe` and `rust4delphi validate-rdata --corrupt-demo combined.obj merged.exe host.map`. The Rust and Python validators reject the same tested corruptions, but they are separate implementations; retain the differential checks when changing either implementation.

`src/DelphiRustKit.psm1` exports `Prepare-DelphiRustStaticObject` for archive-to-object preparation. Required inputs include `-Arch`, `-RustArchive`, `-EntrySymbol`, staging/output paths, and the paths to `llvm-ar`, `llvm-nm`, `llvm-objcopy`, and `dumpbin`. Pass `-RustTools` with the compiled executable for the Rust path, or pass `-Python`, `-CoffScript`, and `-ValidateBindingsScript` for the Python path. Archive members needed by unresolved symbols are selected recursively. The generated `archive-members.json` records each selection and the symbol that required it. `-SupportSymbols`, `-WeakSupportSymbols`, and `-MsvcCrtMembers` remain available for explicit overrides. The root driver reads Cargo build-script messages to locate unbundled static libraries and passes them as `-NativeArchives`. Native imports are verified against installed DLL exports; additional Windows providers are discovered automatically. Forwarded duplicates are resolved to their target DLL. An ambiguous export without a forwarding relationship is rejected. The export index is cached under `build/tools/windows-exports/` and invalidated when DLL names, sizes, timestamps, or the inspecting tool change. Pass `src/runtime.inc` as `-RuntimeTemplate` and a build-local `runtime.inc` as `-RuntimeInclude`. Add `-RuntimeStartup` for the `DelphiRustInitialize` and `DelphiRustFinalize` helpers, with `Winapi.Windows` and `System.SysUtils` in the caller's uses clause. The root driver stages `startup.inc` for the caller to include when using these helpers. Existing hosts and generated units that manage initialization themselves can omit it. The helper writes the runtime include with verified native imports found in the Rust object and applies the matching symbol map. The result exposes `FinalObject`, `CombinedObject`, `UndefinedSymbols`, `DirectMap`, `NativeDeclarations`, `RuntimeInclude`, and `DerivedPdata`. Include the generated `runtime.inc` in Delphi. For Win64, pass `CombinedObject`, `DerivedPdata`, `DirectMap`, and `NativeDeclarations` to the post-link `Invoke-Win64HostGate` with the same tool selection.

`Prepare-WindowsNativeImports` is the exported lower-level import mapper. It takes `-UndefinedSymbols`, `-Arch`, `-Dumpbin`, `-DirectMap`, and `-DelphiDeclarations`; it validates providers against Windows exports and emits a symbol-to-alias map plus matching Delphi `cdecl external` declarations. The alias regression is `pwsh -NoProfile -File .\tests\test_native_import_aliases.ps1`.

## Automatic dependency regression

Run `pwsh -NoProfile -File tests/test_archive_dependencies.ps1 -Arch win64`.
Repeat with `-Arch win32`; `-Tool Python` checks the interpreted preparation path.
The Rust fixture calls a native archive member, which requires two further members
from an unbundled native library reported by Cargo. Its Delphi caller checks the
result of direct and import-slot Winsock calls. The test asserts member provenance
and leaves an unreferenced member with a missing dependency out of the link.

`tests/test_native_dependency_discovery.ps1` checks additional DLL discovery,
forwarding, export-cache reuse and invalidation, and rejection of missing imports.

## Delphi project builds

`build.ps1` accepts `.dproj`, or discovers the sibling project for a `.dpr`.
`tools/build_delphi_project.ps1` uses the installed .NET Framework MSBuild API
under Windows PowerShell, after initializing the selected Studio's `rsvars.bat`.
It loads the original project at its original path and adds build targets in
memory. This preserves relative paths,
imports, platform/configuration conditions and user MSBuild targets.

The input hook adds the generated include/object directory and detailed map
setting. The completion hook runs `tools/complete_delphi_build.ps1` after
`_PasCoreCompile`, before the project's post-build event. The completion script validates metadata and references and runs the corruption
controls for both build paths. Project builds publish the validated
image at the project's normal output path. Standalone Win64 builds retain the
`-linked.exe` output convention.

Run `pwsh -NoProfile -File tests/test_delphi_project.ps1 -Arch win64` for the
project integration regression. Use `-Arch win32`, `-Configuration Debug`,
`-Tool Python`, and `-DebugSymbols` to check the other build selections. It checks
unchanged project/props files, configuration defines, search and output paths,
and project post-build execution. Its Win64 unmerged-image control must fail the
same Rust unwind-entry assertion that passes in the finished application.

`tests/test_project_allocator.ps1` checks shared allocation and caught-panic
recovery while retaining existing project defines. `tests/test_project_packages.ps1`
checks runtime-package settings and both post-build and `-Run` execution without
leaking PATH changes. Each supports `-Arch win32` and `-Arch win64`.

## Staticlib output selection

The application driver uses `cargo rustc --crate-type staticlib` so a crate that
also emits an `rlib` for a Rust caller or binding generator still gets a
staticlib-only application build. With Rust 1.97, mixed output can leave separate native dependency objects that
reference native Windows TLS. Staticlib-only output applies
the selected fat LTO settings and produces the emulated-TLS application object.
The allocation and native-archive regression fixture emits both crate types to
cover this case.

## Independent capability examples

`tests/test_independent_examples.ps1` runs the shared-allocator and caught-panic
applications. It checks that shared allocation uses the default abort mode and
that panic handling uses the default Rust allocator. Both verify their results
at runtime. Use `-Arch win32` or `-Arch win64`, and optionally `-Tool Python`.

The combined allocator/unwind case is under `tests/fixtures/allocator-panic/`,
run by `tests/test_project_allocator.ps1`. It covers their interaction and the
preservation of project defines.
