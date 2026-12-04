program extendedprobe;
{$APPTYPE CONSOLE}
uses Winapi.Windows;
{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
type
  TRustMeasure = record
    Value: Double;
    Count: Cardinal;
  end;
{$IFDEF CPUX64}
function RustAdd(a, b: Integer): Integer; cdecl; external name 'rust_add';
function RustWork(n: Cardinal): UInt64; cdecl; external name 'rust_work';
function RustScale(a, b: Double): Double; cdecl; external name 'rust_scale';
function RustHalf(Value: Single): Single; cdecl; external name 'rust_half';
function RustMeasureMake(Value: Double; Count: Cardinal): TRustMeasure; cdecl; external name 'rust_measure_make';
function RustTlsTick: UInt64; cdecl; external name 'rust_tls_tick';
function RustTlsAddress: NativeUInt; cdecl; external name 'rust_tls_address';
procedure RustForcePanic; cdecl; external name 'rust_force_panic';
type TStackCallback = procedure(Inner, Outer: NativeUInt); cdecl;
procedure RustStackProbe(Callback: TStackCallback); cdecl; external name 'rust_stack_probe';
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
function RustAdd(a, b: Integer): Integer; cdecl; external name '_rust_add';
function RustWork(n: Cardinal): UInt64; cdecl; external name '_rust_work';
function RustScale(a, b: Double): Double; cdecl; external name '_rust_scale';
function RustHalf(Value: Single): Single; cdecl; external name '_rust_half';
function RustMeasureMake(Value: Double; Count: Cardinal): TRustMeasure; cdecl; external name '_rust_measure_make';
function RustTlsTick: UInt64; cdecl; external name '_rust_tls_tick';
function RustTlsAddress: NativeUInt; cdecl; external name '_rust_tls_address';
procedure RustForcePanic; cdecl; external name '_rust_force_panic';
{$ENDIF}
const
  ThreadCount = 8;
{$IFDEF CPUX64}
type
  TRuntimeFunction = packed record BeginAddress, EndAddress, UnwindData: Cardinal; end;
  PRuntimeFunction = ^TRuntimeFunction;
function RtlCaptureStackBackTrace(FramesToSkip, FramesToCapture: DWORD; BackTrace: PPointer; BackTraceHash: Pointer): Word; stdcall;
  external 'kernel32.dll';
function RtlLookupFunctionEntry(ControlPc: UInt64; var ImageBase: UInt64; HistoryTable: Pointer): PRuntimeFunction; stdcall;
  external 'ntdll.dll';
{$ENDIF}
var
  Gate: THandle;
  ThreadHandles: array[0..ThreadCount-1] of THandle;
  Addresses: array[0..ThreadCount-1] of NativeUInt;
  Results: array[0..ThreadCount-1] of DWORD;
  ReadyCount: Longint;

{$IFDEF CPUX64}
function FunctionBegin(Address: NativeUInt): NativeUInt;
var Base: UInt64; Entry: PRuntimeFunction;
begin
  Base := 0; Entry := RtlLookupFunctionEntry(Address, Base, nil);
  if Entry = nil then begin Writeln('Static unwind lookup miss ', Address); Halt(31); end;
  Result := Base + Entry.BeginAddress;
end;

procedure StackCallback(Inner, Outer: NativeUInt); cdecl;
var Frames: array[0..15] of Pointer; Count, I, InnerAt, OuterAt: Integer;
    InnerBegin, OuterBegin: NativeUInt;
begin
  InnerBegin := FunctionBegin(Inner); OuterBegin := FunctionBegin(Outer);
  Count := RtlCaptureStackBackTrace(1, Length(Frames), @Frames[0], nil);
  InnerAt := -1; OuterAt := -1;
  for I := 0 to Count-1 do
  begin
    if FunctionBegin(NativeUInt(Frames[I])) = InnerBegin then InnerAt := I;
    if FunctionBegin(NativeUInt(Frames[I])) = OuterBegin then OuterAt := I;
  end;
  if (InnerAt < 0) or (OuterAt < 0) or (InnerAt >= OuterAt) then Halt(32);
  Writeln('Static unwind stack walk passed: inner frame ', InnerAt, ' pc_rva=', NativeUInt(Frames[InnerAt])-NativeUInt(GetModuleHandle(nil)),
    ' start_rva=', Inner-NativeUInt(GetModuleHandle(nil)), ' outer frame ', OuterAt, ' pc_rva=', NativeUInt(Frames[OuterAt])-NativeUInt(GetModuleHandle(nil)),
    ' start_rva=', Outer-NativeUInt(GetModuleHandle(nil)));
end;

{$ENDIF}
function Worker(Parameter: Pointer): DWORD; stdcall;
var
  Index, Iteration: Integer;
begin
  Index := NativeInt(Parameter);
  Addresses[Index] := RustTlsAddress;
  Result := 11;
  if (Addresses[Index] and 63) <> 0 then Exit;
  Result := 12;
  if RustTlsTick <> 8 then Exit;
  InterlockedIncrement(ReadyCount);
  Result := 13;
  if WaitForSingleObject(Gate, 30000) <> WAIT_OBJECT_0 then Exit;
  for Iteration := 1 to 100 do
  begin
    Result := 14;
    if RustWork(10000) <> 50035000 then Exit;
    Result := 15;
    if RustTlsTick <> UInt64(8 + Iteration) then Exit;
  end;
  Result := 0;
end;

{$IFDEF DELPHI_RUST_ALLOCATOR}
var
  SavedManager: TMemoryManagerEx;
  FailOnce: Boolean;

function FailingGetMem(Size: NativeInt): Pointer;
begin
  if FailOnce then
  begin
    FailOnce := False;
    Exit(nil);
  end;
  Result := SavedManager.GetMem(Size);
end;

procedure CheckAllocatorFailure;
var
  Manager: TMemoryManagerEx;
  Block: Pointer;
begin
  GetMemoryManager(SavedManager);
  Manager := SavedManager;
  Manager.GetMem := FailingGetMem;
  FailOnce := True;
  SetMemoryManager(Manager);
  try
    Block := DelphiRustAlloc(64, 8);
  finally
    SetMemoryManager(SavedManager);
  end;
  if Block <> nil then Halt(27);
  Block := DelphiRustAlloc(High(NativeUInt), 1);
  if Block <> nil then Halt(28);
  Writeln('Rust allocator failure: nil, ceiling: nil');
end;
{$ENDIF}

var
  I, J: Integer;
  ThreadId, ExitCode: DWORD;
  Actual: UInt64;
  Started: UInt64;
  ScaleValue: Double;
  HalfValue: Single;
  MeasureValue: TRustMeasure;
begin
{$IFDEF DELPHI_RUST_ALLOCATOR}
  System.IsMultiThread := True;
{$ENDIF}
  SetErrorMode(SEM_FAILCRITICALERRORS or SEM_NOGPFAULTERRORBOX);
  BindImports;
{$IFDEF CPUX64}
  Writeln('Static Rust unwind records=', (NativeUInt(RustUnwindEndAddress) - NativeUInt(RustUnwindStartAddress)) div 12);
{$ENDIF}
  EmutlsSlot := FlsAlloc(@ReleaseEmutls);
  if EmutlsSlot = High(DWORD) then Halt(75);
  if (ParamCount <> 0) and (ParamStr(1) = '--panic') then
  begin
    Writeln('Invoking deliberate Rust panic');
    Flush(Output);
    RustForcePanic;
    Halt(90);
  end;
  if RustAdd(20, 22) <> 42 then Halt(1);
  ScaleValue := RustScale(1.5, 2.0);
  HalfValue := RustHalf(9.0);
  MeasureValue := RustMeasureMake(12.5, 37);
  if ScaleValue <> 3.0 then Halt(29);
  if Abs(HalfValue - 4.5) > 0.0001 then Halt(30);
  if (MeasureValue.Value <> 12.5) or (MeasureValue.Count <> 37) then Halt(31);
  Writeln('Float probe passed: scale=3 half=4.5 measure=12.5,37');
{$IFDEF CPUX64}
  RustStackProbe(@StackCallback);
{$ENDIF}
  for I := 1 to 100 do
  begin
    Actual := RustWork(10000);
    if Actual <> 50035000 then Halt(2);
  end;
  if RustWork(0) <> 0 then Halt(3);
  if RustTlsTick <> 8 then Halt(4);
  if (RustTlsAddress and 63) <> 0 then Halt(5);
  Gate := CreateEvent(nil, True, False, nil);
  if Gate = 0 then Halt(6);
  for I := 0 to ThreadCount-1 do
  begin
    ThreadHandles[I] := CreateThread(nil, 0, @Worker, Pointer(NativeInt(I)), 0, ThreadId);
    if ThreadHandles[I] = 0 then Halt(7);
  end;
  Started := GetTickCount64;
  while InterlockedCompareExchange(ReadyCount, 0, 0) <> ThreadCount do
  begin
    if GetTickCount64 - Started > 30000 then Halt(21);
    Sleep(1);
  end;
  SetEvent(Gate);
  if WaitForMultipleObjects(ThreadCount, @ThreadHandles[0], True, 30000) <> WAIT_OBJECT_0 then Halt(8);
  for I := 0 to ThreadCount-1 do
  begin
    if not GetExitCodeThread(ThreadHandles[I], ExitCode) then Halt(9);
    Results[I] := ExitCode;
    if ExitCode <> 0 then Halt(ExitCode);
    CloseHandle(ThreadHandles[I]);
    if Addresses[I] = RustTlsAddress then Halt(16);
    for J := 0 to I-1 do
      if Addresses[I] = Addresses[J] then Halt(17);
  end;
  CloseHandle(Gate);
  if RustTlsTick <> 9 then Halt(18);
  if not FlsFree(EmutlsSlot) then Halt(19);
  if (EmutlsAllocated < ThreadCount + 1) or (EmutlsAllocated <> EmutlsFreed) then Halt(20);
  Writeln('Delphi ', SizeOf(Pointer)*8, '-bit: 900 String/Vec cycles passed');
  Writeln('8 worker threads: TLS isolation and 64-byte alignment passed');
  Writeln('Emulated TLS allocations=', EmutlsAllocated, ', freed=', EmutlsFreed);
{$IFDEF DELPHI_RUST_ALLOCATOR}
  CheckAllocatorFailure;
  if RustAllocCount = 0 then Halt(22);
  if RustDeallocCount = 0 then Halt(23);
  if RustAllocCount <> RustDeallocCount then Halt(24);
  if RustReallocCount = 0 then Halt(25);
  Writeln('Rust global allocator via Delphi: allocs=', RustAllocCount, ' deallocs=', RustDeallocCount, ' reallocs=', RustReallocCount);
{$ENDIF}
end.
