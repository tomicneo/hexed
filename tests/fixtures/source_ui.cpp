// Built by tests/ui_source.rs, optimised and not. An @ and a name mark a line that the test looks for.
#include <windows.h>

#define KEEP __declspec(noinline)
#define OUT extern "C" __declspec(dllexport) KEEP

struct Vec3 { float x, y, z; };

struct Item {
    int id;
    int count;
};

enum class State : int { Idle, Running, Hurt };

struct Player {
    char name[16];
    int health;
    int armor{50};
    State state = State::Running;
    Vec3 position;
    Item slots[4];
    unsigned alive : 1, team : 3;
    union {
        int raw;
        float scale;
    };
    Player* next = nullptr;
};

static volatile LONG sink = 0;
Player second = {"second", 40};
Player hero = {"hero", 100, 30, State::Running, {1.5f, 2.0f, -3.25f}, {{7, 1}, {8, 2}, {9, 3}, {10, 4}}, 1, 5, {0x3F800000}, &second};

OUT void touch(int v) { InterlockedAdd(&sink, v); } // @touch_all

static __forceinline int reduce(int damage, int armor) {
    int taken = damage - armor / 10; // @reduce_first
    return taken > 0 ? taken : 0; // @reduce_last
}

template <class T> KEEP T twice(T v) {
    T r = v + v; // @twice
    touch((int)r);
    return r;
}

OUT int hit(Player* player, int damage) {
    int taken = reduce(damage, player->armor); // @reduce
    player->health -= taken; // @lose
    if (player->health <= 0) { // @check
        player->state = State::Hurt;
        player->health = 0;
    }
    touch(player->health); // @look
    return taken; // @hit_last
}

OUT int play(int rounds) {
    int total = 0; // @play_first
    Vec3 place = {1.0f, 2.0f, 4.0f};
    for (int i = 0; i < rounds; i++) { // @loop
        total += hit(&hero, 5 + i); // @call
    }
    total += twice<short>((short)rounds) + twice<int>(rounds + 1); // @templates
    touch(total + (int)place.z); // @after
    return total; // @play_last
}

OUT int doors(int n) {
    if (n & 1) goto second;
    touch(n); second: touch(n + 1); // @doors
    return n;
}

int level = 77; // @level

OUT int shadow(int n) {
    int level = n * 2;
    touch(level); // @shadowed
    return level + 1;
}

OUT int global(int n) {
    return n + level; // @global
}

// Functions inside each other, more than have room beside each other.
template <int N> __forceinline int descend(int v) { return descend<N - 1>(v ^ N) + 1; }
template <> __forceinline int descend<0>(int v) { return InterlockedAdd(&sink, v); } // @deepest
OUT int deep(int n) { return descend<12>(n); }

// All that lies behind it is somewhere else in the memory of the program from then on.
OUT void* grow(int n) {
    return VirtualAlloc(nullptr, n << 16, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE); // @grow
}

OUT int remote(int n);
OUT int gone(int n);

int main() {
    int r = play(3);
    r += doors(2) + doors(3);
    r += remote(r);
    r += gone(r) + global(r) + shadow(r) + deep(r);
    r += grow(3) != nullptr;
    return r & 0x7F;
}

// What a PDB can say about where a file is.
#line 7 "\\\\nowhere.invalid\\share\\secret.cpp"
OUT int remote(int n) { touch(n); return n + 1; }

#line 7 "C:\\nowhere\\gone.cpp"
OUT int gone(int n) { touch(n); return n + 2; }
