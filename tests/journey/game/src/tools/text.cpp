#include "../util/shared.h"
int text_length(const char* s);
int text_twice(const char* s) {
    return 2 * text_length(s); // @tools
}
