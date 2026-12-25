// Included by both files of the fixture: its lines become code in more than one place.
#pragma once
void touch(int v);

static __forceinline int from_header(int n) {
    touch(n + 1000); // @header_first n=1|2
    return n * 2; // @header_last n=1|2
}

inline __declspec(noinline) int once(int n) {
    touch(n); // @once_first n=4
    return n + 1; // @once_last n=4
}
