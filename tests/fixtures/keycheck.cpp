// A program that wants a key, for tests/journeys.rs. It has no window: whoever uses it sets the event
// Local\hexed-press-<process>-<button>. Between two buttons it does what programs do all the time.
#include <windows.h>
#pragma comment(lib, "user32")

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

struct Form { char name[32]; char key[32]; };

DATA Form form = {"ada", "abc"};
DATA volatile LONG pressed = 0;
static volatile LONG ticks = 0;
DATA volatile LONG opened = 0;
DATA volatile LONG refused = 0;

API void build_key(const char* name, char* out) {
    unsigned h = 0x1505;
    for (const char* p = name; *p; p++) h = h * 33 ^ (unsigned char)*p;
    *out++ = 'K'; *out++ = '7'; *out++ = '-';
    for (int i = 28; i >= 0; i -= 4) *out++ = "0123456789ABCDEF"[h >> i & 15]; // @digit
    *out = 0;
}
API int check(const Form* f) {
    char right[32];
    build_key(f->name, right);
    if (lstrcmpA(f->key, right)) { // @compare
        InterlockedIncrement(&refused);
        return 0;
    }
    InterlockedIncrement(&opened);
    return 1;
}
API void tick(void) { InterlockedIncrement(&ticks); }
API void about(void) { OutputDebugStringA("a small program"); }

enum { QUIT, CHECK, ABOUT, BUTTONS };

int main() {
    HANDLE button[BUTTONS];
    for (int i = 0; i < BUTTONS; i++) {
        char name[64];
        wsprintfA(name, "Local\\hexed-press-%u-%u", GetCurrentProcessId(), i);
        button[i] = CreateEventA(0, FALSE, FALSE, name);
    }
    for (;;) {
        DWORD which = WaitForMultipleObjects(BUTTONS, button, FALSE, 20);
        tick();
        if (which == WAIT_TIMEOUT) continue;
        if (which == WAIT_OBJECT_0 + CHECK) check(&form);
        else if (which == WAIT_OBJECT_0 + ABOUT) about();
        else return opened;
        InterlockedIncrement(&pressed);
    }
}
