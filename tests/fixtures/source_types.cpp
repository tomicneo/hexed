// Types as people write them, and some that share a name and a size with those of Windows.
#include <string>
#include <vector>
#include <map>
#include <functional>
#include <atomic>
#define FIELD(type, name) type name
namespace game {
struct Vec3 { float x, y, z; };

class Entity {
public:
    explicit Entity(int id) : id_{id}, health(100) {}
    virtual ~Entity() = default;
    int id() const { return id_; }
    static int count;
protected:
    int id_;
    int health = 100;
    int armor{50};
    float speed{1.5f}, turn{2.5f};
    Vec3 position{};
    std::string name = "none";
    std::vector<Vec3> path;
    std::map<int, Vec3> marks;
    std::function<void(int, Vec3)> on_hit;
    std::atomic<int> refs{0};
    FIELD(int, made_by_macro);
};
int Entity::count = 0;

class Player final : public Entity {
public:
    Player() : Entity(7) {}
    struct Slot {
        unsigned short item;
        unsigned char amount : 5, flags : 3;
        enum class Kind : unsigned char { Empty, Weapon } kind;
    };
    enum State { Idle, Running = 5 } state = Idle;
    Slot slots[6];
    union {
        struct { int gold, silver; };
        long long money;
    };
    union Any { int i; float f; } any;
    Player *next = nullptr, *previous{};
    int (*callback)(Player *who, int why) = nullptr;
    int grid[3][4];
    alignas(16) float matrix[16];
#if defined(NOT_THERE)
    int never;
#else
    int always;
#endif
    void hit(int by) { health -= by; if (health < 0) { state = Running; } }
};
template <class T, int N> struct Pool {
    T items[N];
    int used = 0;
    Pool<T, N> *more;
};
typedef struct {
    int width;
    int height;
} Size;
typedef struct tagNODE {
    struct tagNODE *left, *right;
    int key;
} NODE, *PNODE;
}
struct RECT { float x, y, w, h; };
struct POINT { float yaw; float pitch; };
struct LIST_ENTRY { void *owner; const char *title; };
struct SYSTEMTIME { short hp, mp, str_, dex, wis, luck, level, zone; };
// The same as in Windows, but not from there.
struct SIZE { long cx, cy; };
// The short name of another.
struct Slot { long long other; };
volatile int g_sink;
int main() {
    game::Player p; game::Pool<game::Vec3, 4> pool; game::Size size{1, 2}; game::NODE node{}; game::Player::Slot slot{};
    RECT r{1, 2, 3, 4}; POINT q{1, 2}; LIST_ENTRY l{}; SYSTEMTIME t{}; SIZE s{1, 2}; Slot o{3};
    p.hit(3); pool.used = 1;
    g_sink = p.id() + pool.used + size.width + node.key + slot.item + (int)r.x + (int)q.yaw + (l.owner != nullptr) + t.hp + (int)sizeof(p) + s.cx + (int)o.other;
    return 0;
}
