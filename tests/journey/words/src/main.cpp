// What the words of a program mean where several things share a name, and numbers at the edges of their
// types: see tests/ui_values.rs.
extern "C" __declspec(dllimport) int lib_step(int x);
int in_a(int n);
int in_b(int n);
namespace one { int f(int n); }
namespace two { int f(int n); }
enum Result { Bad = -1, Good = 0, Better = 5 };
enum class Tiny : signed char { Low = -2, High = 3 };
enum Flags : unsigned { Read = 1, Write = 2, Exec = 4 };
struct Named { int id = 4; virtual int name() { return id; } };
struct Shape { int sides = 4; virtual int area() { return 0; } };
struct Square : Named, Shape { int edge = 6; int area() override { return edge * edge; } };

struct Bank {
    int balance = 10;
    int counter = 3;
    int put(int amount) {
        auto add = [this, amount](int extra) {
            int sum = balance + amount + extra; // @lambda
            return sum;
        };
        balance = add(1);
        return balance; // @method
    }
};

int by_ref(bool& done, int& left, int pass) {
    left -= 2;
    return left + done + pass; // @byref
}

int numbers(long hr, unsigned ff, signed char sc, Tiny low) {
    char neg = (char)-1;
    char letter = 'A';
    char32_t wide = U'\u00df';
    Result res = Bad;
    Result away = (Result)-7;
    Flags both = (Flags)5;
    Flags odd = (Flags)9;
    Square square;
    int (Square::*member)() = &Square::area;
    return hr + ff + sc + neg + letter + wide + res + away + both + odd + (int)low + (square.*member)(); // @numbers
}

int main() {
    int sum = 0;
    for (int k = 0; k < 4; k++) {
        sum += in_a(1) + in_b(k) + one::f(k) + two::f(k);
        sum += lib_step(k + 10);
    }
    Bank bank;
    sum += bank.put(5);
    int left = 6;
    for (int pass = 0; pass < 5; pass++) {
        bool done = pass == 3;
        sum += by_ref(done, left, pass);
    }
    sum += numbers((long)0x80004005, 0xFFFFFFFF, -56, Tiny::Low);
    return sum & 1; // @end
}
