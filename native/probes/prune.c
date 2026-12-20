/* The preview contains a reader. Move MAIN before APPLY, then inspect
 * the missing producer and the exact kept task via the C ABI alone. */
#include "longkernel.h"

#define CHECK(x) do { if (!(x)) { static const char msg[] = "FAIL " #x "\n"; \
    lk_write(msg, sizeof(msg) - 1); lk_exit(1); } } while (0)
#define INFO(part,i,j) lk_merge_info(LK_MERGE_##part, i, j)

static _Noreturn void job(lk_word arg, lk_word tid) {
    volatile unsigned char *p = (volatile unsigned char *) LK_SHARED;
    if (tid == 1) p[0] = 99;
    if (tid == 2) p[1] = p[0] + 1;
    if (tid == 3) arg = p[1] + 1;
    lk_emit(arg, tid);
    lk_exit(arg);
}

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    CHECK(lk_info(1).c & LK_FEATURE_PARTIAL_MERGE);
    CHECK(INFO(PARTIAL_LIMITS,0,0).f == LK_BRANCH_CAPACITY);
    lk_word base = lk_memory().a;
    for (lk_word i = 1; i <= 4; i++)
        CHECK(lk_spawn(job, i == 4 ? 42 : i, 1, 0, 1).a == i);
    lk_reply_t src = lk_branch_create(0, 512, 500000, 32, 16, 0);
    CHECK(!src.code);
    for (lk_word i = 2; i <= 4; i++)
        CHECK(!lk_branch_ctl(src.a, LK_BRANCH_START, i, 0, 0, 0).code);
    CHECK(lk_branch_run(src.a, LK_POLICY_FIXED, 0, 0, LK_ANY, 128).a == LK_STOP_BLOCKED);
    lk_word ids[] = {src.a};
    lk_reply_t plan = lk_merge_set(ids, 1, LK_MERGE_PARTIAL);
    CHECK(plan.a == LK_MERGE_READY && plan.c == 14 && plan.d == 3);
    CHECK(!INFO(TOTAL,0,0).c && !lk_head().a);
    CHECK(!lk_start(1).code);
    CHECK(lk_finish(LK_POLICY_FIXED).a == LK_STOP_BLOCKED);
    lk_reply_t result = lk_merge_set(ids, 1, LK_MERGE_PARTIAL | LK_MERGE_APPLY);
    CHECK(result.a == LK_MERGE_APPLIED && result.c == 8 && result.d == 1);
    CHECK(lk_branch_merge(src.a, 0, LK_MERGE_PARTIAL).code == LK_ERR_STALE);
    CHECK(lk_branch_merge(0, 0, LK_MERGE_PARTIAL | 8).code == LK_ERR_ARG);
    lk_reply_t cut = INFO(CUT,0,0);
    CHECK(cut.b == 8 && cut.c == 2 && (cut.d & 4));
    lk_word found = 0;
    for (lk_word i = 0; i < cut.a; i++) {
        lk_reply_t p = INFO(PIECE,0,i);
        if (p.c == LK_EVENT_EMIT && p.b == 3) {
            CHECK(p.a == LK_MERGE_DEPENDENT && (p.f & LK_MERGE_DOWNSTREAM));
            lk_reply_t cause = INFO(LINK,0,i);
            lk_word row = i;
            while (cause.b == LK_MERGE_FLOW_TASK) {
                CHECK(cause.a < row && cause.c == 3 && INFO(PIECE,0,cause.a).b == 3);
                row = cause.a;
                cause = INFO(LINK,0,row);
            }
            CHECK(cause.b == LK_MERGE_FLOW_MEMORY && cause.c == LK_SHARED + 1);
            CHECK(INFO(PIECE,0,cause.a).b == 2 && (cause.e & LK_MERGE_STALE_READ));
            CHECK(INFO(LINK,0,cause.a).d == cause.d);
            CHECK(INFO(PIECE,0,cause.d).b == 2);
            CHECK(INFO(DETAIL,0,cause.d).a == LK_SHARED);
            found++;
        }
    }
    CHECK(found == 1 && INFO(TOTAL,0,0).a == cut.f);
    CHECK(lk_take().code == LK_ERR_NOENT);
    CHECK(lk_commit().a == 2 && lk_take().b == 1 && lk_take().b == 42);
    CHECK(INFO(SUMMARY,0,0).a == LK_MERGE_APPLIED);
    CHECK(lk_reset().a == base && INFO(CUT,0,0).code == LK_ERR_NOENT);
    static const char done[] = "SLICE C PASS | preview=3 apply=1 root=2 dependent=3 survivor=42\n";
    lk_write(done, sizeof(done) - 1);
    lk_exit(0);
}
