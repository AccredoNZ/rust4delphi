program CCode;
{$APPTYPE CONSOLE}

uses Winapi.Windows, System.SysUtils, System.Classes;

{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
{$I startup.inc}

function CCodeSum(Seed: Cardinal): Cardinal; cdecl;
  external name {$IFDEF WIN64}'c_code_sum'{$ELSE}'_c_code_sum'{$ENDIF};
procedure CCodeOverflow(Length: Cardinal); cdecl;
  external name {$IFDEF WIN64}'c_code_overflow'{$ELSE}'_c_code_overflow'{$ENDIF};
procedure CCodeRaiseAfterFill(Length: Cardinal); cdecl;
  external name {$IFDEF WIN64}'c_code_raise_after_fill'{$ELSE}'_c_code_raise_after_fill'{$ENDIF};
function CCodeThreadDrops(Count: Cardinal): Cardinal; cdecl;
  external name {$IFDEF WIN64}'c_code_thread_drops'{$ELSE}'_c_code_thread_drops'{$ENDIF};
function CCodeThreadCount: Cardinal; cdecl;
  external name {$IFDEF WIN64}'c_code_thread_count'{$ELSE}'_c_code_thread_count'{$ENDIF};

procedure CCodeUseLocal; cdecl;
  external name {$IFDEF WIN64}'c_code_use_local'{$ELSE}'_c_code_use_local'{$ENDIF};
function CCodeDrops: Cardinal; cdecl;
  external name {$IFDEF WIN64}'c_code_drops'{$ELSE}'_c_code_drops'{$ENDIF};

var
  DropsBeforeExit: Cardinal;
  NextExit: Pointer;

// Runs after the Rust destructors of the main thread and before Delphi stops.
procedure ReportMainThreadDrops;
begin
  ExitProc := NextExit;
  Writeln('Main thread destructors at exit: ', CCodeDrops - DropsBeforeExit);
end;

threadvar
  DelphiValue: Integer;

// Each thread starts its own counts at 40 and keeps its own threadvar.
function CountsAreOwn(Seed: Integer): Boolean;
var
  Call: Cardinal;
begin
  DelphiValue := Seed;
  Result := True;
  for Call := 1 to 100 do
    Result := Result and (CCodeThreadCount = 40 + Call);
  Result := Result and (DelphiValue = Seed);
end;

procedure CheckThreadCounts;
var
  Threads: array[1..8] of TThread;
  Passed: Integer;
  I: Integer;

  function Counting(Seed: Integer): TThread;
  begin
    Result := TThread.CreateAnonymousThread(
      procedure
      begin
        if CountsAreOwn(Seed) then InterlockedIncrement(Passed);
      end);
    Result.FreeOnTerminate := False;
    Result.Start;
  end;

begin
  Passed := 0;
  if CountsAreOwn(100) then Inc(Passed);
  for I := 1 to 8 do
    Threads[I] := Counting(I);
  for I := 1 to 8 do
  begin
    Threads[I].WaitFor;
    Threads[I].Free;
  end;
  Writeln('Thread-local counts: ', Passed, ' of 9 threads');
end;

begin
  NextExit := ExitProc;
  ExitProc := @ReportMainThreadDrops;
  DelphiRustInitialize;
  try
    if ParamStr(1) = '--overflow' then
      begin
        CCodeOverflow(64);
        Writeln('The stack cookie check did not run');
        Halt(1);
      end;
    if ParamStr(1) = '--raise-overflow' then
      begin
        CCodeRaiseAfterFill(64);
        Halt(1);
      end;
    try
      CCodeRaiseAfterFill(0);
    except
      on E: Exception do Writeln('Delphi caught an exception from C');
    end;
    Writeln('C sum: ', CCodeSum(1));
    Writeln('Thread-local destructors: ', CCodeThreadDrops(8), ' of 8');
    CheckThreadCounts;
    CCodeUseLocal;
    DropsBeforeExit := CCodeDrops;
  finally
    DelphiRustFinalize;
  end;
end.
