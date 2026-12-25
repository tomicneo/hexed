// The program that tests/logs.rs debugs. The first argument says what to do; the exit code tells how
// it went. Built for x64 and x86 by the test itself, without a console.
#include <windows.h>
#include <intrin.h>
#include <setjmp.h>
#include <stdexcept>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#pragma comment(lib, "user32")
#pragma comment(lib, "advapi32")

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)
#pragma section(".bytes", read, execute)
#define CODE extern "C" __declspec(dllexport) __declspec(allocate(".bytes")) const unsigned char

DATA volatile LONG total = 0;
DATA volatile LONG watched = 0;
DATA volatile LONG go_on = 0;
DATA volatile __int64 ready = 0;
DATA volatile __int64 micros = 0;
static volatile LONG sink = 0;

API void marker(void) { InterlockedIncrement(&sink); }
API int add(int a, int b) { InterlockedIncrement(&total); return a + b; }
API int text_length(const char* text) { return (int)strlen(text) + sink * 0; }
API int recurse(int n) { if (n == 0) { marker(); return 1; } int r = recurse(n - 1); return r + n + sink * 0; }
// Long enough for two million of them to take some seconds.
API int factor(int n) { volatile int r = n; for (int i = 0; i < (sizeof(void*) == 8 ? 1600 : 3600); i++) r = r * 3 + 1; return r; }
API int __stdcall takes_off(int a, int b, int c) { marker(); return a + b + c + sink * 0; }
API int caller(int a) { int r = takes_off(a, 2, 3); r = r * 2 + add(r, 1); return r + sink * 0; }
API void write_watched(int v) { watched = v; }
API int through(int (*f)(int), int v) { int r = f(v); return r + 1 + sink * 0; }

static jmp_buf out;
API int leaves(int n) { if (n) { marker(); longjmp(out, n); } return 5 + sink * 0; }
API int middle(int n) { return leaves(n) + 1 + sink * 0; }
__declspec(dllexport) __declspec(noinline) int thrower(int n) { if (n) throw n; return 3 + sink * 0; }

static int raises(void) { __try { RaiseException(0xE0001234, 0, 0, 0); return 100; } __except (EXCEPTION_EXECUTE_HANDLER) { return 1; } }
static int breaks(void) { __try { __debugbreak(); return 100; } __except (EXCEPTION_EXECUTE_HANDLER) { return 1; } }
// xor eax,eax; call [eax]; ret, and at 8: xor esi,esi; mov ecx,4; rep lodsb; ret
CODE faulty[] = {0x31, 0xC0, 0xFF, 0x10, 0xC3, 0xCC, 0xCC, 0xCC, 0x31, 0xF6, 0xB9, 4, 0, 0, 0, 0xF3, 0xAC, 0xC3};
static int faults(int at) {
    marker();
    __try { ((void (*)())(void*)(faulty + at))(); return 2; } __except (EXCEPTION_EXECUTE_HANDLER) { _exit(1); }
}

static int threads(int count, int rounds) {
    static int each; each = rounds;
    HANDLE t[8];
    for (int i = 0; i < count; i++) t[i] = CreateThread(0, 0, [](void*) -> DWORD { int bad = 0; for (int i = 0; i < each; i++) bad += add(i, 1) != i + 1; return bad; }, 0, 0, 0);
    WaitForMultipleObjects(count, t, TRUE, INFINITE);
    int bad = 0;
    for (int i = 0; i < count; i++) { DWORD code; GetExitCodeThread(t[i], &code); bad += code; }
    return bad ? 2 : total == count * rounds ? 1 : 3;
}

static __int64 now() { LARGE_INTEGER c, f; QueryPerformanceCounter(&c); QueryPerformanceFrequency(&f); return c.QuadPart * 1000000 / f.QuadPart; }

// Each begins with an instruction of its own and gives back what it leaves of the registers and flags,
// which the program compares with what they are without a debugger.
#ifdef _WIN64
// in: rcx, rdx. out: rax. Flags are pushed and folded in.
#define TAIL 0x9C, 0x41, 0x58, 0x4C, 0x01, 0xC0, 0xC3 /* pushfq; pop r8; add rax,r8; ret */
CODE first_sub[] = {0x48, 0x29, 0xD1, 0x48, 0x8D, 0x01, TAIL};               // sub rcx,rdx; lea rax,[rcx]
CODE first_add[] = {0x01, 0xD1, 0x48, 0x8D, 0x01, TAIL};                     // add ecx,edx
CODE first_xor[] = {0x31, 0xD1, 0x48, 0x8D, 0x01, TAIL};                     // xor ecx,edx
CODE first_and[] = {0x48, 0x21, 0xD1, 0x48, 0x8D, 0x01, TAIL};               // and rcx,rdx
CODE first_or[] = {0x48, 0x09, 0xD1, 0x48, 0x8D, 0x01, TAIL};                // or rcx,rdx
CODE first_cmp[] = {0x39, 0xD1, 0x48, 0x8D, 0x01, TAIL};                     // cmp ecx,edx
CODE first_test[] = {0x48, 0x85, 0xD1, 0x48, 0x8D, 0x01, TAIL};              // test rcx,rdx
CODE first_imm[] = {0x48, 0x83, 0xE9, 0x80, 0x48, 0x8D, 0x01, TAIL};         // sub rcx,-80
CODE first_mov[] = {0x89, 0xD1, 0x48, 0x8D, 0x01, TAIL};                     // mov ecx,edx
CODE first_lea[] = {0x48, 0x8D, 0x4C, 0x51, 0x07, 0x48, 0x8D, 0x01, TAIL};   // lea rcx,[rcx+rdx*2+7]
CODE first_lea32[] = {0x8D, 0x0C, 0x51, 0x48, 0x8D, 0x01, TAIL};             // lea ecx,[rcx+rdx*2]
CODE first_store[] = {0x89, 0x54, 0x24, 0x08, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3};  // mov [rsp+8],edx; mov rax,[rsp+8]; ret
CODE first_push[] = {0x52, 0x58, 0xC3};                                      // push rdx; pop rax; ret
CODE first_push_sp[] = {0x54, 0x58, 0x48, 0x29, 0xE0, 0xC3};                 // push rsp; pop rax; sub rax,rsp; ret
CODE first_push_imm[] = {0x6A, 0x85, 0x58, 0xC3};                            // push -7B; pop rax; ret
CODE first_jmp[] = {0xEB, 0x01, 0xCC, 0x48, 0x8D, 0x04, 0x11, 0xC3};         // jmp +1; int3; lea rax,[rcx+rdx]; ret
CODE first_call[] = {0xE8, 0x01, 0, 0, 0, 0xC3, 0x48, 0x8D, 0x04, 0x11, 0xC3};  // call +1; ret; lea rax,[rcx+rdx]; ret
CODE first_div[] = {0x48, 0x0F, 0xAF, 0xCA, 0x48, 0x8D, 0x01, 0xC3};         // imul rcx,rdx, which hexed leaves to the processor
typedef unsigned __int64 Word;
typedef Word (*First)(Word, Word);
#else
// in: ecx, edx (fastcall). out: eax.
#define TAIL 0x9C, 0x5A, 0x01, 0xD0, 0xC3 /* pushfd; pop edx; add eax,edx; ret */
CODE first_sub[] = {0x29, 0xD1, 0x8D, 0x01, TAIL};
CODE first_add[] = {0x01, 0xD1, 0x8D, 0x01, TAIL};
CODE first_xor[] = {0x31, 0xD1, 0x8D, 0x01, TAIL};
CODE first_and[] = {0x21, 0xD1, 0x8D, 0x01, TAIL};
CODE first_or[] = {0x09, 0xD1, 0x8D, 0x01, TAIL};
CODE first_cmp[] = {0x39, 0xD1, 0x8D, 0x01, TAIL};
CODE first_test[] = {0x85, 0xD1, 0x8D, 0x01, TAIL};
CODE first_imm[] = {0x83, 0xE9, 0x80, 0x8D, 0x01, TAIL};
CODE first_mov[] = {0x89, 0xD1, 0x8D, 0x01, TAIL};
CODE first_lea[] = {0x8D, 0x4C, 0x51, 0x07, 0x8D, 0x01, TAIL};
CODE first_lea32[] = {0x8D, 0x0C, 0x51, 0x8D, 0x01, TAIL};
CODE first_store[] = {0x89, 0x54, 0x24, 0xF8, 0x8B, 0x44, 0x24, 0xF8, 0xC3};  // mov [esp-8],edx; mov eax,[esp-8]; ret
CODE first_push[] = {0x52, 0x58, 0xC3};
CODE first_push_sp[] = {0x54, 0x58, 0x29, 0xE0, 0xC3};
CODE first_push_imm[] = {0x6A, 0x85, 0x58, 0xC3};
CODE first_jmp[] = {0xEB, 0x01, 0xCC, 0x8D, 0x04, 0x11, 0xC3};
CODE first_call[] = {0xE8, 0x01, 0, 0, 0, 0xC3, 0x8D, 0x04, 0x11, 0xC3};
CODE first_div[] = {0x0F, 0xAF, 0xCA, 0x8D, 0x01, 0xC3};
typedef unsigned Word;
typedef Word(__fastcall* First)(Word, Word);
#endif
#define FIRSTS {first_sub, first_add, first_xor, first_and, first_or, first_cmp, first_test, first_imm, first_mov, first_lea, first_lea32, first_store, first_push, first_push_sp, first_push_imm, first_jmp, first_call, first_div}
static const Word operands[][2] = {{0, 0}, {1, 1}, {5, 3}, {3, 5}, {0x7FFFFFFF, 1}, {0x80000000, 1}, {0xFFFFFFFF, 1}, {(Word)-1, 1}, {(Word)1 << (sizeof(Word) * 8 - 1), 1}, {0x0F, 1}, {0x55, 0xAA}, {(Word)-1, (Word)-1}, {(Word)0x123456789ABCDEF0, (Word)0xFEDCBA9876543210}};
static Word folded(void) {
    const unsigned char* all[] = FIRSTS;
    Word sum = 0;
    for (auto f : all) for (auto& o : operands) sum = sum * 31 + ((First)(void*)f)(o[0], o[1]);
    return sum;
}

// Goes down the stack in odd steps, so that now and then its first push is what touches the next page.
// 00 push edx; 01 push edx; 02 dec ecx; 04 jz +5; 06 call 00; 0B pop eax; 0C pop eax; 0D ret
CODE deeper[] = {0x52, 0x52, 0xFF, 0xC9, 0x74, 5, 0xE8, 0xF5, 0xFF, 0xFF, 0xFF, 0x58, 0x58, 0xC3};

// Code that never runs, for as many marks as anybody could want.
CODE unused[0x10000] = {0x90};
// A thousand instructions that run once, and a way back.
#define TEN(x) x, x, x, x, x, x, x, x, x, x
CODE slide[] = {TEN(TEN(TEN(0x90))), 0xC3};

// xor eax,eax; mov ecx,1000000; L(7): add eax,1; sub ecx,1; jnz L; ret
CODE rounds[] = {0x31, 0xC0, 0xB9, 0x40, 0x42, 0x0F, 0x00, 0x83, 0xC0, 1, 0x83, 0xE9, 1, 0x75, 0xF8, 0xC3};

static unsigned char* writable() { unsigned char* p = (unsigned char*)VirtualAlloc(0, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE); ready = (__int64)(ULONG_PTR)p; return p; }

// Every condition is asked twice about the same flags.
static unsigned char* branches;
API int twice(int which, int a, int b) { return ((int(__fastcall*)(int, int))(void*)(branches + which * 32))(a, b); }
static void make_branches() {
    branches = (unsigned char*)VirtualAlloc(0, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    memset(branches, 0xCC, 0x1000);
    for (int i = 0; i < 20; i++) {
        unsigned char* p = branches + i * 32;
        if (i < 16) {
            // cmp ecx,edx; mov eax,0; jcc +3; lea eax,[eax+1]; jcc +3; lea eax,[eax+2]; ret
            unsigned char code[] = {0x39, 0xD1, 0xB8, 0, 0, 0, 0, (unsigned char)(0x70 + i), 3, 0x8D, 0x40, 1, (unsigned char)(0x70 + i), 3, 0x8D, 0x40, 2, 0xC3};
            memcpy(p, code, sizeof code);
        } else {
            // xor eax,eax; loopne, loope, loop or jecxz +3; lea eax,[eax+1]; lea eax,[eax+ecx*2]; ret
            unsigned char code[] = {0x31, 0xC0, (unsigned char)(0xE0 + i - 16), 3, 0x8D, 0x40, 1, 0x8D, 0x04, 0x48, 0xC3};
            memcpy(p, code, sizeof code);
        }
    }
    DWORD old;
    VirtualProtect(branches, 0x1000, PAGE_EXECUTE_READ, &old);
    ready = (__int64)(ULONG_PTR)branches;
}

static DWORD WINAPI ticking(void* n) { while (!go_on) { InterlockedIncrement((LONG*)n); Sleep(1); } return 0; }
DATA volatile LONG ticks[2] = {0, 0};

DATA volatile LONG owner = 0, waiter = 0;
DATA DWORD locked = 0;

int main(int argc, char** argv) {
    const char* what = argc > 1 ? argv[1] : "";
    int n = argc > 2 ? atoi(argv[2]) : 0;
    auto is = [&](const char* s) { return !strcmp(what, s); };
    if (is("add")) { int s = 0; for (int i = 0; i < n; i++) s += add(i, 1); return s & 0x7F; }
    if (is("slide")) { marker(); __int64 start = now(); ((void (*)())(void*)slide)(); micros = now() - start; marker(); return 1; }
    if (is("calls")) { __int64 start = now(); for (int i = 0; i < n; i++) add(i, 1); micros = now() - start; marker(); return total == n ? 1 : 2; }
    if (is("text")) return text_length("opened a file") + text_length((const char*)L"wide") * 100;
    if (is("recurse")) return recurse(5);
    if (is("caller")) return caller(1);
    if (is("leaves")) {
        int sum = 0;
        for (volatile int i = 0; i < 20; i++) { int r = setjmp(out); if (r == 0) sum += middle(i % 2 ? 3 : 0); else sum += r * 10; }
        for (int i = 0; i < 20; i++) { try { sum += thrower(i % 2); } catch (int v) { sum += v * 7; } }
        return sum == 10 * 6 + 10 * 30 + 10 * 3 + 10 * 7 ? 1 : 2;
    }
    if (is("threads")) return threads(n, 2400 / n);
    if (is("hot")) {
        __int64 start = now();
        int s = 0;
        for (int i = 0; i < 2000000; i++) s += factor(i);
        micros = now() - start;
        marker();
        return s ? 1 : 2;
    }
    if (is("firsts")) { Word sum = folded(); ready = 1; marker(); return folded() == sum ? 1 : 2; }
    if (is("deeper")) return (int)((First)(void*)deeper)(6000, 11);
    if (is("branches")) {
        make_branches();
        marker();
        int bad = 0;
        const int sides[][2] = {{1, 1}, {1, 2}, {2, 1}, {-1, 1}, {(int)0x80000000, 1}};
        for (int i = 0; i < 16; i++) for (auto& s : sides) { int r = twice(i, s[0], s[1]); bad += r != 0 && r != 3; }
        return bad;
    }
    if (is("counters")) { make_branches(); marker(); int r = 0; for (int i = 16; i < 20; i++) r = r * 10 + twice(i, 3, 0); return r % 251; }
    if (is("hold")) {
        HANDLE t[2];
        for (int i = 0; i < 2; i++) t[i] = CreateThread(0, 0, ticking, (void*)&ticks[i], 0, 0);
        owner = GetThreadId(t[0]);
        while (!go_on) { marker(); Sleep(1); }
        WaitForMultipleObjects(2, t, TRUE, INFINITE);
        return 4;
    }
    if (is("faults")) return faults(n);
    if (is("rounds")) { marker(); int r = ((int (*)())(void*)rounds)(); return r == 1000000 ? 1 : 2; }
    if (is("writes")) { marker(); for (int i = 0; i < n; i++) write_watched(i + 1); return watched == n ? 1 : 2; }
    // Many places that call the same, one after the other, and that again and again.
    if (is("sites")) {
        const int stub = n * 5 + 8, rounds = atoi(argv[3]);
        unsigned char* p = (unsigned char*)VirtualAlloc(0, stub + 16, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        for (int i = 0; i < n; i++) { p[i * 5] = 0xE8; *(int*)(p + i * 5 + 1) = stub - (i * 5 + 5); }
        p[n * 5] = 0xC3;
        // mov eax,2000; L: dec eax; jnz L; ret
        const unsigned char work[] = {0xB8, 0xD0, 7, 0, 0, 0xFF, 0xC8, 0x75, 0xFC, 0xC3};
        memcpy(p + stub, work, sizeof work);
        DWORD old; VirtualProtect(p, stub + 16, PAGE_EXECUTE_READ, &old);
        ready = (__int64)(ULONG_PTR)p;
        marker();
        __int64 start = now();
        for (int i = 0; i < rounds; i++) ((void (*)())p)();
        micros = now() - start;
        marker();
        return 1;
    }
    // Code that makes a call, and then other code in its place: a number lies over the call and where it came back to.
    if (is("replaced")) {
        unsigned char* p = writable();
#ifdef _WIN64
        // sub rsp,28; mov ecx,5; mov edx,6; mov rax,add; call rax; add rsp,28; ret
        unsigned char one[] = {0x48, 0x83, 0xEC, 0x28, 0xB9, 5, 0, 0, 0, 0xBA, 6, 0, 0, 0, 0x48, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xD0, 0x48, 0x83, 0xC4, 0x28, 0xC3};
        *(void**)(one + 16) = (void*)add;
        const int call = 0x18;
#else
        // push 6; push 5; mov eax,add; call eax; add esp,8; ret
        unsigned char one[] = {0x6A, 6, 0x6A, 5, 0xB8, 0, 0, 0, 0, 0xFF, 0xD0, 0x83, 0xC4, 8, 0xC3};
        *(void**)(one + 5) = (void*)add;
        const int call = 9;
#endif
        memcpy(p, one, sizeof one);
        marker();
        int bad = 0;
        for (int i = 0; i < n; i++) bad += ((int (*)())p)() != 11;
        memset(p, 0x90, 0x1000);
        // nops; mov eax,11223344; ret
        p[call - 1] = 0xB8; *(int*)(p + call) = 0x11223344; p[call + 4] = 0xC3;
        FlushInstructionCache(GetCurrentProcess(), p, 64);
        // Long enough for whatever is only put aside for a while to come back.
        if (n > 1) Sleep(1500);
        marker();
        return !bad && ((int (*)())p)() == 0x11223344 ? 1 : 2;
    }
    // A library that a call never comes back to is gone, and something else is in its place.
    if (is("gone")) {
        HMODULE m = LoadLibraryA("guest.dll");
        if (!m) return 10;
        auto f = (int (*)(int (*)(int), int))GetProcAddress(m, "through");
        if (!f || (char*)f == (char*)through) return 11;
        if (setjmp(out) == 0) f(leaves, 3);
        const int size = ((IMAGE_NT_HEADERS*)((char*)m + ((IMAGE_DOS_HEADER*)m)->e_lfanew))->OptionalHeader.SizeOfImage;
        FreeLibrary(m);
        unsigned char* p = (unsigned char*)VirtualAlloc(m, size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
        if (p != (unsigned char*)m) return 12;
        memset(p, 0x90, size);
        marker();
        for (int i = 0; i < size; i++) if (p[i] != 0x90) return 2;
        return 1;
    }
    // call T; "kernel32.dll"; T: pop ecx, or mov ecx,[esp]; add esp,4 (8); movzx eax,byte [ecx]; ret
    if (is("inline")) {
        unsigned char* p = writable() + 16;
        const unsigned char code[] = {0xE8, 13, 0, 0, 0, 'k', 'e', 'r', 'n', 'e', 'l', '3', '2', '.', 'd', 'l', 'l', 0};
        const unsigned char pops[] = {0x59, 0x0F, 0xB6, 0x01, 0xC3};
#ifdef _WIN64
        const unsigned char reads[] = {0x48, 0x8B, 0x0C, 0x24, 0x48, 0x83, 0xC4, 8, 0x0F, 0xB6, 0x01, 0xC3};
#else
        const unsigned char reads[] = {0x8B, 0x0C, 0x24, 0x83, 0xC4, 4, 0x0F, 0xB6, 0x01, 0xC3};
#endif
        memcpy(p, code, sizeof code);
        if (n) memcpy(p + sizeof code, reads, sizeof reads); else memcpy(p + sizeof code, pops, sizeof pops);
        marker();
        return ((int (*)())p)() == 'k' ? 1 : 2;
    }
    if (is("waits")) {
        static HANDLE mutex; mutex = CreateMutexA(0, FALSE, 0);
        static CRITICAL_SECTION lock; InitializeCriticalSection(&lock);
        HANDLE a = CreateThread(0, 0, [](void*) -> DWORD { WaitForSingleObject(mutex, INFINITE); EnterCriticalSection(&lock); InterlockedIncrement(&total); while (!go_on) Sleep(1); LeaveCriticalSection(&lock); ReleaseMutex(mutex); return 0; }, 0, 0, 0);
        while (total < 1) Sleep(1);
        HANDLE b = CreateThread(0, 0, [](void*) -> DWORD { InterlockedIncrement(&total); WaitForSingleObject(mutex, INFINITE); ReleaseMutex(mutex); return 0; }, 0, 0, 0);
        CreateThread(0, 0, [](void*) -> DWORD { InterlockedIncrement(&total); EnterCriticalSection(&lock); LeaveCriticalSection(&lock); return 0; }, 0, 0, &locked);
        while (total < 3) Sleep(1);
        Sleep(50);
        owner = GetThreadId(a); waiter = GetThreadId(b); ready = 1;
        WaitForSingleObject(b, INFINITE);
        return 6;
    }
    if (is("handles")) {
        static HANDLE all[10];
        char path[MAX_PATH]; GetModuleFileNameA(0, path, MAX_PATH);
        all[0] = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0);
        all[1] = CreateEventA(0, TRUE, FALSE, "hexed-test-event");
        all[2] = CreateEventA(0, TRUE, FALSE, 0);
        HKEY key; RegOpenKeyExA(HKEY_LOCAL_MACHINE, "SOFTWARE", 0, KEY_READ, &key); all[3] = key;
        // Somebody waits at this end of a pipe, so whoever asks for its name waits as well.
        CreatePipe(&all[4], &all[5], 0, 0);
        CreateThread(0, 0, [](void*) -> DWORD { char b; DWORD n; ReadFile(all[4], &b, 1, &n, 0); return 0; }, 0, 0, 0);
        all[6] = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
        all[7] = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentThreadId());
        all[8] = CreateMutexA(0, FALSE, "hexed-test-mutex");
        Sleep(50);
        ready = (__int64)(ULONG_PTR)all;
        marker();
        return 5;
    }
    if (is("throws")) {
        int s = 0;
        for (int i = 0; i < 4; i++) { try { throw std::runtime_error(i % 2 ? "odd" : "even"); } catch (const std::exception& e) { s += (int)strlen(e.what()); } }
        s += raises();
        s += breaks();
        OutputDebugStringA("the first text"); OutputDebugStringA("another text");
        HMODULE m = LoadLibraryA("version.dll"); FreeLibrary(m);
        HANDLE t = CreateThread(0, 0, [](void*) -> DWORD { marker(); return 0; }, 0, 0, 0);
        WaitForSingleObject(t, INFINITE);
        return s;
    }
    if (is("watch")) { for (int i = 1; i < 6; i++) write_watched(i * 0x11); return watched & 0x7F; }
    if (is("callback")) {
        // Windows calls back, which is where one gets lost in its libraries.
        SetTimer(0, 0, 1, [](HWND, UINT, UINT_PTR, DWORD) { go_on = 1; });
        MSG m;
        while (!go_on && GetMessageA(&m, 0, 0, 0)) DispatchMessageA(&m);
        marker();
        return 8;
    }
    // Stays until it is told to go, for whoever attaches.
    if (is("stay")) {
        char name[64];
        sprintf_s(name, "Local\\hexed-ready-%lu", GetCurrentProcessId());
        CreateEventA(0, TRUE, TRUE, name);
        int bad = 0;
        for (int i = 0; !go_on; i++) { bad += add(i, 1) != i + 1; bad += recurse(3) != 7; if (i % 64 == 0) Sleep(1); }
        return bad ? 2 : 1;
    }
    return 100;
}
