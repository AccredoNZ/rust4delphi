program ZlibDemo;
{$APPTYPE CONSOLE}

uses System.SysUtils, RustZlib;

var
  Source, Compressed, Restored: TBytes;
begin
  Source := TEncoding.UTF8.GetBytes('Hello from Delphi and zlib-rs');
  if RustZlibCompress(Source, rzfZlib, 6, Compressed) <> 0 then
    raise Exception.Create('Rust compression failed');
  if RustZlibDecompress(Compressed, rzfZlib, Restored) <> 0 then
    raise Exception.Create('Rust decompression failed');
  if TEncoding.UTF8.GetString(Restored) <> TEncoding.UTF8.GetString(Source) then
    raise Exception.Create('Restored text differs');
  Writeln(TEncoding.UTF8.GetString(Restored));
  Writeln('Compressed ', Length(Source), ' bytes into ', Length(Compressed), ' bytes');
  Writeln('Restored ', Length(Restored), ' bytes');
end.
