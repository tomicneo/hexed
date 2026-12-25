// Containers of every kind. Behind each stands what hexed has to read out of it: see tests/holds.rs.
#include <array>
#include <list>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <tuple>
#include <unordered_map>
#include <unordered_set>
#include <vector>
#include <windows.h>

enum class Mood { Calm, Angry };

struct Player {
    std::string name;
    int health;
    std::vector<int> scores;
    Mood mood;
    std::optional<int> armor;
};

struct Link {
    int number;
    std::shared_ptr<Link> next;
};

struct Bits {
    unsigned low : 3;
    int high : 5;
    bool on;
};

template <class T> __declspec(noinline) void keep(T& value) {
    static void* volatile seen;
    seen = (void*)&value;
}

__declspec(noinline) int here(int n) {
    return n + (int)GetTickCount() * 0; // @here
}

int main() {
    int count = -5; //= -5
    unsigned char byte = 200; //= 200
    unsigned long long huge = 0xFFFFFFFFFFFFFFFF; //= 18446744073709551615
    double half = 0.5; //= 0.5
    bool yes = true; //= true
    char letter = 'x'; //= 'x'
    Mood mood = Mood::Angry; //= Angry
    int* nothing = nullptr; //= null
    int* leads = &count; //= -> -5
    const char* words = "plain words"; //= "plain words"
    const wchar_t* wide = L"wide \u00e9"; //= L"wide é"
    char letters[8] = "abc"; //= "abc"
    char32_t rune = U'\u00df'; //= 'ß'
    const char32_t* runes = U"runes \u00df"; //= "runes ß"
    int numbers[3] = {1, 2, 3}; //= 3 numbers | [0] 1 | [1] 2 | [2] 3
    Bits bits = {5, -3, true}; //= low 5, high -3, on true | low 5 | high -3 | on true
    std::string brief = "short"; //= "short"
    std::string longer = "a text that is too long to be kept inside of the string"; //= "a text that is too long to be kept inside of the string"
    std::string empty; //= ""
    std::wstring wstring = L"wide and also too long for it"; //= L"wide and also too long for it"
    std::string_view view = std::string_view(longer).substr(2, 4); //= "text"
    std::vector<int> three = {7, -8, 9}; //= 3 numbers | [0] 7 | [1] -8 | [2] 9
    std::vector<int> none; //= empty
    std::vector<bool> flags = {true, false, true}; //= 3 bits | [0] true | [1] false | [2] true
    std::vector<Player> players = {{"Ada", 90, {4, 5}, Mood::Calm, 7}, {"Bob", -1, {}, Mood::Angry, {}}}; //= 2 players | [0] "Ada", health 90, scores 2 numbers | [1] "Bob", health -1, scores empty
    Player hero = players[0]; //= "Ada", health 90, scores 2 numbers | name "Ada" | health 90 | scores 2 numbers | mood Calm | armor 7
    std::array<short, 2> pair_of = {3, 4}; //= 2 numbers | [0] 3 | [1] 4
    std::list<std::string> texts = {"one", "two"}; //= 2 strings | [0] "one" | [1] "two"
    std::map<std::string, int> kills = {{"Bob", 2}, {"Ada", 1}, {"Cy", 3}}; //= 3 pairs | "Ada" 1 | "Bob" 2 | "Cy" 3
    std::set<int> sorted = {5, 3, 9, 1}; //= 4 numbers | [0] 1 | [1] 3 | [2] 5 | [3] 9
    std::unordered_map<int, std::string> names = {{1, "one"}}; //= 1 pair | 1 "one"
    std::unordered_set<int> hashed = {42}; //= 1 number | [0] 42
    std::optional<int> some = 12; //= 12
    std::optional<Player> nobody; //= none
    std::pair<int, std::string> two = {1, "b"}; //= (1, "b") | first 1 | second "b"
    std::tuple<int, std::string, double> all = {1, "b", 2.5}; //= (1, "b", 2.5) | [0] 1 | [1] "b" | [2] 2.5
    std::unique_ptr<Player> owned = std::make_unique<Player>(players[1]); //= -> "Bob", health -1 | name "Bob" | health -1 | scores empty | mood Angry | armor none
    std::unique_ptr<int> gone; //= null
    std::shared_ptr<int> shared = std::make_shared<int>(77); //= -> 77
    std::weak_ptr<int> weak = shared; //= -> 77
    auto ring = std::make_shared<Link>(Link{1}); //= -> number 1, next *
    ring->next = std::make_shared<Link>(Link{2, ring});
    std::vector<int> torn = {1}; //= not valid
    std::map<int, int> freed = {{1, 1}, {2, 2}}; //= not valid
    // Whoever looks at a program that went wrong finds things like these.
    void* kept[3];
    memcpy(kept, &torn, sizeof(kept));
    ((void**)&torn)[1] = (void*)8;
    void* head = *(void**)&freed;
    *(void**)&freed = (void*)0x10;
    keep(count), keep(byte), keep(huge), keep(half), keep(yes), keep(letter), keep(mood), keep(nothing), keep(leads), keep(words), keep(wide), keep(letters), keep(rune), keep(runes), keep(numbers), keep(bits);
    keep(brief), keep(longer), keep(empty), keep(wstring), keep(view), keep(three), keep(none), keep(flags), keep(players), keep(hero), keep(pair_of), keep(texts), keep(kills), keep(sorted);
    keep(names), keep(hashed), keep(some), keep(nobody), keep(two), keep(all), keep(owned), keep(gone), keep(shared), keep(weak), keep(ring), keep(torn), keep(freed);
    int code = here(count); // @stop
    memcpy(&torn, kept, sizeof(kept));
    *(void**)&freed = head;
    ring->next->next.reset();
    keep(count), keep(byte), keep(huge), keep(half), keep(yes), keep(letter), keep(mood), keep(nothing), keep(leads), keep(words), keep(wide), keep(letters), keep(rune), keep(runes), keep(numbers), keep(bits);
    return code + 5; // @end
}
