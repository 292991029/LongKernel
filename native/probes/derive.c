/* Two syscalls in a standalone C program. Request just the consumer's
 * first receipt. The producer has to run again, the consumer does not. */
#include "longkernel.h"

#define CHECK(x) do { if (!(x)) { static const char msg[] = "FAIL " #x "\n"; \
    lk_write(msg, sizeof(msg) - 1); lk_exit(1); } } while (0)

static _Noreturn void worker(lk_word input, lk_word tid) {
    volatile unsigned char *p = (volatile unsigned char *) LK_SHARED;
    if (tid < 3) p[0] = (unsigned char)input;
    if (tid == 3) p[1] = p[0] / 2;
    if (tid == 4) {
        lk_emit(p[1] * 8 + 2, 4);
        lk_emit(66, 4);
    }
    if (tid == 5) lk_emit(99, 5);
    lk_exit(tid);
}

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    CHECK(lk_info(1).c & LK_FEATURE_DERIVE);
    lk_word base = lk_memory().a;
    for (lk_word i = 1; i <= 5; i++)
        CHECK(lk_spawn(worker, 9 + i, 1, 0, i != 1).a == i);
    CHECK(lk_finish(LK_POLICY_FIXED).a == LK_STOP_BLOCKED);
    lk_word src = lk_branch_create(0, 128, 1000000, 32, 16, 0).a;
    for (lk_word i = 3; i <= 5; i++)
        CHECK(!lk_branch_ctl(src, LK_BRANCH_START, i, 0, 0, 0).code);
    CHECK(lk_branch_run(src, LK_POLICY_FIXED, 0, 0, LK_ANY, 128).a == LK_STOP_BLOCKED);
    CHECK(!lk_start(2).code);
    CHECK(lk_finish(LK_POLICY_FIXED).a == LK_STOP_BLOCKED);
    lk_reply_t plan = lk_branch_derive(src, LK_DERIVE_PLAN | LK_DERIVE_EMIT, 4, 1, 0, 0);
    CHECK(!plan.code && plan.a == LK_DERIVE_PLANNED && plan.c == 12 && !plan.b);
    lk_reply_t build = lk_branch_derive(src, LK_DERIVE_EMIT, 4, 1, 64, 1000000);
    CHECK(!build.code && build.a == LK_DERIVE_BUILT && build.b && build.c == 12);
    lk_reply_t work = lk_derive_info(LK_DERIVE_WORK, 0);
    CHECK((work.a & 8) && work.b == 4 && (work.c & 16));
    CHECK(lk_derive_info(LK_DERIVE_TOTAL, 0).e == 1);
    CHECK(lk_task(4).a == LK_STATE_PARKED && lk_take().code == LK_ERR_NOENT);
    CHECK(!lk_branch_ctl(build.b, LK_BRANCH_ADOPT, 0, 0, 0, 0).code);
    CHECK(lk_task(4).a == LK_STATE_READY && lk_task(5).a == LK_STATE_PARKED);
    CHECK(lk_commit().a == 1 && lk_take().b == 42 && lk_take().code == LK_ERR_NOENT);
    CHECK(lk_reset().a == base);
    static const char done[] = "DERIVE C PASS | goal=4.1 recomputed=3 reused=4 omitted=5 receipt=42\n";
    lk_write(done, sizeof(done) - 1);
    lk_exit(0);
}
