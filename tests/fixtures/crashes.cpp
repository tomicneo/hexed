// Fails after a while, for tests/journeys.rs: somebody has put down what is still needed, or with "freed"
// has thrown it away, and somebody else has taken the place.
#include <windows.h>
#include <string.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)

struct Weapon { int* damage; int range; char name[24]; };
struct Player { char name[16]; int health; int strength; Weapon* weapon; };

static volatile LONG noise = 0;
static int sharp = 7;
static char* note;

API void put_down(Player* p) {
    p->weapon = 0; // @nothing
    InterlockedIncrement(&noise);
}
API void scribble(char* to, int n) {
    for (int i = 0; i < n; i++) to[i] = 'a' + (char)(i % 26); // @scribble
}
API void throw_away(Player* p) {
    HeapFree(GetProcessHeap(), 0, p->weapon);
    note = (char*)HeapAlloc(GetProcessHeap(), 0, sizeof(Weapon));
    scribble(note, sizeof(Weapon));
}
API int strike(Player* p) {
    Weapon* w = p->weapon;
    return p->strength * *w->damage + (w->range & 1); // @strike
}
API int turn(Player* p, int number, int how) {
    int left = p->health - number;
    if (number == 3) { // @third
        if (how) throw_away(p); else put_down(p);
    }
    p->health = left;
    return strike(p); // @strikes
}

static Weapon* make() {
    Weapon* w = (Weapon*)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(Weapon));
    w->damage = &sharp;
    w->range = 2;
    lstrcpyA(w->name, "sword");
    return w;
}

int main(int argc, char** argv) {
    int how = argc > 1 && !strcmp(argv[1], "freed");
    Player* p = (Player*)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(Player));
    lstrcpyA(p->name, "Alice");
    p->health = 100;
    p->strength = 2;
    p->weapon = make();
    int sum = 0;
    for (int i = 0; i < 6; i++) sum += turn(p, i, how);
    // 14 for each turn.
    return sum;
}
