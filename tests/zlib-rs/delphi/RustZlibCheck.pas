unit RustZlibCheck;

interface

uses
  System.SysUtils, RustZlib;

type
  TRustZlibPathway = (rzpRustApi, rzpRustCApi, rzpDelphiZlib);
  TRustZlibPathways = set of TRustZlibPathway;
  TRustZlibFormats = set of TRustZlibFormat;
  TRustZlibLevels = set of 0..9;
  TRustZlibCheckKind = (rckRoundTrip, rckIdentical, rckDamaged, rckSize);

  TRustZlibCheckRow = record
    Kind: TRustZlibCheckKind;
    FileName: string;
    Format: TRustZlibFormat;
    Level: Integer;
    CompressPathway: TRustZlibPathway;
    DecompressPathway: TRustZlibPathway;
    Passed: Boolean;
    Detail: string;
    PathwaySize: array[TRustZlibPathway] of Integer;
  end;

  TRustZlibCheckTotals = record
    RoundTrips: Integer;
    Identical: Integer;
    Damaged: Integer;
    Sizes: Integer;
    Failures: Integer;
  end;

  TRustZlibCheckCallback = reference to procedure(const Row: TRustZlibCheckRow);

  TRustZlibStreamTotals = record
    Stream: Integer;
    Parity: Integer;
    Failures: Integer;
  end;

  TRustZlibLineCallback = reference to procedure(const Line: string);

const
  RustZlibAllPathways = [rzpRustApi, rzpRustCApi, rzpDelphiZlib];
  RustZlibAllFormats = [rzfZlib, rzfRaw, rzfGzip];
  RustZlibAllLevels = [0..9];

function RustZlibFormatName(Format: TRustZlibFormat): string;
function RustZlibPathwayName(Pathway: TRustZlibPathway): string;
function PathwayCompress(Pathway: TRustZlibPathway; const Data: TBytes; Format: TRustZlibFormat;
  Level: Integer; out Output: TBytes): Integer;
function PathwayDecompress(Pathway: TRustZlibPathway; const Data: TBytes; Format: TRustZlibFormat;
  out Output: TBytes): Integer;
function RunRustZlibCheck(const Files: TArray<string>; Formats: TRustZlibFormats;
  Levels: TRustZlibLevels; Pathways: TRustZlibPathways;
  const Callback: TRustZlibCheckCallback): TRustZlibCheckTotals;
function RunRustZlibStreamCheck(const Files: TArray<string>;
  const Report: TRustZlibLineCallback): TRustZlibStreamTotals;

implementation

uses
  System.Classes, System.Math, System.ZLib;

const
  MaxInflateCapacity = $40000000;
  MinInflateCapacity = $10000;
  DamageCaseCount = 4;
  DamageCaseNames: array[0..DamageCaseCount - 1] of string =
    ('truncate_1', 'truncate_half', 'btype_11', 'checksum_bit');

function RustZlibFormatName(Format: TRustZlibFormat): string;
begin
  case Format of
    rzfZlib: Result := 'zlib';
    rzfRaw: Result := 'raw';
  else
    Result := 'gzip';
  end;
end;

function RustZlibPathwayName(Pathway: TRustZlibPathway): string;
begin
  case Pathway of
    rzpRustApi: Result := 'rust_api';
    rzpRustCApi: Result := 'rust_c_api';
  else
    Result := 'delphi_zlib';
  end;
end;

function WindowBitsOf(Format: TRustZlibFormat): Integer;
begin
  case Format of
    rzfZlib: Result := 15;
    rzfRaw: Result := -15;
  else
    Result := 31;
  end;
end;

function StreamCompress(UseRust: Boolean; const Data: TBytes; Format: TRustZlibFormat;
  Level: Integer; out Output: TBytes): Integer;
var
  Stream: z_stream;
  Bound: LongWord;
begin
  SetLength(Output, 0);
  FillChar(Stream, SizeOf(Stream), 0);
  if UseRust then
    Result := rszng_deflateInit2_(Stream, Level, Z_DEFLATED, WindowBitsOf(Format), 8,
      Z_DEFAULT_STRATEGY, ZLIB_VERSION, SizeOf(z_stream))
  else
    Result := deflateInit2(Stream, Level, Z_DEFLATED, WindowBitsOf(Format), 8, Z_DEFAULT_STRATEGY);
  if Result <> Z_OK then Exit;
  try
    if UseRust then
      Bound := rszng_deflateBound(Stream, Length(Data))
    else
      Bound := deflateBound(Stream, Length(Data));
    SetLength(Output, Bound);
    Stream.next_in := PByte(Data);
    Stream.avail_in := Length(Data);
    Stream.next_out := PByte(Output);
    Stream.avail_out := Length(Output);
    if UseRust then
      Result := rszng_deflate(Stream, Z_FINISH)
    else
      Result := deflate(Stream, Z_FINISH);
    if Result = Z_STREAM_END then
    begin
      SetLength(Output, Stream.total_out);
      Result := Z_OK;
    end
    else
    begin
      SetLength(Output, 0);
      if (Result = Z_OK) or (Result = Z_BUF_ERROR) then Result := Z_BUF_ERROR;
    end;
  finally
    if UseRust then
      rszng_deflateEnd(Stream)
    else
      deflateEnd(Stream);
  end;
end;

function StreamDecompress(UseRust: Boolean; const Data: TBytes; Format: TRustZlibFormat;
  out Output: TBytes): Integer;
var
  Stream: z_stream;
  Capacity, Used: Integer;
  Grown: Int64;
begin
  SetLength(Output, 0);
  FillChar(Stream, SizeOf(Stream), 0);
  if UseRust then
    Result := rszng_inflateInit2_(Stream, WindowBitsOf(Format), ZLIB_VERSION, SizeOf(z_stream))
  else
    Result := inflateInit2(Stream, WindowBitsOf(Format));
  if Result <> Z_OK then Exit;
  try
    Capacity := Length(Data) * 4;
    if Capacity < MinInflateCapacity then Capacity := MinInflateCapacity;
    SetLength(Output, Capacity);
    Stream.next_in := PByte(Data);
    Stream.avail_in := Length(Data);
    Stream.next_out := PByte(Output);
    Stream.avail_out := Capacity;
    repeat
      if Stream.avail_out = 0 then
      begin
        Used := Capacity;
        Grown := Int64(Capacity) * 2;
        if Grown > MaxInflateCapacity then Grown := MaxInflateCapacity;
        if Grown <= Capacity then
        begin
          Result := Z_BUF_ERROR;
          Break;
        end;
        Capacity := Grown;
        SetLength(Output, Capacity);
        Stream.next_out := PByte(Output) + Used;
        Stream.avail_out := Capacity - Used;
      end;
      if UseRust then
        Result := rszng_inflate(Stream, Z_NO_FLUSH)
      else
        Result := inflate(Stream, Z_NO_FLUSH);
    until Result <> Z_OK;
    if Result = Z_STREAM_END then
    begin
      SetLength(Output, Stream.total_out);
      Result := Z_OK;
    end
    else
      SetLength(Output, 0);
  finally
    if UseRust then
      rszng_inflateEnd(Stream)
    else
      inflateEnd(Stream);
  end;
end;

function PathwayCompress(Pathway: TRustZlibPathway; const Data: TBytes; Format: TRustZlibFormat;
  Level: Integer; out Output: TBytes): Integer;
begin
  case Pathway of
    rzpRustApi: Result := RustZlibCompress(Data, Format, Level, Output);
    rzpRustCApi: Result := StreamCompress(True, Data, Format, Level, Output);
  else
    Result := StreamCompress(False, Data, Format, Level, Output);
  end;
end;

function PathwayDecompress(Pathway: TRustZlibPathway; const Data: TBytes; Format: TRustZlibFormat;
  out Output: TBytes): Integer;
begin
  case Pathway of
    rzpRustApi: Result := RustZlibDecompress(Data, Format, Output);
    rzpRustCApi: Result := StreamDecompress(True, Data, Format, Output);
  else
    Result := StreamDecompress(False, Data, Format, Output);
  end;
end;

function ReadAllBytes(const FileName: string): TBytes;
var
  Stream: TFileStream;
begin
  Stream := TFileStream.Create(FileName, fmOpenRead or fmShareDenyWrite);
  try
    SetLength(Result, Stream.Size);
    if Length(Result) > 0 then Stream.ReadBuffer(Result[0], Length(Result));
  finally
    Stream.Free;
  end;
end;

function SameBytes(const A, B: TBytes): Boolean;
begin
  Result := (Length(A) = Length(B)) and ((Length(A) = 0) or CompareMem(Pointer(A), Pointer(B), Length(A)));
end;

function FirstDifference(const A, B: TBytes): Integer;
var
  Count: Integer;
begin
  Count := Length(A);
  if Length(B) < Count then Count := Length(B);
  Result := 0;
  while (Result < Count) and (A[Result] = B[Result]) do Inc(Result);
end;

function MakeDamaged(const Compressed: TBytes; Format: TRustZlibFormat; CaseIndex: Integer;
  out Damaged: TBytes): Boolean;
var
  Offset: Integer;
begin
  Result := False;
  SetLength(Damaged, 0);
  if (Format = rzfGzip) and ((Length(Compressed) < 18) or (Compressed[3] <> 0)) then Exit;
  case CaseIndex of
    0:
      begin
        if Length(Compressed) < 1 then Exit;
        Damaged := Copy(Compressed, 0, Length(Compressed) - 1);
      end;
    1:
      Damaged := Copy(Compressed, 0, Length(Compressed) div 2);
    2:
      begin
        case Format of
          rzfRaw: Offset := 0;
          rzfZlib: Offset := 2;
        else
          Offset := 10;
        end;
        if Offset >= Length(Compressed) then Exit;
        Damaged := Copy(Compressed);
        Damaged[Offset] := Damaged[Offset] or $06;
      end;
    3:
      begin
        case Format of
          rzfZlib: Offset := Length(Compressed) - 1;
          rzfGzip: Offset := Length(Compressed) - 8;
        else
          Exit;
        end;
        if Offset < 0 then Exit;
        Damaged := Copy(Compressed);
        Damaged[Offset] := Damaged[Offset] xor $01;
      end;
  else
    Exit;
  end;
  Result := True;
end;

function RunRustZlibCheck(const Files: TArray<string>; Formats: TRustZlibFormats;
  Levels: TRustZlibLevels; Pathways: TRustZlibPathways;
  const Callback: TRustZlibCheckCallback): TRustZlibCheckTotals;
var
  Totals: TRustZlibCheckTotals;
  FileIndex, Level, CaseIndex: Integer;
  FormatKind: TRustZlibFormat;
  Compress, Decompress: TRustZlibPathway;
  Original, Damaged, Restored: TBytes;
  Compressed: array[TRustZlibPathway] of TBytes;
  CompressCode: array[TRustZlibPathway] of Integer;
  Code: Integer;
  Row: TRustZlibCheckRow;
  Loaded, AllCompressed: Boolean;

  procedure BeginRow(Kind: TRustZlibCheckKind);
  var
    Pathway: TRustZlibPathway;
  begin
    Row := Default(TRustZlibCheckRow);
    Row.Kind := Kind;
    Row.FileName := ExtractFileName(Files[FileIndex]);
    Row.Format := FormatKind;
    Row.Level := Level;
    Row.Passed := True;
    for Pathway := Low(Pathway) to High(Pathway) do
      if (Pathway in Pathways) and (CompressCode[Pathway] = Z_OK) then
        Row.PathwaySize[Pathway] := Length(Compressed[Pathway])
      else
        Row.PathwaySize[Pathway] := -1;
  end;

  procedure Emit;
  begin
    if Row.Passed then
      case Row.Kind of
        rckRoundTrip: Inc(Totals.RoundTrips);
        rckIdentical: Inc(Totals.Identical);
        rckDamaged: Inc(Totals.Damaged);
        rckSize: Inc(Totals.Sizes);
      end
    else
      Inc(Totals.Failures);
    if Assigned(Callback) then Callback(Row);
  end;

begin
  Totals := Default(TRustZlibCheckTotals);
  for FileIndex := 0 to High(Files) do
  begin
    FormatKind := rzfZlib;
    Level := 0;
    for Compress := Low(Compress) to High(Compress) do
      CompressCode[Compress] := Z_ERRNO;
    Loaded := True;
    try
      Original := ReadAllBytes(Files[FileIndex]);
    except
      on E: Exception do
      begin
        Loaded := False;
        BeginRow(rckRoundTrip);
        Row.Passed := False;
        Row.Detail := 'read failed: ' + E.Message;
        Emit;
      end;
    end;
    if not Loaded then Continue;
    for FormatKind := Low(FormatKind) to High(FormatKind) do
    begin
      if not (FormatKind in Formats) then Continue;
      for Level := 0 to 9 do
      begin
        if not (Level in Levels) then Continue;
        AllCompressed := True;
        for Compress := Low(Compress) to High(Compress) do
        begin
          CompressCode[Compress] := Z_ERRNO;
          SetLength(Compressed[Compress], 0);
          if Compress in Pathways then
          begin
            CompressCode[Compress] := PathwayCompress(Compress, Original, FormatKind, Level, Compressed[Compress]);
            if CompressCode[Compress] <> Z_OK then AllCompressed := False;
          end;
        end;

        if AllCompressed and (Pathways = RustZlibAllPathways) then
        begin
          BeginRow(rckSize);
          Emit;
        end;

        if AllCompressed and ([rzpRustApi, rzpRustCApi] <= Pathways) then
        begin
          BeginRow(rckIdentical);
          Row.CompressPathway := rzpRustApi;
          Row.DecompressPathway := rzpRustCApi;
          Row.Passed := SameBytes(Compressed[rzpRustApi], Compressed[rzpRustCApi]);
          if not Row.Passed then
            Row.Detail := Format('rust_api %d bytes, rust_c_api %d bytes, first difference at %d',
              [Length(Compressed[rzpRustApi]), Length(Compressed[rzpRustCApi]),
               FirstDifference(Compressed[rzpRustApi], Compressed[rzpRustCApi])]);
          Emit;
        end;

        for Compress := Low(Compress) to High(Compress) do
        begin
          if not (Compress in Pathways) then Continue;
          for Decompress := Low(Decompress) to High(Decompress) do
          begin
            if not (Decompress in Pathways) then Continue;
            BeginRow(rckRoundTrip);
            Row.CompressPathway := Compress;
            Row.DecompressPathway := Decompress;
            if CompressCode[Compress] <> Z_OK then
            begin
              Row.Passed := False;
              Row.Detail := Format('compress returned %d', [CompressCode[Compress]]);
            end
            else
            begin
              Code := PathwayDecompress(Decompress, Compressed[Compress], FormatKind, Restored);
              if Code <> Z_OK then
              begin
                Row.Passed := False;
                Row.Detail := Format('decompress returned %d', [Code]);
              end
              else if Length(Restored) <> Length(Original) then
              begin
                Row.Passed := False;
                Row.Detail := Format('size %d, expected %d', [Length(Restored), Length(Original)]);
              end
              else if not SameBytes(Restored, Original) then
              begin
                Row.Passed := False;
                Row.Detail := Format('bytes differ at %d', [FirstDifference(Restored, Original)]);
              end;
            end;
            Emit;
          end;
        end;

        for Compress := Low(Compress) to High(Compress) do
        begin
          if (not (Compress in Pathways)) or (CompressCode[Compress] <> Z_OK) then Continue;
          for CaseIndex := 0 to DamageCaseCount - 1 do
          begin
            if (CaseIndex = 3) and (FormatKind = rzfRaw) then Continue;
            for Decompress := Low(Decompress) to High(Decompress) do
            begin
              if not (Decompress in Pathways) then Continue;
              BeginRow(rckDamaged);
              Row.CompressPathway := Compress;
              Row.DecompressPathway := Decompress;
              Row.Detail := DamageCaseNames[CaseIndex];
              if not MakeDamaged(Compressed[Compress], FormatKind, CaseIndex, Damaged) then
              begin
                Row.Passed := False;
                Row.Detail := Row.Detail + ': damage not applicable to this compressed data';
              end
              else
              begin
                Code := PathwayDecompress(Decompress, Damaged, FormatKind, Restored);
                if Code = Z_OK then
                begin
                  Row.Passed := False;
                  Row.Detail := Row.Detail + ': decompress returned Z_OK';
                end;
              end;
              Emit;
            end;
          end;
        end;
      end;
    end;
  end;
  Result := Totals;
end;

const
  StreamChunk = 4093;
  BlockSize = $10000;
  SourcePrefix: array[0..2] of Byte = ($A1, $B2, $C3);
  SourceSuffix: array[0..4] of Byte = ($5A, $5A, $5A, $5A, $5A);

type
  TItemContext = record
    Original: TBytes;
    Compressed: TBytes;
    FormatKind: TRustZlibFormat;
    WindowBits: Integer;
  end;

  TTrace = class
  private
    FLines: TStringList;
  public
    constructor Create;
    destructor Destroy; override;
    procedure Add(const Line: string);
    procedure Bad(const Text: string);
    function Step(const Name: string; const Body: TFunc<string>): Boolean;
    procedure StepInt(const Name: string; const Body: TFunc<Int64>; Expected: Int64);
    procedure StepError(const Name: string; ErrorClass: ExceptClass; const ErrorText: string;
      const Body: TProc);
    property Lines: TStringList read FLines;
  end;

  TItemProc = reference to procedure(UseRust: Boolean; T: TTrace);

  TCountingStream = class(TStream)
  private
    FData: TBytes;
    FPosition: Int64;
    FFreed: PBoolean;
  public
    ReadCalls: Integer;
    constructor Create(const Data: TBytes; Freed: PBoolean);
    destructor Destroy; override;
    function Read(var Buffer; Count: Longint): Longint; override;
    function Seek(const Offset: Int64; Origin: TSeekOrigin): Int64; override;
  end;

  TProbe = class
  public
    Dest: TMemoryStream;
    T: TTrace;
    Events: Integer;
    procedure CompProgress(Sender: TObject);
    procedure DecompProgress(Sender: TObject);
  end;

constructor TTrace.Create;
begin
  inherited Create;
  FLines := TStringList.Create;
end;

destructor TTrace.Destroy;
begin
  FLines.Free;
  inherited Destroy;
end;

procedure TTrace.Add(const Line: string);
begin
  FLines.Add(Line);
end;

procedure TTrace.Bad(const Text: string);
begin
  FLines.Add('INV: ' + Text);
end;

function TTrace.Step(const Name: string; const Body: TFunc<string>): Boolean;
begin
  Result := True;
  try
    Add(Name + ' = ' + Body());
  except
    on E: Exception do
    begin
      Result := False;
      Add(Name + ' raised ' + E.ClassName + ': ' + E.Message);
    end;
  end;
end;

procedure TTrace.StepInt(const Name: string; const Body: TFunc<Int64>; Expected: Int64);
var
  Value: Int64;
begin
  try
    Value := Body();
    Add(Name + ' = ' + IntToStr(Value));
    if Value <> Expected then Bad(Format('%s returned %d, expected %d', [Name, Value, Expected]));
  except
    on E: Exception do
    begin
      Add(Name + ' raised ' + E.ClassName + ': ' + E.Message);
      Bad(Name + ' raised an exception, expected ' + IntToStr(Expected));
    end;
  end;
end;

procedure TTrace.StepError(const Name: string; ErrorClass: ExceptClass; const ErrorText: string;
  const Body: TProc);
begin
  try
    Body();
    Add(Name + ' returned');
    Bad(Name + ' did not raise ' + ErrorClass.ClassName);
  except
    on E: Exception do
    begin
      Add(Name + ' raised ' + E.ClassName + ': ' + E.Message);
      if (E.ClassType <> ErrorClass) or (E.Message <> ErrorText) then
        Bad(Format('%s raised %s: %s, expected %s: %s', [Name, E.ClassName, E.Message, ErrorClass.ClassName, ErrorText]));
    end;
  end;
end;

constructor TCountingStream.Create(const Data: TBytes; Freed: PBoolean);
begin
  inherited Create;
  FData := Data;
  FFreed := Freed;
end;

destructor TCountingStream.Destroy;
begin
  FFreed^ := True;
  inherited Destroy;
end;

function TCountingStream.Read(var Buffer; Count: Longint): Longint;
begin
  Inc(ReadCalls);
  Result := Length(FData) - FPosition;
  if Result > Count then Result := Count;
  if Result < 0 then Result := 0;
  if Result > 0 then Move(FData[FPosition], Buffer, Result);
  Inc(FPosition, Result);
end;

function TCountingStream.Seek(const Offset: Int64; Origin: TSeekOrigin): Int64;
begin
  case Origin of
    soBeginning: FPosition := Offset;
    soCurrent: Inc(FPosition, Offset);
  else
    FPosition := Length(FData) + Offset;
  end;
  Result := FPosition;
end;

procedure TProbe.CompProgress(Sender: TObject);
var
  Rate, Expected: Single;
begin
  Inc(Events);
  if Dest.Size <> Int64(Events) * BlockSize then
    T.Bad(Format('event %d: Dest holds %d bytes', [Events, Dest.Size]));
  if Sender is TZCompressionStream then
    Rate := TZCompressionStream(Sender).CompressionRate
  else
    Rate := TRustZlibCompressionStream(Sender).CompressionRate;
  Expected := (1.0 - (Dest.Size / TStream(Sender).Size)) * 100.0;
  if Abs(Rate - Expected) > 0.001 then
    T.Bad(Format('event %d: CompressionRate %g, expected %g', [Events, Double(Rate), Double(Expected)]));
end;

procedure TProbe.DecompProgress(Sender: TObject);
begin
  Inc(Events);
end;

function NewCompStream(UseRust: Boolean; Dest: TStream; WindowBits: Integer): TStream;
begin
  if UseRust then
    Result := TRustZlibCompressionStream.Create(Dest, Integer(ZLevels[zcDefault]), WindowBits)
  else
    Result := TZCompressionStream.Create(Dest, zcDefault, WindowBits);
end;

function NewDecompStream(UseRust: Boolean; Source: TStream; WindowBits: Integer;
  OwnsStream: Boolean): TStream;
begin
  if UseRust then
    Result := TRustZlibDecompressionStream.Create(Source, WindowBits, OwnsStream)
  else
    Result := TZDecompressionStream.Create(Source, WindowBits, OwnsStream);
end;

function IsPrefixOf(Part: TBytesStream; const Whole: TBytes): Boolean;
begin
  Result := (Part.Size <= Length(Whole)) and
    ((Part.Size = 0) or CompareMem(Part.Memory, Pointer(Whole), Part.Size));
end;

function ReadToEnd(T: TTrace; S: TStream; Acc: TStream; LogCounts: Boolean): Boolean;
var
  Buf: TBytes;
  Counts: string;
  Got, Size: Integer;
begin
  Result := True;
  Size := StreamChunk;
  SetLength(Buf, Size);
  Counts := '';
  repeat
    try
      Got := S.Read(Buf[0], Size);
    except
      on E: Exception do
      begin
        T.Add('read raised ' + E.ClassName + ': ' + E.Message);
        Result := False;
        Exit;
      end;
    end;
    if Got > 0 then Acc.WriteBuffer(Buf[0], Got);
    Counts := Counts + IntToStr(Got) + ',';
  until Got <= 0;
  if LogCounts then T.Add('reads = ' + Counts);
end;

function PackSource(const Compressed: TBytes): TBytes;
begin
  SetLength(Result, SizeOf(SourcePrefix) + Length(Compressed) + SizeOf(SourceSuffix));
  Move(SourcePrefix, Result[0], SizeOf(SourcePrefix));
  if Length(Compressed) > 0 then Move(Compressed[0], Result[SizeOf(SourcePrefix)], Length(Compressed));
  Move(SourceSuffix, Result[SizeOf(SourcePrefix) + Length(Compressed)], SizeOf(SourceSuffix));
end;

procedure TraceCreate(T: TTrace; const Make: TFunc<TStream>);
var
  S: TStream;
begin
  S := nil;
  if T.Step('create', function: string
    begin
      S := Make();
      Result := 'ok';
    end) then
    T.Step('free', function: string
      begin
        FreeAndNil(S);
        Result := 'ok';
      end);
end;

function MirrorCompress(const Original: TBytes; Level, WindowBits, Chunk: Integer;
  out Output: TBytes): Integer;
var
  Z: z_stream;
  Dest: TBytesStream;
  Buffer: TBytes;
  Pos, Count: Integer;
begin
  SetLength(Output, 0);
  SetLength(Buffer, BlockSize);
  FillChar(Z, SizeOf(Z), 0);
  Result := rszng_deflateInit2_(Z, Level, Z_DEFLATED, WindowBits, 8, Z_DEFAULT_STRATEGY,
    ZLIB_VERSION, SizeOf(z_stream));
  if Result <> Z_OK then Exit;
  Dest := TBytesStream.Create;
  try
    Z.next_out := @Buffer[0];
    Z.avail_out := Length(Buffer);
    Pos := 0;
    while Pos < Length(Original) do
    begin
      Count := Length(Original) - Pos;
      if Count > Chunk then Count := Chunk;
      Z.next_in := @Original[Pos];
      Z.avail_in := Count;
      while Z.avail_in > 0 do
      begin
        Result := rszng_deflate(Z, Z_NO_FLUSH);
        if (Result < 0) and (Result <> Z_BUF_ERROR) then Exit;
        if Z.avail_out = 0 then
        begin
          Dest.WriteBuffer(Buffer[0], Length(Buffer));
          Z.next_out := @Buffer[0];
          Z.avail_out := Length(Buffer);
        end;
      end;
      Inc(Pos, Count);
    end;
    Z.next_in := nil;
    Z.avail_in := 0;
    repeat
      Result := rszng_deflate(Z, Z_FINISH);
      if (Result < 0) and (Result <> Z_BUF_ERROR) then Exit;
      if Result = Z_STREAM_END then Break;
      Dest.WriteBuffer(Buffer[0], Length(Buffer) - Integer(Z.avail_out));
      Z.next_out := @Buffer[0];
      Z.avail_out := Length(Buffer);
    until False;
    if Integer(Z.avail_out) < Length(Buffer) then
      Dest.WriteBuffer(Buffer[0], Length(Buffer) - Integer(Z.avail_out));
    Output := Copy(Dest.Bytes, 0, Dest.Size);
    Result := Z_OK;
  finally
    rszng_deflateEnd(Z);
    Dest.Free;
  end;
end;

var
  FixedBufferData: TBytes;

function FixedBuffer: TBytes;
var
  Text: AnsiString;
  I: Integer;
begin
  if Length(FixedBufferData) = 0 then
  begin
    Text := '';
    I := 0;
    while Length(Text) < 200000 do
    begin
      Text := Text + AnsiString(Format('line %d value %d of the fixed buffer'#13#10, [I, (I * 7919) mod 1000]));
      Inc(I);
    end;
    SetLength(FixedBufferData, 200000);
    Move(Text[1], FixedBufferData[0], 200000);
  end;
  Result := FixedBufferData;
end;

procedure CheckConstructorOutput(UseRust: Boolean; T: TTrace; Dest: TBytesStream;
  const Buffer: TBytes; Level, WindowBits: Integer);
var
  Output, Expected, Restored: TBytes;
  Code: Integer;
  Kind: TRustZlibFormat;
begin
  Output := Copy(Dest.Bytes, 0, Dest.Size);
  if UseRust then
  begin
    Code := MirrorCompress(Buffer, Level, WindowBits, Length(Buffer), Expected);
    if Code <> Z_OK then
      T.Bad(Format('mirror compress returned %d', [Code]))
    else if not SameBytes(Output, Expected) then
      T.Bad(Format('output differs from the mirror: %d bytes, mirror %d bytes, first difference at %d',
        [Length(Output), Length(Expected), FirstDifference(Output, Expected)]))
    else
      T.Add('output = mirror');
  end
  else
  begin
    if WindowBits < 0 then Kind := rzfRaw
    else if WindowBits > 15 then Kind := rzfGzip
    else Kind := rzfZlib;
    Code := StreamDecompress(False, Output, Kind, Restored);
    if Code <> Z_OK then
      T.Bad(Format('output does not decode, code %d', [Code]))
    else if not SameBytes(Restored, Buffer) then
      T.Bad('output decodes to other data')
    else
      T.Add('output = mirror');
  end;
end;

procedure TraceCreateWrite(UseRust: Boolean; T: TTrace; Dest: TBytesStream; Level, WindowBits: Integer;
  const Make: TFunc<TStream>);
var
  S: TStream;
  Buffer: TBytes;
begin
  S := nil;
  Buffer := FixedBuffer;
  if not T.Step('create', function: string
    begin
      S := Make();
      Result := 'ok';
    end) then Exit;
  T.Step('write', function: string
    begin
      Result := IntToStr(S.Write(Buffer[0], Length(Buffer)));
    end);
  T.Step('free', function: string
    begin
      FreeAndNil(S);
      Result := 'ok';
    end);
  CheckConstructorOutput(UseRust, T, Dest, Buffer, Level, WindowBits);
end;

procedure ItemCtorComp(UseRust: Boolean; T: TTrace; Variant: Integer);
var
  Dest: TBytesStream;
  Level: Integer;
begin
  Level := Integer(ZLevels[zcDefault]);
  if Variant = 3 then Level := 6;
  Dest := TBytesStream.Create;
  try
    TraceCreateWrite(UseRust, T, Dest, Level, 15, function: TStream
      begin
        case Variant of
          0:
            if UseRust then Result := TRustZlibCompressionStream.Create(Dest)
            else Result := TZCompressionStream.Create(Dest);
          1:
            if UseRust then Result := TRustZlibCompressionStream.Create(Dest, zcDefault, 15)
            else Result := TZCompressionStream.Create(Dest, zcDefault, 15);
          2:
            if UseRust then Result := TRustZlibCompressionStream.Create(clDefault, Dest)
            else Result := TZCompressionStream.Create(clDefault, Dest);
        else
          if UseRust then Result := TRustZlibCompressionStream.Create(Dest, 6, 15)
          else Result := TZCompressionStream.Create(Dest, zcDefault, 15);
        end;
      end);
  finally
    Dest.Free;
  end;
end;

procedure ItemCtorDecomp(UseRust: Boolean; T: TTrace; Variant: Integer);
var
  Source: TCountingStream;
  Freed: Boolean;
begin
  Freed := False;
  Source := TCountingStream.Create(nil, @Freed);
  try
    TraceCreate(T, function: TStream
      begin
        case Variant of
          0:
            if UseRust then Result := TRustZlibDecompressionStream.Create(Source)
            else Result := TZDecompressionStream.Create(Source);
          1:
            if UseRust then Result := TRustZlibDecompressionStream.Create(Source, 15)
            else Result := TZDecompressionStream.Create(Source, 15);
        else
          if UseRust then Result := TRustZlibDecompressionStream.Create(Source, 15, False)
          else Result := TZDecompressionStream.Create(Source, 15, False);
        end;
      end);
    if Freed then
      T.Bad('Source freed by Free of the decompression stream')
    else
      T.Add('source alive');
  finally
    if not Freed then Source.Free;
  end;
end;

procedure ItemCtorCompWindow(UseRust: Boolean; T: TTrace; WindowBits: Integer;
  Level: TZCompressionLevel);
var
  Dest: TBytesStream;
begin
  Dest := TBytesStream.Create;
  try
    TraceCreateWrite(UseRust, T, Dest, Integer(ZLevels[Level]), WindowBits, function: TStream
      begin
        if UseRust then Result := TRustZlibCompressionStream.Create(Dest, Level, WindowBits)
        else Result := TZCompressionStream.Create(Dest, Level, WindowBits);
      end);
  finally
    Dest.Free;
  end;
end;

procedure ItemCtorDecompWindow(UseRust: Boolean; T: TTrace; WindowBits: Integer);
var
  Source: TMemoryStream;
begin
  Source := TMemoryStream.Create;
  try
    TraceCreate(T, function: TStream
      begin
        if UseRust then Result := TRustZlibDecompressionStream.Create(Source, WindowBits)
        else Result := TZDecompressionStream.Create(Source, WindowBits);
      end);
  finally
    Source.Free;
  end;
end;

procedure ItemCtorLevel(UseRust: Boolean; T: TTrace; Level: Integer);
var
  Dest: TMemoryStream;
  Z: z_stream;
  Code: Integer;
begin
  if not UseRust then
  begin
    FillChar(Z, SizeOf(Z), 0);
    Code := deflateInit2(Z, Level, Z_DEFLATED, 15, 8, Z_DEFAULT_STRATEGY);
    if Code = Z_OK then deflateEnd(Z);
    if Code < 0 then
      T.Add('create raised ' + EZCompressionError.ClassName + ': ' + string(_z_errmsg[2 - Code]))
    else
    begin
      T.Add('create = ok');
      T.Add('free = ok');
    end;
    Exit;
  end;
  Dest := TMemoryStream.Create;
  try
    TraceCreate(T, function: TStream
      begin
        Result := TRustZlibCompressionStream.Create(Dest, Level, 15);
      end);
  finally
    Dest.Free;
  end;
end;

procedure ItemCompDest(const C: TItemContext; UseRust: Boolean; T: TTrace);
var
  Dest: TMemoryStream;
  S: TStream;
  Pos, Count: Integer;
  Body, Restored: TBytes;
  Code: Integer;
begin
  Dest := TMemoryStream.Create;
  try
    Dest.WriteBuffer(SourcePrefix, SizeOf(SourcePrefix));
    S := nil;
    if not T.Step('create', function: string
      begin
        S := NewCompStream(UseRust, Dest, C.WindowBits);
        Result := 'ok';
      end) then
    begin
      T.Bad('create failed');
      Exit;
    end;
    Pos := 0;
    while Pos < Length(C.Original) do
    begin
      Count := Length(C.Original) - Pos;
      if Count > StreamChunk then Count := StreamChunk;
      T.Step('write', function: string
        begin
          Result := IntToStr(S.Write(C.Original[Pos], Count));
        end);
      Dest.Position := 0;
      Inc(Pos, Count);
    end;
    T.Step('free', function: string
      begin
        FreeAndNil(S);
        Result := 'ok';
      end);
    if (Dest.Size < SizeOf(SourcePrefix)) or not CompareMem(Dest.Memory, @SourcePrefix, SizeOf(SourcePrefix)) then
      T.Bad('Dest prefix changed')
    else
    begin
      SetLength(Body, Dest.Size - SizeOf(SourcePrefix));
      if Length(Body) > 0 then Move((PByte(Dest.Memory) + SizeOf(SourcePrefix))^, Body[0], Length(Body));
      Code := RustZlibDecompress(Body, C.FormatKind, Restored);
      if Code <> Z_OK then
        T.Bad(Format('Dest after the prefix does not decode, code %d', [Code]))
      else if not SameBytes(Restored, C.Original) then
        T.Bad('Dest after the prefix decodes to other data')
      else
        T.Add('decoded = original');
    end;
  finally
    Dest.Free;
  end;
end;

procedure ItemCompSeek(const C: TItemContext; UseRust: Boolean; T: TTrace);
var
  Dest: TMemoryStream;
  S: TStream;
  Pos, Count, Wrote: Integer;
  Total, Sz, Ps: Int64;
  Dummy: Byte;
  One: Integer;
begin
  Dest := TMemoryStream.Create;
  try
    S := nil;
    if not T.Step('create', function: string
      begin
        S := NewCompStream(UseRust, Dest, C.WindowBits);
        Result := 'ok';
      end) then
    begin
      T.Bad('create failed');
      Exit;
    end;
    Pos := 0;
    while Pos < Length(C.Original) do
    begin
      Count := Length(C.Original) - Pos;
      if Count > StreamChunk then Count := StreamChunk;
      Wrote := -1;
      Sz := -1;
      Ps := -1;
      T.Step('write', function: string
        begin
          Wrote := S.Write(C.Original[Pos], Count);
          Sz := S.Size;
          Ps := S.Position;
          Result := Format('%d size=%d position=%d', [Wrote, Sz, Ps]);
        end);
      Inc(Pos, Count);
      if (Wrote <> Count) or (Sz <> Pos) or (Ps <> Pos) then
        T.Bad(Format('after %d bytes: write %d, Size %d, Position %d', [Pos, Wrote, Sz, Ps]));
    end;
    Total := Pos;
    One := 1;
    T.StepInt('seek_size_beginning', function: Int64
      begin
        Result := S.Seek(Total, soBeginning);
      end, Total);
    T.StepInt('seek_0_current', function: Int64
      begin
        Result := S.Seek(Int64(0), soCurrent);
      end, Total);
    T.StepInt('seek_0_end', function: Int64
      begin
        Result := S.Seek(Int64(0), soEnd);
      end, Total);
    T.StepError('seek_size1_beginning', EZCompressionError, SZInvalid, procedure
      begin
        S.Seek(Total + 1, soBeginning);
      end);
    T.StepError('seek_1_current', EZCompressionError, SZInvalid, procedure
      begin
        S.Seek(Int64(1), soCurrent);
      end);
    T.StepError('seek_m1_end', EZCompressionError, SZInvalid, procedure
      begin
        S.Seek(Int64(-1), soEnd);
      end);
    T.StepError('read', EZCompressionError, SZInvalid, procedure
      begin
        S.Read(Dummy, One);
      end);
    T.Step('free', function: string
      begin
        FreeAndNil(S);
        Result := 'ok';
      end);
  finally
    Dest.Free;
  end;
end;

procedure ItemCompProgress(const C: TItemContext; UseRust: Boolean; T: TTrace);
var
  Dest: TMemoryStream;
  S: TStream;
  Probe: TProbe;
  Pos, Count, EventsBefore: Integer;
  Before: Int64;
  Rate: Single;
begin
  Dest := TMemoryStream.Create;
  Probe := TProbe.Create;
  try
    Probe.Dest := Dest;
    Probe.T := T;
    S := nil;
    if not T.Step('create', function: string
      begin
        S := NewCompStream(UseRust, Dest, C.WindowBits);
        Result := 'ok';
      end) then
    begin
      T.Bad('create failed');
      Exit;
    end;
    if UseRust then
    begin
      TRustZlibCompressionStream(S).OnProgress := Probe.CompProgress;
      Rate := TRustZlibCompressionStream(S).CompressionRate;
    end
    else
    begin
      TZCompressionStream(S).OnProgress := Probe.CompProgress;
      Rate := TZCompressionStream(S).CompressionRate;
    end;
    if Rate <> 0 then T.Bad('CompressionRate is not 0 before the first Write');
    Pos := 0;
    while Pos < Length(C.Original) do
    begin
      Count := Length(C.Original) - Pos;
      if Count > StreamChunk then Count := StreamChunk;
      T.Step('write', function: string
        begin
          Result := IntToStr(S.Write(C.Original[Pos], Count));
        end);
      Inc(Pos, Count);
    end;
    Before := Dest.Size;
    EventsBefore := Probe.Events;
    if (Before mod BlockSize <> 0) or (EventsBefore <> Before div BlockSize) then
      T.Bad(Format('%d events for %d bytes in Dest before Destroy', [EventsBefore, Before]))
    else
      T.Add('events = one per block');
    T.Step('free', function: string
      begin
        FreeAndNil(S);
        Result := 'ok';
      end);
    if Probe.Events <> EventsBefore then T.Bad('Destroy fired OnProgress');
  finally
    Probe.Free;
    Dest.Free;
  end;
end;

procedure ItemDecompSource(const C: TItemContext; UseRust: Boolean; T: TTrace; Owns: Boolean);
var
  Source: TCountingStream;
  Freed: Boolean;
  S: TStream;
  Acc: TBytesStream;
begin
  Freed := False;
  Source := TCountingStream.Create(PackSource(C.Compressed), @Freed);
  Acc := TBytesStream.Create;
  try
    Source.Position := SizeOf(SourcePrefix);
    S := nil;
    if not T.Step('create', function: string
      begin
        S := NewDecompStream(UseRust, Source, C.WindowBits, Owns);
        Result := 'ok';
      end) then
    begin
      T.Bad('create failed');
      Exit;
    end;
    ReadToEnd(T, S, Acc, True);
    if not SameBytes(Copy(Acc.Bytes, 0, Acc.Size), C.Original) then T.Bad('data read differs from the original');
    T.Step('free', function: string
      begin
        FreeAndNil(S);
        Result := 'ok';
      end);
    if Owns then
    begin
      if not Freed then T.Bad('Source not freed with OwnsStream = True') else T.Add('source freed');
    end
    else if Freed then
      T.Bad('Source freed with OwnsStream = False')
    else
    begin
      T.StepInt('source_position', function: Int64
        begin
          Result := Source.Position;
        end, SizeOf(SourcePrefix) + Length(C.Compressed));
      Source.Position := SizeOf(SourcePrefix);
      S := nil;
      if T.Step('create_2', function: string
        begin
          S := NewDecompStream(UseRust, Source, C.WindowBits, False);
          Result := 'ok';
        end) then
      begin
        T.Step('read_100', function: string
          var
            Part: array[0..99] of Byte;
          begin
            Result := IntToStr(S.Read(Part, SizeOf(Part)));
          end);
        T.Step('free_2', function: string
          begin
            FreeAndNil(S);
            Result := 'ok';
          end);
        T.Step('source_position_2', function: string
          begin
            Result := IntToStr(Source.Position);
          end);
      end;
    end;
  finally
    Acc.Free;
    if not Freed then Source.Free;
  end;
end;

procedure ItemDecompSeek(const C: TItemContext; UseRust: Boolean; T: TTrace);
var
  Source: TCountingStream;
  Freed: Boolean;
  S: TStream;
  Buf: TBytes;
  L, Off1, Off2, Off3, K, P, ReadSize: Integer;

  function ReadAt(const Name: string; Offset, Count: Integer): Integer;
  var
    Got, Expected: Integer;
    Next: Int64;
  begin
    Expected := L - Offset;
    if Expected > Count then Expected := Count;
    Got := -1;
    T.Step(Name, function: string
      begin
        Got := S.Read(Buf[0], Count);
        Result := IntToStr(Got);
      end);
    if Got <> Expected then
      T.Bad(Format('%s returned %d, expected %d', [Name, Got, Expected]))
    else if (Got > 0) and not CompareMem(@Buf[0], @C.Original[Offset], Got) then
      T.Bad(Name + ' data differs from the original');
    Next := Offset + Expected;
    T.StepInt(Name + '_position', function: Int64
      begin
        Result := S.Position;
      end, Next);
    Result := Offset + Expected;
  end;

  procedure SeekTo(const Name: string; Offset: Int64; Origin: TSeekOrigin; Expected: Int64);
  begin
    T.StepInt(Name, function: Int64
      begin
        Result := S.Seek(Offset, Origin);
      end, Expected);
    T.StepInt(Name + '_position', function: Int64
      begin
        Result := S.Position;
      end, Expected);
    T.Step(Name + '_source_position', function: string
      begin
        Result := IntToStr(Source.Position);
      end);
  end;

  function OpenStream: Boolean;
  begin
    Source.Position := SizeOf(SourcePrefix);
    S := nil;
    Result := T.Step('create', function: string
      begin
        S := NewDecompStream(UseRust, Source, C.WindowBits, False);
        Result := 'ok';
      end);
    if not Result then T.Bad('create failed');
  end;

  procedure CloseStream;
  begin
    T.Step('free', function: string
      begin
        FreeAndNil(S);
        Result := 'ok';
      end);
    T.Step('source_position_after_free', function: string
      begin
        Result := IntToStr(Source.Position);
      end);
  end;

var
  Dummy: Byte;
  One: Integer;
begin
  L := Length(C.Original);
  ReadSize := StreamChunk;
  SetLength(Buf, ReadSize);
  Freed := False;
  Source := TCountingStream.Create(PackSource(C.Compressed), @Freed);
  try
    if not OpenStream then Exit;
    T.StepInt('size', function: Int64
      begin
        Result := S.Size;
      end, L);
    T.StepInt('size_position', function: Int64
      begin
        Result := S.Position;
      end, 0);
    Off1 := L div 4;
    SeekTo('seek_current_forward', Off1, soCurrent, Off1);
    P := ReadAt('read_1', Off1, Min(ReadSize, (L - Off1 + 1) div 2));
    K := Min(70000, (L - P + 1) div 2);
    SeekTo('seek_current_k', K, soCurrent, P + K);
    P := ReadAt('read_k', P + K, ReadSize);
    SeekTo('seek_current_0', 0, soCurrent, P);
    P := ReadAt('read_0', P, ReadSize);
    Off2 := P + (L - P) div 2;
    SeekTo('seek_beginning_forward', Off2, soBeginning, Off2);
    ReadAt('read_2', Off2, ReadSize);
    Off3 := Off1 div 2;
    SeekTo('seek_beginning_backward', Off3, soBeginning, Off3);
    ReadAt('read_3', Off3, ReadSize);
    SeekTo('seek_0_end', 0, soEnd, L);
    ReadAt('read_end', L, ReadSize);
    SeekTo('seek_beginning_after_end', Off3, soBeginning, Off3);
    ReadAt('read_4', Off3, ReadSize);
    One := 1;
    T.StepError('seek_m1_current', EZDecompressionError, SZInvalid, procedure
      begin
        S.Seek(Int64(-1), soCurrent);
      end);
    T.StepError('seek_1_end', EZDecompressionError, SZInvalid, procedure
      begin
        S.Seek(Int64(1), soEnd);
      end);
    T.StepError('write', EZDecompressionError, SZInvalid, procedure
      begin
        S.Write(Dummy, One);
      end);
    CloseStream;

    if not OpenStream then Exit;
    P := ReadAt('partial_read', 0, Min(100, L));
    T.StepInt('size_after_partial_read', function: Int64
      begin
        Result := S.Size;
      end, L);
    T.StepInt('size_after_partial_read_position', function: Int64
      begin
        Result := S.Position;
      end, P);
    ReadAt('read_after_size', P, ReadSize);
    CloseStream;
  finally
    if not Freed then Source.Free;
  end;
end;

procedure ItemDecompProgress(const C: TItemContext; UseRust: Boolean; T: TTrace);
var
  Source: TCountingStream;
  Freed: Boolean;
  S: TStream;
  Acc: TBytesStream;
  Probe: TProbe;
begin
  Freed := False;
  Source := TCountingStream.Create(C.Compressed, @Freed);
  Acc := TBytesStream.Create;
  Probe := TProbe.Create;
  try
    S := nil;
    if not T.Step('create', function: string
      begin
        S := NewDecompStream(UseRust, Source, C.WindowBits, False);
        Result := 'ok';
      end) then
    begin
      T.Bad('create failed');
      Exit;
    end;
    if UseRust then
      TRustZlibDecompressionStream(S).OnProgress := Probe.DecompProgress
    else
      TZDecompressionStream(S).OnProgress := Probe.DecompProgress;
    ReadToEnd(T, S, Acc, False);
    if Probe.Events <> Source.ReadCalls then
      T.Bad(Format('%d events for %d Source.Read calls', [Probe.Events, Source.ReadCalls]))
    else
      T.Add('events = ' + IntToStr(Probe.Events));
    T.Step('free', function: string
      begin
        FreeAndNil(S);
        Result := 'ok';
      end);
  finally
    Probe.Free;
    Acc.Free;
    if not Freed then Source.Free;
  end;
end;

procedure ItemDamage(const C: TItemContext; CaseIndex: Integer; UseRust: Boolean; T: TTrace);
var
  Damaged: TBytes;
  Source: TCountingStream;
  Freed: Boolean;
  S: TStream;
  Acc: TBytesStream;
begin
  if not MakeDamaged(C.Compressed, C.FormatKind, CaseIndex, Damaged) then
  begin
    T.Bad('damage not applicable to this compressed data');
    Exit;
  end;
  Freed := False;
  Source := TCountingStream.Create(Damaged, @Freed);
  Acc := TBytesStream.Create;
  try
    S := nil;
    if not T.Step('create', function: string
      begin
        S := NewDecompStream(UseRust, Source, C.WindowBits, False);
        Result := 'ok';
      end) then
    begin
      T.Bad('create failed');
      Exit;
    end;
    if ReadToEnd(T, S, Acc, False) then T.Add('outcome = no exception');
    if not IsPrefixOf(Acc, C.Original) then T.Bad('output is not a prefix of the original data');
    T.Step('free', function: string
      begin
        FreeAndNil(S);
        Result := 'ok';
      end);
  finally
    Acc.Free;
    if not Freed then Source.Free;
  end;
end;

function CompareTraces(SystemTrace, RustTrace: TTrace; out Detail: string): Boolean;
var
  I, Count: Integer;

  function FirstBad(T: TTrace): string;
  var
    J: Integer;
  begin
    Result := '';
    for J := 0 to T.Lines.Count - 1 do
      if T.Lines[J].StartsWith('INV: ') then Exit(T.Lines[J]);
  end;

begin
  Result := False;
  Detail := FirstBad(SystemTrace);
  if Detail <> '' then
  begin
    Detail := 'System.ZLib class ' + Detail;
    Exit;
  end;
  Detail := FirstBad(RustTrace);
  if Detail <> '' then
  begin
    Detail := 'RustZlib class ' + Detail;
    Exit;
  end;
  Count := Min(SystemTrace.Lines.Count, RustTrace.Lines.Count);
  for I := 0 to Count - 1 do
    if SystemTrace.Lines[I] <> RustTrace.Lines[I] then
    begin
      Detail := Format('step %d differs: System.ZLib [%s] RustZlib [%s]', [I + 1, SystemTrace.Lines[I], RustTrace.Lines[I]]);
      Exit;
    end;
  if SystemTrace.Lines.Count <> RustTrace.Lines.Count then
  begin
    Detail := Format('step counts differ: System.ZLib %d RustZlib %d', [SystemTrace.Lines.Count, RustTrace.Lines.Count]);
    Exit;
  end;
  Detail := '';
  Result := True;
end;

function ChunkedCompress(const Original: TBytes; Level, WindowBits, Chunk: Integer;
  out Output: TBytes): string;
var
  Dest: TBytesStream;
  S: TRustZlibCompressionStream;
  Pos, Count: Integer;
begin
  Result := '';
  SetLength(Output, 0);
  Dest := TBytesStream.Create;
  try
    try
      S := TRustZlibCompressionStream.Create(Dest, Level, WindowBits);
      try
        Pos := 0;
        while Pos < Length(Original) do
        begin
          Count := Length(Original) - Pos;
          if Count > Chunk then Count := Chunk;
          if S.Write(Original[Pos], Count) <> Count then Exit('Write returned a short count');
          Inc(Pos, Count);
        end;
      finally
        S.Free;
      end;
    except
      on E: Exception do Exit(E.ClassName + ': ' + E.Message);
    end;
    Output := Copy(Dest.Bytes, 0, Dest.Size);
  finally
    Dest.Free;
  end;
end;

function ChunkedDecompress(const Compressed: TBytes; WindowBits, Chunk: Integer;
  out Output: TBytes): string;
var
  Source, Acc: TBytesStream;
  S: TRustZlibDecompressionStream;
  Buf: TBytes;
  Got: Integer;
begin
  Result := '';
  SetLength(Output, 0);
  SetLength(Buf, Chunk);
  Source := TBytesStream.Create(Compressed);
  Acc := TBytesStream.Create;
  try
    try
      S := TRustZlibDecompressionStream.Create(Source, WindowBits);
      try
        repeat
          Got := S.Read(Buf[0], Chunk);
          if Got > 0 then Acc.WriteBuffer(Buf[0], Got);
        until Got <= 0;
      finally
        S.Free;
      end;
    except
      on E: Exception do Exit(E.ClassName + ': ' + E.Message);
    end;
    Output := Copy(Acc.Bytes, 0, Acc.Size);
  finally
    Acc.Free;
    Source.Free;
  end;
end;

function RunRustZlibStreamCheck(const Files: TArray<string>;
  const Report: TRustZlibLineCallback): TRustZlibStreamTotals;
var
  Totals: TRustZlibStreamTotals;
  C: TItemContext;
  FileIndex, Level, ChunkIndex, ChunkCount, CaseIndex, Code, OneshotCode, WB, V: Integer;
  Chunks: array[0..2] of Integer;
  ZLevel: TZCompressionLevel;
  Oneshot, Chunked, Restored, Mirror: TBytes;
  FileName, FormatName, Problem: string;
  FormatKind: TRustZlibFormat;

  procedure Emit(const Line: string);
  begin
    if Assigned(Report) then Report(Line);
  end;

  procedure StreamFailure(const Direction, Detail: string);
  begin
    Inc(Totals.Failures);
    Emit(Format('FAIL file=%s kind=stream format=%s level=%d chunk=%d direction=%s detail=%s',
      [FileName, FormatName, Level, Chunks[ChunkIndex], Direction, Detail]));
  end;

  procedure ParityItem(const Name, ForFile, ForFormat: string; const Item: TItemProc);
  var
    SystemTrace, RustTrace: TTrace;
    Ok: Boolean;
    Detail, Where: string;
  begin
    SystemTrace := TTrace.Create;
    RustTrace := TTrace.Create;
    try
      try
        Item(False, SystemTrace);
        Item(True, RustTrace);
        Ok := CompareTraces(SystemTrace, RustTrace, Detail);
      except
        on E: Exception do
        begin
          Ok := False;
          Detail := 'unexpected ' + E.ClassName + ': ' + E.Message;
        end;
      end;
    finally
      RustTrace.Free;
      SystemTrace.Free;
    end;
    if Ok then
      Inc(Totals.Parity)
    else
    begin
      Inc(Totals.Failures);
      if ForFile = '' then
        Where := ''
      else
        Where := ' file=' + ForFile + ' format=' + ForFormat;
      Detail := StringReplace(StringReplace(Detail, #13, ' ', [rfReplaceAll]), #10, ' ', [rfReplaceAll]);
      Emit('PARITY item=' + Name + Where + ' detail=' + Copy(Detail, 1, 400));
    end;
  end;

begin
  Totals := Default(TRustZlibStreamTotals);
  Level := 0;
  ChunkIndex := 0;
  Chunks[0] := 4093;
  Chunks[1] := 65536;
  Chunks[2] := 1;

  for V := 0 to 3 do
    ParityItem('ctor_comp_overload' + IntToStr(V), '', '',
      procedure(UseRust: Boolean; T: TTrace)
      begin
        ItemCtorComp(UseRust, T, V);
      end);
  for V := 0 to 2 do
    ParityItem('ctor_decomp_overload' + IntToStr(V), '', '',
      procedure(UseRust: Boolean; T: TTrace)
      begin
        ItemCtorDecomp(UseRust, T, V);
      end);
  for WB := -16 to 48 do
  begin
    for ZLevel := Low(TZCompressionLevel) to High(TZCompressionLevel) do
      ParityItem(Format('ctor_comp_wb%d_level%d', [WB, Ord(ZLevel)]), '', '',
        procedure(UseRust: Boolean; T: TTrace)
        begin
          ItemCtorCompWindow(UseRust, T, WB, ZLevel);
        end);
    ParityItem(Format('ctor_decomp_wb%d', [WB]), '', '',
      procedure(UseRust: Boolean; T: TTrace)
      begin
        ItemCtorDecompWindow(UseRust, T, WB);
      end);
  end;
  for V := -2 to 10 do
    ParityItem(Format('ctor_comp_level%d', [V]), '', '',
      procedure(UseRust: Boolean; T: TTrace)
      begin
        ItemCtorLevel(UseRust, T, V);
      end);

  for FileIndex := 0 to High(Files) do
  begin
    FileName := ExtractFileName(Files[FileIndex]);
    FormatName := 'zlib';
    try
      C.Original := ReadAllBytes(Files[FileIndex]);
    except
      on E: Exception do
      begin
        Inc(Totals.Failures);
        Emit(Format('FAIL file=%s kind=stream format=%s level=%d chunk=%d direction=read detail=%s',
          [FileName, FormatName, Level, Chunks[ChunkIndex], E.Message]));
        Continue;
      end;
    end;
    ChunkCount := 2;
    if Length(C.Original) <= 65536 then ChunkCount := 3;
    for FormatKind := Low(FormatKind) to High(FormatKind) do
    begin
      FormatName := RustZlibFormatName(FormatKind);
      C.FormatKind := FormatKind;
      C.WindowBits := WindowBitsOf(FormatKind);

      for Level := 0 to 9 do
      begin
        OneshotCode := RustZlibCompress(C.Original, FormatKind, Level, Oneshot);
        for ChunkIndex := 0 to ChunkCount - 1 do
        begin
          Problem := ChunkedCompress(C.Original, Level, C.WindowBits, Chunks[ChunkIndex], Chunked);
          if Problem = '' then
          begin
            Code := RustZlibDecompress(Chunked, FormatKind, Restored);
            if Code <> Z_OK then
              Problem := Format('decompress returned %d', [Code])
            else if Length(Restored) <> Length(C.Original) then
              Problem := Format('size %d, expected %d', [Length(Restored), Length(C.Original)])
            else if not SameBytes(Restored, C.Original) then
              Problem := Format('bytes differ at %d', [FirstDifference(Restored, C.Original)]);
          end;
          if Problem = '' then
          begin
            Code := MirrorCompress(C.Original, Level, C.WindowBits, Chunks[ChunkIndex], Mirror);
            if Code <> Z_OK then
              Problem := Format('mirror compress returned %d', [Code])
            else if not SameBytes(Chunked, Mirror) then
              Problem := Format('chunked output differs from the mirror: %d bytes, mirror %d bytes, first difference at %d',
                [Length(Chunked), Length(Mirror), FirstDifference(Chunked, Mirror)]);
          end;
          if Problem = '' then
            Inc(Totals.Stream)
          else
            StreamFailure('compress', Problem);
          if (Problem = '') and not SameBytes(Chunked, Oneshot) then
            Emit(Format('STREAMDIFF file=%s format=%s level=%d chunk=%d chunked=%d oneshot=%d',
              [FileName, FormatName, Level, Chunks[ChunkIndex], Length(Chunked), Length(Oneshot)]));

          if OneshotCode <> Z_OK then
            Problem := Format('one-shot compress returned %d', [OneshotCode])
          else
          begin
            Problem := ChunkedDecompress(Oneshot, C.WindowBits, Chunks[ChunkIndex], Restored);
            if Problem = '' then
              if Length(Restored) <> Length(C.Original) then
                Problem := Format('size %d, expected %d', [Length(Restored), Length(C.Original)])
              else if not SameBytes(Restored, C.Original) then
                Problem := Format('bytes differ at %d', [FirstDifference(Restored, C.Original)]);
          end;
          if Problem = '' then
            Inc(Totals.Stream)
          else
            StreamFailure('decompress', Problem);
        end;
      end;

      Code := RustZlibCompress(C.Original, FormatKind, 6, C.Compressed);
      if Code <> Z_OK then
      begin
        Inc(Totals.Failures);
        Emit(Format('PARITY item=setup file=%s format=%s detail=compress returned %d', [FileName, FormatName, Code]));
        Continue;
      end;
      ParityItem('comp_dest', FileName, FormatName,
        procedure(UseRust: Boolean; T: TTrace)
        begin
          ItemCompDest(C, UseRust, T);
        end);
      ParityItem('comp_seek', FileName, FormatName,
        procedure(UseRust: Boolean; T: TTrace)
        begin
          ItemCompSeek(C, UseRust, T);
        end);
      ParityItem('comp_progress', FileName, FormatName,
        procedure(UseRust: Boolean; T: TTrace)
        begin
          ItemCompProgress(C, UseRust, T);
        end);
      ParityItem('decomp_source', FileName, FormatName,
        procedure(UseRust: Boolean; T: TTrace)
        begin
          ItemDecompSource(C, UseRust, T, False);
        end);
      ParityItem('decomp_owns', FileName, FormatName,
        procedure(UseRust: Boolean; T: TTrace)
        begin
          ItemDecompSource(C, UseRust, T, True);
        end);
      ParityItem('decomp_seek', FileName, FormatName,
        procedure(UseRust: Boolean; T: TTrace)
        begin
          ItemDecompSeek(C, UseRust, T);
        end);
      ParityItem('decomp_progress', FileName, FormatName,
        procedure(UseRust: Boolean; T: TTrace)
        begin
          ItemDecompProgress(C, UseRust, T);
        end);
      for CaseIndex := 0 to DamageCaseCount - 1 do
      begin
        if (CaseIndex = 3) and (FormatKind = rzfRaw) then Continue;
        ParityItem('damage_' + DamageCaseNames[CaseIndex], FileName, FormatName,
          procedure(UseRust: Boolean; T: TTrace)
          begin
            ItemDamage(C, CaseIndex, UseRust, T);
          end);
      end;
    end;
  end;
  Result := Totals;
end;

end.
