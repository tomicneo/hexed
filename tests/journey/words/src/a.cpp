static int counter = 100;
namespace one {
int limit = 11;
int f(int n) {
    return limit + n; // @one
}
}
int in_a(int n) {
    counter += n;
    return counter; // @a
}
