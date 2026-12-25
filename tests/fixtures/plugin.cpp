// A library, and with HOST a small stand-in for `rundll32`, which loads the library that its command
// line names and calls the export. Built for x64 and x86 by tests/unpack.rs.
#include <windows.h>
#include <stdlib.h>
#include <string.h>

#ifdef HOST

// `"C:\there\plugin.dll",Start and more`
int WINAPI WinMain(HINSTANCE self, HINSTANCE, LPSTR line, int) {
    char dll[1024];
    char* end = strstr(line, "\",");
    if (*line != '"' || !end) return 1;
    *end = 0;
    strcpy_s(dll, line + 1);
    char* name = end + 2;
    char* rest = strchr(name, ' ');
    if (rest) *rest++ = 0;
    HMODULE m = LoadLibraryA(dll);
    if (!m) return 2;
    typedef void(CALLBACK * Export)(HWND, HINSTANCE, LPSTR, int);
    Export f = (Export)GetProcAddress(m, *name == '#' ? (LPCSTR)(ULONG_PTR)atoi(name + 1) : name);
    if (!f) return 3;
    f(0, self, rest ? rest : (char*)"", 0);
    return 4;
}

#else

extern "C" __declspec(dllexport) volatile LONG early = 0;

static void NTAPI before(void*, DWORD why, void*) { if (why == DLL_PROCESS_ATTACH) InterlockedIncrement(&early); }
#ifdef _WIN64
#pragma comment(linker, "/INCLUDE:_tls_used")
#pragma comment(linker, "/INCLUDE:first_callback")
#pragma const_seg(".CRT$XLB")
extern "C" const PIMAGE_TLS_CALLBACK first_callback = before;
#pragma const_seg()
#else
#pragma comment(linker, "/INCLUDE:__tls_used")
#pragma comment(linker, "/INCLUDE:_first_callback")
#pragma comment(linker, "/EXPORT:Start=_Start@16")
#pragma data_seg(".CRT$XLB")
extern "C" PIMAGE_TLS_CALLBACK first_callback = before;
#pragma data_seg()
#endif
extern "C" __declspec(dllexport) void* const callback = (void*)before;

BOOL WINAPI DllMain(HINSTANCE, DWORD why, void*) { if (why == DLL_PROCESS_ATTACH) InterlockedIncrement(&early); return TRUE; }

// Ends the program with what it was given.
extern "C"
#ifdef _WIN64
__declspec(dllexport)
#endif
void CALLBACK Start(HWND, HINSTANCE, LPSTR rest, int) { ExitProcess(atoi(rest) + early); }

#endif
