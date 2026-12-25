// Built by tests/source.rs, optimised and not, for x64 and x86. An @ and a name mark a line that the
// test looks for. What variables hold when that line begins stands behind the mark: `n=1|5` is 1 or
// 5, as the function is called twice.
#include <windows.h>
#include <intrin.h>
#include <stdlib.h>
#include "source_shared.h"

#define NEVER __declspec(noinline)

static volatile LONG sink = 0;
static volatile int one = 1;
NEVER void touch(int v) { InterlockedAdd(&sink, v); }

struct Point {
    int x;
    int y;
    long long far_away;
    char name[16];
};

struct Shape : Point {
    enum Kind { Dot, Line } kind;
    union {
        float radius;
        struct { short w, h; } box;
    };
    unsigned solid : 1, lines : 3;
    Shape* next = nullptr;
    int area() const { return box.w * box.h; }
    virtual ~Shape() {}
};

template <class T> NEVER T twice(T v) {
    T r = v + v; // @twice
    touch((int)r);
    return r;
}

static __forceinline int inner(int a) {
    int b = a * 3; // @inner_first
    touch(b); // @inner_second b=18|48
    return b + one; // @inner_third b=18|48 a=6|16
}

static __forceinline int outer(int a) {
    touch(a); // @outer_first
    int c = inner(a + 1); // @outer_calls a=5|15
    return c + a; // @outer_last c=19|49 a=5|15
}

NEVER int inlines(int n) {
    int total = 0; // @inlines_first
    total += outer(n); // @inlines_a n=5 total=0
    total += outer(n + 10); // @inlines_b total=24 n=5
    touch(total); // @inlines_touch total=88
    return total; // @inlines_last total=88
}

NEVER int loops(int n) {
    int sum = 0; // @loops_first n=10
    for (int i = 0; i < n; i++) { // @loops_for
        int square = i * i; // @loops_square
        touch(square); // @loops_touch
        sum += square; // @loops_sum
    }
    while (sum > 100) sum -= one; // @loops_one_line
    touch(sum); // @loops_after sum=100
    return sum; // @loops_last sum=100
}

NEVER int branches(int n) {
    int r;
    if (n > 3) { // @branches_if n=1|5
        r = n * 2; // @branches_yes
        touch(1); // @branches_yes_touch r=10
    } else {
        r = n - 1; // @branches_no
        touch(2); // @branches_no_touch r=0
    }
    switch (n & 3) { // @branches_switch r=0|10 n=1|5
    case 0: touch(10); break; // @branches_zero
    case 1: touch(11); break; // @branches_one
    case 2: touch(12); break; // @branches_two
    default: touch(13); break; // @branches_default
    }
    return r + one; // @branches_last r=0|10
}

NEVER long long variables(int first, double second, Point third, Point* fourth, int unused) {
    int local = first * 7; // @variables_first first=2 second=2.5 third.x=3 third.far_away=5 unused=9
    touch(local); // @variables_local local=14 first=2
    long long wide = (long long)local << 33; // @variables_wide local=14 second=2.5
    int many[4] = {local, 2, 3, one}; // @variables_many wide=120259084288 local=14
    touch(many[one & 3]); // @variables_after_many many[0]=14 many[2]=3 many[3]=1
    double ratio = second * one; // @variables_ratio second=2.5
    touch((int)ratio); // @variables_touch_ratio ratio=2.5
    {
        int block = third.x + fourth->y; // @variables_block third.x=3 third.y=4 ratio=2.5
        touch(block); // @variables_in_block block=7 many[1]=2
        wide += block; // @variables_block_last block=7
    }
    Point copy = third; // @variables_copy wide=120259084295 third.x=3
    copy.x += one; // @variables_copy_x copy.x=3 copy.y=4 copy.far_away=5
    touch(copy.x); // @variables_touch_copy copy.x=4
    touch(first); // @variables_touch_first first=2 copy.x=4
    return wide + many[3] + copy.x + (long long)ratio; // @variables_last wide=120259084295 many[3]=1 ratio=2.5 copy.x=4 unused=9 first=2
}

NEVER int across(int n) {
    int before = n + 100; // @across_first n=1
    touch(1); // @across_call before=101 n=1
    touch(before); // @across_before before=101
    int after = before ^ one; // @across_after before=101
    touch(after); // @across_last after=100
    return after; // @across_return after=100
}

NEVER int room(int n) {
    char* p = (char*)_alloca(n * 16 + 16); // @room_alloca n=3
    p[0] = (char)n; // @room_store n=3
    touch(p[0]); // @room_touch n=3
    return p[0] + n; // @room_last n=3
}

NEVER int catches(int n) {
    int kept = n * 5; // @catches_first n=1
    try {
        touch(kept); // @catches_try kept=5 n=1
        if (n > 0) throw n; // @catches_throw kept=5 n=1
    } catch (int e) {
        kept += e; // @catches_caught kept=5 e=1
        touch(kept); // @catches_touch kept=6 e=1
    }
    return kept; // @catches_last kept=6
}

// Small, but handed over by address because copying it takes code.
struct Owner {
    int held;
    int more;
    Owner(int n) : held(n), more(n + 1) {}
    Owner(const Owner& o) : held(o.held + 1), more(o.more) {}
    ~Owner() { touch(held); }
};

NEVER int owns(Owner mine, Point far_one, int n) {
    int r = mine.held + n; // @owns_first mine.held=8 far_one.y=4 n=1
    touch(r); // @owns_touch r=9
    return r + far_one.x; // @owns_last r=9 mine.more=8 far_one.y=4
}

NEVER int shared(int n) {
    int r = from_header(n); // @shared_calls n=1
    touch(r); // @shared_touch r=2
    return r;
}
int other_shared(int n);

int run() {
    Point p = {3, 4, 5, "point"};
    Shape s;
    s.box = {2, 3};
    long long r = 0;
    r += inlines(one + 4);
    r += loops(one + 9);
    r += branches(one) + branches(one + 4);
    r += (int)twice<short>((short)one) + twice<int>(one + 1) + (int)twice<double>(one * 2.5);
    r += variables(one + 1, 2.5, p, &p, 9);
    r += across(one);
    r += room(one + 2);
    r += catches(one);
    r += shared(one) + other_shared(one);
    r += s.area();
    Owner owner(one + 6);
    r += owns(owner, p, one);
    return (int)(r % 1000);
}

int main() { return run(); }
