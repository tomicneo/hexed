#include "source_says.h"
static __declspec(noinline) int helper(int in_a) {
    int doubled = in_a * 2;
    LOOK(in_a, doubled);
    return doubled + 1;
}
int from_a(int n) { return helper(n) + helper(n + 1); }
