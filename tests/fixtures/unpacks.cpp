// Unpacks the program that it carries, gives it its imports and jumps to it, for tests/journeys.rs. With
// "far" it does that in memory of its own instead of a section that is empty in the file.
#include <windows.h>
#include <string.h>

#define DATA extern "C" __declspec(dllexport)

typedef int (*Entry)();
const int WHOLE = 0x200, ENTRY = 0x100;

#pragma comment(linker, "/SECTION:.room,ERW")
#pragma bss_seg(".room")
extern "C" { __declspec(dllexport) unsigned char room[0x2000]; }
#pragma bss_seg()

// Two slots for imports, a text at 40, a function at 80 and the entry at 100, which returns 42.
struct Carried {
    unsigned char b[WHOLE];
    template <int N> constexpr void put(int at, const int (&code)[N]) { for (int i = 0; i < N; i++) b[at + i] = (unsigned char)code[i]; }
    constexpr Carried() : b() {
        const char text[] = "hello from inside";
        for (int i = 0; i < sizeof text; i++) b[0x40 + i] = (unsigned char)text[i];
#ifdef _WIN64
        // sub rsp,28; lea rcx,[text]; call [first slot]; add rsp,28; ret
        put(0x80, {0x48, 0x83, 0xEC, 0x28, 0x48, 0x8D, 0x0D, 0xB5, 0xFF, 0xFF, 0xFF, 0xFF, 0x15, 0x6F, 0xFF, 0xFF, 0xFF, 0x48, 0x83, 0xC4, 0x28, 0xC3});
        // sub rsp,28; call 80; call [second slot]; test eax,eax; je; mov eax,42; add rsp,28; ret
        put(ENTRY, {0x48, 0x83, 0xEC, 0x28, 0xE8, 0x77, 0xFF, 0xFF, 0xFF, 0xFF, 0x15, 0xF9, 0xFE, 0xFF, 0xFF, 0x85, 0xC0, 0x74, 5, 0xB8, 42, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0xC3});
#else
        // push text; call [first slot]; ret
        put(0x80, {0x68, 0x40, 0, 0, 0, 0xFF, 0x15, 0, 0, 0, 0, 0xC3});
        // call 80; call [second slot]; test eax,eax; je; mov eax,42; ret
        put(ENTRY, {0xE8, 0x7B, 0xFF, 0xFF, 0xFF, 0xFF, 0x15, 4, 0, 0, 0, 0x85, 0xC0, 0x74, 5, 0xB8, 42, 0, 0, 0, 0xC3});
#endif
    }
};
// Addresses in it that count from where it is.
#ifdef _WIN64
static const int MOVED[] = {-1};
#else
static const int MOVED[] = {0x81, 0x87, 0x107, -1};
#endif

static constexpr unsigned next(unsigned s) { s ^= s << 13; s ^= s >> 17; return s ^ s << 5; }
// What is packed looks like noise, and so does what is around it.
struct Packed {
    unsigned char b[0x6000];
    constexpr Packed() : b() {
        Carried c;
        unsigned s = 0x2545F491;
        for (int i = 0; i < sizeof b; i++) {
            s = next(s);
            b[i] = (unsigned char)(s >> 11 ^ (i < WHOLE ? c.b[i] : 0));
        }
    }
};
#pragma section(".packed", read, execute)
extern "C" { extern __declspec(dllexport) __declspec(allocate(".packed")) const Packed packed = {}; }

extern "C" __declspec(dllexport) __declspec(noinline) void unpack(volatile unsigned char* to) {
    unsigned s = 0x2545F491;
    for (int i = 0; i < WHOLE; i++) {
        s = next(s);
        to[i] = packed.b[i] ^ (unsigned char)(s >> 11);
    }
}

int main(int argc, char** argv) {
    bool far_away = argc > 1 && !strcmp(argv[1], "far");
    unsigned char* to = far_away ? (unsigned char*)VirtualAlloc(0, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) : room;
    unpack(to);
    for (const int* m = MOVED; *m >= 0; m++) *(DWORD UNALIGNED*)(to + *m) += (DWORD)(ULONG_PTR)to;
    HMODULE k = GetModuleHandleA("kernel32.dll");
    ((void**)to)[0] = (void*)GetProcAddress(k, "OutputDebugStringA");
    ((void**)to)[1] = (void*)GetProcAddress(k, "GetCurrentProcessId");
    return ((Entry)(void*)(to + ENTRY))();
}
