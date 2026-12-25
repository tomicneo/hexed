// Prints what its variables hold on many lines: file|line|names|values.
#include "source_says.h"
#include <windows.h>
#include <malloc.h>
#include <string>
#include <vector>
#include <coroutine>
#include <map>
FILE *g_out;
__declspec(noinline) void look_(const char *file, int line, const char *names, std::initializer_list<Num> v) {
    fprintf(g_out, "%s|%d|%s|", file, line, names);
    for (auto &n : v) fprintf(g_out, "%c%lld,", n.tag, n.v);
    fprintf(g_out, "\n");
}
int from_a(int), from_b(int);
volatile int g_sink;
#define NI __declspec(noinline)

NI int one_line(int n, int k) {
    int s = 0;
    for (int i = 0; i < n; i++) s += i * k + (s ^ i);
    LOOK(n, k, s);
    for (int i = 0; i < 3; i++) { s -= i; g_sink = s; }
    int w = n; while (w > 1) { w = w % 2 ? w * 3 + 1 : w / 2; g_sink = w; }
    LOOK(w, s);
    return s;
}

NI int lambdas(int n) {
    int base = n * 7, total = 0;
    long long wide = 1LL << 40 | n;
    auto add = [base, wide, &total](int step) {
        int next = base + step;
        LOOK(step, next, base, wide, total);
        total += next;
        LOOK(total, next);
        return next * 2;
    };
    for (int j = 0; j < 3; j++) g_sink = add(j);
    LOOK(total, base, wide);
    return total;
}

template <class T, int N> struct Ring {
    T items[N];
    int head = 0;
    NI void push(T value) {
        int at = head % N;
        items[at] = value;
        head++;
        LOOK(value, at, this->head, this->items[0]);
    }
    T sum() const {
        T all{};
        for (int i = 0; i < N; i++) {
            all += items[i];
            g_sink = i;
        }
        LOOK(all, this->head);
        return all;
    }
};
template <class T> NI T largest(T one, T two) {
    T best = one > two ? one : two;
    LOOK(one, two, best);
    return best;
}

inline int deep3(int c, int d) {
    int mix = c * 31 + d;
    LOOK(c, d, mix);
    return mix ^ 5;
}
inline int deep2(int b, int more) {
    int got = deep3(b + 1, more);
    LOOK(b, more, got);
    return got + deep3(b + 2, more * 2);
}
__forceinline int deep1(int a) {
    int left = deep2(a * 2, a + 100);
    LOOK(a, left);
    return left;
}
NI int inlining(int n) {
    int x = deep1(n);
    LOOK(n, x);
    int y = deep1(x & 15) + x;
    LOOK(n, x, y);
    return y;
}

struct Oops { int code; double how; };
NI void thrower(int level, double how) {
    LOOK(level, how);
    if (level == 0) throw Oops{77, how * 2};
    thrower(level - 1, how + 1);
}
NI int exceptions(int n) {
    int before = n + 1000;
    int kept = 5;
    try {
        LOOK(before, n);
        kept = 6;
        thrower(3, 0.5);
        kept = 7;
    } catch (const Oops &e) {
        int inside = before + kept;
        LOOK(inside, before, kept, n);
        LOOK(e.code, e.how);
        g_sink = inside;
    }
    LOOK(before, kept, n);
    return before;
}
NI int structured(int n) {
    int state = n;
    int *volatile nothing = nullptr;
    __try {
        state = 20 + n;
        LOOK(state, n);
#ifdef __clang__
        RaiseException(0xE0000001, 0, 0, 0);
#else
        *nothing = 1;
#endif
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        LOOK(n);
        state += 1000;
    }
    __try {
        state++;
        LOOK(state, n);
    } __finally {
        g_sink = state;
        LOOK(state, n);
    }
    LOOK(state, n);
    return state;
}

NI int table(int which, int extra) {
    int r = extra;
    switch (which) {
    case 0: r += 3;
        LOOK(r, extra);
        break;
    case 1: r *= 5;
        LOOK(r, which);
        break;
    case 2: r -= 7;
        LOOK(r, which);
    case 3: r ^= 9;
        LOOK(r, extra);
        break;
    case 4: r = extra << 2;
        LOOK(r);
        break;
    case 5: r = g_sink + 1;
        LOOK(r);
        break;
    case 6: { int own = extra * extra;
        LOOK(own, r);
        r = own; break; }
    case 7: r = ~r;
        LOOK(r, which);
        break;
    default: r = -1;
        LOOK(r, which);
    }
    LOOK(which, r);
    return r;
}

struct Gen {
    struct promise_type {
        int now = 0;
        Gen get_return_object() { return {std::coroutine_handle<promise_type>::from_promise(*this)}; }
        std::suspend_always initial_suspend() { return {}; }
        std::suspend_always final_suspend() noexcept { return {}; }
        std::suspend_always yield_value(int v) { now = v; return {}; }
        void return_void() {}
        void unhandled_exception() {}
    };
    std::coroutine_handle<promise_type> h;
};
Gen counting(int from, int to) {
    int steps = 0;
    for (int i = from; i < to; i++) {
        steps += 2;
        LOOK(i, steps, from, to);
        co_yield i * 10;
        LOOK(i, steps);
    }
    LOOK(steps, from);
}
NI int coroutines(int n) {
    auto g = counting(n, n + 3);
    int all = 0;
    while (g.h.resume(), !g.h.done()) {
        all += g.h.promise().now;
        LOOK(all, n);
    }
    g.h.destroy();
    return all;
}

struct Small { short a, b; };
struct Big { int a[9]; double d; };
enum Color : unsigned char { Red = 3, Green = 200 };
enum class Mode { Off, On = 70000 };
NI double kinds(char c, unsigned char u, short s, bool yes, Color color, Mode mode, float f, double d, long long q, Small tiny, Big big, const char *text, int last) {
    float half = f / 2;
    unsigned long long huge = (unsigned long long)q * 3;
    Small copy = tiny;
    copy.a++;
    int &ref_last = last;
    ref_last += 2;
    LOOK(c, u, s, yes, color, mode, f, d, q, last);
    LOOK(half, huge, copy.a, tiny.b, big.a[3], big.d, text);
    auto [first, second] = tiny;
    LOOK(first, second, last);
    big.a[2] = last;
    double out = half * d + big.a[2];
    LOOK(out, big.a[2], big.a[8]);
    return out;
}
struct Shape {
    int id;
    virtual int area(int scale) { LOOK(scale, this->id); return id * scale; }
    virtual ~Shape() {}
};
struct Square : Shape {
    int side;
    int area(int scale) override {
        int base = Shape::area(scale);
        int mine = side * side * scale;
        LOOK(base, mine, scale, this->side, this->id);
        return mine + base;
    }
};
NI int room(int n) {
    char big[9000];
    memset(big, n, sizeof big);
    int *more = (int *)_alloca(n * 40);
    more[n] = n * 3;
    int got = more[n] + big[n * 100];
    g_sink = got;
    LOOK(n, got);
    std::string s(n, 'x');
    std::vector<int> v(s.size() + 3, 4);
    size_t many = v.size();
    LOOK(many, n, got);
    return got;
}
NI int shadows(int n) {
    int v = n;
    LOOK(v);
    {
        int v = n * 2;
        LOOK(v, n);
        for (int v = 0; v < 2; v++) {
            g_sink = v;
            LOOK(v);
        }
        LOOK(v);
    }
    LOOK(v);
    static int kept_static = 40;
    kept_static += n;
    LOOK(kept_static, v);
    return v;
}
NI int __stdcall wide_args(long long a, int b, long long c, float d, short e, long long f) {
    long long sum = a + b + c + e + f;
    LOOK(a, b, c, d, e, f);
    g_sink = (int)sum;
    LOOK(sum, b, d);
    return (int)(sum % 1000);
}
NI int directives(int n) {
    int a = n + 1;
#line 500 "made\\grammar.y"
    LOOK(a, n);
    int b = a * 2;
#line 10 "made\\other.y"
    LOOK(b, a);
#line 300 "made\\third.y"
    LOOK(b, n);
    return b;
}
NI void touch(double *d, long long *l) { *d += 1; *l += 2; }
struct Wide { int tag; double weight; long long id; };
NI double aligned(int n, double a) {
    double local = a * 2;
    long long big = n + 5000000000LL;
    touch(&local, &big);
    LOOK(n, local, big);
    Wide w{n, a, big};
    touch(&w.weight, &w.id);
    LOOK(w.tag, w.weight, w.id, local);
    return local + w.weight + n;
}
NI int loops_named_i(int n) {
    int all = 0;
    for (int i = 0; i < n; i++) {
        g_sink = i;
        LOOK(i, all);
        all += i;
    }
    for (int i = 100; i < 100 + n; i++) {
        g_sink = i;
        LOOK(i, all);
        all += i;
    }
    return all;
}
int main(int argc, char **argv) {
    g_out = fopen(argv[1], "w");
    int t = argc;
    t += one_line(9, 3);
    t += lambdas(4);
    Ring<int, 3> ring; Ring<double, 2> reals;
    for (int i = 0; i < 4; i++) { ring.push(i * 11); reals.push(i * 1.5); }
    t += ring.sum() + (int)reals.sum();
    t += largest(3, 9) + (int)largest(2.5, 1.5) + largest<short>(7, 5);
    t += inlining(6);
    t += exceptions(2);
    t += structured(3);
    for (int i = 0; i < 10; i++) t += table(i, i + 13);
    t += coroutines(5);
    Big big{}; for (int i = 0; i < 9; i++) big.a[i] = i * 100; big.d = 6.25;
    t += (int)kinds('c', 250, -300, true, Green, Mode::On, 3.5f, 7.25, -5000000000LL, Small{11, -12}, big, "hello", 90);
    Square sq; sq.id = 8; sq.side = 5; Shape *volatile shape = &sq;
    t += shape->area(3);
    t += room(12);
    t += shadows(21);
    t += wide_args(1LL << 35, 4, -9, 1.25f, -3, 1LL << 33);
    t += from_a(3) + from_b(3);
    t += directives(5);
    t += (int)aligned(3, 0.75) + loops_named_i(3);
    fclose(g_out);
    return 77;
}
