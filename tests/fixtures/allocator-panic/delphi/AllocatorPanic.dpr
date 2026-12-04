program AllocatorPanic;
{$APPTYPE CONSOLE}

uses Winapi.Windows, System.SysUtils;

{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
{$I startup.inc}

type ERustPanic = class(Exception);

function RustTrySum(Fail: Cardinal; Total: PUInt64): Cardinal; cdecl;
  external name {$IFDEF WIN64}'rust_try_sum'{$ELSE}'_rust_try_sum'{$ENDIF};

function SumFromRust(TriggerPanic: Boolean): UInt64;
var Status: Cardinal;
begin
  Status := RustTrySum(Ord(TriggerPanic), @Result);
  case Status of
    0: ;
    1: raise ERustPanic.Create('Rust request failed; the panic was caught inside Rust');
  else
    raise Exception.Create('Invalid Rust request');
  end;
end;

var
  Sum: UInt64;
  AllocationsBefore, FreesBefore, Allocations, Frees: Longint;
begin
  DelphiRustInitialize;
  try
    AllocationsBefore := RustAllocCount;
    FreesBefore := RustDeallocCount;
    Sum := SumFromRust(False);
    Allocations := RustAllocCount - AllocationsBefore;
    Frees := RustDeallocCount - FreesBefore;
    if Sum <> 15 then raise Exception.Create('Unexpected Rust sum');
    if (Allocations <= 0) or (Allocations <> Frees) then
      raise Exception.Create('Rust request allocations were not balanced through Delphi');
    Writeln('Rust sum: ', Sum);
    Writeln('Rust allocations through Delphi: ', Allocations, '; freed: ', Frees);
    Flush(Output);
    try
      SumFromRust(True);
      raise Exception.Create('Expected a caught Rust panic');
    except
      on E: ERustPanic do Writeln('Delphi caught: ', E.Message);
    end;
    Sum := SumFromRust(False);
    if Sum <> 15 then raise Exception.Create('Rust call after panic failed');
    Writeln('Rust call after panic: ', Sum);
  finally
    DelphiRustFinalize;
  end;
end.
