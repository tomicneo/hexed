// Programs that make the code they run, as packers do. The first argument says where. The code that is
// made returns 42, which becomes the exit code. Built for x64 and x86 by tests/unpack.rs.
#include <windows.h>
#include <string.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

typedef int (*Code)();
static volatile LONG sink = 0;
DATA volatile LONG early = 0;

// mov eax,42; ret
static const unsigned char PACKED[] = {0xB8 ^ 0x5A, 42 ^ 0x5A, 0x5A, 0x5A, 0x5A, 0xC3 ^ 0x5A};

// Room that is not in the file, and can be written and run from the start.
#pragma comment(linker, "/SECTION:.empty,ERW")
#pragma bss_seg(".empty")
extern "C" { __declspec(dllexport) unsigned char empty[0x3000]; }
#pragma bss_seg()

API void marker(void) { InterlockedIncrement(&sink); }

// A table of functions of its own that it exports.
extern "C" { extern __declspec(dllexport) void (*const handlers[3])(void) = {marker, marker, marker}; }

API void unpack(volatile unsigned char* to) {
    for (int i = 0; i < sizeof PACKED; i++) to[i] = PACKED[i] ^ 0x5A;
}

// Overwritten in memory: in the file it returns 1.
API int secret(void) { InterlockedIncrement(&sink); return 1; }
// Between it and the rest, so that both cases are there: the same page and another one.
#pragma section(".far", read, execute)
extern "C" __declspec(dllexport) __declspec(allocate(".far")) const unsigned char distant[0x1000] = {0xB8, 1, 0, 0, 0, 0xC3};

// Code in pages of its own, of which a byte here and there is changed. In the file all of it returns 1.
#pragma section(".old", read, execute)
struct Old {
    unsigned char b[0x4000];
    template <int N> constexpr void put(int at, const int (&code)[N]) { for (int i = 0; i < N; i++) b[at + i] = (unsigned char)code[i]; }
    constexpr Old() : b() {
        // Goes on over the end of its page: mov eax,5; jmp to 100. There: mov eax,1; ret
        put(0x100, {0xB8, 1, 0, 0, 0, 0xC3});
        put(0xFFE, {0xB8, 5, 0, 0, 0, 0xE9, 0xF8, 0xF0, 0xFF, 0xFF});
        // mov ecx,60000; dec ecx; jnz; mov eax,1; ret
        put(0x2000, {0xB9, 0x60, 0xEA, 0, 0, 0xFF, 0xC9, 0x75, 0xFC, 0xB8, 1, 0, 0, 0, 0xC3});
        // nop; mov eax,1; ret
        put(0x3000, {0x90, 0xB8, 1, 0, 0, 0, 0xC3});
    }
};
extern "C" { extern __declspec(dllexport) __declspec(allocate(".old")) const Old old = {}; }

// What `Launch::patches` changes: a number beside an address that is relocated in 32-bit code, and a
// pointer.
API int given(void) { return early + 93; }
API int plain(void) { return early; }
extern "C" __declspec(dllexport) int (*volatile chosen)() = plain;

static int own_section(void* where) {
    DWORD old;
    VirtualProtect(where, 16, PAGE_EXECUTE_READWRITE, &old);
    unpack((unsigned char*)where);
    VirtualProtect(where, 16, old, &old);
    return ((Code)where)();
}

static int run(const void* at) { return ((Code)(void*)at)(); }

static void change(int at, unsigned char to) {
    DWORD was;
    void* p = (void*)(old.b + at);
    VirtualProtect(p, 1, PAGE_EXECUTE_READWRITE, &was);
    *(volatile unsigned char*)p = to;
    VirtualProtect(p, 1, was, &was);
}

DATA unsigned char* volatile first = 0;
DATA unsigned char* volatile second = 0;
API void make_second(void) { unpack(second); }

// Code that makes more code elsewhere, runs it, and goes on itself.
static int layers() {
    first = (unsigned char*)VirtualAlloc(0, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    second = (unsigned char*)VirtualAlloc(0, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    unsigned char* p = first;
    void* calls[2] = {(void*)make_second, second};
    // sub rsp,28
    if (sizeof p == 8) { memcpy(p, "\x48\x83\xEC\x28", 4); p += 4; }
    for (void* to : calls) {
        // mov rax,to; call rax
        if (sizeof p == 8) *p++ = 0x48;
        *p++ = 0xB8;
        memcpy(p, &to, sizeof to);
        p += sizeof to;
        *p++ = 0xFF;
        *p++ = 0xD0;
    }
    if (sizeof p == 8) { memcpy(p, "\x48\x83\xC4\x28", 4); p += 4; }
    *p = 0xC3;
    return run(first);
}

// The same memory twice: one view is written, the other one runs.
static int two_views() {
    HANDLE m = CreateFileMappingA(INVALID_HANDLE_VALUE, 0, PAGE_EXECUTE_READWRITE, 0, 0x2000, 0);
    unsigned char* w = (unsigned char*)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0);
    first = (unsigned char*)MapViewOfFile(m, FILE_MAP_READ | FILE_MAP_EXECUTE, 0, 0, 0);
    unpack(w);
    run(first);
    unpack(w + 0x1000);
    return run(first + 0x1000);
}

// What a program finds out about its own code, and code that Windows writes for it.
static int asks() {
    MEMORY_BASIC_INFORMATION m;
    VirtualQuery(old.b, &m, sizeof m);
    if (m.Protect != PAGE_EXECUTE_READ || m.RegionSize < sizeof old) return 1;
    MEMORY_BASIC_INFORMATION next;
    VirtualQuery((char*)m.BaseAddress + m.RegionSize, &next, sizeof next);
    if (next.Protect == m.Protect && next.AllocationBase == m.AllocationBase) return 3;
    VirtualQuery(empty, &m, sizeof m);
    if (!(m.Protect & (PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY)) || m.RegionSize < sizeof empty) return 2;
    return 42;
}
static int written_by_windows() {
    HANDLE self = GetCurrentProcess();
    SIZE_T n;
    // Into code that can be written, and has run.
    empty[0] = 0xC3;
    run(empty);
    run(empty);
    if (!WriteProcessMemory(self, empty, "\xC3\x90", 2, &n)) return 3;
    run(empty);
    // Into code that cannot.
    unsigned char to = 42;
    if (!WriteProcessMemory(self, (void*)(old.b + 0x3002), &to, 1, &n)) return 4;
    return run(old.b + 0x3000);
}

// Much memory that can be written and run, from before the search.
static int large() {
    const SIZE_T size = 256 << 20;
    unsigned char* p = (unsigned char*)VirtualAlloc(0, size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    marker();
    unpack(p + 0x1000000);
    DWORD was;
    VirtualProtect(p, size, PAGE_EXECUTE_READ, &was);
    return run(p + 0x1000000);
}

// The first instruction counts how often it was run in a place that is written in between.
API int again_and_again(int times) {
    int sum = 0;
    empty[0] = 0xB8; empty[5] = 0xC3;
    for (int i = 0; i < times; i++) { *(volatile int*)&empty[1] = 1; sum += ((Code)(void*)empty)(); }
    return sum;
}

static void NTAPI before(void*, DWORD why, void*) { if (why == DLL_PROCESS_ATTACH) early = 1; }
#ifdef _WIN64
#pragma comment(linker, "/INCLUDE:_tls_used")
#pragma comment(linker, "/INCLUDE:first_callback")
#pragma const_seg(".CRT$XLB")
extern "C" const PIMAGE_TLS_CALLBACK first_callback = before;
#pragma const_seg()
#else
#pragma comment(linker, "/INCLUDE:__tls_used")
#pragma comment(linker, "/INCLUDE:_first_callback")
#pragma data_seg(".CRT$XLB")
extern "C" PIMAGE_TLS_CALLBACK first_callback = before;
#pragma data_seg()
#endif
extern "C" __declspec(dllexport) void* const callback = (void*)before;

int main(int argc, char** argv) {
    const char* what = argc > 1 ? argv[1] : "";
    marker();
    if (!strcmp(what, "memory")) {
        void* p = VirtualAlloc(0, 0x2000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        unpack((unsigned char*)p + 0x10);
        DWORD old;
        VirtualProtect(p, 0x2000, PAGE_EXECUTE_READ, &old);
        return ((Code)((char*)p + 0x10))();
    }
    if (!strcmp(what, "writable")) {
        void* p = VirtualAlloc(0, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
        unpack((unsigned char*)p);
        return ((Code)p)();
    }
    if (!strcmp(what, "near")) return own_section((void*)secret);
    if (!strcmp(what, "far")) return own_section((void*)distant);
    if (!strcmp(what, "empty")) { unpack(empty + 0x800); return ((Code)(void*)(empty + 0x800))(); }
    if (!strcmp(what, "swaps")) return again_and_again(3000) == 3000 ? 42 : 1;
    if (!strcmp(what, "given")) return given();
    if (!strcmp(what, "chosen")) return chosen();
    if (!strcmp(what, "straddle")) { change(0x101, 42); change(0x1800, 1); return run(old.b + 0xFFE); }
    if (!strcmp(what, "late")) { change(0x2800, 1); change(0x3002, 42); run(old.b + 0x2000); return run(old.b + 0x3000); }
    if (!strcmp(what, "layers")) return layers();
    if (!strcmp(what, "views")) return two_views();
    if (!strcmp(what, "asks")) return asks();
    if (!strcmp(what, "windows")) return written_by_windows();
    if (!strcmp(what, "large")) return large();
    if (!strcmp(what, "nothing")) return early ? 42 : 1;
    return 100;
}
