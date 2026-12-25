#pragma once
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <unordered_map>
#include <vector>

enum class Mood { Calm, Angry };

struct Player {
    std::string name;
    int health = 100;
    std::vector<int> scores;
    Mood mood = Mood::Calm;
    std::optional<int> armor;
};

struct World {
    std::vector<Player> players;
    std::shared_ptr<Player> first;
    std::unique_ptr<Player> last;
    std::map<std::string, int> kills;
    std::unordered_map<int, std::string> names;

    void add(const Player& p);
    void tick(int n);
    void fail(int code);
};
