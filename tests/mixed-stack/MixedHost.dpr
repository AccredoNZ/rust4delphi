program MixedHost;
{$APPTYPE CONSOLE}
{$O-}
{$STACKFRAMES ON}

uses Winapi.Windows, System.SysUtils;

{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
{$I startup.inc}

type TCallback = function: Cardinal; cdecl;
function RustMixedEntry(Callback: TCallback): Cardinal; cdecl;
  external name {$IFDEF WIN64}'rust_mixed_entry'{$ELSE}'_rust_mixed_entry'{$ENDIF};

function DelphiCallback: Cardinal; cdecl;
begin
  if (ParamCount = 1) and (ParamStr(1) = '--debug') then
  begin
    {$IFDEF CPUX86}
    asm INT 3 end;
    {$ELSE}
    DebugBreak;
    {$ENDIF}
  end;
  Result := 40;
end;

procedure DelphiCaller;
begin
  if RustMixedEntry(@DelphiCallback) <> 42 then Halt(1);
  Writeln('MIXED_STACK_PASS');
end;

begin
  DelphiRustInitialize;
  try
    DelphiCaller;
  finally
    DelphiRustFinalize;
  end;
end.
