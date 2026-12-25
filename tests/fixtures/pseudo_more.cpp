// Code whose pseudocode once said something else than this source (tests/pseudo.rs, tests/ui_pseudo.rs).
#include <windows.h>
#include <math.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)

struct Player { int hp; int mp; };
struct Vec3 { float x, y, z; };
union Num { int i; float f; unsigned char b[4]; };
extern "C" __declspec(dllexport) Player team[5] = { { 10, 1 }, { 20, 2 }, { 30, 3 }, { 40, 4 }, { 999, 5 } };
extern "C" __declspec(dllexport) Num mixed = { 0x01020304 };
extern "C" __declspec(dllexport) volatile int sink = 0;
extern "C" __declspec(dllexport) int total = 0;

#pragma optimize("", off)
API int nibble(unsigned char b) { return b / 16; }
API int half(unsigned char b) { return b / 2; }
API int low(unsigned char b) { return b % 16; }
API int wide_nibble(unsigned char b) { return (unsigned short)b / 16; }
API int not_mod(unsigned short a) { return ~(a % 4); }
API int two_loops(Player* who) {
    int sum = 0;
    for (int i = 0; i < 4; i++) sum += who[i].hp;
    for (int i = 0; i < 4; i++) sum += who[i].hp * 2;
    return sum;
}
API int counted(int n) { total = n; total = n + 1; return n * 2 + 1; }
API int three(int first) {
    int one = counted(first);
    int two = counted(one);
    int last = counted(two);
    sink = last;
    return one + two * last;
}
API int six(int a, int b, int c, int d, int e, int f) { sink = f; return a - b + c - d + e * f; }
API int caught(int n) {
    try {
        if (n > 3) throw n;
        sink = n;
    } catch (int e) {
        return e + 100;
    }
    return n;
}
#pragma optimize("", on)

API void ask(int* to, int n) { *to = n * 3; }
// The place for `answer` is the room that x64 keeps for one of the arguments.
API int roomy(int first, int second, int third) { int answer; ask(&answer, first + second); return answer - third; }
API int twice() { int a = sink; int b = sink; return b - a; }
API float length2(Vec3 v) { return v.x * v.x + v.y * v.y + v.z * v.z; }
API int num(Num n) { return n.f > 1.5f ? n.i : n.b[2]; }
API int below() { return 1u < 1u - mixed.b[1]; }

struct Counter {
    int n;
    virtual int next(int by) { return n += by; }
    __declspec(noinline) int add(int by, int times) { n += by * times; return n; }
};
struct Body { Vec3 at; __declspec(noinline) Vec3 where(float by) { Vec3 r = { at.x * by, at.y, at.z }; return r; } };
static __declspec(noinline) int __fastcall hidden(int a, int b) { sink = b; return a * 5 - b; }
API int __fastcall fast(int a, int b, int c) { sink = a; return a - b * 2 + c * 3; }
API int __stdcall slow(int a, int b, int c) { sink = c; return a * b - c; }
API int use_fast(int n) { return fast(n, 7, 9) - hidden(n, 6); }
API int use_slow(int n) { return slow(n, 7, 9) + slow(4, n, 5); }
API int use_method(Counter* c, int n) { return c->add(n, 3) - 1; }
API int use_virtual(Counter* c, int n) { return c->next(n); }
API float use_body(Body* b) { return b->where(2).y; }

API long long mul64(long long a, long long b) { return a * b; }
API long long div64(long long a, long long b) { return a / b; }
API long long rem64(long long a, long long b) { return a % b; }
API unsigned long long udiv64(unsigned long long a, unsigned long long b) { return a / b; }
API unsigned long long urem64(unsigned long long a, unsigned long long b) { return a % b; }
API long long both64(long long a, long long b) { return a / b ^ a % b; }
API long long shl64(long long a, int by) { return a << by; }
API long long shr64(long long a, int by) { return a >> by; }
API unsigned long long ushr64(unsigned long long a, int by) { return a >> by; }
API long long whole(double a) { return (long long)(a * 2.0); }
API double fraction(long long a) { return (double)a * 0.5; }
API double root(double a) { return sqrt(a) + 1.0; }
API double wave(double a) { return sin(a) * 2.0; }

int main() {
    Counter c; c.n = 2;
    Body b = { { 1, 2, 3 } };
    int t = three(3) + two_loops(team) + twice() + six(1, 2, 3, 4, 5, 6) + caught(2);
    t += nibble(0x5C) + half(7) + low(0x3A) + wide_nibble(0x7F) + not_mod(7);
    t += roomy(1, 2, 3) + (int)length2(b.at) + num(mixed) + below();
    t += use_fast(t) + use_slow(t) + use_method(&c, t) + use_virtual(&c, 1) + (int)use_body(&b);
    t += (int)(mul64(t, 3) + div64(t, 3) + rem64(t, 3) + udiv64(t, 3) + urem64(t, 3) + both64(t, 3));
    t += (int)(shl64(t, 3) + shr64(t, 3) + ushr64(t, 3) + whole(2.5) + fraction(7) + root(4.0) + wave(1.0));
    return t & 0x7F;
}
