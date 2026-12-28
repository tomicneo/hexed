// A program whose names and texts are longer than any place they are shown in (tests/ui_cut.rs).
#include <windows.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)

extern "C" __declspec(dllexport) volatile long sink = 0;

#pragma optimize("", off)
API int a_function_with_a_name_so_long_that_neither_a_menu_nor_a_list_shows_all_of_it_at_once(const char* text) {
    sink = text[0];
    return text[1];
}

API int tell(int n) {
    const char* words =
        "The first words of a text that is far too long for one line, "
        "so that it has to go on below, and on again, with one thing after the other, "
        "until everything that there is to say has been said and nothing is left out, "
        "which takes three hundred letters or a few more, and then come the last words";
    int all = n;
    all += words[0];
    sink = all;
    all += a_function_with_a_name_so_long_that_neither_a_menu_nor_a_list_shows_all_of_it_at_once(words);
    return all;
}

int main() { return tell(1) & 1; }
#pragma optimize("", on)
