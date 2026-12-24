program SshDemo;
{$APPTYPE CONSOLE}

uses System.SysUtils, RustSsh;

var
  Client: TRustSshClient;
  Reply: TRustSshResult;
  Source, Restored: TBytes;
  Id: TGUID;
  Name, FileName: string;
  Index: Integer;
  Found: Boolean;
begin
  if ParamCount <> 4 then
  begin
    Writeln('usage: SshDemo host port user SHA256:fingerprint');
    Writeln('Set SSH_PASSWORD to the password of the user.');
    Halt(64);
  end;
  try
    Client := TRustSshClient.Create(ParamStr(1), StrToInt(ParamStr(2)), ParamStr(3),
      GetEnvironmentVariable('SSH_PASSWORD'), ParamStr(4));
    try
      Reply := Client.Exec('echo Hello from Delphi and puressh');
      Writeln(Trim(Reply.Output));
      Writeln('Command exit status ', Reply.ExitStatus);

      // A new name, so that the demo replaces no file of yours.
      CreateGUID(Id);
      FileName := 'rust4delphi-' + Copy(GUIDToString(Id), 2, 36) + '.bin';
      SetLength(Source, 300000);
      for Index := 0 to High(Source) do
        Source[Index] := Byte(Index * 31);
      Client.Upload(Source, FileName);
      try
        Found := False;
        for Name in Client.List('.') do
          Found := Found or (Name = FileName);
        if not Found then
          raise Exception.Create('The uploaded file is not in the list');
        Restored := Client.Download(FileName);
      finally
        Client.Remove(FileName);
      end;
      if (Length(Restored) <> Length(Source)) or
        not CompareMem(PByte(Source), PByte(Restored), Length(Source)) then
        raise Exception.Create('The downloaded bytes differ');
      Writeln('Uploaded, listed, downloaded and removed ', Length(Source), ' bytes');
    finally
      Client.Free;
    end;
  except
    on E: Exception do
    begin
      Writeln(E.ClassName, ': ', E.Message);
      ExitCode := 1;
    end;
  end;
end.
