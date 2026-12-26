// Ways through functions, for the pseudocode as boxes (tests/pseudo.rs). What each of them does shows in what
// it writes to `sink`, one after the other. Every function is in here twice, optimised and, with `_slow` behind
// its name, not.
#ifndef TWICE
#define TWICE
#include <windows.h>
#define API extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" __declspec(dllexport) volatile int sink = 0;

#define NAME(n) n
#include __FILE__
#undef NAME
#pragma optimize("", off)
#define NAME(n) n##_slow
#include __FILE__
#pragma optimize("", on)
int main() { return 0; }

#else

API void NAME(either)(int n) { if (n < 4) sink = 1; else sink = 2; sink = 3; }
API void NAME(only)(int n) { if (n == 5) sink = 1; sink = 3; }
API void NAME(unless)(int n) { if (!(n > 2)) { sink = 1; sink = 4; } sink = 3; }
API void NAME(both)(int n) { if (n > 3 && n != 7) sink = 1; else sink = 2; }
API void NAME(one_of)(int n) { if (n == 1 || n > 8) sink = 1; else sink = 2; }
API void NAME(times)(int n) { for (int i = 0; i < n; i++) sink = i; sink = 100; }
API void NAME(until)(int n) { do { sink = n; n--; } while (n > 0); sink = 100; }
API void NAME(leaves)(int n) { sink = 1; if (n < 0) return; sink = 2; if (n == 6) return; sink = 3; }
API void NAME(skips)(int n) {
    for (int i = 0; i < n; i++) {
        if (i == 2) continue;
        if (i == 5) break;
        sink = i;
    }
    sink = 100;
}
API void NAME(choose)(int n) {
    switch (n) {
        case 1: sink = 11; break;
        case 2:
        case 3: sink = 23; break;
        case 4: sink = 44;
        case 5: sink = 55; break;
        case 6: sink = 66; break;
        case 7: sink = 77; return;
        case 8: break;
        default: sink = 99;
    }
    sink = 100;
}
API void NAME(for_ever)(int n) { sink = 1; for (;;) { n = n + 1; sink = n; } }
API void NAME(hangs)(int n) { sink = 1; if (n == 3) for (;;) {} sink = 2; }
API void NAME(never)(int n) { sink = 1; if (n != n) sink = 7; ExitProcess(n); }
#endif
