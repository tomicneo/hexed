// The program that tests/record.rs records. The first argument says what to do, and the exit code
// what came of it. Built for x64 and x86 by the test itself, without a console.
#include <windows.h>
#include <intrin.h>
#include <immintrin.h>
#include <stdexcept>
#include <stdlib.h>
#include <string.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

struct Node { Node* next; int pad, value; };
DATA Node* root = 0;
DATA volatile int plain[4] = {11, 22, 33, 44};
DATA volatile int kept = 0;
DATA volatile LONG go_on = 0;
DATA volatile LONG shared = 0;
DATA __declspec(align(16)) char from[64] = {1, 2, 3, 4, 5, 6, 7, 8};
DATA __declspec(align(16)) char to[64] = {0};

// Each of these returns a value that went a certain way.
API int by_global(void) { return root->next->value; }
API int by_copy(void) { __movsb((unsigned char*)to, (unsigned char*)from, 32); return *(volatile int*)(to + 4); }
API int by_xmm(void) { _mm_storeu_si128((__m128i*)(to + 16), _mm_loadu_si128((__m128i*)from)); return *(volatile int*)(to + 20); }
static __declspec(noinline) float halved(int v) { return (float)v; }
API int by_float(void) { volatile float f = halved(plain[1]); return (int)f; }
static __declspec(noinline) int handed(int v) { return v; }
API int by_call(void) { kept = handed(plain[2]); return kept; }
API int by_windows(void) { kept = (int)GetCurrentProcessId(); return kept; }
struct Box { int in, out; };
API BOOL CALLBACK called_back(PINIT_ONCE, PVOID p, PVOID*) { Box* b = (Box*)p; b->out = b->in; return TRUE; }
API int by_callback(void) {
    INIT_ONCE once = INIT_ONCE_STATIC_INIT;
    Box b = {plain[3], 0};
    InitOnceExecuteOnce(&once, called_back, &b, 0);
    return ((volatile Box*)&b)->out;
}
// On pages that nobody touches before.
DATA __declspec(align(4096)) volatile int distant[2048] = {0};
static DWORD WINAPI changing(void*) { while (shared != 1) Sleep(1); distant[1500] = 8; shared = 7; return 0; }
API int by_another(void) { shared = 1; while (shared == 1) Sleep(1); return shared; }
API int by_nobody(void) { return distant[1500]; }
API int both(void) { int a = by_another(); return a * 100 + by_nobody(); }

// Of everything something, and none of it from outside.
DATA __declspec(align(16)) unsigned char room[256] = {0};
API int inner(int a, int b) { return a * 3 + b; }
API int mixed(int n) {
    int sum = n;
    volatile double d = n;
    for (int i = 0; i < 6; i++) {
        room[i * 8 + 3] = (unsigned char)(sum >> 1);
        sum = inner(sum, room[(sum & 31) + i]);
        d = d * 1.5 + i;
        _mm_storeu_si128((__m128i*)(room + 64 + i * 4), _mm_loadu_si128((__m128i*)(room + i)));
        _bittestandset((long*)room, 700 + i);
        if (sum & 4) __stosb(room + 200, (unsigned char)i, 9);
    }
    __movsb(room + 101, room + 64, 23);
    for (int i = 0; i < 256; i++) if (i % 16 == 5) sum = sum * 31 + room[i];
    return (sum + (int)d) & 0x7FFF;
}

// The same with a call into Windows in the middle.
API int with_windows(int n) { int r = inner(n, 1); kept = r; r += GetCurrentProcessId() ? 5 : 6; kept = r; return inner(r, kept); }

API int thrown(int n) {
    try { if (n > 1) throw std::runtime_error("no"); return 1; }
    catch (const std::exception&) { return 41 + kept * 0; }
}

API int spin(int n) { int s = 0; for (int i = 0; i < n; i++) { kept = s; s += i ^ kept; } return s & 0xFF; }

// Eight of them at once, each with a result of its own.
API int crowded(int n) { int s = n; for (int i = 0; i < 40; i++) { s = inner(s, i) & 0xFFFF; if (GetCurrentThreadId() == 0) s = 0; } return s; }
static int results[8];
static DWORD WINAPI crowd(void* p) { int n = (int)(INT_PTR)p; for (int i = 0; i < 200; i++) results[n] = crowded(n); return 0; }
static int alone(int n) { int s = n; for (int i = 0; i < 40; i++) s = (s * 3 + i) & 0xFFFF; return s; }

// What once sent the way of a value astray. A pointer to a function with data beside it:
struct Table { void (WINAPI* wait)(DWORD); volatile int value; char rest[4080]; };
DATA __declspec(align(4096)) Table table = {0};
static DWORD WINAPI writes_table(void*) { while (!go_on) Sleep(1); table.value = 5; return 0; }
API int by_table(void) { go_on = 1; table.wait(400); return table.value; }
// -1 or 0, whatever was in the register before.
API long long minus(int x) { return x ? -1 : 0; }
API int by_minus(int x) { kept = plain[3]; return (int)minus(x); }
API long long by_all(void) { volatile long long q = -1; return q; }
// Two numbers in one register.
static Box pair;
static __declspec(noinline) int second(Box b) { return b.out; }
static __declspec(noinline) void fill(volatile Box* b) { b->out = plain[1]; b->in = plain[2]; }
API int by_half(void) { fill(&pair); return second(pair); }
// It changes by itself.
API int by_clock(void) {
    volatile DWORD* low = (volatile DWORD*)0x7FFE0014;
    DWORD first = *low, now;
    do now = *low; while (now == first);
    return (int)now;
}
// Zero before, and written as zero by Windows.
API int by_high(void) { LARGE_INTEGER f; ((volatile LARGE_INTEGER*)&f)->QuadPart = 0; QueryPerformanceFrequency(&f); return ((volatile LARGE_INTEGER*)&f)->u.HighPart; }
static void* (__cdecl* copies)(void*, const void*, size_t);
API int by_memcpy(void) { copies(to, from, 32); return *(volatile int*)(to + 4); }
// The second of three pages goes away before the third is written.
API int by_gone(volatile char* v) {
    kept = v[0] + v[4096] + v[8192];
    VirtualFree((void*)(v + 4096), 4096, MEM_DECOMMIT);
    GetSystemTimeAsFileTime((LPFILETIME)(v + 8192));
    return *(volatile int*)(v + 8192);
}
// Whatever lies on the stack where Windows has been.
#pragma warning(disable : 4700 4701)
static __declspec(noinline) int leftover(int i) { volatile int a[256]; return a[i]; }
API int by_leftover(int i) { char b[8]; GetEnvironmentVariableA("nothing_like_that", b, 8); return leftover(i); }

API int asked(const char* text) { int n = lstrlenA(text); kept = n; return n; }

// How fractions are calculated is changed in the middle.
API int rounding(void) {
    volatile float a = 1, b = 3;
    volatile float x = a / b;
    _mm_setcsr(_mm_getcsr() | 0x2000);
    volatile float y = a / b;
    return (*(volatile int*)&x & 0xFF) << 8 | (*(volatile int*)&y & 0xFF);
}
API float held(volatile float* p) { return *p; }
API int holds(void) { static volatile float d[2] = {10.5f, 20}; float t = held(d); kept = 1; return (int)(t * 100); }
// fld1; fldpi; faddp; fstp st0; mov ecx, 7; movd mm0, ecx; emms; ret
#pragma section(".text")
DATA __declspec(allocate(".text")) const unsigned char x87[] = {0xD9, 0xE8, 0xD9, 0xEB, 0xDE, 0xC1, 0xDD, 0xD8, 0xB9, 7, 0, 0, 0, 0x0F, 0x6E, 0xC1, 0x0F, 0x77, 0xC3};
API int wide_ones(int n) {
    __m256i a = _mm256_loadu_si256((__m256i*)from), b = _mm256_set1_epi32(n);
    for (int i = 0; i < 2; i++) {
        a = _mm256_add_epi32(_mm256_shuffle_epi32(a, 0x39), b);
        _mm256_storeu_si256((__m256i*)(to + i * 32), a);
        b = _mm256_permute2x128_si256(a, b, 0x21);
    }
    _mm256_zeroupper();
    return *(int*)(to + 36);
}

// A library that throws, and one that lets it out.
API int throws(int n) { if (n > 1) throw n; return 0; }
API int careful(int n) { try { if (n > 1) throw n; return 0; } catch (int m) { return m * 2; } }
static int(__cdecl* library)(int);
API int by_library(int n) {
    int r;
    try { r = library(n); } catch (int m) { r = m * 3; }
    kept = r;
    return r + 1;
}

API void ready(void) { kept = kept + 0; }

int main(int argc, char** argv) {
    const char* what = argc > 1 ? argv[1] : "";
    Node last = {0, 0, 77};
    root = (Node*)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(Node));
    root->next = &last;
    ready();
    if (!strcmp(what, "ways")) {
        int all = by_global() == 77;
        all += by_copy() == 0x08070605;
        all += by_xmm() == 0x08070605;
        all += by_float() == 22;
        all += by_call() == 33;
        all += by_windows() == (int)GetCurrentProcessId();
        all += by_callback() == 44;
        return all;
    }
    int n = argc > 2 ? atoi(argv[2]) : 3;
    if (!strcmp(what, "by_table")) {
        table.wait = (void (WINAPI*)(DWORD))GetProcAddress(GetModuleHandleA("kernel32"), "Sleep");
        CreateThread(0, 0, writes_table, 0, 0, 0);
        return by_table();
    }
    if (!strcmp(what, "by_minus")) return by_minus(n) + 5;
    if (!strcmp(what, "by_all")) return by_all() == -1;
    if (!strcmp(what, "by_half")) return by_half();
    if (!strcmp(what, "by_clock")) return by_clock() & 0;
    if (!strcmp(what, "by_high")) return by_high();
    if (!strcmp(what, "by_memcpy")) {
        copies = (void* (__cdecl*)(void*, const void*, size_t))GetProcAddress(GetModuleHandleA("ntdll"), "memcpy");
        return by_memcpy() == 0x08070605;
    }
    if (!strcmp(what, "by_gone")) return by_gone((char*)VirtualAlloc(0, 12288, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)) & 0;
    if (!strcmp(what, "by_leftover")) return by_leftover(n) & 0;
    if (!strcmp(what, "by_callback")) return by_callback();
    if (!strcmp(what, "asked")) return asked((char*)memcpy(to, "eleven char", 12));
    if (!strcmp(what, "rounding")) return rounding();
    if (!strcmp(what, "holds")) return holds();
    if (!strcmp(what, "x87")) return ((int(__cdecl*)(void))(void*)x87)() & 0;
    if (!strcmp(what, "wide_ones")) return wide_ones(n) & 0xFFFF;
    if (!strcmp(what, "library")) {
        library = (int(__cdecl*)(int))GetProcAddress(LoadLibraryA(argv[2]), argv[3]);
        return by_library(5);
    }
    if (!strcmp(what, "another")) {
        HANDLE t = CreateThread(0, 0, changing, 0, 0, 0);
        int r = both();
        WaitForSingleObject(t, INFINITE);
        return r;
    }
    if (!strcmp(what, "mixed")) return mixed(argc);
    if (!strcmp(what, "windows")) return with_windows(argc);
    if (!strcmp(what, "thrown")) return thrown(argc);
    if (!strcmp(what, "spin")) return spin(100000000);
    if (!strcmp(what, "crowd")) {
        HANDLE t[8];
        for (int i = 0; i < 8; i++) t[i] = CreateThread(0, 0, crowd, (void*)(INT_PTR)i, 0, 0);
        WaitForMultipleObjects(8, t, TRUE, INFINITE);
        int right = 0;
        for (int i = 0; i < 8; i++) right += results[i] == alone(i);
        return right;
    }
    return 100;
}
