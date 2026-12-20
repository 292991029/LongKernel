#include "longkernel.h"

static volatile lk_word initialized = 42;
static volatile lk_word zeroed[600];

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    lk_reply_t info = lk_info(LK_ABI_MAJOR);
    if (info.code || info.a != LK_ABI_MAJOR || !(info.c & LK_FEATURE_DISPATCH) || !info.d ||
        initialized != 42 || zeroed[599] || lk_info(45).code != LK_ERR_VERSION)
        lk_exit(1);
    zeroed[599] = 74;
    static const char line[] = "C ABI PASS | data+bss\n";
    lk_write(line, sizeof(line)-1);
    lk_exit(zeroed[599] == 74 ? 0 : 1);
}
