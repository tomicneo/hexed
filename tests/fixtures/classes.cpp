// The program whose objects tests/classes.rs looks at. Built for x64 and x86 by the test itself.
#include <windows.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

DATA volatile LONG sink = 0, go_on = 0;
API void marker(void) { InterlockedIncrement(&sink); }

struct Player {
    virtual int kind() { return sink; }
    int id;
    float speed;
    int health;
    unsigned short armor;
    unsigned char level;
    double x;
    Player* target;
    void(__cdecl* on_hit)(void);
    int scores[4];
};
struct Boss : Player {
    int kind() override { return sink + 1; }
    int rage;
};
struct World {
    int day;
    Player* players[4];
};
// Something that is no pointer, at a place of its own in the file.
struct Clock {
    int ticks;
    float rate;
};

// Where the fields really are, for the test to compare with.
#define AT(f) (DWORD) offsetof(Player, f)
DATA const DWORD layout[] = {AT(id), AT(speed), AT(health), AT(armor), AT(level), AT(x), AT(target), AT(on_hit), AT(scores), sizeof(Player), sizeof(Boss), (DWORD) offsetof(World, players)};
DATA World* world = 0;
DATA Clock ticking = {7, 1.5f};

API void hurt(Player* p, int by) {
    p->health -= by;
    if (p->health < 0) p->on_hit();
}

// For a minute of running, however long it has stood in between.
static DWORD WINAPI hurting(void*) {
    for (int i = 0; i < 1200 && !go_on; i++) { hurt(world->players[0], 1); Sleep(50); }
    return 0;
}

extern "C" int main(int argc, char** argv) {
    world = new World();
    world->day = 3;
    for (int i = 0; i < 4; i++) {
        Player* p = world->players[i] = i == 1 ? new Boss : new Player;
        p->id = i, p->speed = 1.5f, p->health = 1000000, p->armor = 2, p->level = 3, p->x = 2.25, p->on_hit = marker;
        p->target = i ? world->players[i - 1] : 0;
        for (int k = 0; k < 4; k++) p->scores[k] = i * 10 + k;
    }
    ((Boss*)world->players[1])->rage = 77;
    if (argc > 1 && !strcmp(argv[1], "wait")) {
        char name[64];
        sprintf_s(name, "Local\\hexed-ready-%lu", GetCurrentProcessId());
        CreateEventA(0, TRUE, FALSE, name);
    }
    marker();
    WaitForSingleObject(CreateThread(0, 0, hurting, 0, 0, 0), INFINITE);
    return 5;
}
