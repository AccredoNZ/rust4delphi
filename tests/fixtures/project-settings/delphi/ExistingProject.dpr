program ExistingProject;
{$APPTYPE CONSOLE}
uses Winapi.Windows, System.SysUtils, ProjectOptions;
{$I project-options.inc}
{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
{$I startup.inc}
function RustSum(Count: Cardinal): Cardinal; cdecl;
  external name {$IFDEF WIN64}'rust_sum'{$ELSE}'_rust_sum'{$ENDIF};
{$IFDEF WIN64}
function RtlLookupFunctionEntry(ControlPc: UInt64; var ImageBase: UInt64;
  HistoryTable: Pointer): Pointer; stdcall; external 'ntdll.dll';
{$ENDIF}
var
  Sum: Cardinal;
{$IFDEF WIN64}
  ImageBase: UInt64;
{$ENDIF}
begin
  try
    DelphiRustInitialize;
    try
{$IFDEF WIN64}
      if RtlLookupFunctionEntry(UInt64(@RustSum), ImageBase, nil) = nil then
        raise Exception.Create('Rust unwind metadata is not linked');
{$ENDIF}
      Sum := RustSum(5);
      if Sum <> 15 then raise Exception.Create('Unexpected Rust sum');
      Writeln(ProjectGreeting, ': ', Sum, ' (', ConfigurationName, ')');
      if (ParamCount = 1) and (ParamStr(1) = '--post-build') then
        Writeln('Project post-build event passed');
    finally
      DelphiRustFinalize;
    end;
  except
    on E: Exception do begin
      Writeln(ErrOutput, E.Message);
      Halt(1);
    end;
  end;
end.
