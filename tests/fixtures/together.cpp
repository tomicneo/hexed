// What tests/together.rs debugs with several features of the engine on at once. The first argument says
// what to do, and the exit code is 42 if all of it went as it does without a debugger. Built for x64 and
// x86, and as a library that comes in two kinds.
#include <windows.h>
#include <setjmp.h>
#include <stdlib.h>
#include <string.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

#ifdef WHICH
// Both lie at the same address, one after the other, with other code there.
API int which(int n) { for (int i = 0; i < WHICH; i++) n = n * WHICH + i; return n; }
#else

static volatile LONG sink = 0;
DATA volatile LONG times = 0;
DATA volatile LONG go_on = 0;
#pragma section(".table", read, write)
extern "C" __declspec(dllexport) __declspec(allocate(".table")) __declspec(align(4096)) volatile LONG table[0x1000] = {};
extern "C" __declspec(dllexport) __declspec(allocate(".table")) __declspec(align(4096)) volatile LONG behind = 0;

API void marker(void) { InterlockedIncrement(&sink); }

// Functions that begin with a one-byte instruction, as bytes so that they are the same for x64 and x86.
#pragma section(".bytes", read, execute)
// 00 push ebx; 01 call 09; 06 jmp 01; 08 int3; 09 nop; 0A ret. It gets to 01 again without the push.
extern "C" __declspec(dllexport) __declspec(allocate(".bytes")) const unsigned char spins[] = {0x53, 0xE8, 3, 0, 0, 0, 0xEB, 0xF9, 0xCC, 0x90, 0xC3};
// 00 push ebx; 01 push edi; 02 mov ebx, 12345678; 07 mov edi, ecx; 09 inc edi; 0B call 20; 10 test edi, 3F
// 16 jne 09; 18 pop edi; 19 pop ebx; 1A ret
// 20 push ebx; 21 nop; 22 nop; 23 pop eax; 24 cmp eax, ebx; 26 jne 29; 28 ret; 29 ud2
extern "C" __declspec(dllexport) __declspec(allocate(".bytes")) const unsigned char pushes[] = {
    0x53, 0x57, 0xBB, 0x78, 0x56, 0x34, 0x12, 0x89, 0xCF, 0xFF, 0xC7, 0xE8, 0x10, 0, 0, 0, 0xF7, 0xC7, 0x3F, 0, 0, 0, 0x75, 0xF1, 0x5F, 0x5B, 0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC,
    0x53, 0x90, 0x90, 0x58, 0x39, 0xD8, 0x75, 1, 0xC3, 0x0F, 0x0B};
// Rests as `running` does.
static DWORD WINAPI looping(void* f) { for (int n = 0;; n += 64) { ((void(__fastcall*)(int))f)(n); Sleep(1); } }
static int beside(const unsigned char* code) {
    CreateThread(0, 0, looping, (void*)code, 0, 0);
    // Never for longer than a minute, in case nobody comes.
    for (int i = 0; !go_on && i < 30000; i++) { marker(); Sleep(1); }
    ExitProcess(42);
}

// Counts how often it is run and throws in the middle.
API int faulty(int n) {
    times = times + 1;
    __try { *(volatile int*)(ULONG_PTR)(n & 1) = n; } __except (EXCEPTION_EXECUTE_HANDLER) { return 41 + times; }
    return 1;
}

// Functions that are left by a jump out of them, with the longjmp of the program or one of Windows.
static jmp_buf out;
static void(__cdecl* volatile jump)(jmp_buf, int) = (void(__cdecl*)(jmp_buf, int))longjmp;
API int leaves(int n) { times = times + 1; if (n) jump(out, n); return 5; }
API int leaping(int n) {
    volatile int sum = 0;
    if (int came = setjmp(out)) return came + sum;
    sum = 2;
    return leaves(n) + 100;
}

// The same from so far down that the stack pointer says little.
API int leaves_far(int n) { volatile char much[0x18000]; much[0] = (char)n; much[1] = 0; return leaves(much[0]) + much[1]; }
API int leaping_far(int n) {
    volatile int sum = 0;
    if (int came = setjmp(out)) return came + sum;
    sum = 2;
    return leaves_far(n) + 100;
}

// Two fibers that are in the same function.
static LPVOID fibers[2];
API int switching(int me, int rounds) {
    int sum = 0;
    for (int i = 0; i < rounds; i++) { sum += me * 2 + 1; SwitchToFiber(fibers[1 - me]); }
    return sum;
}
static VOID CALLBACK other_fiber(void*) { times = switching(1, 1000); }

// The same with the smallest stacks there are, of which one begins where the other ends.
static LPVOID home, many[64];
static char* stacks[64];
static VOID CALLBACK small_fiber(void* p) {
    char here;
    stacks[(INT_PTR)p] = &here;
    SwitchToFiber(home);
    if (GetCurrentFiber() == fibers[1]) switching(1, 1000);
    times = switching(0, 10);
    SwitchToFiber(home);
}
static int small_fibers(void) {
    home = ConvertThreadToFiber(0);
    for (int i = 0; i < 64; i++) { many[i] = CreateFiberEx(0x1000, 0x10000, 0, small_fiber, (void*)(INT_PTR)i); SwitchToFiber(many[i]); }
    for (int a = 0; a < 64; a++) for (int b = 0; b < 64; b++) if (!fibers[0] && stacks[b] - stacks[a] > 0x8000 && stacks[b] - stacks[a] <= 0x10000) { fibers[0] = many[a]; fibers[1] = many[b]; }
    if (!fibers[0]) return 1;
    SwitchToFiber(fibers[0]);
    return times + 32;
}

// Threads that run through the same places nearly all the time. They rest now and then, or on a crowded
// computer nobody else would get to run between their breakpoints.
API int busy(int n) { InterlockedIncrement(&times); return n + 1; }
static DWORD WINAPI running(void*) { for (int i = 1; !go_on; i++) { busy(1); if (i % 64 == 0) Sleep(1); } return 0; }

// Windows writes into the table long after it was asked to.
static int slow_read(void) {
    HANDLE read, write;
    char name[64] = "\\\\.\\pipe\\hexed-together-";
    _ultoa(GetCurrentProcessId(), name + strlen(name), 10);
    read = CreateNamedPipeA(name, PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED, 0, 1, 4096, 4096, 0, 0);
    write = CreateFileA(name, GENERIC_WRITE, 0, 0, OPEN_EXISTING, 0, 0);
    for (int i = 0; i < 3; i++) CreateThread(0, 0, running, 0, 0, 0);
    int good = 0;
    for (int i = 0; i < 40; i++) {
        OVERLAPPED o = {};
        DWORD n = 0;
        if (!ReadFile(read, (void*)&table[0x400], 4, 0, &o) && GetLastError() != ERROR_IO_PENDING) return 2;
        Sleep(1);
        int v = i + 1;
        WriteFile(write, &v, 4, &n, 0);
        while (!HasOverlappedIoCompleted(&o)) Sleep(1);
        good += table[0x400] == v;
    }
    go_on = 1;
    return good + 2;
}

// Makes a function in memory of its own, which it can run at once or only later.
static int unpacks(bool at_once) {
    static const unsigned char answer[] = {0xB8, 42, 0, 0, 0, 0xC3};
    DWORD old;
    void* p = VirtualAlloc(0, 0x1000, MEM_COMMIT | MEM_RESERVE, at_once ? PAGE_EXECUTE_READWRITE : PAGE_READWRITE);
    memcpy(p, answer, sizeof answer);
    if (!at_once && (!VirtualProtect(p, 0x1000, PAGE_EXECUTE_READ, &old) || old != PAGE_READWRITE)) return 2;
    return ((int (*)())p)();
}

// Reads into the table from a pipe, in which something is at once or only when it may go on.
static HANDLE into;
static DWORD WINAPI writing(void*) {
    while (!go_on) Sleep(1);
    int v = 7;
    DWORD n;
    WriteFile(into, &v, 4, &n, 0);
    return 0;
}
static int reads(bool at_once) {
    HANDLE from;
    DWORD n = 0;
    CreatePipe(&from, &into, 0, 0);
    go_on = at_once;
    CreateThread(0, 0, writing, 0, 0, 0);
    marker();
    if (!ReadFile(from, (void*)&table[0x40], 4, &n, 0)) return 1000 + GetLastError();
    return n == 4 && table[0x40] == 7 ? 42 : 2;
}

static int libraries(char** names) {
    int sum = 0;
    for (int i = 0; i < 4; i++) {
        HMODULE m = LoadLibraryA(names[i % 2]);
        if (!m || (i && (HMODULE)fibers[0] != m)) return 3;
        fibers[0] = m;
        sum += ((int(__cdecl*)(int))GetProcAddress(m, "which"))(1);
        FreeLibrary(m);
    }
    return sum;
}

// Asks whether it is debugged in the ways that hexed answers.
static LONG(NTAPI* set_thread)(HANDLE, ULONG, void*, ULONG);
static LONG(NTAPI* ask_process)(HANDLE, ULONG, void*, ULONG, ULONG*);
static LONG(NTAPI* close_handle)(HANDLE);
API int asks(void) {
    int bad = 0;
    for (int i = 0; i < 5; i++) {
        if (set_thread(GetCurrentThread(), 0x11, 0, 0) != 0) bad |= 1;
        ULONG_PTR port = 1;
        if (ask_process(GetCurrentProcess(), 7, &port, sizeof port, 0) != 0 || port) bad |= 2;
        HANDLE object = (HANDLE)1;
        if (ask_process(GetCurrentProcess(), 0x1E, &object, sizeof object, 0) != (LONG)0xC0000353 || object) bad |= 4;
        if (close_handle((HANDLE)0xDEAD0) != (LONG)0xC0000008) bad |= 8;
        if (close_handle(CreateEventA(0, 0, 0, 0)) != 0) bad |= 16;
    }
    return 42 + bad;
}

API void crash(void) { *(volatile int*)16 = 1; }
static int crashing(void) {
    // Windows is to show nothing.
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    for (int i = 0; i < 3; i++) CreateThread(0, 0, running, 0, 0, 0);
    char name[64] = "Local\\hexed-ready-";
    _ultoa(GetCurrentProcessId(), name + strlen(name), 10);
    CreateEventA(0, TRUE, TRUE, name);
    // Never for longer than ten minutes, in case nobody comes.
    for (int i = 0; !go_on && i < 600000; i++) { table[0x20]++; Sleep(1); }
    crash();
    return 1;
}

int main(int argc, char** argv) {
    const char* what = argc > 1 ? argv[1] : "";
    auto is = [&](const char* s) { return !strcmp(what, s); };
    marker();
    if (is("faulty")) return faulty(argc);
    if (is("leaping") || is("windows_leaps")) {
        if (is("windows_leaps")) jump = (void(__cdecl*)(jmp_buf, int))GetProcAddress(LoadLibraryA("msvcrt.dll"), "longjmp");
        marker();
        return leaping(39) + times;
    }
    if (is("leaping_far")) return leaping_far(39) + times;
    if (is("spins")) return beside(spins);
    if (is("pushes")) return beside(pushes);
    if (is("allocates") || is("protects")) return unpacks(is("allocates"));
    if (is("reads") || is("waits")) return reads(is("reads"));
    if (is("small_fibers")) return small_fibers();
    if (is("fibers")) {
        fibers[0] = ConvertThreadToFiber(0);
        fibers[1] = CreateFiber(0, other_fiber, 0);
        int r = switching(0, 14);
        return r + 28;
    }
    if (is("asks")) {
        HMODULE nt = GetModuleHandleA("ntdll.dll");
        *(FARPROC*)&set_thread = GetProcAddress(nt, "NtSetInformationThread");
        *(FARPROC*)&ask_process = GetProcAddress(nt, "NtQueryInformationProcess");
        *(FARPROC*)&close_handle = GetProcAddress(nt, "NtClose");
        return asks();
    }
    if (is("crashing")) return crashing();
    if (is("slow_read")) return slow_read();
    if (is("libraries")) return libraries(argv + 2) ? 42 : 1;
    return 100;
}
#endif
