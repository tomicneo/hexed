#include "game/player.h"
#include "util/shared.h"
#include <windows.h>
#include <cstdlib>

static World world; // @world

int sum(int a, int b) {
    int total = a + b; // @total
    return total;      // @back
}

int crash(int* where) {
    return *where + 1; // @fault
}

int main(int argc, char** argv) {
    std::string mode = argc > 1 ? argv[1] : "none"; // @first
    Player hero;
    hero.name = "Ada";
    hero.health = 90;
    world.add(hero);
    world.add(Player{"A name that is far too long to be kept inside of the string itself", 12, {4, 5, 6}});
    int count = 0;
    for (int i = 0; i < 20; i++) {
        count += shared_step(i); // @loop
        world.tick(i);
    }
    int both = sum(count, sum(1, 2)); // @nested
    world.first->health = both;       // @assigned
    if (mode == "throw") {
        world.fail(both); // @throws
    }
    if (mode == "crash") {
        return crash(nullptr); // @crashes
    }
    if (mode == "plugin") {
        HMODULE m = LoadLibraryA("plugin.dll"); // @load
        auto run = (int (*)(int))GetProcAddress(m, "run");
        both += run(both); // @enter
    }
    return both & 0x7F; // @last
}
