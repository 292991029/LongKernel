/* A C controller and two tasks. The consumer requires initialisation.
 * GUARD alone retries from a clean checkpoint. COMMIT stays explicit. */
#include "longkernel.h"
#define CHECK(x) do { if (!(x)) { static const char msg[] = "FAIL " #x "\n"; \
    lk_write(msg,sizeof(msg)-1); lk_exit(1); } } while (0)

static _Noreturn void process(lk_word producer, lk_word tid) {
    volatile lk_word *slot = (volatile lk_word *)LK_SHARED;
    if (lk_lock(0).code) lk_exit(91);
    if (producer) {
        *slot = 42;
    } else {
        lk_word got = *slot;
        if (lk_emit(got,tid).code) lk_exit(92);
        /* A real user exception on the wrong order, after a reversible emit. */
        if (got != 42) __asm__ volatile ("unimp");
    }
    if (lk_unlock(0).code) lk_exit(93);
    lk_exit(42);
}

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    CHECK(lk_info(1).c & LK_FEATURE_GUARD);
    const lk_word base = lk_memory().a;
    CHECK(lk_spawn(process,0,8,0,0).a==1);
    CHECK(lk_spawn(process,1,1,0,0).a==2);
    const lk_word first[] = {LK_POLICY_FIXED};
    lk_reply_t outcome = lk_guard(first,1,64,0,LK_ANY,42);
    CHECK(!outcome.code && outcome.a==LK_GUARD_RECOVERED && outcome.d==LK_STOP_FAULT);
    CHECK(lk_attempt(1,0).b==1);
    CHECK(lk_trace(lk_attempt(1,1).c,2).c==2);
    CHECK(lk_attempt(outcome.b,0).a==LK_STOP_FINISHED);
    CHECK(lk_head().f==0 && lk_take().code==LK_ERR_NOENT);
    CHECK(lk_commit().a==1);
    lk_reply_t receipt = lk_take();
    CHECK(!receipt.code && receipt.a==1 && receipt.b==42 && receipt.f==1);
    CHECK(lk_take().code==LK_ERR_NOENT);
    CHECK(lk_reset().a==base);

    /* An explicit list can instead choose the initialisation order. */
    const lk_word prefix[]={2};
    const lk_word custom[]={lk_guard_plan(LK_POLICY_FIXED,prefix,1),LK_POLICY_RR};
    CHECK(lk_spawn(process,0,8,0,0).a==1);
    CHECK(lk_spawn(process,1,1,0,0).a==2);
    outcome = lk_guard(custom,2,64,0,LK_ANY,42);
    CHECK(outcome.a==LK_GUARD_CLEAN && outcome.b==1 && outcome.c==1);
    CHECK(lk_commit().a==1 && lk_take().b==42);
    CHECK(lk_reset().a==base);
    if (lk_info(1).c & LK_FEATURE_ADAPT) {
        /* No previous GUARD call should have filled the opt-in cache. */
        CHECK(lk_hint(LK_HINT_STATS,0,0,0).a==0);
        for (lk_word i=0; i<2; ++i) {
            CHECK(lk_spawn(process,0,8,0,0).a==1);
            CHECK(lk_spawn(process,1,1,0,0).a==2);
            outcome=lk_adapt(LK_POLICY_FIXED,7,64,0,LK_ANY,42);
            CHECK(!outcome.code);
            lk_reply_t last=lk_hint(LK_HINT_LAST,0,0,0);
            CHECK(!last.code && last.c==LK_POLICY_FIXED);
            if (i==0) {
                CHECK(outcome.a==LK_GUARD_RECOVERED && last.f==LK_STOP_FAULT);
                CHECK(!last.d && last.e==lk_attempt(outcome.b,1).a);
                lk_reply_t record=lk_hint(LK_HINT_READ,0,0,0);
                CHECK(record.c==last.e && record.a==last.a && record.b==last.b);
                CHECK(lk_hint(LK_HINT_CLEAR,0,0,0).a==1);
                CHECK(lk_hint(LK_HINT_PUT,record.a,record.b,record.c).a==1);
            } else {
                CHECK(outcome.a==LK_GUARD_CLEAN && outcome.c==1 && !last.f);
                CHECK(last.d==lk_attempt(1,1).a && lk_hint(LK_HINT_STATS,0,0,0).d==1);
            }
            CHECK(lk_commit().a==1 && lk_take().b==42);
            CHECK(lk_reset().a==base);
        }
        static const char learned[]="ADAPT C PASS | fault=learned import=ok next=clean\n";
        lk_write(learned,sizeof(learned)-1);
    }
    static const char ok[]="SALVAGE C PASS | fault=2 init=42 losing_emit=discarded clean=1\n";
    lk_write(ok,sizeof(ok)-1);
    lk_exit(0);
}
