// A program that asks in several ways whether it is debugged. Exit code 77: not debugged. Otherwise
// each bit is a check that gave it away. Built for x64 and x86 by tests/unpack.rs.
#include <windows.h>
#include <winternl.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)

typedef NTSTATUS(NTAPI* AskProcess)(HANDLE, ULONG, void*, ULONG, ULONG*);
typedef NTSTATUS(NTAPI* AskSystem)(ULONG, void*, ULONG, ULONG*);
typedef NTSTATUS(NTAPI* SetThread)(HANDLE, ULONG, void*, ULONG);
typedef NTSTATUS(NTAPI* AskThread)(HANDLE, ULONG, void*, ULONG, ULONG*);
typedef NTSTATUS(NTAPI* NewThread)(HANDLE*, ACCESS_MASK, void*, HANDLE, void*, void*, ULONG, SIZE_T, SIZE_T, SIZE_T, void*);

static FARPROC windows(const char* name) { return GetProcAddress(GetModuleHandleA("ntdll"), name); }
static volatile LONG sink = 0;

API void marker(void) { InterlockedIncrement(&sink); }

API bool by_flag(void) { return IsDebuggerPresent() != 0; }

API bool by_port(void) {
    BOOL there = FALSE;
    CheckRemoteDebuggerPresent(GetCurrentProcess(), &there);
    return there != 0;
}

API bool by_object(void) {
    HANDLE object = 0;
    ULONG length = 0;
    NTSTATUS s = ((AskProcess)windows("NtQueryInformationProcess"))(GetCurrentProcess(), 0x1E, &object, sizeof object, &length);
    // What it says without a debugger.
    return object || s != (NTSTATUS)0xC0000353;
}

API bool by_flags(void) {
    ULONG inherited = 0;
    ((AskProcess)windows("NtQueryInformationProcess"))(GetCurrentProcess(), 0x1F, &inherited, 4, 0);
    return inherited == 0;
}

// The thread hides, and looks whether that has worked. Something that is refused must stay so.
API bool by_hiding(void) {
    SetThread hide = (SetThread)windows("NtSetInformationThread");
    AskThread ask = (AskThread)windows("NtQueryInformationThread");
    BOOLEAN hidden = 0;
    if (hide(GetCurrentThread(), 0x11, &hidden, 1) >= 0) return true;
    if (hide(GetCurrentThread(), 0x11, 0, 0) < 0) return true;
    return ask(GetCurrentThread(), 0x11, &hidden, 1, 0) < 0 || !hidden;
}

API bool by_kernel(void) {
    BOOLEAN kernel[2] = {0, 0};
    ((AskSystem)windows("NtQuerySystemInformation"))(0x23, kernel, 2, 0);
    return kernel[0] || !kernel[1];
}

API bool by_closing(void) {
    HANDLE fixed = CreateEventA(0, 0, 0, 0);
    SetHandleInformation(fixed, HANDLE_FLAG_PROTECT_FROM_CLOSE, HANDLE_FLAG_PROTECT_FROM_CLOSE);
    __try {
        if (CloseHandle((HANDLE)(ULONG_PTR)0x1234560) || GetLastError() != ERROR_INVALID_HANDLE) return true;
        if (CloseHandle(fixed)) return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return true; }
    SetHandleInformation(fixed, HANDLE_FLAG_PROTECT_FROM_CLOSE, 0);
    return !CloseHandle(fixed);
}

static DWORD WINAPI unseen(void*) { marker(); return 5; }

API bool by_birth(void) {
    HANDLE t = 0;
    DWORD code = 0;
    if (((NewThread)windows("NtCreateThreadEx"))(&t, THREAD_ALL_ACCESS, 0, GetCurrentProcess(), (void*)unseen, 0, 4, 0, 0, 0, 0) < 0) return true;
    WaitForSingleObject(t, INFINITE);
    GetExitCodeThread(t, &code);
    return code != 5;
}

int main(int argc, char** argv) {
    // Without hiding, which a debugger that does not know of it would not survive.
    if (argc > 1 && argv[1][0] == 'a') return 256 + (by_flag() | by_port() << 1 | by_object() << 2 | by_flags() << 3 | by_kernel() << 5 | by_closing() << 6);
    if (argc > 1) {
        // Nobody handles this. Windows asks too then, and must hear the truth.
        *(volatile int*)8 = 1;
    }
    int seen = by_flag() | by_port() << 1 | by_object() << 2 | by_flags() << 3 | by_hiding() << 4 | by_kernel() << 5 | by_closing() << 6 | by_birth() << 7;
    // A thread that was hidden from the debugger would end the program here.
    marker();
    return seen ? 256 + seen : 77;
}
