type
  PEmutlsControl = ^TEmutlsControl;
  TEmutlsControl = record
    Size: NativeUInt;
    Alignment: NativeUInt;
    Index: NativeUInt;
    InitialValue: Pointer;
  end;
  PEmutlsNode = ^TEmutlsNode;
  TEmutlsNode = record
    Next: PEmutlsNode;
    Control: PEmutlsControl;
    Data: Pointer;
  end;
var
  EmutlsSlot: DWORD;
  EmutlsAllocated: Longint;
  EmutlsFreed: Longint;
{$IFDEF DELPHI_RUST_ALLOCATOR}
  RustAllocCount: Longint;
  RustDeallocCount: Longint;
  RustReallocCount: Longint;
{$ENDIF}

{$IFDEF DELPHI_RUST_ALLOCATOR}
{ Rust's #[global_allocator] routes all Vec/String/Box heap traffic through
  these exports, so it shares Delphi's memory manager instead of the OS heap.
  The true block start is stored just before the aligned pointer handed to Rust.
  The host and every allocator export set System.IsMultiThread so FastMM
  enables its own synchronization before raw CreateThread workers allocate. }
function DelphiRustAllocAligned(Size, Align: NativeUInt): Pointer;
var
  Total: NativeUInt;
  Base: Pointer;
  Aligned: PByte;
begin
  if (Align > NativeUInt(High(NativeInt)) - SizeOf(Pointer)) or
    (Size > NativeUInt(High(NativeInt)) - SizeOf(Pointer) - Align) then Exit(nil);
  Total := Size + Align + SizeOf(Pointer);
  Base := GetMemory(NativeInt(Total));
  if Base = nil then Exit(nil);
  Aligned := PByte((NativeUInt(Base) + SizeOf(Pointer) + Align - 1) and not (Align - 1));
  PPointer(Aligned - SizeOf(Pointer))^ := Base;
  InterlockedIncrement(RustAllocCount);
  Result := Aligned;
end;

procedure DelphiRustDeallocAligned(Ptr: Pointer);
var
  Base: Pointer;
begin
  if Ptr = nil then Exit;
  Base := PPointer(PByte(Ptr) - SizeOf(Pointer))^;
  FreeMem(Base);
  InterlockedIncrement(RustDeallocCount);
end;

function DelphiRustAlloc(Size, Align: NativeUInt): Pointer; cdecl;
begin
  System.IsMultiThread := True;
  Result := DelphiRustAllocAligned(Size, Align);
end;

function DelphiRustAllocZeroed(Size, Align: NativeUInt): Pointer; cdecl;
begin
  System.IsMultiThread := True;
  Result := DelphiRustAlloc(Size, Align);
  if Result <> nil then FillChar(Result^, Size, 0);
end;

procedure DelphiRustDealloc(Ptr: Pointer; Size, Align: NativeUInt); cdecl;
begin
  System.IsMultiThread := True;
  DelphiRustDeallocAligned(Ptr);
end;

function DelphiRustRealloc(Ptr: Pointer; OldSize, Align, NewSize: NativeUInt): Pointer; cdecl;
var
  CopySize: NativeUInt;
begin
  System.IsMultiThread := True;
  Result := DelphiRustAllocAligned(NewSize, Align);
  if (Result <> nil) and (Ptr <> nil) then
  begin
    if OldSize < NewSize then CopySize := OldSize else CopySize := NewSize;
    Move(Ptr^, Result^, CopySize);
    DelphiRustDeallocAligned(Ptr);
  end;
  InterlockedIncrement(RustReallocCount);
end;
{$ENDIF}

procedure ReleaseEmutls(Value: Pointer); stdcall;
var
  Node, Next: PEmutlsNode;
begin
  Node := Value;
  while Node <> nil do
  begin
    Next := Node.Next;
    HeapFree(GetProcessHeap, 0, Node);
    InterlockedIncrement(EmutlsFreed);
    Node := Next;
  end;
end;

function __emutls_get_address(Control: PEmutlsControl): Pointer; cdecl;
var
  Head, Node: PEmutlsNode;
  Alignment, AllocationSize: NativeUInt;
begin
  Head := FlsGetValue(EmutlsSlot);
  Node := Head;
  while Node <> nil do
  begin
    if Node.Control = Control then Exit(Node.Data);
    Node := Node.Next;
  end;
  Alignment := Control.Alignment;
  if (Alignment = 0) or ((Alignment and (Alignment - 1)) <> 0) then ExitProcess(71);
  if Control.Size > High(NativeUInt) - SizeOf(TEmutlsNode) - Alignment then ExitProcess(72);
  AllocationSize := SizeOf(TEmutlsNode) + Alignment - 1 + Control.Size;
  Node := HeapAlloc(GetProcessHeap, HEAP_ZERO_MEMORY, AllocationSize);
  if Node = nil then ExitProcess(73);
  Node.Next := Head;
  Node.Control := Control;
  Node.Data := Pointer((NativeUInt(Node) + SizeOf(TEmutlsNode) + Alignment - 1) and not (Alignment - 1));
  if Control.InitialValue <> nil then Move(Control.InitialValue^, Node.Data^, Control.Size);
  if not FlsSetValue(EmutlsSlot, Node) then ExitProcess(74);
  InterlockedIncrement(EmutlsAllocated);
  Result := Node.Data;
end;

function memcpy(Dest, Src: Pointer; Count: NativeUInt): Pointer; cdecl;
  external 'msvcrt.dll' name 'memcpy';
function memset(Dest: Pointer; Value: Integer; Count: NativeUInt): Pointer; cdecl;
  external 'msvcrt.dll' name 'memset';
function memcmp(A, B: PByte; Count: NativeUInt): Integer; cdecl;
  external 'msvcrt.dll' name 'memcmp';
function memmove(Dest, Src: Pointer; Count: NativeUInt): Pointer; cdecl;
  external 'msvcrt.dll' name 'memmove';
function strlen(S: PByte): NativeUInt; cdecl;
  external 'msvcrt.dll' name 'strlen';

procedure __CxxFrameHandler3; external 'msvcrt.dll' name '__CxxFrameHandler3';
{$IFDEF CPUX64}
var
  _fltused: Integer = $9875;
{$ENDIF}
{$IFDEF CPUX86}
var
  __fltused: Integer = $9875;
{$ENDIF}
{$IFDEF CPUX64}
procedure __chkstk; external 'ntdll.dll' name '__chkstk';
{$ENDIF}
{$IFDEF CPUX86}
procedure __chkstk; external 'ntdll.dll' name '_chkstk';
procedure __aulldiv; external 'ntdll.dll' name '_aulldiv';
procedure __aullrem; external 'ntdll.dll' name '_aullrem';
{$ENDIF}
