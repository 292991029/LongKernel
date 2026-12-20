/* A controller in plain C. The kernel sees no C-specific structures. */
#include "longkernel.h"
#define CHECK(x) do { if (!(x)) { const char msg[] = "FAIL " #x "\n"; \
    lk_write(msg,sizeof(msg)-1); lk_exit(1); } } while (0)

static _Noreturn void task(lk_word value, lk_word id) {
    if (lk_lock(1).code) lk_exit(1);
    lk_yield_now();
    if (lk_unlock(1).code) lk_exit(2);
    if (lk_emit(value, id).code) lk_exit(3);
    lk_exit(value);
}

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    CHECK(lk_info(LK_ABI_MAJOR).a == LK_ABI_MAJOR);
    CHECK(lk_spawn(task,27,10,40,0).a == 1);
    CHECK(lk_spawn(task,95,1,80,0).a == 2);
    CHECK(lk_pick(2,0).c == LK_EVENT_LOCK);
    CHECK(lk_step(LK_POLICY_FIXED).c == LK_EVENT_WAIT);
    lk_reply_t m = lk_save();
    CHECK(m.code == 0);
    CHECK(lk_follow(1,8,0).a == LK_STOP_READY);
    CHECK(lk_trace(lk_head().a,1).c == lk_mask(1));
    CHECK(lk_task(1).a == LK_STATE_READY);
    CHECK(lk_restore(m.a,0).b == m.b);
    CHECK(lk_task(1).b == 2);
    CHECK(lk_finish(LK_POLICY_EDF).a == LK_STOP_FINISHED);
    CHECK(lk_take().code == LK_ERR_NOENT);
    CHECK(lk_commit().a == 2);
    CHECK(lk_take().b == 27);
    CHECK(lk_take().b == 95);
    CHECK(lk_restore(m.a,0).code == LK_ERR_STALE);
    static const char line[] = "CONTROL PASS | C spawn + wait + follow + restore + commit\n";
    lk_write(line, sizeof(line)-1);
    lk_exit(0);
}
