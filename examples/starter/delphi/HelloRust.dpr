program HelloRust;
{$APPTYPE CONSOLE}

uses Winapi.Windows, System.SysUtils;

{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
{$I startup.inc}

function RustAdd(Left, Right: Integer): Integer; cdecl;
  external name {$IFDEF WIN64}'rust_add'{$ELSE}'_rust_add'{$ENDIF};

var Sum: Integer;
begin
  DelphiRustInitialize;
  try
    Sum := RustAdd(20, 22);
    if Sum <> 42 then raise Exception.Create('Unexpected Rust result');
    Writeln('20 + 22 = ', Sum);
  finally
    DelphiRustFinalize;
  end;
end.
