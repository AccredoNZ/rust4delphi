program unwindprobe;
{$APPTYPE CONSOLE}
uses Winapi.Windows, System.SysUtils;
type
  PDiagnosticUInt64 = ^UInt64;
{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
{$IFDEF REAL_TYPE_INFO}
{$I unwind_runtime.inc}
{$I typeinfo.inc}
{$ENDIF}
{$IFDEF CPUX64}
function RustCatchProbe(Value: Integer): Integer; cdecl; external name 'rust_catch_probe';
function RustDiagnosticProbe(Kind: Integer; Buffer: PByte; Capacity: Cardinal; Written: PCardinal; Required: PDiagnosticUInt64): Cardinal; cdecl; external name 'rust_diagnostic_probe';
function RustGuardDropCount: Integer; cdecl; external name 'rust_guard_drop_count';
function RustPayloadDropCount: Integer; cdecl; external name 'rust_payload_drop_count';
function RustIsPanicking: Byte; cdecl; external name 'rust_is_panicking';
procedure RustForcePanic; cdecl; external name 'rust_force_panic';
procedure RustUnwindStart; external name 'rust_unwind_start';
procedure RustUnwindEnd; external name 'rust_unwind_end';
function RustUnwindStartAddress: Pointer; assembler;
asm
  LEA RAX, RustUnwindStart
end;
function RustUnwindEndAddress: Pointer; assembler;
asm
  LEA RAX, RustUnwindEnd
end;
{$ENDIF}
{$IFDEF CPUX86}
function RustCatchProbe(Value: Integer): Integer; cdecl; external name '_rust_catch_probe';
function RustDiagnosticProbe(Kind: Integer; Buffer: PByte; Capacity: Cardinal; Written: PCardinal; Required: PDiagnosticUInt64): Cardinal; cdecl; external name '_rust_diagnostic_probe';
function RustGuardDropCount: Integer; cdecl; external name '_rust_guard_drop_count';
function RustPayloadDropCount: Integer; cdecl; external name '_rust_payload_drop_count';
function RustIsPanicking: Byte; cdecl; external name '_rust_is_panicking';
procedure RustForcePanic; cdecl; external name '_rust_force_panic';
{$ENDIF}

type
  EDelphiRustPanic = class(Exception)
  public
    Status: Cardinal;
    Written: Cardinal;
    Required: UInt64;
    constructor CreateDiagnostic(AStatus, AWritten: Cardinal; ARequired: UInt64; const Text: string);
  end;

constructor EDelphiRustPanic.CreateDiagnostic(AStatus, AWritten: Cardinal; ARequired: UInt64; const Text: string);
begin
  inherited Create(Text);
  Status := AStatus;
  Written := AWritten;
  Required := ARequired;
end;

procedure Fail(const MessageText: string; Code: Cardinal);
begin
  Writeln('FAIL ', MessageText);
  Flush(Output);
  ExitProcess(Code);
end;

procedure CallAndCheck(Value, ExpectedResult, ExpectedGuard, ExpectedPayload: Integer; ExpectedPanicking: Byte = 0);
var R, G, P: Integer;
begin
  try
    R := RustCatchProbe(Value);
  except
    on E: Exception do
      Fail('native Delphi exception escaped Rust catch: ' + E.ClassName + ': ' + E.Message, 20);
  end;
  G := RustGuardDropCount;
  P := RustPayloadDropCount;
  if R <> ExpectedResult then Fail(Format('result=%d expected=%d', [R, ExpectedResult]), 21);
  if G <> ExpectedGuard then Fail(Format('guard drops=%d expected=%d', [G, ExpectedGuard]), 22);
  if P <> ExpectedPayload then Fail(Format('payload drops=%d expected=%d', [P, ExpectedPayload]), 23);
  if RustIsPanicking <> ExpectedPanicking then Fail('Rust thread::panicking state mismatch', 24);
end;

function DiagnosticText(Kind: Integer): string;
begin
  case Kind of
    1: Result := 'static diagnostic';
    2: Result := 'owned diagnostic';
    3: Result := '<non-string panic payload>';
    4: Result := 'unicode diagnostic ' + #$2603;
    5: Result := 'embedded' + #0 + 'nul';
  else
    Result := '';
  end;
end;

procedure CallWithTranslation(Kind: Integer; Capacity: Cardinal);
var Buffer: TBytes; Written, Status: Cardinal; Required: UInt64; Text: string; BufferPtr: PByte;
begin
  SetLength(Buffer, Capacity);
  if Capacity = 0 then BufferPtr := nil else BufferPtr := @Buffer[0];
  Written := High(Cardinal);
  Required := High(UInt64);
  Status := RustDiagnosticProbe(Kind, BufferPtr, Capacity, @Written, @Required);
  if RustIsPanicking <> 0 then Fail('Rust panic state remained set after diagnostic call', 36);
  if Status = 0 then
  begin
    if (Written <> 0) or (Required <> 0) then Fail('normal diagnostic returned stale lengths', 32);
    Exit;
  end;
  if (Status < 1) or (Status > 3) then Fail(Format('invalid diagnostic status=%d', [Status]), 30);
  Text := TEncoding.UTF8.GetString(Buffer, 0, Integer(Written));
  Buffer := nil;
  raise EDelphiRustPanic.CreateDiagnostic(Status, Written, Required, Text);
end;

procedure CheckDiagnostic(const Name: string; Kind: Integer; Capacity: Cardinal;
  ExpectedStatus: Cardinal; ExpectedText: string; ExpectedWritten: Cardinal; ExpectedRequired: UInt64;
  Control: string = '');
var Finalized, ExpectedFinalized, Caught, ExpectedCaught: Boolean;
    ActualStatus, ActualWritten, ExpectedPayloadDrops, ExpectedPanicking: Cardinal;
    ActualRequired: UInt64;
begin
  Finalized := False;
  ExpectedFinalized := True;
  ExpectedPayloadDrops := Ord(Kind = 3);
  ExpectedPanicking := 0;
  ExpectedCaught := True;
  if Control = 'finally' then ExpectedFinalized := False;
  if Control = 'cleanup' then Inc(ExpectedPayloadDrops);
  if Control = 'state' then ExpectedPanicking := 1;
  if Control = 'translation' then ExpectedCaught := False;
  Caught := False;
  ActualStatus := 0;
  ActualWritten := 0;
  ActualRequired := 0;
  try
    try
      CallWithTranslation(Kind, Capacity);
    except
      on E: EDelphiRustPanic do
      begin
        Caught := True;
        ActualStatus := E.Status;
        ActualWritten := E.Written;
        ActualRequired := E.Required;
        if Control = 'text' then ExpectedText := ExpectedText + ' wrong';
        if Control = 'length' then Inc(ExpectedRequired);
        if E.Message <> ExpectedText then Fail('diagnostic text mismatch', 31);
        if (E.Status <> ExpectedStatus) or (E.Written <> ExpectedWritten) or
           (E.Required <> ExpectedRequired) then Fail('diagnostic lengths/status mismatch', 32);
      end;
      on E: Exception do Fail('wrong Delphi exception class=' + E.ClassName, 33);
    end;
  finally
    Finalized := True;
  end;
  if Finalized <> ExpectedFinalized then Fail('diagnostic finally did not run', 34);
  if Caught <> ExpectedCaught then Fail('diagnostic translation control', 33);
  if RustIsPanicking <> ExpectedPanicking then Fail('diagnostic state control', 36);
  if RustGuardDropCount <> 1 then Fail('diagnostic guard cleanup mismatch', 35);
  if RustPayloadDropCount <> ExpectedPayloadDrops then Fail('diagnostic payload cleanup mismatch', 35);
  Writeln(Format('PASS diagnostic case=%s status=%d written=%d required=%d guard_drops=%d payload_drops=%d panicking=false finally=true translated=true',
    [Name, ActualStatus, ActualWritten, ActualRequired, RustGuardDropCount, RustPayloadDropCount]));
end;
procedure RunDiagnosticRepeat;
var FirstText, SecondText: string; NormalRaised: Boolean;
begin
  FirstText := ''; SecondText := ''; NormalRaised := False;
  try CallWithTranslation(1, 64); except on E: EDelphiRustPanic do FirstText := E.Message; end;
  try CallWithTranslation(0, 64); except on E: Exception do NormalRaised := True; end;
  try CallWithTranslation(2, 64); except on E: EDelphiRustPanic do SecondText := E.Message; end;
  if (FirstText <> 'static diagnostic') or (SecondText <> 'owned diagnostic') then Fail('diagnostic repeat stale text', 31);
  if NormalRaised then Fail('normal call raised stale diagnostic', 32);
  if (RustGuardDropCount <> 2) or (RustPayloadDropCount <> 0) then Fail('diagnostic repeat cleanup mismatch', 35);
  if RustIsPanicking <> 0 then Fail('diagnostic repeat state mismatch', 36);
  Writeln('PASS diagnostic repeat normal_between=1 stale_diagnostic=false guard_drops=2 payload_drops=0 panicking=false');
end;
procedure RunDiagnosticMode(const Mode: string);
var Kind: Integer; Capacity, Written: Cardinal; Required: UInt64; ExpectedText: string; ExpectedStatus: Cardinal; Control: string;
begin
  if Mode = '--diag-repeat' then begin RunDiagnosticRepeat; Exit; end;
  Kind := 1; Control := '';
  if Mode = '--diag-static' then Kind := 1
  else if Mode = '--diag-owned' then Kind := 2
  else if Mode = '--diag-opaque' then Kind := 3
  else if Mode = '--diag-opaque-small' then Kind := 3
  else if Mode = '--diag-unicode' then Kind := 4
  else if Mode = '--diag-nul' then Kind := 5
  else if Mode = '--diag-exact' then Kind := 2
  else if Mode = '--diag-small' then Kind := 2
  else if Mode = '--diag-zero' then Kind := 4
  else if Mode = '--diag-unicode-small' then Kind := 4
  else if Mode = '--diag-control-text' then begin Kind := 1; Control := 'text'; end
  else if Mode = '--diag-control-length' then begin Kind := 2; Control := 'length'; end
  else if Mode = '--diag-control-translation' then begin Kind := 1; Control := 'translation'; end
  else if Mode = '--diag-control-finally' then begin Kind := 1; Control := 'finally'; end
  else if Mode = '--diag-control-cleanup' then begin Kind := 3; Control := 'cleanup'; end
  else if Mode = '--diag-control-state' then begin Kind := 1; Control := 'state'; end
  else Fail('unknown diagnostic mode', 30);

  ExpectedText := DiagnosticText(Kind);
  Required := Length(TEncoding.UTF8.GetBytes(ExpectedText));
  ExpectedStatus := 1;
  Capacity := Required + 16;
  if Kind = 3 then ExpectedStatus := 3;
  if Mode = '--diag-exact' then Capacity := Required;
  if Mode = '--diag-small' then Capacity := 4;
  if Mode = '--diag-opaque-small' then Capacity := 4;
  if Mode = '--diag-zero' then Capacity := 0;
  if Mode = '--diag-unicode-small' then Capacity := 21;
  if (Mode = '--diag-small') or (Mode = '--diag-zero') or (Mode = '--diag-unicode-small') or (Mode = '--diag-opaque-small') then ExpectedStatus := 2;
  Written := Required;
  if Capacity < Required then
  begin
    Written := Capacity;
    if (Kind = 2) or (Kind = 3) then ExpectedText := Copy(ExpectedText, 1, Integer(Written))
    else if (Kind = 4) and (Capacity = 21) then begin Written := 19; ExpectedText := 'unicode diagnostic '; end
    else Written := 0;
    ExpectedText := TEncoding.UTF8.GetString(TEncoding.UTF8.GetBytes(ExpectedText), 0, Integer(Written));
  end;
  CheckDiagnostic(Mode, Kind, Capacity, ExpectedStatus, ExpectedText, Written, Required, Control);
end;

var I, Value, PanicCount: Integer; Mode: string;
begin
{$IFDEF DELPHI_RUST_ALLOCATOR}
  System.IsMultiThread := True;
{$ENDIF}
  SetErrorMode(SEM_FAILCRITICALERRORS or SEM_NOGPFAULTERRORBOX);
  BindImports;
  EmutlsSlot := FlsAlloc(@ReleaseEmutls);
  if EmutlsSlot = High(DWORD) then Fail('FlsAlloc failed', 75);
{$IFDEF CPUX64}
  Writeln('Static Rust unwind records=', (NativeUInt(RustUnwindEndAddress) - NativeUInt(RustUnwindStartAddress)) div 12);
{$ENDIF}

  if (ParamCount = 1) and (ParamStr(1) = '--panic') then RustForcePanic;
  if (ParamCount = 1) and (Copy(ParamStr(1), 1, 6) = '--diag') then begin
    RunDiagnosticMode(ParamStr(1));
{$IFDEF DELPHI_RUST_ALLOCATOR}
    if RustAllocCount <> RustDeallocCount then Fail(Format('allocator imbalance allocs=%d deallocs=%d', [RustAllocCount, RustDeallocCount]), 25);
    if RustAllocCount = 0 then Fail('Delphi allocator was not exercised', 26);
    Writeln('Rust global allocator via Delphi: allocs=', RustAllocCount, ' deallocs=', RustDeallocCount, ' reallocs=', RustReallocCount);
{$ENDIF}
    Flush(Output); ExitProcess(0);
  end;
  if (ParamCount = 1) and (ParamStr(1) = '--control-result') then CallAndCheck(-1, -998, 1, 1);
  if (ParamCount = 1) and (ParamStr(1) = '--control-guard') then CallAndCheck(-1, -999, 0, 1);
  if (ParamCount = 1) and (ParamStr(1) = '--control-payload') then CallAndCheck(-1, -999, 1, 0);
  if (ParamCount = 1) and (ParamStr(1) = '--control-state') then CallAndCheck(1, 1, 0, 0, 1);
  if (ParamCount = 1) and (ParamStr(1) = '--repeat') then
  begin
    PanicCount := 0;
    for I := 1 to 20 do
    begin
      if (I mod 2) = 1 then
      begin
        Inc(PanicCount);
        Value := -I;
        CallAndCheck(Value, -999, PanicCount, PanicCount);
      end
      else
        CallAndCheck(I, I, PanicCount, PanicCount);
    end;
  Writeln('PASS repeat=20 panic=10 normal=10 guard_drops=', RustGuardDropCount,
      ' payload_drops=', RustPayloadDropCount, ' panicking=false');
  end
  else
  begin
    CallAndCheck(1, 1, 0, 0);
    CallAndCheck(-1, -999, 1, 1);
  Writeln('PASS single normal=1 panic=1 guard_drops=1 payload_drops=1 panicking=false');
  end;
{$IFDEF DELPHI_RUST_ALLOCATOR}
  if RustAllocCount <> RustDeallocCount then Fail(Format('allocator imbalance allocs=%d deallocs=%d', [RustAllocCount, RustDeallocCount]), 25);
  if RustAllocCount = 0 then Fail('Delphi allocator was not exercised', 26);
  Writeln('Rust global allocator via Delphi: allocs=', RustAllocCount, ' deallocs=', RustDeallocCount, ' reallocs=', RustReallocCount);
{$ENDIF}
  Flush(Output);
end.