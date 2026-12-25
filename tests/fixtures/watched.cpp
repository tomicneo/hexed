// A program that uses a table in every way: with many threads, with long instructions and through
// Windows. The first argument says how. Built for x64 by tests/unpack.rs.
#include <winsock2.h>
#include <windows.h>
#include <intrin.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "ws2_32")

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

// Pages of its own.
#pragma section(".table", read, write)
extern "C" __declspec(dllexport) __declspec(allocate(".table")) __declspec(align(4096)) volatile LONG table[0x1000] = {};
extern "C" __declspec(dllexport) __declspec(allocate(".table")) __declspec(align(4096)) volatile LONG behind = 0;
static volatile LONG sink = 0;

API void marker(void) { InterlockedIncrement(&sink); }
API void write_table(int i, int v) { table[i] = v; }
API int read_table(int i) { return table[i]; }
API void add_table(int i) { InterlockedIncrement(&table[i]); }
API void copy_table(void) { __movsd((unsigned long*)&table[0x500], (unsigned long*)&table[0x100], 0x300); }

static DWORD WINAPI adding(void* n) {
    for (int i = 0; i < 300; i++) add_table(0x400 + (int)(ULONG_PTR)n * 8);
    return 0;
}

static int from_file(bool overlapped) {
    wchar_t dir[MAX_PATH], path[MAX_PATH];
    GetTempPathW(MAX_PATH, dir);
    GetTempFileNameW(dir, L"hxd", 0, path);
    HANDLE f = CreateFileW(path, GENERIC_READ | GENERIC_WRITE, 0, 0, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE | (overlapped ? FILE_FLAG_OVERLAPPED : 0), 0);
    int from[0x100];
    for (int i = 0; i < 0x100; i++) from[i] = 7;
    DWORD n = 0;
    OVERLAPPED o = {};
    o.hEvent = CreateEventW(0, TRUE, FALSE, 0);
    WriteFile(f, from, sizeof from, &n, &o);
    GetOverlappedResult(f, &o, &n, TRUE);
    ResetEvent(o.hEvent);
    o.Offset = 0;
    marker();
    BOOL good = ReadFile(f, (void*)&table[0x3F0], sizeof from, overlapped ? 0 : &n, &o);
    if (!good && GetLastError() == ERROR_IO_PENDING) good = GetOverlappedResult(f, &o, &n, TRUE);
    CloseHandle(f);
    return good && table[0x400] == 7 && table[0x4EF] == 7 && table[0x4F0] == 0 ? 42 : 1;
}

static SOCKET partner;
static DWORD WINAPI sending(void*) { Sleep(200); int v[0x40]; for (int& x : v) x = 9; send(partner, (char*)v, sizeof v, 0); return 0; }

// To itself, inside this machine.
static int from_socket(void) {
    WSADATA d;
    if (WSAStartup(0x202, &d)) return 2;
    SOCKET l = socket(AF_INET, SOCK_STREAM, 0), a = socket(AF_INET, SOCK_STREAM, 0);
    sockaddr_in me = {};
    me.sin_family = AF_INET;
    me.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    int len = sizeof me;
    if (bind(l, (sockaddr*)&me, len) || listen(l, 1) || getsockname(l, (sockaddr*)&me, &len) || connect(a, (sockaddr*)&me, len)) return 3;
    partner = accept(l, 0, 0);
    CreateThread(0, 0, sending, 0, 0, 0);
    marker();
    int n = 0, got;
    while (n < 0x100 && (got = recv(a, (char*)&table[0x400] + n, 0x400 - n, 0)) > 0) n += got;
    return n == 0x100 && table[0x400] == 9 && table[0x43F] == 9 ? 42 : 1;
}

int main(int argc, char** argv) {
    const char* what = argc > 1 ? argv[1] : "";
    marker();
    if (!strcmp(what, "once")) { write_table(0x400, 5); write_table(0x3FF, 6); return read_table(0x400) + 37; }
    if (!strcmp(what, "threads")) {
        HANDLE t[4];
        for (int i = 0; i < 4; i++) t[i] = CreateThread(0, 0, adding, (void*)(ULONG_PTR)i, 0, 0);
        WaitForMultipleObjects(4, t, TRUE, INFINITE);
        return table[0x400] == 300 && table[0x408] == 300 && table[0x410] == 300 && table[0x418] == 300 ? 42 : 1;
    }
    if (!strcmp(what, "copy")) { for (int i = 0; i < 0x300; i++) table[0x100 + i] = i; marker(); copy_table(); return table[0x7FF] == 0x2FF ? 42 : 1; }
    if (!strcmp(what, "protect")) {
        // It must see and set its own protection, not ours.
        DWORD old = 0, again = 0;
        MEMORY_BASIC_INFORMATION m;
        VirtualProtect((void*)table, 0x1000, PAGE_READONLY, &old);
        VirtualProtect((void*)table, 0x1000, PAGE_READWRITE, &again);
        write_table(0x10, 3);
        VirtualQuery((void*)table, &m, sizeof m);
        return old == PAGE_READWRITE || old == PAGE_WRITECOPY ? again == PAGE_READONLY ? 42 : 2 : 1;
    }
    if (!strcmp(what, "busy")) { for (int i = 0; i < 20000; i++) write_table(1, i); marker(); return table[1] == 19999 ? 42 : 1; }
    if (!strcmp(what, "stack")) { volatile int here[4] = {}; marker(); here[1] = 2; return here[1] + 40; }
    if (!strcmp(what, "file")) return from_file(false);
    if (!strcmp(what, "overlapped")) return from_file(true);
    if (!strcmp(what, "socket")) return from_socket();
    return 100;
}
