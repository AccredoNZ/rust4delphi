{$IFDEF DELPHI_RUST_ALLOCATOR}
var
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

// The TLS index of the module. Rust and C code read it to find their
// thread-local values.
var
  _tls_index: Cardinal;

// Delphi gives a module a TLS directory only if the module has a threadvar.
threadvar
  DelphiRustTlsAnchor: Byte;

// The table that the kit adds to the Rust object. The step after linking sets
// the integer that follows its 16-byte magic.
procedure DelphiRustTlsTable; external name 'rust_tls_table';

// Call this before any Rust code runs.
procedure DelphiRustInitializeTls;
const
  Message: AnsiString = 'This executable is missing the rust4delphi step that ' +
    'follows the Delphi link. Build it with rust4delphi.';
var
  Written: DWORD;
begin
  if PCardinal(PByte(@DelphiRustTlsTable) + 16)^ = 0 then
  begin
{$IF Declared(Exception)}
    raise Exception.Create(string(Message));
{$ELSE}
    WriteFile(GetStdHandle(STD_ERROR_HANDLE), PAnsiChar(Message)^, Length(Message), Written, nil);
    ExitProcess(73);
{$IFEND}
  end;
  DelphiRustTlsAnchor := 0;
  _tls_index := SysInit.TlsIndex;
end;

function memcpy(Dest, Src: Pointer; Count: NativeUInt): Pointer; cdecl;
  external 'msvcrt.dll' name 'memcpy';
function memset(Dest: Pointer; Value: Integer; Count: NativeUInt): Pointer; cdecl;
  external 'msvcrt.dll' name 'memset';
function memcmp(A, B: PByte; Count: NativeUInt): Integer; cdecl;
  external 'msvcrt.dll' name 'memcmp';
function memmove(Dest, Src: Pointer; Count: NativeUInt): Pointer; cdecl;
  external 'msvcrt.dll' name 'memmove';
function wcslen(S: PWideChar): NativeUInt; cdecl;
  external 'msvcrt.dll' name 'wcslen';
function strlen(S: PByte): NativeUInt; cdecl;
  external 'msvcrt.dll' name 'strlen';

procedure __CxxFrameHandler3; external 'msvcrt.dll' name '__CxxFrameHandler3';

// Stack cookie support for C code that MSVC compiles with /GS. The MSVC CRT
// normally supplies these names. Each startup calls DelphiRustInitializeStackCookie
// before any C code runs.
var
  __security_cookie: NativeUInt = {$IFDEF CPUX64}$00002B992DDFA232{$ELSE}$BB40E64E{$ENDIF};

procedure DelphiRustInitializeStackCookie;
var
  Counter: Int64;
begin
  QueryPerformanceCounter(Counter);
  __security_cookie := __security_cookie xor NativeUInt(Counter) xor GetCurrentThreadId
    {$IFDEF CPUX64} xor (NativeUInt(Counter) shl 32) {$ENDIF};
  {$IFDEF CPUX64}
  // The top 16 bits stay zero, as in the MSVC CRT.
  __security_cookie := __security_cookie and $0000FFFFFFFFFFFF;
  {$ENDIF}
end;

// MSVC passes the frame's cookie in RCX (x64) or ECX (x86) and expects every
// register to be unchanged.
procedure __security_check_cookie;
asm
  {$IFDEF CPUX64}
  .NOFRAME
  CMP RCX, [REL __security_cookie]
  {$ELSE}
  CMP ECX, [__security_cookie]
  {$ENDIF}
  JNE @@Fail
  RET
@@Fail:
  MOV ECX, 2 // FAST_FAIL_STACK_COOKIE_CHECK_FAILURE
  INT $29
end;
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
