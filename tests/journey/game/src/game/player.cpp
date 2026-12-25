#include "player.h"
#include <stdexcept>

void World::add(const Player& p) {
    players.push_back(p); // @push
    if (!first) {
        first = std::make_shared<Player>(p);
        last = std::make_unique<Player>(p);
    }
    kills[p.name] = p.health; // @kills
    names[(int)players.size()] = p.name;
}

void World::tick(int n) {
    for (auto& p : players) {
        p.health -= n % 2; // @hurt
        if (p.health < 50) {
            p.mood = Mood::Angry;
        }
    }
}

void World::fail(int code) {
    if (code > 1) {
        throw std::runtime_error("the world has ended"); // @throw
    }
}
