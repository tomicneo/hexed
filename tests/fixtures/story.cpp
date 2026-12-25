// The program that tests/story.rs lets fail. The first argument says how. Built for x64 and x86 by
// the test itself, without a console.
#include <windows.h>
#include <immintrin.h>
#include <intrin.h>
#include <stdexcept>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#pragma function(memcpy, strlen)
#define API extern "C" __declspec(dllexport) __declspec(noinline)

static volatile LONG sink = 0;

struct Weapon { int damage, range; };
struct Player { char name[32]; Weapon* weapon; };

API int null_field(Player* p) { return p->weapon->range + sink; }
API int freed_block(Player* p) { return p->weapon->range + sink; }
API int runs_out(int n) { char room[200]; room[n & 127] = (char)n; sink += room[n & 63]; return runs_out(n + 1) + room[5]; }
API int bad_call(int (*volatile* what)(int)) { return (*what)(5) + sink; }
API int divides(int a, int b) { return a / b + sink; }
API int throws(int n) { if (n + sink >= 0) throw std::runtime_error("no such door"); return n; }
// Called through a pointer, since the compiler would make a mere jump of it.
static void (*volatile end)() = abort;
API int gives_up(int n) { if (n + sink >= 0) end(); return n + sink; }
API int waits(int n) { Sleep(INFINITE); return n + sink; }
#ifdef _WIN64
extern "C" void __cdecl __security_check_cookie(uintptr_t);
#else
extern "C" void __fastcall __security_check_cookie(uintptr_t);
#endif
API int overruns(int n) { sink += n; __security_check_cookie(0x1234); return n + sink; }
API int past_the_end(volatile char* p, int n) { for (int i = 0; i < n; i++) p[i] = 7; return sink; }
API int no_address(Player* p) { return p->weapon->range + sink; }
API int measures(const char* s) { return (int)strlen(s) + sink; }
API int guarded(Player* p) { __try { return p->weapon->range + sink; } __except (GetExceptionCode() == EXCEPTION_ACCESS_VIOLATION) { return 77; } }

// Ways to get to an address where nothing can run.
typedef int (*Fn)(int);
struct Door { Fn open; };
API int calls(Fn volatile* w) { return (*w)(5) + sink; }
API int jumps(Fn volatile* w) { return (*w)(5); }
API int through(int (*volatile* via)(Fn volatile*), Fn volatile* w) { return (*via)(w) + sink; }
API void before(int n) { sink += n; }
// Keeps `d` in a register that it has saved, and leaves by a jump.
API int leaves(Door* d, int n) { before(n); return d->open(n); }
API int keeps_nothing(int none) { static Door shut; return leaves(&shut, 1) + none; }
API int smashed(void* to, int n) { char room[64]; room[n & 31] = 1; sink += room[n & 15]; *(void* volatile*)_AddressOfReturnAddress() = to; return sink; }

API int minus_one(volatile char* p) { return *p + sink; }
API int crosses(volatile UNALIGNED int* p) { return *p + sink; }
API int copies(void* to, const void* from, int n) { memcpy(to, from, n); return sink; }
API int crooked(float* p) { _mm256_stream_ps(p, _mm256_setzero_ps()); return sink; }
API int trap(int n) { if (n + sink >= 0) __ud2(); return n + sink; }
API int raises(DWORD code) { ULONG_PTR a[2] = { 0, 0x10 }; RaiseException(code, 0, code == EXCEPTION_ACCESS_VIOLATION ? 2 : 0, a); return sink; }
API int pong(int n);
API int ping(int n) { char room[200]; room[n & 127] = (char)n; sink += room[n & 63]; return pong(n + 1) + room[5]; }
API int pong(int n) { char room[200]; room[n & 127] = (char)n; sink += room[n & 63]; return ping(n + 1) + room[5]; }
API int frees(void* p) { return HeapFree(GetProcessHeap(), 0, p) + sink; }
API int refuses(char* p) { return strcpy_s(p, 3, "too long") + sink; }
API int no_throw(int n) noexcept { if (n + sink >= 0) throw 5; return n; }
API int throws_int(int n) { if (n + sink >= 0) throw 5; return n; }
API int prints(const char* p) { char out[64]; sprintf(out, "%s", p); return out[0] + sink; }
API int __stdcall pair(int a, int b) { InterlockedIncrement(&sink); return a * b + sink; }

// Three calls deep, each with values of its own in the registers that a callee hands back.
API void marker(void) { InterlockedIncrement(&sink); }
API int inner(int a, int b) {
    char room[64];
    room[a & 31] = (char)b;
    marker();
    return a + b + room[b & 31] + sink * 0;
}
API int middle(int a, int b) {
    int c = a * 3, d = b * 5, e = 0;
    for (int i = 0; i < 2; i++) e += inner(c + i, d - i) + c * d;
    return e + c + d;
}
API int outer(int a, int b) {
    int c = a * 7, d = b * 11, e = 0;
    for (int i = 0; i < 2; i++) e += middle(c + i, d - i) + c * d;
    return e + c + d;
}

int main(int argc, char** argv) {
    // Nothing of this may ever put up a window.
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    _set_abort_behavior(0, _WRITE_ABORT_MSG);
    _set_error_mode(_OUT_TO_STDERR);
    const char* what = argc > 1 ? argv[1] : "";
    auto is = [&](const char* s) { return strcmp(what, s) == 0; };
    Player* p = (Player*)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(Player));
    // One page, and nothing behind it.
    void* room = VirtualAlloc(0, 0x3000, MEM_RESERVE, PAGE_READWRITE);
    char* page = (char*)VirtualAlloc(room, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    int r = sink;
    if (is("null")) r += null_field(p);
    if (is("freed")) {
        // As a debug library does it, and seen again through a pointer that was kept.
        memset(p, 0xDD, sizeof *p);
        r += freed_block(p);
    }
    if (is("stack")) r += runs_out(0);
    if (is("call")) { static int (*volatile none)(int) = 0; r += bad_call(&none); }
    if (is("divide")) r += divides(argc, sink);
    if (is("throw")) r += throws(argc);
    if (is("abort")) r += gives_up(argc);
    if (is("cookie")) r += overruns(argc);
    if (is("past")) r += past_the_end(page, 0x2000);
    if (is("text")) { memset(p, 'A', sizeof *p); r += no_address(p); }
    if (is("strlen")) r += measures((const char*)(UINT_PTR)(0x10 + sink));
    if (is("guarded")) return guarded(p);
    if (is("registers")) return outer(argc + 1, argc + 2) == 0;
    if (is("sleep")) r += waits(argc);
    static Fn volatile none = 0, odd = (Fn)(UINT_PTR)0x4141414141414141ull;
    static int (*volatile via)(Fn volatile*) = jumps;
    if (is("calls")) r += calls(&none);
    if (is("odd")) r += calls(&odd);
    if (is("middle")) { static int (*volatile middle)(int); middle = (int (*)(int))((char*)&bad_call + 1); r += calls(&middle); }
    if (is("jumps")) r += jumps(&none);
    if (is("through")) r += through(&via, &none);
    if (is("leaves")) r += keeps_nothing(argc - 2);
    if (is("smashed")) r += smashed((void*)(UINT_PTR)0x4141414141414141ull, argc);
    if (is("minus")) r += minus_one((char*)-1);
    if (is("crosses")) r += crosses((int*)(page + 0xFFE));
    if (is("copies")) r += copies(page + 0xF85, page, 0x90);
    if (is("crooked")) r += crooked((float*)(page + 16));
    if (is("trap")) r += trap(argc);
    if (is("raise-access")) r += raises(EXCEPTION_ACCESS_VIOLATION);
    if (is("raise-divide")) r += raises(EXCEPTION_INT_DIVIDE_BY_ZERO);
    if (is("raise-illegal")) r += raises(EXCEPTION_ILLEGAL_INSTRUCTION);
    if (is("pingpong")) r += ping(0);
    if (is("badfree")) r += frees((void*)(UINT_PTR)0x12345670);
    if (is("twice")) { frees(p); r += frees(p); r += frees(p); }
    if (is("refuses")) r += refuses(page);
    if (is("noexcept")) r += no_throw(argc);
    if (is("throwint")) r += throws_int(argc);
    if (is("prints")) r += prints((char*)8);
    if (is("pair")) r += pair(argc + 5, argc + 6);
    return r == 0 ? 3 : 4;
}
