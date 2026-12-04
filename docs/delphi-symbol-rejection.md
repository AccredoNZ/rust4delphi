# Delphi COFF symbol rejection

Tested 2026-12-05 with DCC32 and DCC64 file version 37.0.57242.3601.

Both compilers accept a 255-byte ASCII COFF symbol name and reject a 256-byte
name with E1028, Bad global symbol definition. Length excludes the terminating
NUL. All tested longer names, up to 1024 bytes, also fail.

This reproduces without Rust, the kit combiner, symbol rewriting, allocator
support, TLS, or unwind metadata. The object has one .text section, two symbols,
and one relocation. Its short entry point calls the other function, which returns
42. The Win64 entry reserves the required shadow space and aligns the stack.

The Delphi caller is:

```pascal
program SymbolProbe;
{$APPTYPE CONSOLE}
{$L probe.obj}
function Probe: Integer; cdecl; external name 'probe_entry';
begin
  Writeln(Probe);
end.
```

## Reproduce

From the rust4delphi root:

```powershell
C:\Python314\python.exe tests\repro_delphi_symbols.py
```

The script uses only Python's standard library. Toolchain paths are constants at
its start. It constructs COFF directly and invokes DCC32/DCC64 without compiler
configuration files. It does not load the kit or alter its naming code. Six actual
Rust symbol spellings from the interoptopus zlib example are embedded, so no other
checkout or Rust build is required.

For just the name-length experiment, add `--phase length`. Build output goes to
`build/symbol-repro`. A nonzero runner exit means a result differs from the observed
boundary or an accepted executable fails its runtime check.

## Results

| Control | Win32 and Win64 result |
| --- | --- |
| Ordinary names, 8 through 255 bytes at tested lengths | Compile and print 42 |
| Ordinary names, 256 through 1024 bytes at tested lengths | E1028 |
| External or static storage, function or untyped record | Same 255/256 boundary |
| Long target unused, with no relocation to it | Still E1028 at 256 |
| MAP generation disabled | Still E1028 at 256 |
| Explicit Delphi external declaration for target | Still E1028 at 256 |
| Rust and EH-style prefixes | Accepted at 64; rejected at 256 and 512 |
| Six real Rust names, 270 to 313 bytes | E1028, like equal-length ordinary names |
| Real-name prefix shortened to 254 or 255 bytes | Accepted |
| Same real-name prefix at 256 bytes | E1028 |
| Microsoft link.exe, identical objects at 255, 256 and 1024 bytes | Link and return 42 on both architectures |

The complete run contains 158 Delphi compilations, with 56 accepted and 102
expected E1028 rejections. All accepted Delphi executables print 42 and exit zero.
All six Microsoft-linker controls succeed and exit 42. No result contradicts the
observed boundary.

## What this establishes

A name exceeding 255 ASCII bytes is independently sufficient to trigger E1028
when these Delphi compilers import an otherwise working COFF object. Rust
mangling syntax, missing Delphi declarations, symbol function type, visibility,
references, and MAP generation are not required to trigger this failure. Microsoft
link.exe accepts the same inputs, including the 1024-byte names.

This establishes the externally observable restriction in the tested Delphi
version. It does not identify Delphi's internal buffer or implementation, prove
behavior for every COFF record form or non-ASCII name, or establish behavior in
other compiler versions.

The preparation tools alias only names exceeding 255 bytes and retain the
original names for standard demangling. See [symbols and stack traces](technical.md#symbols-and-stack-traces)
and the [bound-PDB proof](mixed-stack-proof.md). The observed limit does not justify
renaming shorter symbols.

## Evidence

`tests/repro_delphi_symbols.py` writes input names, compiler commands and
diagnostics, runtime results, object and toolchain hashes, LLVM inspections and
an aggregate summary to `build-evidence/delphi-symbol-rejection`.
