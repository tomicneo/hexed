#include "shared.h"
int text_length(const char* s) {
    int n = 0;
    while (s[n]) n++; // @util
    return n;
}
