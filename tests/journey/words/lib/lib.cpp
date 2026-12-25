static int passes = 0;
struct Load { int kind; int size; };
extern "C" __declspec(dllexport) int lib_step(int x) {
    Load load = {x % 2, x * 3};
    passes++;
    return load.size + passes; // @lib
}
