program stackprobe;
{$APPTYPE CONSOLE}
uses Winapi.Windows, System.SysUtils;
{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}

type
  TStackCallback = function: Cardinal; cdecl;

function RustStackInner(Callback: TStackCallback): Cardinal; cdecl; external name '_rust_stack_inner';
function RustStackOuter(Callback: TStackCallback): Cardinal; cdecl; external name '_rust_stack_outer';
function RustStackEndMarker: Cardinal; cdecl; external name '_rust_stack_end_marker';
procedure RustForcePanic; cdecl; external name '_rust_force_panic';

var
  Frames: array[0..15] of Pointer;
  FrameCount, I: Word;
  ModuleBase: NativeUInt;

function RtlCaptureStackBackTrace(FramesToSkip, FramesToCapture: DWORD;
  BackTrace: PPointer; BackTraceHash: PDWORD): Word; stdcall;
  external 'kernel32.dll' name 'RtlCaptureStackBackTrace';

function CaptureFromRust: Cardinal; cdecl;
var
  J: Integer;
begin
  FrameCount := RtlCaptureStackBackTrace(0, Length(Frames), @Frames[0], nil);
  Writeln('Captured frames=', FrameCount);
  for J := 0 to FrameCount - 1 do
    Writeln('frame[', J, ']=RVA 0x', IntToHex(NativeUInt(Frames[J]) - ModuleBase, 8));
  Result := FrameCount;
end;

begin
{$IFDEF DELPHI_RUST_ALLOCATOR}
  System.IsMultiThread := True;
{$ENDIF}
  SetErrorMode(SEM_FAILCRITICALERRORS or SEM_NOGPFAULTERRORBOX);
  BindImports;
  EmutlsSlot := FlsAlloc(@ReleaseEmutls);
  if EmutlsSlot = High(DWORD) then Halt(75);
  if (ParamCount = 1) and (ParamStr(1) = '--panic') then
  begin
    Writeln('Invoking deliberate Rust panic');
    Flush(Output);
    RustForcePanic;
    Halt(90);
  end;
  ModuleBase := NativeUInt(GetModuleHandle(nil));
  Writeln('module-base=0x', IntToHex(ModuleBase, 8));
  Writeln('rust_stack_inner=RVA 0x', IntToHex(NativeUInt(@RustStackInner) - ModuleBase, 8));
  Writeln('rust_stack_outer=RVA 0x', IntToHex(NativeUInt(@RustStackOuter) - ModuleBase, 8));
  Writeln('rust_stack_end_marker=RVA 0x', IntToHex(NativeUInt(@RustStackEndMarker) - ModuleBase, 8));
  if RustStackEndMarker <> 0 then Halt(78);
  if RustStackOuter(@CaptureFromRust) < 3 then Halt(77);
  if not FlsFree(EmutlsSlot) then Halt(76);
end.
