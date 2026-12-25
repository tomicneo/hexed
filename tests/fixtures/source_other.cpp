#include "source_shared.h"

// The marks of this file are looked for by the same test.
int other_shared(int n) {
    int r = from_header(n + 1); // @other_calls n=1
    r += once(r); // @other_once r=4
    return r; // @other_last r=9
}
