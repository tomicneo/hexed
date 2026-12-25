// The program that tests/look.rs looks at without debugging it. Built for x64 and x86 by the test itself.
// It ends by itself after a minute.
#include <windows.h>
#include <sddl.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "advapi32")

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

// Goes up all the time.
DATA volatile LONG beats = 0;
// What is written to `question` comes back doubled.
DATA volatile LONG question = 0, answer = 0;
DATA volatile LONG load = 0, go_on = 0;
// How often a debugger was there, and how many threads have begun.
DATA volatile LONG noticed = 0, begun = 0;
// The same number from before anybody could look at this.
DATA volatile LONG begun_alone = -1;
DATA const LONG fixed[4] = {11, 22, 33, 44};
DATA void* volatile block = 0;

API void marker(void) { InterlockedIncrement(&noticed); }

static void NTAPI each_thread(void*, DWORD why, void*) { if (why == DLL_THREAD_ATTACH) InterlockedIncrement(&begun); }
#ifdef _WIN64
#pragma comment(linker, "/INCLUDE:_tls_used")
#pragma comment(linker, "/INCLUDE:on_thread")
#pragma const_seg(".CRT$XLB")
extern "C" const PIMAGE_TLS_CALLBACK on_thread = each_thread;
#pragma const_seg()
#else
#pragma comment(linker, "/INCLUDE:__tls_used")
#pragma comment(linker, "/INCLUDE:_on_thread")
#pragma data_seg(".CRT$XLB")
extern "C" PIMAGE_TLS_CALLBACK on_thread = each_thread;
#pragma data_seg()
#endif

static bool debugged() {
    static auto query = (LONG(NTAPI*)(HANDLE, int, void*, ULONG, ULONG*))GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryInformationProcess");
    BOOL remote = FALSE;
    DWORD_PTR port = 0;
    CheckRemoteDebuggerPresent(GetCurrentProcess(), &remote);
    query(GetCurrentProcess(), 7, &port, sizeof port, 0);
    return IsDebuggerPresent() || remote || port;
}

static DWORD WINAPI resting(void*) { Sleep(INFINITE); return 0; }

// What others may not do with this process, although its user started them.
static void forbid(const char* rights) {
    char text[64];
    sprintf_s(text, "D:(D;;%s;;;WD)(A;;GA;;;WD)", rights);
    PSECURITY_DESCRIPTOR d = 0;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorA(text, SDDL_REVISION_1, &d, 0)) ExitProcess(2);
    if (!SetKernelObjectSecurity(GetCurrentProcess(), DACL_SECURITY_INFORMATION, d)) ExitProcess(3);
}

extern "C" int main(int argc, char** argv) {
    const char* what = argc > 1 ? argv[1] : "";
    if (!strcmp(what, "unwritable")) forbid("0x20");
    if (!strcmp(what, "unreadable")) forbid("0x10");
    DWORD id;
    HANDLE asleep = CreateThread(0, 0, resting, 0, CREATE_SUSPENDED, &id);
    auto call = (HRESULT(WINAPI*)(HANDLE, PCWSTR))GetProcAddress(GetModuleHandleA("kernel32.dll"), "SetThreadDescription");
    if (call) call(asleep, L"asleep");
    // Two pages, the second of which may only be read.
    char* pages = (char*)VirtualAlloc(0, 0x2000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    DWORD old;
    memset(pages, 0x41, 0x2000);
    VirtualProtect(pages + 0x1000, 0x1000, PAGE_READONLY, &old);
    block = pages;
    // As packers do, so that nobody finds out from the memory how large this is.
    if (!strcmp(what, "headless")) {
        void* head = GetModuleHandleA(0);
        if (!VirtualProtect(head, 0x1000, PAGE_READWRITE, &old)) ExitProcess(4);
        SecureZeroMemory(head, 0x1000);
        VirtualProtect(head, 0x1000, old, &old);
    }
    char name[64];
    sprintf_s(name, "Local\\hexed-ready-%lu", GetCurrentProcessId());
    begun_alone = begun;
    CreateEventA(0, TRUE, TRUE, name);
    HMODULE more = 0;
    ULONGLONG start = GetTickCount64();
    while (!go_on && GetTickCount64() - start < 60000) {
        Sleep(10);
        beats++;
        answer = question * 2;
        if (debugged()) noticed++;
        if (load && !more) more = LoadLibraryA("version.dll");
        if (!load && more) FreeLibrary(more), more = 0;
    }
    return go_on ? 8 : 9;
}
