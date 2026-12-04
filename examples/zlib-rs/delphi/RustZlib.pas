unit RustZlib;

{$Q-}
{$R-}

interface

uses
  System.SysUtils, System.Classes, System.ZLib;

type
  TRustZlibFormat = (rzfZlib, rzfRaw, rzfGzip);

const
  RustZlibSymbolPrefix = {$IFDEF WIN64}''{$ELSE}'_'{$ENDIF};

{$IFDEF WIN64}
var
  RustZlibUnwindRecords: NativeUInt;
{$ENDIF}

function RustZlibCompress(const Data: TBytes; Format: TRustZlibFormat; Level: Integer;
  out Output: TBytes): Integer;
function RustZlibDecompress(const Data: TBytes; Format: TRustZlibFormat; out Output: TBytes;
  SizeHint: NativeUInt = 0): Integer;

function rszng_deflateInit2_(var strm: z_stream; level, method, windowBits, memLevel, strategy: Integer;
  version: MarshaledAString; stream_size: Integer): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rszng_deflateInit2_';
function rszng_deflate(var strm: z_stream; flush: Integer): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rszng_deflate';
function rszng_deflateEnd(var strm: z_stream): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rszng_deflateEnd';
function rszng_deflateBound(var strm: z_stream; sourceLen: LongWord): LongWord; cdecl;
  external name RustZlibSymbolPrefix + 'rszng_deflateBound';
function rszng_inflateInit2_(var strm: z_stream; windowBits: Integer;
  version: MarshaledAString; stream_size: Integer): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rszng_inflateInit2_';
function rszng_inflate(var strm: z_stream; flush: Integer): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rszng_inflate';
function rszng_inflateEnd(var strm: z_stream): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rszng_inflateEnd';

type
  TRustZlibCompressionStream = class(TStream)
  private
    FStream: TStream;
    FStreamStartPos: Int64;
    FStreamPos: Int64;
    FOnProgress: TNotifyEvent;
    FHandle: Pointer;
    FBuffer: TBytes;
    FNextIn: PByte;
    FAvailIn: Cardinal;
    FNextOut: PByte;
    FAvailOut: Cardinal;
    FZTotalIn: LongWord;
    FZTotalOut: LongWord;
    FTotalIn: Int64;
    FTotalOut: Int64;
    function GetCompressionRate: Single;
    function Deflate(Flush: Integer): Integer;
  protected
    function GetSize: Int64; override;
    procedure DoProgress; dynamic;
  public
    constructor Create(Dest: TStream); overload;
    constructor Create(Dest: TStream; CompressionLevel: TZCompressionLevel; WindowBits: Integer); overload;
    constructor Create(CompressionLevel: TCompressionLevel; Dest: TStream); overload;
    constructor Create(Dest: TStream; Level: Integer; WindowBits: Integer); overload;
    destructor Destroy; override;
    function Read(var Buffer; Count: Longint): Longint; override;
    function Write(const Buffer; Count: Longint): Longint; override;
    function Seek(const Offset: Int64; Origin: TSeekOrigin): Int64; override;
    property CompressionRate: Single read GetCompressionRate;
    property OnProgress: TNotifyEvent read FOnProgress write FOnProgress;
  end;

  TRustZlibDecompressionStream = class(TStream)
  private
    FStream: TStream;
    FStreamStartPos: Int64;
    FStreamPos: Int64;
    FOnProgress: TNotifyEvent;
    FHandle: Pointer;
    FBuffer: TBytes;
    FNextIn: PByte;
    FAvailIn: Cardinal;
    FNextOut: PByte;
    FAvailOut: Cardinal;
    FZTotalOut: LongWord;
    FOwnsStream: Boolean;
    FSize: Int64;
    FTotalOut: Int64;
    function Inflate: Integer;
  protected
    function GetSize: Int64; override;
    procedure DoProgress; dynamic;
  public
    constructor Create(Source: TStream); overload;
    constructor Create(Source: TStream; WindowBits: Integer); overload;
    constructor Create(Source: TStream; WindowBits: Integer; OwnsStream: Boolean); overload;
    destructor Destroy; override;
    function Read(var Buffer; Count: Longint): Longint; override;
    function Write(const Buffer; Count: Longint): Longint; override;
    function Seek(const Offset: Int64; Origin: TSeekOrigin): Int64; override;
    property OnProgress: TNotifyEvent read FOnProgress write FOnProgress;
  end;

implementation

uses
  Winapi.Windows;

{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}

const
  MaxOutputCapacity = $40000000;
  MinOutputCapacity = $10000;

function rustzlib_compress_bound(input_len: NativeUInt): NativeUInt; cdecl;
  external name RustZlibSymbolPrefix + 'rustzlib_compress_bound';
function rustzlib_compress(input: PByte; input_len: NativeUInt; output: PByte; output_cap: NativeUInt;
  var output_len: NativeUInt; format, level: Integer): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rustzlib_compress';
function rustzlib_decompress(input: PByte; input_len: NativeUInt; output: PByte; output_cap: NativeUInt;
  var output_len: NativeUInt; format: Integer): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rustzlib_decompress';
function rustzlib_deflate_new(level, window_bits: Integer): Pointer; cdecl;
  external name RustZlibSymbolPrefix + 'rustzlib_deflate_new';
function rustzlib_deflate_chunk(handle: Pointer; input: PByte; input_len: NativeUInt;
  var input_used: NativeUInt; output: PByte; output_cap: NativeUInt; var output_used: NativeUInt;
  flush: Integer): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rustzlib_deflate_chunk';
procedure rustzlib_deflate_free(handle: Pointer); cdecl;
  external name RustZlibSymbolPrefix + 'rustzlib_deflate_free';
function rustzlib_inflate_new(window_bits: Integer): Pointer; cdecl;
  external name RustZlibSymbolPrefix + 'rustzlib_inflate_new';
function rustzlib_inflate_chunk(handle: Pointer; input: PByte; input_len: NativeUInt;
  var input_used: NativeUInt; output: PByte; output_cap: NativeUInt;
  var output_used: NativeUInt): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rustzlib_inflate_chunk';
function rustzlib_inflate_reset(handle: Pointer): Integer; cdecl;
  external name RustZlibSymbolPrefix + 'rustzlib_inflate_reset';
procedure rustzlib_inflate_free(handle: Pointer); cdecl;
  external name RustZlibSymbolPrefix + 'rustzlib_inflate_free';

{$IFDEF WIN64}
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

function RustZlibCompress(const Data: TBytes; Format: TRustZlibFormat; Level: Integer;
  out Output: TBytes): Integer;
var
  OutputLength: NativeUInt;
begin
  SetLength(Output, rustzlib_compress_bound(Length(Data)));
  OutputLength := 0;
  Result := rustzlib_compress(PByte(Data), Length(Data), PByte(Output), Length(Output),
    OutputLength, Ord(Format), Level);
  if Result = Z_OK then
    SetLength(Output, OutputLength)
  else
    SetLength(Output, 0);
end;

function RustZlibDecompress(const Data: TBytes; Format: TRustZlibFormat; out Output: TBytes;
  SizeHint: NativeUInt): Integer;
var
  Capacity: NativeUInt;
  OutputLength: NativeUInt;
begin
  Capacity := SizeHint;
  if Capacity < NativeUInt(Length(Data)) * 4 then Capacity := NativeUInt(Length(Data)) * 4;
  if Capacity < MinOutputCapacity then Capacity := MinOutputCapacity;
  if Capacity > MaxOutputCapacity then Capacity := MaxOutputCapacity;
  repeat
    SetLength(Output, Capacity);
    OutputLength := 0;
    Result := rustzlib_decompress(PByte(Data), Length(Data), PByte(Output), Capacity,
      OutputLength, Ord(Format));
    if (Result <> Z_BUF_ERROR) or (Capacity >= MaxOutputCapacity) then Break;
    Capacity := Capacity * 2;
    if Capacity > MaxOutputCapacity then Capacity := MaxOutputCapacity;
  until False;
  if Result = Z_OK then
    SetLength(Output, OutputLength)
  else
    SetLength(Output, 0);
end;

function StreamCompressCheck(Code: Integer): Integer;
begin
  Result := Code;
  if Code < 0 then
    raise EZCompressionError.Create(string(_z_errmsg[2 - Code])) at ReturnAddress;
end;

function StreamCompressCheckWithoutBufferError(Code: Integer): Integer;
begin
  Result := Code;
  if Code < 0 then
    if Code <> Z_BUF_ERROR then
      raise EZCompressionError.Create(string(_z_errmsg[2 - Code])) at ReturnAddress;
end;

function StreamDecompressCheck(Code: Integer): Integer;
begin
  Result := Code;
  if (Code < 0) or (Code = Z_NEED_DICT) then
    raise EZDecompressionError.Create(string(_z_errmsg[2 - Code])) at ReturnAddress;
end;

function StreamDecompressCheckWithoutBufferError(Code: Integer): Integer;
begin
  Result := Code;
  if (Code < 0) or (Code = Z_NEED_DICT) then
    if Code <> Z_BUF_ERROR then
      raise EZDecompressionError.Create(string(_z_errmsg[2 - Code])) at ReturnAddress;
end;

procedure UpdateVal(Prev, Cur: LongWord; var Val: Int64);
begin
  if Cur < Prev then
    Val := Val + Int64((High(LongWord) - Prev) + Cur)
  else
    Val := Val + Int64(Cur - Prev);
end;

{ TRustZlibCompressionStream }

constructor TRustZlibCompressionStream.Create(Dest: TStream);
begin
  Create(Dest, zcDefault, 15);
end;

constructor TRustZlibCompressionStream.Create(Dest: TStream; CompressionLevel: TZCompressionLevel;
  WindowBits: Integer);
begin
  Create(Dest, Integer(ZLevels[CompressionLevel]), WindowBits);
end;

constructor TRustZlibCompressionStream.Create(CompressionLevel: TCompressionLevel; Dest: TStream);
begin
  Create(Dest, TZCompressionLevel(Byte(CompressionLevel)), 15);
end;

constructor TRustZlibCompressionStream.Create(Dest: TStream; Level: Integer; WindowBits: Integer);
begin
  inherited Create;
  FStream := Dest;
  FStreamStartPos := Dest.Position;
  FStreamPos := FStreamStartPos;
  SetLength(FBuffer, $10000);

  FNextOut := @FBuffer[0];
  FAvailOut := Length(FBuffer);

  FHandle := rustzlib_deflate_new(Level, WindowBits);
  if FHandle = nil then
    StreamCompressCheck(Z_STREAM_ERROR)
  else
    StreamCompressCheck(Z_OK);
end;

destructor TRustZlibCompressionStream.Destroy;
begin
  if FHandle <> nil then
  begin
    FNextIn := nil;
    FAvailIn := 0;

    try
      if FStream.Position <> FStreamPos then FStream.Position := FStreamPos;

      while StreamCompressCheckWithoutBufferError(Deflate(Z_FINISH)) <> Z_STREAM_END do
      begin
        FStream.WriteBuffer(FBuffer, Length(FBuffer) - Integer(FAvailOut));

        FNextOut := @FBuffer[0];
        FAvailOut := Length(FBuffer);
      end;

      if Integer(FAvailOut) < Length(FBuffer) then
      begin
        FStream.WriteBuffer(FBuffer, Length(FBuffer) - Integer(FAvailOut));
      end;
    finally
      rustzlib_deflate_free(FHandle);
      FHandle := nil;
    end;
  end;

  inherited Destroy;
end;

function TRustZlibCompressionStream.Deflate(Flush: Integer): Integer;
var
  InputUsed: NativeUInt;
  OutputUsed: NativeUInt;
begin
  Result := rustzlib_deflate_chunk(FHandle, FNextIn, FAvailIn, InputUsed, FNextOut, FAvailOut,
    OutputUsed, Flush);
  Inc(FNextIn, InputUsed);
  Dec(FAvailIn, Cardinal(InputUsed));
  Inc(FNextOut, OutputUsed);
  Dec(FAvailOut, Cardinal(OutputUsed));
  Inc(FZTotalIn, LongWord(InputUsed));
  Inc(FZTotalOut, LongWord(OutputUsed));
end;

procedure TRustZlibCompressionStream.DoProgress;
begin
  if Assigned(FOnProgress) then FOnProgress(Self);
end;

function TRustZlibCompressionStream.Read(var Buffer; Count: Longint): Longint;
begin
  raise EZCompressionError.Create(SZInvalid);
end;

function TRustZlibCompressionStream.Write(const Buffer; Count: Longint): Longint;
var
  PrevTotalIn: LongWord;
  PrevTotalOut: LongWord;
begin
  FNextIn := @Buffer;
  FAvailIn := Count;

  while FAvailIn > 0 do
  begin
    PrevTotalIn := FZTotalIn;
    PrevTotalOut := FZTotalOut;
    try
      StreamCompressCheckWithoutBufferError(Deflate(Z_NO_FLUSH));
    finally
      UpdateVal(PrevTotalIn, FZTotalIn, FTotalIn);
      UpdateVal(PrevTotalOut, FZTotalOut, FTotalOut);
    end;

    if FAvailOut = 0 then
    begin
      if FStream.Position <> FStreamPos then FStream.Position := FStreamPos;
      FStream.WriteBuffer(FBuffer, Length(FBuffer));
      Inc(FStreamPos, Length(FBuffer));

      FNextOut := @FBuffer[0];
      FAvailOut := Length(FBuffer);

      DoProgress;
    end;
  end;

  Result := Count;
end;

function TRustZlibCompressionStream.GetSize: Int64;
begin
  Result := FTotalIn;
end;

function TRustZlibCompressionStream.Seek(const Offset: Int64; Origin: TSeekOrigin): Int64;

  procedure Error;
  begin
    raise EZCompressionError.Create(SZInvalid);
  end;

begin
  case Origin of
    soBeginning:
      if FTotalIn <> Offset then
        Error;
    soCurrent, soEnd:
      if Offset <> 0 then
        Error;
  end;
  Result := FTotalIn;
end;

function TRustZlibCompressionStream.GetCompressionRate: Single;
begin
  if FTotalIn = 0 then Result := 0
  else Result := (1.0 - (FTotalOut / FTotalIn)) * 100.0;
end;

{ TRustZlibDecompressionStream }

constructor TRustZlibDecompressionStream.Create(Source: TStream);
begin
  Create(Source, 15, False);
end;

constructor TRustZlibDecompressionStream.Create(Source: TStream; WindowBits: Integer);
begin
  Create(Source, WindowBits, False);
end;

constructor TRustZlibDecompressionStream.Create(Source: TStream; WindowBits: Integer;
  OwnsStream: Boolean);
begin
  inherited Create;
  FStream := Source;
  FStreamStartPos := Source.Position;
  FStreamPos := FStreamStartPos;
  SetLength(FBuffer, $10000);

  FOwnsStream := OwnsStream;
  FSize := -1;
  FNextIn := @FBuffer[0];
  FAvailIn := 0;

  FHandle := rustzlib_inflate_new(WindowBits);
  if FHandle = nil then
    StreamDecompressCheckWithoutBufferError(Z_STREAM_ERROR)
  else
    StreamDecompressCheckWithoutBufferError(Z_OK);
end;

destructor TRustZlibDecompressionStream.Destroy;
begin
  if FHandle <> nil then
  begin
    rustzlib_inflate_free(FHandle);
    FHandle := nil;
  end;
  if FOwnsStream then
    FStream.Free
  else
    try
      FStream.Position := FStreamPos - FAvailIn;
    except
    end;
  inherited Destroy;
end;

function TRustZlibDecompressionStream.Inflate: Integer;
var
  InputUsed: NativeUInt;
  OutputUsed: NativeUInt;
begin
  Result := rustzlib_inflate_chunk(FHandle, FNextIn, FAvailIn, InputUsed, FNextOut, FAvailOut,
    OutputUsed);
  Inc(FNextIn, InputUsed);
  Dec(FAvailIn, Cardinal(InputUsed));
  Inc(FNextOut, OutputUsed);
  Dec(FAvailOut, Cardinal(OutputUsed));
  Inc(FZTotalOut, LongWord(OutputUsed));
end;

procedure TRustZlibDecompressionStream.DoProgress;
begin
  if Assigned(FOnProgress) then FOnProgress(Self);
end;

function TRustZlibDecompressionStream.Read(var Buffer; Count: Longint): Longint;
var
  ZResult: Integer;
  PrevTotalOut: LongWord;
begin
  FNextOut := @Buffer;
  FAvailOut := Count;

  ZResult := Z_OK;

  while (FAvailOut > 0) and (ZResult <> Z_STREAM_END) and (ZResult <> Z_BUF_ERROR) do
  begin
    if FAvailIn = 0 then
    begin
      if FStream.Position <> FStreamPos then FStream.Position := FStreamPos;
      FAvailIn := FStream.Read(FBuffer, Length(FBuffer));
      Inc(FStreamPos, FAvailIn);

      FNextIn := @FBuffer[0];

      DoProgress;
    end;

    PrevTotalOut := FZTotalOut;
    try
      ZResult := StreamDecompressCheckWithoutBufferError(Inflate);
    finally
      UpdateVal(PrevTotalOut, FZTotalOut, FTotalOut);
    end;
  end;

  if (ZResult = Z_STREAM_END) and (FAvailIn > 0) then
  begin
    Dec(FStreamPos, FAvailIn);

    FAvailIn := 0;
  end;

  Result := NativeUInt(Count) - FAvailOut;
end;

function TRustZlibDecompressionStream.Write(const Buffer; Count: Longint): Longint;
begin
  raise EZDecompressionError.Create(SZInvalid);
end;

function TRustZlibDecompressionStream.GetSize: Int64;
begin
  if FSize = -1 then
    FSize := inherited GetSize;
  Result := FSize;
end;

function TRustZlibDecompressionStream.Seek(const Offset: Int64; Origin: TSeekOrigin): Int64;
const
  BufSize = 8192;
var
  Buf: TBytes;
  I: Integer;
  LocalOffset: Int64;
begin
  if (NativeUInt(Offset) < FTotalOut) and (Origin = soBeginning) then
  begin
    StreamDecompressCheck(rustzlib_inflate_reset(FHandle));

    FNextIn := @FBuffer[0];
    FAvailIn := 0;
    FTotalOut := 0;
    FZTotalOut := 0;

    FStream.Position := FStreamStartPos;
    FStreamPos := FStreamStartPos;
  end;
  if ((Offset >= 0) and (Origin = soCurrent)) or
    (((NativeUInt(Offset) >= FTotalOut)) and (Origin = soBeginning)) then
  begin
    LocalOffset := Offset;
    if Origin = soBeginning then Dec(LocalOffset, FTotalOut);

    if LocalOffset > 0 then
    begin
      SetLength(Buf, BufSize);
      for I := 1 to LocalOffset div BufSize do ReadBuffer(Buf, BufSize);
      ReadBuffer(Buf, LocalOffset mod BufSize);
    end;
  end
  else if (Offset = 0) and (Origin = soEnd) then
  begin
    SetLength(Buf, BufSize);
    while Read(Buf, 0, BufSize) > 0 do ;
  end
  else raise EZDecompressionError.Create(SZInvalid);

  Result := FTotalOut;
end;

initialization
  BindImports;
  {$IFDEF WIN64}
  RustZlibUnwindRecords := (NativeUInt(RustUnwindEndAddress) - NativeUInt(RustUnwindStartAddress)) div 12;
  {$ENDIF}
  EmutlsSlot := FlsAlloc(@ReleaseEmutls);
  if EmutlsSlot = High(DWORD) then Halt(75);

finalization
  FlsFree(EmutlsSlot);

end.
