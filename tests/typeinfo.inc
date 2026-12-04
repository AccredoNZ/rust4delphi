{$L typeinfo.obj}
{$L sizeddelete.obj}
{$L delete.obj}

procedure free(Ptr: Pointer); cdecl; external 'msvcrt.dll' name 'free';
