#pragma once
#include <cstdio>
#include <cstring>
#include <cstdint>
#include <initializer_list>
extern FILE *g_out;
struct Num { char tag; long long v;
    Num(double d) : tag('d') { memcpy(&v, &d, 8); }
    Num(float f) : tag('d') { double d = f; memcpy(&v, &d, 8); }
    template <class T> Num(T *p) : tag('p'), v((long long)(size_t)p) {}
    template <class T> Num(T n) : tag('i'), v((long long)n) {}
};
void look_(const char *file, int line, const char *names, std::initializer_list<Num> v);
#define LOOK(...) look_(__FILE__, __LINE__, #__VA_ARGS__, {__VA_ARGS__})
