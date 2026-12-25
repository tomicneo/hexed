static int counter = 200;
namespace two {
int limit = 22;
struct Gate {
    static int width;
    int f(int n) {
        return limit + width + n; // @two
    }
};
int Gate::width = 5;
int f(int n) {
    return Gate{}.f(n);
}
}
namespace {
int hidden = 31;
}
int in_b(int n) {
    counter += n;
    return counter + hidden; // @b
}
