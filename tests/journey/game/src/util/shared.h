#pragma once
inline __declspec(noinline) int shared_step(int n) {
    return n * 2 + 1; // @step
}
