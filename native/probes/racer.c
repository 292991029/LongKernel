/* Standalone C11 target ELF for LongKernel's black-box model checker.
 * Uses only the public SDK header; unaware of the controller or scheduler. */
#include "longkernel.h"

__attribute__((section(".text.entry"), noreturn))
void _start(lk_word role, lk_word tid) {
    (void)tid;
    volatile lk_word *sh = (volatile lk_word *)LK_SHARED;
    if (role == 0) {
        if (lk_lock(0).code) lk_exit(100);
        lk_word v = sh[0] + 1;
        sh[0] = v;
        if (lk_unlock(0).code) lk_exit(101);
        lk_exit(v);
    }
    if (role == 1) {
        lk_yield_now();
        lk_word v = sh[0] + 10;
        sh[0] = v;
        lk_exit(v);
    }
    if (role == 2) {
        lk_burn(3);
        if (lk_lock(1).code) lk_exit(102);
        lk_word v = sh[512] + 1;
        sh[512] = v;
        if (lk_unlock(1).code) lk_exit(103);
        lk_exit(v);
    }
    if (role == 10 || role == 11) {
        lk_word first = role - 10;
        lk_word second = 1 - first;
        if (lk_lock(first).code) lk_exit(110);
        lk_yield_now();
        if (lk_lock(second).code) lk_exit(111);
        if (lk_unlock(second).code) lk_exit(112);
        if (lk_unlock(first).code) lk_exit(113);
        lk_exit(0);
    }
    if (role == 12) {
        if (lk_lock(2).code) lk_exit(120);
        lk_yield_now();
        if (lk_unlock(2).code) lk_exit(121);
        lk_exit(0);
    }
    lk_exit(200);
}
