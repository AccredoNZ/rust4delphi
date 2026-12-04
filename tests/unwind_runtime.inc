{$IFDEF CPUX64}
procedure _CxxThrowException; external 'msvcrt.dll' name '_CxxThrowException';
{$ENDIF}
{$IFDEF CPUX86}
procedure RustCxxThrowException; external 'msvcrt.dll' name '_CxxThrowException';
{$ENDIF}
