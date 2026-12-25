// Things that happen while a program runs, for tests/journeys.rs. It has no window: whoever uses it sets the
// event Local\hexed-press-<process>-<button>.
#include <windows.h>
#pragma comment(lib, "user32")

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

DATA volatile LONG pressed = 0;
DATA volatile LONG laps = 0;
DATA volatile LONG handled = 0;
static CRITICAL_SECTION left, right;
static volatile LONG first_in = 0, second_in = 0;

API int throws(int n) {
    __try {
        RaiseException(0xE0001234 + n, 0, 0, 0);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        InterlockedIncrement(&handled);
    }
    return n;
}
API int touches(volatile int* p) {
    __try {
        return *p;
    } __except (GetExceptionCode() == EXCEPTION_ACCESS_VIOLATION) {
        InterlockedIncrement(&handled);
    }
    return 0;
}
API void lap(void) { InterlockedIncrement(&laps); }
API DWORD WINAPI runner(void*) {
    for (;;) { lap(); Sleep(5); }
}
API DWORD WINAPI other(void*) {
    EnterCriticalSection(&right);
    second_in = 1;
    while (!first_in) Sleep(1);
    EnterCriticalSection(&left); // waits for main
    return 0;
}
static void deadlock() {
    EnterCriticalSection(&left);
    first_in = 1;
    CreateThread(0, 0, other, 0, 0, 0);
    while (!second_in) Sleep(1);
    pressed++;
    EnterCriticalSection(&right); // waits for the other
}

enum { QUIT, THROW, TOUCH, LOAD, THREAD, SAY, LOCK, BUTTONS };

int main() {
    InitializeCriticalSection(&left);
    InitializeCriticalSection(&right);
    HANDLE button[BUTTONS];
    for (int i = 0; i < BUTTONS; i++) {
        char name[64];
        wsprintfA(name, "Local\\hexed-press-%u-%u", GetCurrentProcessId(), i);
        button[i] = CreateEventA(0, FALSE, FALSE, name);
    }
    for (int n = 0;; n++) {
        switch (WaitForMultipleObjects(BUTTONS, button, FALSE, INFINITE) - WAIT_OBJECT_0) {
            case THROW: throws(1); break;
            case TOUCH: touches((volatile int*)0x10); break;
            case LOAD: LoadLibraryA("version.dll"); break;
            case THREAD: CreateThread(0, 0, runner, 0, 0, 0); break;
            case SAY: OutputDebugStringA("score 12"); OutputDebugStringA("error: no such door"); break;
            case LOCK: deadlock(); break;
            default: return handled;
        }
        InterlockedIncrement(&pressed);
    }
}
