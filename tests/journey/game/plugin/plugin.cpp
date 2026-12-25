#include "../src/util/shared.h"
extern "C" __declspec(dllexport) int run(int n) {
    int more = shared_step(n); // @plugin
    return more;
}
