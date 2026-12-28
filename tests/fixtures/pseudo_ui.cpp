// A program to read as pseudocode and to step through (tests/ui_pseudo.rs): it finds a function by
// walking the export directory by hand, as what hides its imports does, calls it, and runs code that
// it writes into memory first.
#include <windows.h>
#include <string.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)

struct Player { int id; short level; float speed; int scores[4]; };
extern "C" __declspec(dllexport) Player player = { 7, 3, 1.5f, { 10, 20, 30, 40 } };
extern "C" __declspec(dllexport) volatile long sink = 0;

#pragma optimize("", off)
API void* find_export(HMODULE modHandle, const char* wanted) {
    IMAGE_DOS_HEADER* dosHeader = (IMAGE_DOS_HEADER*)modHandle;
    IMAGE_NT_HEADERS* ntHeaders = (IMAGE_NT_HEADERS*)((char*)modHandle + dosHeader->e_lfanew);
    IMAGE_EXPORT_DIRECTORY* imgExportDir = (IMAGE_EXPORT_DIRECTORY*)((char*)modHandle + ntHeaders->OptionalHeader.DataDirectory[0].VirtualAddress);
    DWORD* funcsPtr = (DWORD*)((char*)modHandle + imgExportDir->AddressOfFunctions);
    DWORD* namesPtr = (DWORD*)((char*)modHandle + imgExportDir->AddressOfNames);
    WORD* ordsPtr = (WORD*)((char*)modHandle + imgExportDir->AddressOfNameOrdinals);
    for (DWORD i = 0; i < imgExportDir->NumberOfNames; i++) {
        if (strcmp((char*)modHandle + namesPtr[i], wanted) == 0) return (char*)modHandle + funcsPtr[ordsPtr[i]];
    }
    return 0;
}

API int total_of(Player* who, int extra) {
    int total = extra;
    for (int i = 0; i < 4; i++) {
        total += who->scores[i];
        sink = total;
    }
    who->level = (short)(total / 10);
    return total;
}
#pragma optimize("", on)

// Kept in registers.
API int mix(int seed, int rounds) {
    int state = seed;
    for (int i = 0; i < rounds; i++) {
        state = state * 31 + i;
        sink = state;
        if (state & 1) state ^= 0x5A5A;
    }
    return state;
}

typedef int (*Twist)(int, int);

// add ecx, edx; lea eax, [rcx+rcx*2]; test eax, eax; jg +2; neg eax; ret
const unsigned char written[] = { 0x01, 0xD1, 0x8D, 0x04, 0x49, 0x85, 0xC0, 0x7F, 0x02, 0xF7, 0xD8, 0xC3 };

API int run_written(int a, int b) {
    unsigned char* room = (unsigned char*)VirtualAlloc(0, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    memcpy(room, written, sizeof written);
    int out = ((Twist)room)(a, b);
    sink = out;
    return out;
}

API int half(int a, int b) { return a / 2 - b; }

Twist volatile twists[] = { half, mix };

// Where the call goes is not in the code.
API int by_table(int which, int n) {
    int out = twists[which & 1](n, 2);
    sink = out;
    return out + 1;
}

// What a call returns stays in a register that the calls after it keep.
API int kept_over(int n) {
    int good = 0;
    if (n > 3) good = half(n, 1);
    for (int i = 0; i < 3; i++) mix(i, i < good ? 2 : 3);
    if (good != 3) sink = good;
    return good;
}

// The same behind a branch that begins with nothing but what the next call is given.
API int kept_behind(int n) {
    int good = 0;
    if (n > 64) {
        mix(1, 1);
    } else {
        good = half(9, 1);
        for (int i = 0; i < 3; i++) mix(i, i < good ? 2 : 3);
        if (good != 3) sink = good;
    }
    mix(2, 2);
    return good;
}

int main() {
    Player* hidden = (Player*)find_export(GetModuleHandleW(0), "player");
    int all = hidden ? total_of(hidden, 5) : 0;
    all += mix(all, 6);
    all += run_written(all & 0xFF, 2);
    all += by_table(2, all);
    all += kept_over(12);
    all += kept_behind(12);
    return all & 0x7F;
}
