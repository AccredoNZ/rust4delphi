unsigned long __stdcall htonl(unsigned long);
__declspec(dllimport) unsigned short __stdcall htons(unsigned short);
int native_leaf(int value) {
    return (int)htonl(htonl(htons(htons((unsigned short)value))));
}
