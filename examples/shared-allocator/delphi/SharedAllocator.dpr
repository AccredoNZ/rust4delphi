program SharedAllocator;
{$APPTYPE CONSOLE}
uses Winapi.Windows, System.SysUtils;
{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
{$I startup.inc}
function RustSum: UInt64; cdecl;
  external name {$IFDEF WIN64}'rust_sum'{$ELSE}'_rust_sum'{$ENDIF};
var
  Sum: UInt64;
  AllocationsBefore, FreesBefore, Allocations, Frees: Longint;
begin
  DelphiRustInitialize;
  try
    AllocationsBefore := RustAllocCount;
    FreesBefore := RustDeallocCount;
    Sum := RustSum;
    Allocations := RustAllocCount - AllocationsBefore;
    Frees := RustDeallocCount - FreesBefore;
    if Sum <> 15 then raise Exception.Create('Unexpected Rust sum');
    if (Allocations <= 0) or (Allocations <> Frees) then
      raise Exception.Create('Rust allocations were not balanced through Delphi');
    Writeln('Rust sum: ', Sum);
    Writeln('Rust allocations through Delphi: ', Allocations, '; freed: ', Frees);
  finally
    DelphiRustFinalize;
  end;
end.
