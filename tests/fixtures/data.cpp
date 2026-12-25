// The program that tests/data.rs looks for values in. Built for x64 and x86 by the test itself.
#include <windows.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)

DATA volatile LONG sink = 0, go_on = 0;
API void marker(void) { InterlockedIncrement(&sink); }

// ---- objects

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
};

// Where the fields really are, for the test to compare with.
#define AT(f) (DWORD) offsetof(Player, f)
DATA const DWORD layout[] = {AT(id), AT(speed), AT(health), AT(armor), AT(level), AT(x), AT(target), AT(on_hit), AT(scores), sizeof(Player)};

API void hurt(Player* p, int by) {
    p->health -= by;
    if (p->health < 0) p->on_hit();
}
API float walk(Player* p, float seconds) {
    p->x += p->speed * seconds;
    return p->speed;
}
// Everything the other two do as well, some of it through a pointer kept in another register.
API int turn(Player* p, int by) {
    int sum = p->id + p->kind();
    hurt(p, by - p->armor);
    walk(p, 0.5f);
    for (int i = 0; i < p->level; i++) sum += p->scores[i & 3];
    if (p->target) sum += p->target->health;
    marker();
    return sum + p->health;
}

// Arrays whose elements have fields of their own.
struct Item { int id; float value; };
struct Big { int a, b, c, d, e; };
struct Bag {
    int count;
    Item items[8];
    short tags[6];
    int tail;
    Big bigs[4];
    int last;
};
DATA const DWORD bag[] = {(DWORD) offsetof(Bag, items), (DWORD) offsetof(Bag, tags), (DWORD) offsetof(Bag, tail), (DWORD) offsetof(Bag, bigs), (DWORD) offsetof(Bag, last), sizeof(Bag)};
API int item_ids(Bag* b, int n) { return b->items[n & 7].id + b->last; }
API float item_values(Bag* b, int n) { return b->items[n & 7].value + b->last; }
API int tagged(Bag* b, int n) { return b->tags[n % 6] + b->tail; }
API int big(Bag* b, int n) { return b->bigs[n & 3].c + b->count; }
// One that needs no number to be found.
API int second(Bag* b) { return b->items[1].id++; }

static const int PLAYERS = 2000;
DATA Player* players[PLAYERS] = {0};
DATA volatile LONG chosen = 1234;

static void people() {
    for (int i = 0; i < PLAYERS; i++) {
        Player* p = players[i] = i % 7 ? new Player : new Boss;
        p->id = i, p->speed = 1.5f, p->health = 100, p->armor = 2, p->level = 3, p->x = i, p->on_hit = marker;
        p->target = i ? players[i - 1] : 0;
        for (int k = 0; k < 4; k++) p->scores[k] = i * k;
    }
}

// ---- a value among 200 MB

static const size_t BYTES = 200u << 20, APART = 64;
enum { LESS, SAME, MORE };
static const int CHOSEN[] = {LESS, SAME, LESS, MORE}, PLAN = LESS + 3 * SAME + 9 * LESS + 27 * MORE;

static int moved(int v, int how, int round) { return how == SAME ? v : how == LESS ? v - 7 - round : v + 3 + round; }

// Every other value begins the same, and each does something else in at least one round.
static int narrowing() {
    unsigned char* room = (unsigned char*)VirtualAlloc(0, BYTES, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (!room) return 3;
    DWORD noise = 1;
    for (size_t i = 0; i < BYTES / 4; i++) ((DWORD*)room)[i] = noise = noise * 1664525 + 1013904223;
    for (size_t i = 0; i < BYTES / APART; i++) {
        if (i % 3 == 1) *(float*)(room + i * APART) = 100;
        else if (i % 3 == 2) *(double*)(room + i * APART) = 100;
        else *(int*)(room + i * APART) = 100;
    }
    marker();
    int power = 1;
    for (int round = 0; round < 4; round++, power *= 3) {
        for (size_t i = 0; i < BYTES / APART; i++) {
            // In base 3 the number says what it does, and PLAN stands for what the chosen one does.
            int plan = (int)(i % 81), how = plan / power % 3;
            if (plan == PLAN) how = MORE - how;
            void* at = room + i * APART;
            if (i % 3 == 1) *(float*)at = (float)moved((int)*(float*)at, how, round);
            else if (i % 3 == 2) *(double*)at = moved((int)*(double*)at, how, round);
            else *(int*)at = moved(*(int*)at, how, round);
        }
        for (int i = 0; i < PLAYERS; i++) {
            int how = i == chosen ? CHOSEN[round] : i / power % 3;
            if (i != chosen && i % 81 == PLAN) how = MORE - how;
            players[i]->health = moved(players[i]->health, how, round);
        }
        // Two that come close.
        players[chosen + 1]->health = players[chosen]->health + 1 + (round == 3) * -20;
        marker();
    }
    return 7;
}

// ---- blocks of heaps

struct Block {
    unsigned char* at;
    DWORD_PTR size;
    // 0 in use, 1 freed, 2 in a segment heap, 3 given to somebody else since it was freed.
    DWORD_PTR state;
};
DATA Block blocks[4000] = {0};
DATA volatile LONG count = 0;

static void note(void* at, size_t size, int state) {
    Block b = {(unsigned char*)at, size, (DWORD_PTR)state};
    blocks[count++] = b;
}

static int heaps() {
    HANDLE own = HeapCreate(0, 0, 0);
    // One whose first segment is larger than any that grows by itself.
    HANDLE all[] = {GetProcessHeap(), own, HeapCreate(0, 100 << 20, 0)};
    for (HANDLE h : all) {
        // Of every size, apart from each other, then many of one size, which get a place of their own.
        for (size_t n = 1; n < 400; n += 3) note(HeapAlloc(h, 0, n), n, 0);
        LONG many = count;
        for (int i = 0; i < 600; i++) note(HeapAlloc(h, 0, 72), 72, 0);
        for (LONG i = many + 1; i < count; i += 3) { HeapFree(h, 0, blocks[i].at); blocks[i].state = 1; }
        size_t large[] = {5000, 70000, 400000, 3 << 20};
        for (size_t n : large) note(HeapAlloc(h, 0, n), n, 0);
        // Freed between two that are not, so that it stays a block of its own.
        void* before = HeapAlloc(h, 0, 9000); void* freed = HeapAlloc(h, 0, 9000); void* after = HeapAlloc(h, 0, 9000);
        note(before, 9000, 0), note(freed, 9000, 1), note(after, 9000, 0);
        HeapFree(h, 0, freed);
    }
    // HeapCreate leaves this wish out. It has to be able to grow.
    auto create = (HANDLE(NTAPI*)(ULONG, void*, SIZE_T, SIZE_T, void*, void*))GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlCreateHeap");
    HANDLE segment = create(HEAP_CREATE_SEGMENT_HEAP | HEAP_GROWABLE, 0, 0, 0, 0, 0);
    if (segment) {
        // Windows may still give an ordinary one, as it does to programs with 32 bits.
        int state = *(DWORD*)((char*)segment + 2 * sizeof(void*)) == 0xDDEEDDEE ? 2 : 0;
        for (size_t n = 8; n < 300; n += 40) note(HeapAlloc(segment, 0, n), n, state);
    }
    for (HANDLE h : all) {
        PROCESS_HEAP_ENTRY e = {0};
        while (HeapWalk(h, &e)) {
            for (LONG i = 0; i < count && e.wFlags & PROCESS_HEAP_ENTRY_BUSY; i++) {
                if (blocks[i].state == 1 && blocks[i].at == e.lpData) blocks[i].state = 3;
            }
        }
    }
    marker();
    return 8;
}

extern "C" int main(int argc, char** argv) {
    people();
    const char* what = argc > 1 ? argv[1] : "";
    if (!strcmp(what, "narrow")) return narrowing();
    if (!strcmp(what, "heaps")) return heaps();
    if (!strcmp(what, "kin")) {
        for (int i = 0; i < PLAYERS; i += 50) { delete players[i]; players[i] = 0; }
        // The address of the table where there is no object: on the stack, in memory that nobody can
        // write to, as code is, and in a block that is free.
        void* table = *(void**)players[2];
        void* volatile copies[4] = {table, table, table, table};
        void** fixed = (void**)VirtualAlloc(0, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        fixed[2] = table;
        DWORD before;
        VirtualProtect(fixed, 4096, PAGE_READONLY, &before);
        void** freed = (void**)HeapAlloc(GetProcessHeap(), 0, 9000);
        void* after = HeapAlloc(GetProcessHeap(), 0, 9000);
        HeapFree(GetProcessHeap(), 0, freed);
        freed[500] = table;
        return (turn(players[2], 3) & 0 | 9) + (copies[argc & 3] == after);
    }
    if (!strcmp(what, "late")) {
        marker();
        int* room = (int*)VirtualAlloc(0, 16 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        for (int i = 0; i < 1000; i++) room[i * 1000] = 7654321;
        count = 1;
        while (!go_on) Sleep(5);
        return 9;
    }
    if (!strcmp(what, "bag")) {
        Bag b = {0};
        return item_ids(&b, argc) + (int)item_values(&b, argc) + tagged(&b, argc) + big(&b, argc) + second(&b);
    }
    if (!strcmp(what, "wait")) {
        // As it is without a debugger, which changes what a heap adds to its blocks.
        heaps();
        char name[64];
        sprintf_s(name, "Local\\hexed-ready-%lu", GetCurrentProcessId());
        CreateEventA(0, TRUE, FALSE, name);
        while (!go_on) Sleep(5);
        return 8;
    }
    return 1;
}
