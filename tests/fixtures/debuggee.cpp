// The program that tests/debugger.rs debugs. The first argument says what to do; the exit code
// tells how it went. Built for x64 and x86 by the test itself, without a console.
#include <windows.h>
#include <intrin.h>
#include <stdexcept>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)
#pragma section(".bytes", read, execute)
#define CODE extern "C" __declspec(dllexport) __declspec(allocate(".bytes")) const unsigned char

DATA volatile LONG watched = 0;
DATA volatile __int64 ready = 0;
DATA volatile LONG go_on = 0;
DATA volatile LONG total = 0;
DATA unsigned char buffer[256] = {1, 2, 3, 4, 5, 6, 7, 8};
static volatile LONG sink = 0;
// A page of its own.
#pragma section(".paged", read, write)
extern "C" __declspec(dllexport) __declspec(allocate(".paged")) __declspec(align(4096)) volatile LONG paged[0x400] = {};

// Every address and byte of these is known to the test.
// 00 xor eax,eax; 02 inc eax; 04 call 11; 09 cmp eax,5; 0C jne 10; 0E nop; 0F ret; 10 int3; 11 add eax,4; 14 ret
CODE sequence[] = {0x31, 0xC0, 0xFF, 0xC0, 0xE8, 8, 0, 0, 0, 0x83, 0xF8, 5, 0x75, 2, 0x90, 0xC3, 0xCC, 0x83, 0xC0, 4, 0xC3};
// 00 call 05; 05 pop rax; 06 xor eax,eax; 08 ret
CODE where_am_i[] = {0xE8, 0, 0, 0, 0, 0x58, 0x31, 0xC0, 0xC3};
// pushf; pop rax; ret
CODE flags_of[] = {0x9C, 0x58, 0xC3};
// 00 int1; 01 ret
CODE own_int1[] = {0xF1, 0xC3};
#ifdef _WIN64
// 00 pushfq; 01 or qword [rsp],100; 09 popfq; 0A nop; 0B ret
CODE own_trap[] = {0x9C, 0x48, 0x81, 0x0C, 0x24, 0, 1, 0, 0, 0x9D, 0x90, 0xC3};
// 00 push rdi; 01 mov rdi,rcx; 04 mov ecx,20; 09 xor eax,eax; 0B rep stosb; 0D pop rdi; 0E ret
CODE fill[] = {0x57, 0x48, 0x89, 0xCF, 0xB9, 0x20, 0, 0, 0, 0x31, 0xC0, 0xF3, 0xAA, 0x5F, 0xC3};
// mov eax,ss; mov ss,eax; pushfq; pop rax; ret
CODE flags_after_ss[] = {0x8C, 0xD0, 0x8E, 0xD0, 0x9C, 0x58, 0xC3};
#else
// 00 pushfd; 01 or dword [esp],100; 08 popfd; 09 nop; 0A ret
CODE own_trap[] = {0x9C, 0x81, 0x0C, 0x24, 0, 1, 0, 0, 0x9D, 0x90, 0xC3};
// 00 push edi; 01 mov edi,[esp+8]; 05 mov ecx,20; 0A xor eax,eax; 0C rep stosb; 0E pop edi; 0F ret
CODE fill[] = {0x57, 0x8B, 0x7C, 0x24, 8, 0xB9, 0x20, 0, 0, 0, 0x31, 0xC0, 0xF3, 0xAA, 0x5F, 0xC3};
CODE flags_after_ss[] = {0x8C, 0xD0, 0x8E, 0xD0, 0x9C, 0x58, 0xC3};
#endif

API void marker(void) { InterlockedIncrement(&sink); }
API int counted(int i) { InterlockedIncrement(&total); return i * 2 + sink * 0; }
API void write_watched(int v) { watched = v; }
API int read_watched(void) { return watched; }

API int recurse(int n) {
    if (n == 0) { marker(); return 1; }
    int r = recurse(n - 1);
    return r + n + sink * 0;
}

API int around(int n) { do { sink = n; } while (--n); return 7; }

API int chain_c(int x) { char room[300]; sprintf_s(room, "%d", x); marker(); return (int)strlen(room) + sink * 0; }
API int chain_b(int x) { int r = chain_c(x + 1); return r * 3 + sink * 0; }
API int chain_a(int x) { int r = chain_b(x + 1); return r + 1 + sink * 0; }

API int __stdcall std_inner(int a, int b, int c) { marker(); return a + b + c + sink * 0; }
API int fast_outer(int a) { int r = std_inner(a, 2, 3); r += std_inner(a, r, 1); return r + sink * 0; }

API void storm(void) { InterlockedIncrement(&total); }
API void quiet_storm(void) { InterlockedIncrement(&watched); }

static LONG rounds = 300;
static volatile LONG stormed = 0;
static DWORD WINAPI storming(void*) { LONG i = 0; for (; rounds ? i < rounds : !go_on; i++) { storm(); quiet_storm(); } InterlockedExchangeAdd(&stormed, i); return 0; }
// Programs that never end by themselves do so after ten minutes, in case the test that wants them is gone.
static const DWORD LONGEST = 600000;
static DWORD WINAPI spinning(void*) { for (;;) sink++; }
static volatile LONG asleep = 0;
static DWORD WINAPI sleeping(void*) { InterlockedIncrement(&asleep); Sleep(INFINITE); return 0; }
static DWORD WINAPI patient(void*) { InterlockedIncrement(&asleep); while (!go_on) Sleep(1); write_watched(77); return 0; }
static DWORD WINAPI worker(void*) { write_watched(77); return 0; }
typedef LONG(NTAPI* Yield)(void);
#ifdef _M_IX86
// Keeps in ebx how often it has been in Windows, and the same in `total`, one instruction apart.
static __declspec(naked) void cycle(Yield) {
    __asm {
        mov esi, [esp + 4]
        xor ebx, ebx
    again:
        inc ebx
        mov total, ebx
        call esi
        jmp again
    }
}
static DWORD WINAPI cycling(void*) { cycle((Yield)GetProcAddress(GetModuleHandleA("ntdll"), "NtYieldExecution")); return 0; }
#endif
static DWORD WINAPI locking(void*) {
    typedef LONG(NTAPI * Lock)(ULONG, ULONG*, ULONG_PTR*);
    ULONG_PTR cookie;
    ((Lock)GetProcAddress(GetModuleHandleA("ntdll"), "LdrLockLoaderLock"))(0, 0, &cookie);
    go_on = 1;
    Sleep(INFINITE);
    return 0;
}
static HANDLE spawn(LPTHREAD_START_ROUTINE f, DWORD flags = 0) { DWORD id; return CreateThread(0, 0, f, 0, flags, &id); }

// For whoever started it without a debugger.
static void announce() {
    char name[64];
    sprintf_s(name, "Local\\hexed-ready-%lu", GetCurrentProcessId());
    CreateEventA(0, TRUE, TRUE, name);
    ready = 1;
}

static DWORD caught_flags = 0;
static int filter(EXCEPTION_POINTERS* e) { caught_flags = e->ContextRecord->EFlags; return EXCEPTION_EXECUTE_HANDLER; }
API void bad_read(void) { sink += *(volatile int*)0; }
API void bad_write(void) { *(volatile int*)16 = 1; }
API int handled_fault(void) {
    __try { bad_read(); } __except (filter(GetExceptionInformation())) { return caught_flags & 0x100 ? 45 : 44; }
    return 1;
}
API int own_int3(void) {
    __try { __debugbreak(); return 9; } __except (EXCEPTION_EXECUTE_HANDLER) { return 10; }
}
API int trapped(const unsigned char* f) {
    marker();
    __try { ((void (*)())(void*)f)(); } __except (GetExceptionCode() == EXCEPTION_SINGLE_STEP ? EXCEPTION_EXECUTE_HANDLER : EXCEPTION_CONTINUE_SEARCH) { return 1; }
    return 2;
}
API void sets_event(void) { SetEvent(CreateEventA(0, 1, 0, 0)); }
API int thrower(void) {
    try { throw std::runtime_error("boom"); } catch (const std::exception& e) { return (int)strlen(e.what()); }
}
#pragma warning(disable : 4717)
API int bottomless(int n) { volatile char room[4000]; room[n % 4000] = 1; return bottomless(n + 1) + room[5]; }

static int hidden() {
    int marks = IsDebuggerPresent() ? 1 : 0;
#ifdef _WIN64
    unsigned char* peb = (unsigned char*)__readgsqword(0x60);
    unsigned char* heap = *(unsigned char**)(peb + 0x30);
    DWORD global = *(DWORD*)(peb + 0xBC), flags = *(DWORD*)(heap + 0x70), force = *(DWORD*)(heap + 0x74);
#else
    unsigned char* peb = (unsigned char*)__readfsdword(0x30);
    unsigned char* heap = *(unsigned char**)(peb + 0x18);
    DWORD global = *(DWORD*)(peb + 0x68), flags = *(DWORD*)(heap + 0x40), force = *(DWORD*)(heap + 0x44);
#endif
    if (global & 0x70) marks |= 2;
    if ((flags & 0x40000060) || force) marks |= 4;
    return marks;
}
static void name_threads() {
    typedef HRESULT(WINAPI * Describe)(HANDLE, PCWSTR);
    ((Describe)GetProcAddress(GetModuleHandleA("kernelbase"), "SetThreadDescription"))(GetCurrentThread(), L"the main one");
    HANDLE t = spawn(sleeping);
    while (!asleep) Sleep(1);
    struct { DWORD type; const char* name; DWORD id, flags; } old = {0x1000, "the old way", GetThreadId(t), 0};
    __try { RaiseException(0x406D1388, 0, sizeof old / sizeof(ULONG_PTR), (ULONG_PTR*)&old); } __except (EXCEPTION_EXECUTE_HANDLER) {}
}

static void reload() {
    for (int i = 0; i < 3; i++) {
        HMODULE m = LoadLibraryA("version.dll");
        typedef DWORD(WINAPI * Size)(LPCWSTR, LPDWORD);
        DWORD h;
        ((Size)GetProcAddress(m, "GetFileVersionInfoSizeW"))(L"nothing here", &h);
        FreeLibrary(m);
    }
}

static int guarded() {
    unsigned char* p = (unsigned char*)VirtualAlloc(0, 0x3000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    memset(p, 0x41, 0x3000);
    DWORD old;
    VirtualProtect(p + 0x1000, 0x1000, PAGE_READWRITE | PAGE_GUARD, &old);
    ready = (__int64)(ULONG_PTR)p;
    marker();
    __try { sink += p[0x1800]; } __except (GetExceptionCode() == STATUS_GUARD_PAGE_VIOLATION ? EXCEPTION_EXECUTE_HANDLER : EXCEPTION_CONTINUE_SEARCH) { return 21; }
    return 22;
}

static int many_regions() {
    for (int i = 0; i < 40; i++) {
        unsigned char* p = (unsigned char*)VirtualAlloc(0, 128 * 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        DWORD old;
        for (int k = 0; k < 128; k += 2) VirtualProtect(p + k * 0x1000, 0x1000, PAGE_READONLY, &old);
    }
    marker();
    return ((int (*)())(void*)sequence)();
}

// Code that arrives late, as in a packed program.
static int unpack() {
    unsigned char* p = (unsigned char*)VirtualAlloc(0, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    memset(p, 0x90, 64);
    p[64] = 0xC3;
    ready = (__int64)(ULONG_PTR)p;
    marker();
    static const unsigned char code[] = {0xB8, 0x2A, 0, 0, 0, 0xC3};  // mov eax,42; ret
    memcpy(p, code, sizeof code);
    marker();
    return ((int (*)())p)();
}

// Memory made on demand: the handler sees to it and lets the instruction go on, with the registers
// that Windows has written down. `patiently`, not before the debugger is gone or says so.
static unsigned char* late = 0;
static int make(EXCEPTION_POINTERS* e, bool patiently) {
    caught_flags = e->ContextRecord->EFlags;
    ready = 1;
    while (patiently && !go_on && IsDebuggerPresent()) Sleep(1);
    VirtualAlloc(late, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    return EXCEPTION_CONTINUE_EXECUTION;
}
API void touch_late(void) { late[5] = 7; }
static int on_demand(bool patiently) {
    late = (unsigned char*)VirtualAlloc(0, 0x1000, MEM_RESERVE, PAGE_READWRITE);
    __try { touch_late(); } __except (make(GetExceptionInformation(), patiently)) {}
    for (int i = 0; i < 10; i++) quiet_storm();
    return caught_flags & 0x100 ? 20 : 19;
}

// Threads, modules and exceptions that never end, until the program is told to go on. Whatever is
// not as it should be sets a bit of its own.
DATA volatile LONG mishaps = 0;
// Goes up as long as they are all alive.
DATA volatile LONG beats = 0;
static DWORD WINAPI bearing(void*) { while (!go_on) { HANDLE t = spawn(worker); WaitForSingleObject(t, INFINITE); CloseHandle(t); InterlockedIncrement(&beats); } return 0; }
static DWORD WINAPI loading(void*) { while (!go_on) { reload(); InterlockedIncrement(&beats); } return 0; }
static DWORD WINAPI raising(void*) {
    while (!go_on) {
        if (int r = handled_fault(); r != 44) InterlockedOr(&mishaps, 1 | r << 8);
        __try { RaiseException(0xE06D7363, 0, 0, 0); InterlockedOr(&mishaps, 2); } __except (EXCEPTION_EXECUTE_HANDLER) {}
        VirtualFree(late, 0x1000, MEM_DECOMMIT);
        __try { touch_late(); } __except (make(GetExceptionInformation(), false)) {}
        if (caught_flags & 0x100) InterlockedOr(&mishaps, 4);
        InterlockedIncrement(&beats);
    }
    return 0;
}
static DWORD WINAPI signalling(void*) {
    HANDLE e = CreateEventA(0, 1, 0, 0);
    while (!go_on) { SetEvent(e); if (WaitForSingleObject(e, 0) != WAIT_OBJECT_0) InterlockedOr(&mishaps, 8); ResetEvent(e); if (((int (*)())(void*)sequence)() != 5) InterlockedOr(&mishaps, 16); InterlockedIncrement(&beats); }
    return 0;
}
// Code that is made, run and made anew, in a page that allows both and in one that goes back and forth.
static DWORD WINAPI making(void*) {
    unsigned char* p = (unsigned char*)VirtualAlloc(0, 0x2000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    for (int i = 1; !go_on; i++) {
        for (int k = 0; k < 2; k++) {
            unsigned char* at = p + k * 0x1000 + 0x20;
            DWORD was;
            if (k) VirtualProtect(at, 6, PAGE_READWRITE, &was);
            at[0] = 0xB8; at[5] = 0xC3;
            *(volatile int*)(at + 1) = i;
            if (k) VirtualProtect(at, 6, PAGE_EXECUTE_READ, &was);
            if (((int (*)())at)() != i) InterlockedOr(&mishaps, 32);
        }
        paged[i & 0xFF] = i;
        if (paged[i & 0xFF] != i) InterlockedOr(&mishaps, 64);
        Sleep(i % 8 == 0);
    }
    return 0;
}
static int restless() {
    late = (unsigned char*)VirtualAlloc(0, 0x1000, MEM_RESERVE, PAGE_READWRITE);
    rounds = 0;
    LPTHREAD_START_ROUTINE all[] = {storming, storming, bearing, raising, loading, signalling, making};
    HANDLE t[7];
    for (int i = 0; i < 7; i++) t[i] = spawn(all[i]);
    announce();
    if (WaitForMultipleObjects(7, t, TRUE, LONGEST) == WAIT_TIMEOUT) return 4;
    return mishaps ? 3 : total == stormed ? 1 : 2;
}

int main(int argc, char** argv) {
    const char* what = argc > 1 ? argv[1] : "";
    auto is = [&](const char* s) { return !strcmp(what, s); };
    if (is("exit")) return 7;
    if (is("arguments")) return argc == 4 && !strcmp(argv[2], "two words") && !strcmp(argv[3], "x") ? 11 : 12;
    if (is("folder")) { char b[MAX_PATH]; GetCurrentDirectoryA(MAX_PATH, b); OutputDebugStringA(b); return 0; }
    if (is("around")) { ready = around(3000000); return 9; }
    if (is("recurse")) return recurse(5);
    if (is("calls")) { int s = 0; for (int i = 0; i < 10; i++) s += counted(i); return s; }
    if (is("errors")) { for (int i = 0; i < 10; i++) { SetLastError(0x1000 + i); counted(i); } return 16; }
    if (is("many")) { for (int i = 0; i < 3000; i++) counted(i); return total == 3000 ? 3 : 4; }
    if (is("watch")) {
        write_watched(1); write_watched(2);
        int r = read_watched();
        write_watched(3);
        WaitForSingleObject(spawn(worker), INFINITE);
        return r + watched;
    }
    if (is("steps")) return ((int (*)())(void*)sequence)();
    if (is("where")) return ((int (*)())(void*)where_am_i)() + 13;
    if (is("flags")) return ((size_t(*)())(void*)flags_of)() & 0x100 ? 2 : 1;
    if (is("flags_ss")) return ((size_t(*)())(void*)flags_after_ss)() & 0x100 ? 2 : 1;
    if (is("fill")) { ((void (*)(void*))(void*)fill)(buffer); return buffer[0] + buffer[31]; }
    if (is("recurse")) return recurse(5);
    if (is("chain")) return chain_a(1);
    if (is("stdcall")) return fast_outer(1);
    if (is("threads") || is("storm")) {
        // The storm goes on for a while after the debugger has left, however long that takes.
        if (is("storm")) rounds = 0;
        HANDLE t[8];
        for (auto& h : t) h = spawn(storming);
        if (!rounds) { while (IsDebuggerPresent()) Sleep(1); Sleep(20); go_on = 1; }
        WaitForMultipleObjects(8, t, TRUE, INFINITE);
        return total == stormed && watched == stormed ? 1 : 2;
    }
    // As on a computer with a single processor.
    if (is("one")) SetProcessAffinityMask(GetCurrentProcess(), (DWORD_PTR)1 << GetCurrentProcessorNumber());
    if (is("wait") || is("one")) {
        spawn(sleeping);
        while (!asleep) Sleep(1);
        announce();
        while (!go_on) { counted(1); Sleep(1); } return 33; }
    if (is("busy")) { HANDLE t = spawn(spinning); while (!sink) Sleep(1); go_on = (LONG)GetThreadId(t); ready = 1; Sleep(LONGEST); return 4; }
#ifdef _M_IX86
    if (is("cycle")) { HANDLE t = spawn(cycling); while (!total) Sleep(1); go_on = (LONG)GetThreadId(t); ready = 1; Sleep(LONGEST); return 4; }
#endif
    if (is("locked")) { spawn(locking); Sleep(LONGEST); return 4; }
    if (is("suspended")) { HANDLE t = spawn(patient); while (!asleep) Sleep(1); Sleep(50); SuspendThread(t); marker(); go_on = 1; ResumeThread(t); WaitForSingleObject(t, INFINITE); return watched; }
    // A thread that Windows has made but not begun. Its number is in `total`.
    if (is("held_birth")) { HANDLE t = spawn(worker, CREATE_SUSPENDED); total = (LONG)GetThreadId(t); announce(); while (!go_on) Sleep(1); ResumeThread(t); WaitForSingleObject(t, INFINITE); return 8; }
    if (is("births")) { for (int i = 0; i < 60; i++) { HANDLE t = spawn(worker); for (volatile int k = 0; k < i * 8000; k++) {} marker(); WaitForSingleObject(t, INFINITE); } return watched; }
    if (is("relay")) {
        static HANDLE e; e = CreateEventA(0, FALSE, FALSE, 0);
        spawn([](void*) -> DWORD { Sleep(100); storm(); SetEvent(e); return 0; });
        marker();
        WaitForSingleObject(e, INFINITE);
        return 6;
    }
    if (is("fault")) return handled_fault();
    if (is("demand")) return on_demand(false);
    if (is("demand_wait")) return on_demand(true);
    if (is("restless")) return restless();
    if (is("crash")) { bad_write(); return 1; }
    if (is("report")) {
        typedef HRESULT(WINAPI * Block)(void*, DWORD);
        ((Block)GetProcAddress(GetModuleHandleA("kernel32"), "WerRegisterMemoryBlock"))(buffer, 64);
        bad_write();
        return 1;
    }
    if (is("int3")) return own_int3();
    if (is("int1")) return trapped(own_int1);
    if (is("trap")) return trapped(own_trap);
    if (is("event")) { sets_event(); return 9; }
    if (is("swallow")) { RaiseException(0xE0001234, 0, 0, 0); OutputDebugStringA("after"); OutputDebugStringA("later"); return 9; }
    if (is("long")) { static char b[2001]; memset(b, 'x', 2000); for (int i = 0; i < 9500; i++) OutputDebugStringA(b); OutputDebugStringA("the last"); return 9; }
    if (is("throw")) return thrower();
    if (is("uncaught")) throw std::runtime_error("nobody listens");
    if (is("overflow")) return bottomless(0);
    if (is("null_call")) { ((void (*)())(ULONG_PTR)go_on)(); return 1; }
    if (is("output")) { OutputDebugStringA("plain text\n"); OutputDebugStringW(L"wide \x4F60\x597D"); return 0; }
    if (is("hidden")) return hidden();
    if (is("wide")) { ready = 1; ready = 2; marker(); return 14; }
    if (is("crowd")) { for (int i = 0; i < 200; i++) spawn(sleeping); while (asleep < 200) Sleep(1); marker(); return 15; }
    if (is("names")) { name_threads(); marker(); return 0; }
    if (is("reload")) { reload(); return 5; }
    if (is("guard")) return guarded();
    if (is("regions")) return many_regions();
    if (is("unpack")) return unpack();
    if (is("end_thread")) { WaitForSingleObject(spawn([](void*) -> DWORD { marker(); return 0; }), INFINITE); return 8; }
    if (is("float")) { __m128 v = _mm_set_ps(4, 3, 2, 1); marker(); alignas(16) float f[4]; _mm_store_ps(f, v); return (int)(f[0] + f[3]); }
    return 100;
}
