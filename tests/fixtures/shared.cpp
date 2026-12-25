// For tests/journeys.rs, with buttons as in game.cpp: helpers that several kinds of things go through, a
// world that is not there from the start, and functions whose names end alike.
#include <windows.h>
#pragma comment(lib, "user32")

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

struct Player { int health; int armour; char name[16]; };
struct Timer { int left; int rounds; };
struct World { int seed; int size; Player* player; };

DATA World* volatile world = 0;
DATA Timer* volatile timer = 0;
DATA volatile LONG pressed = 0;
static volatile LONG noise = 0;

API void lower(int* value, int by) {
    *value -= by; // @lower
    InterlockedIncrement(&noise);
}
API void hurt(Player* p) { lower(&p->health, p->armour + 4); }
API void tick(Timer* t) {
    lower(&t->left, 1);
    t->rounds++;
}
API void sting(Player* p) {
    if (p->armour) p->health -= 3; // @sting
    InterlockedIncrement(&noise);
}
API void begin(void) {
    Player* p = (Player*)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(Player));
    p->health = 100;
    p->armour = 3;
    World* w = (World*)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(World));
    w->player = p;
    world = w;
}
API void end(void) { world = 0; }

API int run_throws(int n) {
    RaiseException(0xE0001234 + n, 0, 0, 0);
    return n + noise;
}
API int middle(int n) { return run_throws(n) + 1; }
API int throws(int n) {
    __try {
        return middle(n) + 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        InterlockedIncrement(&noise);
    }
    return n;
}

API int write(int n) {
    char text[64];
    int a = n * 3 + wsprintfA(text, "%d and %d", n, n + 1);
    a += lstrlenA(text);
    if (a > 1000) MessageBeep(a);
    return a;
}

enum { QUIT, HURT, TICK, BEGIN, END, STING, THROW, WRITE, BUTTONS };

int main() {
    HANDLE button[BUTTONS];
    for (int i = 0; i < BUTTONS; i++) {
        char name[64];
        wsprintfA(name, "Local\\hexed-press-%u-%u", GetCurrentProcessId(), i);
        button[i] = CreateEventA(0, FALSE, FALSE, name);
    }
    timer = (Timer*)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(Timer));
    timer->left = 0x55;
    for (;;) {
        switch (WaitForMultipleObjects(BUTTONS, button, FALSE, INFINITE) - WAIT_OBJECT_0) {
            case HURT: hurt(world->player); break;
            case TICK: tick(timer); break;
            case BEGIN: begin(); break;
            case END: end(); break;
            case STING: sting(world->player); break;
            case THROW: throws(1); break;
            case WRITE: write(4); break;
            default: return 7;
        }
        InterlockedIncrement(&pressed);
    }
}
