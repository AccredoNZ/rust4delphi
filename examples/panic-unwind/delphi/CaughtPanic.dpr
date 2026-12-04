program CaughtPanic;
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
begin
  DelphiRustInitialize;
  try
    Sum := SumFromRust(False);
    if Sum <> 15 then raise Exception.Create('Unexpected Rust sum');
    Writeln('Rust sum: ', Sum);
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
