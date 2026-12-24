unit RustSsh;

// SSH commands and SFTP transfers through src/lib.rs. Use each client from one
// thread, and free it before this unit finalizes.

interface

uses
  System.SysUtils;

type
  ERustSsh = class(Exception);

  TRustSshResult = record
    Output: string;
    ErrorOutput: string;
    ExitStatus: Integer;
  end;

  TRustSshClient = class
  private
    FSession: Pointer;
  public
    // Fingerprint is the SHA256: form that ssh-keygen -lf prints.
    constructor Create(const Host: string; Port: Word; const User, Password, Fingerprint: string);
    destructor Destroy; override;
    function Exec(const Command: string): TRustSshResult;
    function List(const Path: string): TArray<string>;
    procedure Upload(const Data: TBytes; const Path: string);
    function Download(const Path: string): TBytes;
    procedure Remove(const Path: string);
  end;

implementation

uses
  Winapi.Windows;

{$L rust.obj}
{$I bindings.inc}
{$I runtime.inc}
{$I startup.inc}

const
  Prefix = {$IFDEF WIN64}''{$ELSE}'_'{$ENDIF};

type
  // The Buffer record of src/lib.rs.
  TRustBuffer = record
    Data: PByte;
    Len: NativeUInt;
  end;

procedure ssh_buffer_free(var Buffer: TRustBuffer); cdecl;
  external name Prefix + 'ssh_buffer_free';
function ssh_connect(Host: PAnsiChar; Port: Word; User, Password, Fingerprint: PAnsiChar;
  var Session: Pointer; var Error: TRustBuffer): Integer; cdecl;
  external name Prefix + 'ssh_connect';
procedure ssh_disconnect(Session: Pointer); cdecl;
  external name Prefix + 'ssh_disconnect';
function ssh_exec(Session: Pointer; Command: PAnsiChar; var ExitStatus: Integer;
  var Output, ErrorOutput, Error: TRustBuffer): Integer; cdecl;
  external name Prefix + 'ssh_exec';
function ssh_list(Session: Pointer; Path: PAnsiChar; var Names, Error: TRustBuffer): Integer; cdecl;
  external name Prefix + 'ssh_list';
function ssh_upload(Session: Pointer; Path: PAnsiChar; Data: PByte; Length: NativeUInt;
  var Error: TRustBuffer): Integer; cdecl;
  external name Prefix + 'ssh_upload';
function ssh_download(Session: Pointer; Path: PAnsiChar; var Data, Error: TRustBuffer): Integer; cdecl;
  external name Prefix + 'ssh_download';
function ssh_remove(Session: Pointer; Path: PAnsiChar; var Error: TRustBuffer): Integer; cdecl;
  external name Prefix + 'ssh_remove';

// Copies a Rust buffer and frees it.
function Take(var Buffer: TRustBuffer): TBytes;
begin
  SetLength(Result, Buffer.Len);
  if Buffer.Len > 0 then
    Move(Buffer.Data^, Result[0], Buffer.Len);
  ssh_buffer_free(Buffer);
end;

function TakeText(var Buffer: TRustBuffer): string;
begin
  Result := TEncoding.UTF8.GetString(Take(Buffer));
end;

procedure Check(Status: Integer; var Error: TRustBuffer);
begin
  if Status <> 0 then
    raise ERustSsh.Create(TakeText(Error));
end;

constructor TRustSshClient.Create(const Host: string; Port: Word;
  const User, Password, Fingerprint: string);
var
  Error: TRustBuffer;
begin
  inherited Create;
  Error := Default(TRustBuffer);
  Check(ssh_connect(PAnsiChar(UTF8Encode(Host)), Port, PAnsiChar(UTF8Encode(User)),
    PAnsiChar(UTF8Encode(Password)), PAnsiChar(UTF8Encode(Fingerprint)), FSession, Error), Error);
end;

destructor TRustSshClient.Destroy;
begin
  if FSession <> nil then
    ssh_disconnect(FSession);
  inherited;
end;

function TRustSshClient.Exec(const Command: string): TRustSshResult;
var
  Output, ErrorOutput, Error: TRustBuffer;
begin
  Output := Default(TRustBuffer);
  ErrorOutput := Default(TRustBuffer);
  Error := Default(TRustBuffer);
  Check(ssh_exec(FSession, PAnsiChar(UTF8Encode(Command)), Result.ExitStatus, Output,
    ErrorOutput, Error), Error);
  Result.Output := TakeText(Output);
  Result.ErrorOutput := TakeText(ErrorOutput);
end;

function TRustSshClient.List(const Path: string): TArray<string>;
var
  Names, Error: TRustBuffer;
begin
  Names := Default(TRustBuffer);
  Error := Default(TRustBuffer);
  Check(ssh_list(FSession, PAnsiChar(UTF8Encode(Path)), Names, Error), Error);
  Result := TakeText(Names).Split([#10], TStringSplitOptions.ExcludeEmpty);
end;

procedure TRustSshClient.Upload(const Data: TBytes; const Path: string);
var
  Error: TRustBuffer;
begin
  Error := Default(TRustBuffer);
  Check(ssh_upload(FSession, PAnsiChar(UTF8Encode(Path)), PByte(Data), Length(Data), Error), Error);
end;

function TRustSshClient.Download(const Path: string): TBytes;
var
  Data, Error: TRustBuffer;
begin
  Data := Default(TRustBuffer);
  Error := Default(TRustBuffer);
  Check(ssh_download(FSession, PAnsiChar(UTF8Encode(Path)), Data, Error), Error);
  Result := Take(Data);
end;

procedure TRustSshClient.Remove(const Path: string);
var
  Error: TRustBuffer;
begin
  Error := Default(TRustBuffer);
  Check(ssh_remove(FSession, PAnsiChar(UTF8Encode(Path)), Error), Error);
end;

initialization
  DelphiRustInitialize;
finalization
  DelphiRustFinalize;
end.
