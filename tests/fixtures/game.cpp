// A game without a picture, for tests/journeys.rs. It waits for its buttons as others wait for messages:
// whoever plays sets the event Local\hexed-press-<process>-<button>. `pressed` counts those it is done with.
#include <windows.h>
#pragma comment(lib, "user32")
#include <stdio.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

struct Weapon { int damage, range; };
struct Player { char name[16]; float x, y; int health; int armour; Weapon* weapon; };

DATA Player* volatile me = 0;
DATA volatile LONG pressed = 0;
static volatile LONG noise = 0;

static Player* join(const char* name, int health) {
    Player* p = (Player*)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(Player));
    lstrcpyA(p->name, name);
    p->health = health;
    p->armour = 3;
    p->weapon = (Weapon*)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(Weapon));
    p->weapon->damage = 7;
    return p;
}

API void arrow(Player* p, int strength) {
    int hurts = strength - p->armour;
    if (hurts > 0) { // @armour
        p->x += 0.5f;
        p->health -= hurts; // @arrow
    }
    InterlockedIncrement(&noise);
}
API void fall(Player* p, int height) {
    p->y -= (float)height;
    if (height > 3) p->health -= height * 2; // @fall
    InterlockedIncrement(&noise);
}
API void poison(Player* p) {
    int left = p->health - 1;
    p->health = left > 0 ? left : 0;
    InterlockedIncrement(&noise);
}
API void open_door(int number) {
    char text[64];
    wsprintfA(text, "door %d is locked", number);
    OutputDebugStringA(text);
}
API void swap_player(void) { me = join("Bertha", 70); }

enum { QUIT, ARROW, FALL, POISON, DOOR, SWAP, BUTTONS };

int main() {
    HANDLE button[BUTTONS];
    for (int i = 0; i < BUTTONS; i++) {
        char name[64];
        wsprintfA(name, "Local\\hexed-press-%u-%u", GetCurrentProcessId(), i);
        button[i] = CreateEventA(0, FALSE, FALSE, name);
    }
    me = join("Alice", 100);
    for (;;) {
        DWORD which = WaitForMultipleObjects(BUTTONS, button, FALSE, INFINITE) - WAIT_OBJECT_0;
        switch (which) {
            case ARROW: arrow(me, 10); break;
            case FALL: fall(me, 5); break;
            case POISON: poison(me); break;
            case DOOR: open_door(7); break;
            case SWAP: swap_player(); break;
            default: return me->health;
        }
        InterlockedIncrement(&pressed);
    }
}
