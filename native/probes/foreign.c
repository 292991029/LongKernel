/* A separately linked worker. Its entry point receives the spawn arguments. */
#include "longkernel.h"

static volatile lk_word bias = 7;
static volatile lk_word scratch[620];

__attribute__((section(".text.entry"),noreturn))
void _start(lk_word delta, lk_word tid) {
    if (bias != 7 || scratch[619] || lk_who().a != tid) lk_exit(201);
    lk_reply_t request = lk_recv();
    if (request.code) lk_exit(202);
    scratch[619] = request.b + delta + bias;
    bias = 0;
    if (lk_emit(scratch[619], tid).code) lk_exit(203);
    if (lk_reply(request.a, scratch[619], request.c).code) lk_exit(204);
    lk_exit(scratch[619]);
}
