/* A C controller merges two private copies of the same static variable.
 * Between preview and apply a source moves. The kernel must check it again. */
#include "longkernel.h"
#define CHECK(x) do { if (!(x)) { static const char msg[] = "FAIL " #x "\n"; \
    lk_write(msg, sizeof(msg)-1); lk_exit(1); } } while (0)
#define STATUS(id) lk_branch_info(id, LK_BRANCH_STATUS, 0, 0)
#define INFO(part,i,j) lk_merge_info(LK_MERGE_##part, i, j)
#define STEP(id,task) lk_branch_run(id, LK_POLICY_ONCE, 0, task, LK_ANY, 128)
#define CTL(id,op) lk_branch_ctl(id, LK_BRANCH_##op, 0, 0, 0, 0)

static volatile lk_word value;

static _Noreturn void job(lk_word arg, lk_word tid) {
    value = arg;
    lk_emit(value, tid);
    lk_exit(value);
}

static lk_word fork_one(lk_word tid) {
    lk_reply_t r = lk_branch_create(0, 1024, 500000, 8, 8, 0);
    CHECK(r.code == 0);
    CHECK(STEP(r.a,tid).c == LK_EVENT_EMIT);
    return r.a;
}

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    CHECK(lk_info(1).c & LK_FEATURE_MERGE);
    lk_word base = lk_memory().a;
    CHECK(lk_spawn(job, 10, 1, 0, 0).a == 1);
    CHECK(lk_spawn(job, 32, 1, 0, 0).a == 2);
    lk_word limited = lk_branch_create(0, 128, 500000, 8, 0, 0).a;
    CHECK(STEP(limited,1).a == LK_STOP_QUOTA);
    CHECK(lk_branch_merge(limited,0,LK_MERGE_APPLY).e == LK_MERGE_STATE);
    CHECK(CTL(limited,DROP).code == 0);

    lk_word a = fork_one(1), b = fork_one(2);
    CHECK(CTL(b,PAUSE).c == LK_BRANCH_PAUSED);
    CHECK(lk_branch_merge(0,a,0).code == LK_ERR_ARG);
    CHECK(lk_branch_merge(a,a,0).code == LK_ERR_ARG);
    CHECK(lk_branch_merge(a,b,8).code == LK_ERR_ARG);
    CHECK(lk_branch_merge(a,b+1,0).code == LK_ERR_NOENT);
    lk_reply_t plan = lk_branch_merge(a,b,0);
    CHECK(!plan.code && plan.a == LK_MERGE_READY && plan.d == 2);
    CHECK(INFO(ORDER,0,0).a == a && !INFO(ORDER,0,0).f);
    CHECK(INFO(PAIR,0,1).a == 0);
    CHECK(INFO(SOURCE,2,0).code == LK_ERR_NOENT);
    CHECK(INFO(PAIR,0,0).code == LK_ERR_ARG);

    CHECK(STEP(a,2).c == LK_EVENT_EMIT);
    lk_reply_t conflict = lk_branch_merge(a,b,LK_MERGE_APPLY);
    CHECK(conflict.a == LK_MERGE_CONFLICT && conflict.e == LK_MERGE_TASK);
    CHECK(INFO(PAIR,0,1).d == 2 && INFO(SOURCE,1,0).e == 1);
    CHECK(!STATUS(a).code && !STATUS(b).code && !lk_head().a);
    CHECK(CTL(a,DROP).code == 0);
    lk_word c = fork_one(1);
    CHECK(lk_branch_merge(a,c,LK_MERGE_APPLY).code == LK_ERR_STALE);
    CHECK(INFO(SUMMARY,0,0).a == LK_MERGE_CONFLICT);
    lk_reply_t ok = lk_branch_merge(c,b,LK_MERGE_APPLY);
    CHECK(!ok.code && ok.a == LK_MERGE_APPLIED && ok.b == 3 && ok.c == 3);
    CHECK(INFO(ORDER,0,0).a == b && INFO(ORDER,1,0).a == c);
    CHECK(STATUS(b).code == LK_ERR_STALE && STATUS(c).code == LK_ERR_STALE);
    CHECK(lk_finish(LK_POLICY_FIXED).a == LK_STOP_FINISHED);
    CHECK(lk_task(1).c == 10 && lk_task(2).c == 32);
    CHECK(lk_take().code == LK_ERR_NOENT);
    CHECK(lk_commit().a == 2);
    lk_reply_t first = lk_take(), second = lk_take();
    CHECK(first.b == 32 && second.b == 10 && first.f+1 == second.f);
    CHECK(lk_reset().a == base && INFO(SUMMARY,0,0).code == LK_ERR_NOENT);
    /* An explicit list leaves a fourth valid branch untouched. */
    lk_word ids[4];
    for (lk_word i = 0; i < 4; ++i) {
        CHECK(lk_spawn(job, i+1, 1, 0, 0).a == i+1);
    }
    for (lk_word i = 0; i < 4; ++i) ids[i] = fork_one(i+1);
    lk_word requested[3] = {ids[3], ids[0], ids[1]};
    CHECK(lk_merge_set(requested, 0, 0).code == LK_ERR_RANGE);
    CHECK(lk_merge_set(requested, 9, 0).code == LK_ERR_RANGE);
    CHECK(lk_merge_set(NULL, 3, LK_MERGE_APPLY).code == LK_ERR_RANGE);
    CHECK(lk_merge_set(requested, 3, 0).c == 11);
    lk_reply_t set = lk_merge_set(requested, 3, LK_MERGE_APPLY);
    CHECK(set.a == LK_MERGE_APPLIED && set.b == 7 && set.c == 11 && set.d == 3);
    CHECK(INFO(SOURCE, 2, 0).a == ids[3]);
    CHECK(STATUS(ids[2]).a == ids[2]);
    CHECK(lk_commit().a == 3);
    CHECK(lk_take().b == 1 && lk_take().b == 2 && lk_take().b == 4);
    CHECK(lk_reset().a == base);
    static const char done[] = "MERGE C PASS | recheck=task2 budget=blocked private=10+32 receipts=32,10 list=3\n";
    lk_write(done,sizeof(done)-1);
    lk_exit(0);
}
