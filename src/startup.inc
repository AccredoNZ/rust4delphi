var
  DelphiRustInitialized: Boolean;

{$IFDEF CPUX64}
procedure DelphiRustUnwindStart; external name 'rust_unwind_start';
procedure DelphiRustUnwindEnd; external name 'rust_unwind_end';

function DelphiRustUnwindStartAddress: Pointer; assembler;
asm
  LEA RAX, DelphiRustUnwindStart
end;

function DelphiRustUnwindEndAddress: Pointer; assembler;
asm
  LEA RAX, DelphiRustUnwindEnd
end;
{$ENDIF}

procedure DelphiRustInitialize;
begin
  if DelphiRustInitialized then Exit;
  {$IFDEF DELPHI_RUST_ALLOCATOR}
  System.IsMultiThread := True;
  {$ENDIF}
  BindImports;
  {$IFDEF CPUX64}
  if NativeUInt(DelphiRustUnwindEndAddress) <= NativeUInt(DelphiRustUnwindStartAddress) then
    raise Exception.Create('Rust unwind table is empty');
  {$ENDIF}
  EmutlsSlot := FlsAlloc(@ReleaseEmutls);
  if EmutlsSlot = High(DWORD) then RaiseLastOSError;
  DelphiRustInitialized := True;
end;

procedure DelphiRustFinalize;
begin
  if not DelphiRustInitialized then Exit;
  if not FlsFree(EmutlsSlot) then RaiseLastOSError;
  DelphiRustInitialized := False;
end;
