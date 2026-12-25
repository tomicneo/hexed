// Functions whose C the decompiler has to find again (tests/pseudo.rs). Built for x64 and x86 by the
// test itself. Every function is in here twice, optimised and, with `_slow` behind its name, not.
#ifndef TWICE
#define TWICE
#include <windows.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

struct Item {
    int id;
    unsigned short kind;
    unsigned char level;
    unsigned char pad;
    double weight;
    Item* next;
    int scores[4];
};
typedef int (*Step)(int);
struct Counter {
    int total;
    int step;
    __declspec(noinline) int add(int times) { total += step * times; return total; }
    virtual int twice() { return total * 2; }
};

DATA volatile LONG sink = 0;
DATA Item first = { 7, 2, 3, 0, 1.5, 0, { 1, 2, 3, 4 } };
int plus_one(int n) { return n + sink; }
int minus_one(int n) { return n - sink; }
int negative(int n) { return -n + sink; }
DATA Step steps[3] = { plus_one, minus_one, negative };
API int other(int n) { sink = n; return n ^ 0x55; }
__declspec(noreturn) __declspec(noinline) void give_up(int why) { ExitProcess(why); }

#define NAME(n) n
#include __FILE__
#undef NAME
#pragma optimize("", off)
#define NAME(n) n##_slow
#include __FILE__
#pragma optimize("", on)

Counter counter;
int main(int count, char** words) {
    counter.step = count;
    if (count < 1000) return 0;
    // So that nothing is left out.
    return counter.add(3) + counter.twice() + sum(steps ? &count : 0, 1) + (int)(SIZE_T)find_export(GetModuleHandleW(0), words[0]);
}
int WINAPI WinMain(HINSTANCE, HINSTANCE, char*, int) { return main(__argc, __argv); }

#else

API int NAME(sum)(const int* values, int count) {
    int total = 0;
    for (int i = 0; i < count; i++) {
        if (values[i] > 100) total += values[i];
    }
    return total;
}

API int NAME(pick)(int which) {
    switch (which) {
        case 0: return other(11);
        case 1: return other(22) + 1;
        case 2: return other(33) * 3;
        case 3: return other(44) - 9;
        case 4: return other(55) / 7;
        case 5: return other(66) + 1234;
        case 9: return other(77) & 0xF0;
        default: return -1;
    }
}

API double NAME(weigh)(const Item* item) {
    double all = 0;
    while (item) {
        all += item->weight * item->level + 2.5;
        item = item->next;
    }
    return all;
}

API float NAME(blend)(float a, float b, float t) { return a + (b - a) * t; }

API void NAME(fill)(Item* item, int id) {
    item->id = id;
    item->kind = 5;
    item->scores[2] = id * 10;
    item->next = &first;
}

API int NAME(by_table)(int which, int n) { return steps[which](n); }

API int NAME(tail)(int n) { return other(n + 3); }

API int NAME(guarded)(int* from) {
    int got = -1;
    __try {
        got = *from + 1000;
    } __except (GetExceptionCode() == EXCEPTION_ACCESS_VIOLATION) {
        got = other(5);
    }
    return got;
}

API int NAME(careful)(int n) {
    if (n < 0) give_up(3);
    return n * 5;
}

API HANDLE NAME(open_log)(void) {
    HANDLE file = CreateFileW(L"C:\\hexed.log", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0);
    if (file == INVALID_HANDLE_VALUE) OutputDebugStringA("no log file");
    return file;
}

API int NAME(methods)(Counter* c) { return c->add(3) + c->twice(); }

API unsigned long long NAME(wide)(unsigned long long a, unsigned long long b) { return (a + b) ^ (a >> 5); }

// What a program does that hides which functions it uses.
API void* NAME(find_export)(HMODULE modHandle, const char* name) {
    IMAGE_DOS_HEADER* dosHeader = (IMAGE_DOS_HEADER*)modHandle;
    IMAGE_NT_HEADERS* ntHeaders = (IMAGE_NT_HEADERS*)((char*)modHandle + dosHeader->e_lfanew);
    IMAGE_EXPORT_DIRECTORY* imgExportDir = (IMAGE_EXPORT_DIRECTORY*)((char*)modHandle + ntHeaders->OptionalHeader.DataDirectory[0].VirtualAddress);
    DWORD* funcsPtr = (DWORD*)((char*)modHandle + imgExportDir->AddressOfFunctions);
    DWORD* namesPtr = (DWORD*)((char*)modHandle + imgExportDir->AddressOfNames);
    WORD* ordsPtr = (WORD*)((char*)modHandle + imgExportDir->AddressOfNameOrdinals);
    for (DWORD i = 0; i < imgExportDir->NumberOfNames; i++) {
        const char* found = (const char*)modHandle + namesPtr[i];
        int at = 0;
        while (found[at] && found[at] == name[at]) at++;
        if (found[at] == name[at]) return (char*)modHandle + funcsPtr[ordsPtr[i]];
    }
    return 0;
}
#endif
