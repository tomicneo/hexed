#include "source_says.h"

// A function that is called like one elsewhere, on other lines. With /ZI the two would share a base for
// __LINE__ too, so the line is written out.
static __declspec(noinline) int helper(int in_b) {
    int tripled = in_b * 3;
    look_(__FILE__, 7, "in_b, tripled", {in_b, tripled});
    return tripled + 1;
}
int from_b(int n) { return helper(n) + helper(n + 1); }
