/* A standalone controller. The only long-lived handle is the history ID. */
#include "longkernel.h"

#define CHECK(x) do { if (!(x)) { static const char msg[] = "FAIL " #x "\n"; \
    lk_write(msg, sizeof(msg) - 1); lk_exit(1); } } while (0)

static _Noreturn void worker(lk_word arg, lk_word tid) {
    volatile unsigned char *p = (volatile unsigned char *)LK_SHARED;
    if (tid == 1) *p = (unsigned char)arg;
    if (tid == 2) lk_emit(*p + 1, 2);
    if (tid == 3) lk_emit(99, 3);
    lk_exit(tid);
}

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    CHECK(lk_info(1).c & LK_FEATURE_HISTORY);
    lk_word base = lk_memory().a;
    for (lk_word i = 1; i <= 3; ++i)
        CHECK(lk_spawn(worker, 41, 1, 0, 0).a == i);
    lk_word s = lk_branch_create(0, 128, 1000000, 64, 8, 0).a;
    CHECK(lk_branch_run(s, LK_POLICY_FIXED, 0, 0, LK_ANY, 128).a == LK_STOP_FINISHED);
    lk_reply_t q = lk_history_create(s, 0, 0, 0, 0, LK_HISTORY_MEASURE);
    CHECK(!q.code && q.e == 2);
    lk_reply_t record = lk_history_create(s, q.a, q.b, 1, 0, 0);
    lk_word id = record.a;
    CHECK(!record.code && (id & LK_HISTORY_ID_BIT));
    CHECK(!lk_branch_ctl(s, LK_BRANCH_DROP, 0, 0, 0, 0).code);
    CHECK(lk_branch_info(s, LK_BRANCH_STATUS, 0, 0).code == LK_ERR_STALE);
    CHECK(lk_history_ctl(id, LK_HISTORY_PAUSE, 0, 0, 0, 0).b == LK_HISTORY_PAUSED);
    lk_reply_t plan = lk_history_derive(id, LK_DERIVE_PLAN | LK_DERIVE_EMIT, 2, 1, 0, 0);
    CHECK(!plan.code && plan.a == LK_DERIVE_PLANNED && plan.c == 3);
    CHECK(lk_history_ctl(id, LK_HISTORY_RESUME, 0, 0, 0, 0).b == LK_HISTORY_READY);
    lk_reply_t r = lk_history_derive(id, LK_DERIVE_EMIT, 2, 1, 0, 1000000);
    CHECK(!r.code && r.a == LK_DERIVE_BUILT && r.c == 3 && !r.e);
    CHECK(lk_history_info(id, LK_HISTORY_USAGE, 0).e == 1);
    CHECK(lk_history_info(id, LK_HISTORY_STATUS, 0).b == LK_HISTORY_LIMITED);
    CHECK(!lk_history_ctl(id, LK_HISTORY_DROP, 0, 0, 0, 0).code);
    CHECK(lk_take().code == LK_ERR_NOENT);
    CHECK(!lk_branch_ctl(r.b, LK_BRANCH_ADOPT, 0, 0, 0, 0).code);
    CHECK(lk_commit().a == 1 && lk_take().b == 42 && lk_take().code == LK_ERR_NOENT);
    CHECK(lk_reset().a == base);
    static const char done[] = "ARCHIVE C PASS | source=gone goal=2.1 steps=0 omitted=3 receipt=42\n";
    lk_write(done, sizeof(done)-1);
    lk_exit(0);
}
