program RustZlibTest;

{$APPTYPE CONSOLE}

uses
  Winapi.Windows, System.SysUtils, RustZlib, RustZlibCheck;

var
  Settings: TFormatSettings;

procedure ReportRow(const Row: TRustZlibCheckRow);
var
  Ratio: string;
begin
  if Row.Kind = rckSize then
  begin
    if Row.PathwaySize[rzpDelphiZlib] > 0 then
      Ratio := Format('%.2f', [Row.PathwaySize[rzpRustApi] / Row.PathwaySize[rzpDelphiZlib]], Settings)
    else
      Ratio := '0.00';
    Writeln(Format('SIZE file=%s format=%s level=%d rust_api=%d rust_c_api=%d delphi=%d ratio=%s',
      [Row.FileName, RustZlibFormatName(Row.Format), Row.Level, Row.PathwaySize[rzpRustApi],
       Row.PathwaySize[rzpRustCApi], Row.PathwaySize[rzpDelphiZlib], Ratio]));
  end
  else if not Row.Passed then
  begin
    case Row.Kind of
      rckRoundTrip:
        Writeln(Format('FAIL file=%s kind=roundtrip format=%s level=%d compress=%s decompress=%s detail=%s',
          [Row.FileName, RustZlibFormatName(Row.Format), Row.Level, RustZlibPathwayName(Row.CompressPathway),
           RustZlibPathwayName(Row.DecompressPathway), Row.Detail]));
      rckIdentical:
        Writeln(Format('FAIL file=%s kind=identical format=%s level=%d detail=%s',
          [Row.FileName, RustZlibFormatName(Row.Format), Row.Level, Row.Detail]));
      rckDamaged:
        Writeln(Format('FAIL file=%s kind=damaged format=%s level=%d compress=%s decompress=%s detail=%s',
          [Row.FileName, RustZlibFormatName(Row.Format), Row.Level, RustZlibPathwayName(Row.CompressPathway),
           RustZlibPathwayName(Row.DecompressPathway), Row.Detail]));
    end;
  end;
end;

procedure ReportLine(const Line: string);
begin
  Writeln(Line);
end;

procedure Fail(const Message: string);
begin
  Writeln('FAIL ' + Message);
  Writeln('RustZlibTest FAIL failures=1');
  Halt(1);
end;

var
  Folder: string;
  Search: TSearchRec;
  Names: TArray<string>;
  Totals: TRustZlibCheckTotals;
  StreamTotals: TRustZlibStreamTotals;
  I, J: Integer;
  Swap: string;
begin
  SetErrorMode(SEM_FAILCRITICALERRORS or SEM_NOGPFAULTERRORBOX);
  Settings := TFormatSettings.Invariant;
  {$IFDEF WIN64}
  Writeln('Static Rust unwind records=', RustZlibUnwindRecords);
  {$ENDIF}
  if ParamCount <> 1 then Fail('usage: RustZlibTest <corpus folder>');
  Folder := IncludeTrailingPathDelimiter(ParamStr(1));
  if not DirectoryExists(Folder) then Fail('corpus folder not found: ' + Folder);
  if FindFirst(Folder + '*', faAnyFile, Search) = 0 then
  try
    repeat
      if (Search.Attr and faDirectory) = 0 then
      begin
        SetLength(Names, Length(Names) + 1);
        Names[High(Names)] := Folder + Search.Name;
      end;
    until FindNext(Search) <> 0;
  finally
    FindClose(Search);
  end;
  if Length(Names) = 0 then Fail('corpus folder has no files: ' + Folder);
  for I := 1 to High(Names) do
    for J := I downto 1 do
      if CompareStr(Names[J - 1], Names[J]) > 0 then
      begin
        Swap := Names[J - 1];
        Names[J - 1] := Names[J];
        Names[J] := Swap;
      end;
  try
    Totals := RunRustZlibCheck(Names, RustZlibAllFormats, RustZlibAllLevels, RustZlibAllPathways, ReportRow);
  except
    on E: Exception do Fail('exception ' + E.ClassName + ': ' + E.Message);
  end;
  try
    StreamTotals := RunRustZlibStreamCheck(Names, ReportLine);
  except
    on E: Exception do Fail('exception ' + E.ClassName + ': ' + E.Message);
  end;
  if (Totals.Failures = 0) and (StreamTotals.Failures = 0) then
    Writeln(Format('RustZlibTest PASS roundtrips=%d identical=%d damaged=%d stream=%d parity=%d',
      [Totals.RoundTrips, Totals.Identical, Totals.Damaged, StreamTotals.Stream, StreamTotals.Parity]))
  else
  begin
    Writeln(Format('RustZlibTest FAIL failures=%d', [Totals.Failures + StreamTotals.Failures]));
    Halt(1);
  end;
end.
