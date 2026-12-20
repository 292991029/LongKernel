/* One code image, identical entry PC, two roles distinguished by argument.
 * A negative exit check, without any exception or RPC. */
#include "longkernel.h"
#define CHECK(x) do { if (!(x)) { static const char s[]="FAIL " #x "\n"; \
  lk_write(s,sizeof(s)-1); lk_exit(1); } } while(0)
#define RULE(n) lk_rule(LK_RULE_##n,0,0,0,0,0)

static _Noreturn void step(lk_word writer, lk_word id) {
    volatile int8_t *where = (volatile int8_t *)(LK_SHARED+4099);
    if (lk_lock(0).code) lk_exit(91);
    lk_word value = (lk_word)-7;
    if (writer) {
        *where = -7;
    } else {
        value = (lk_word)*where;
        lk_emit(value,id);
    }
    if (lk_unlock(0).code) lk_exit(92);
    lk_exit(value);
}

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    CHECK(lk_info(1).c & LK_FEATURE_INFER);
    lk_reply_t old = {0};
    for (lk_word pass=0;pass<3;pass++) {
        CHECK(!lk_reset().code);
        lk_word reader=pass ? 2 : 1;
        CHECK(lk_spawn(step,reader==2,pass?2:9,0,0).a==1);
        CHECK(lk_spawn(step,reader==1,pass?18:1,0,0).a==2);
        /* Explicit reader prefix must survive a detour through the writer. */
        lk_word plan=lk_guard_plan(LK_POLICY_FIXED,&reader,1);
        lk_reply_t out=lk_infer(plan,13,64,0,LK_ANY,(lk_word)-7);
        lk_reply_t last=RULE(LAST), sites=RULE(SITES), proof=RULE(EVIDENCE);
        CHECK(!out.code && !last.code && !sites.code && !proof.code);
        CHECK(sites.b==reader && sites.a==3-reader && sites.c==LK_SHARED+4099 && sites.d==1);
        CHECK(proof.b==249 && proof.d<proof.e);
        CHECK(!lk_attempt(out.b,0).code && lk_attempt(out.b,0).a==LK_STOP_FINISHED);
        if (pass==0) {
            CHECK(out.a==LK_GUARD_RECOVERED && out.d==LK_STOP_MISMATCH);
            CHECK(last.a==LK_RULE_LEARNED && last.e>out.b && proof.f>proof.e);
            CHECK(lk_attempt(last.e,2).a==LK_RULE_PROBE);
            CHECK(lk_attempt(last.e,0).a==LK_STOP_MISMATCH);
            old=RULE(READ);
            CHECK(!old.code && old.b!=old.c);
            CHECK(RULE(CLEAR).a==1);
            CHECK(lk_rule(LK_RULE_PUT,old.a,old.b,old.c,old.d,old.e).a==1);
        } else if (pass==1) {
            CHECK(out.a==LK_GUARD_CLEAN && out.c==1 && out.d==LK_STOP_FINISHED);
            CHECK(last.a==LK_RULE_HIT && last.d>=2 && !last.e);
            CHECK(lk_attempt(1,2).a==LK_RULE_CONSTRAINED);
            CHECK(RULE(READ).b==old.b && RULE(READ).c==old.c);
            /* Stale read PC. Even a clean finish is insufficient without
               a witnessed edge. Retry and learn the correct site. */
            CHECK(lk_rule(LK_RULE_PUT,old.a,old.b,old.c,old.d,old.e^2).a==1);
        } else {
            CHECK(out.a==LK_GUARD_RECOVERED && out.d==LK_STOP_UNAVAILABLE);
            CHECK(last.a==LK_RULE_LEARNED && last.b==2 && last.f==1);
            CHECK(RULE(STATS).e==1 && RULE(READ).e==old.e);
        }
        CHECK(lk_take().code==LK_ERR_NOENT);
        CHECK(lk_commit().a==1);
        lk_reply_t msg=lk_take();
        CHECK(!msg.code && msg.a==reader && msg.b==(lk_word)-7 && msg.f==pass+1);
        CHECK(lk_take().code==LK_ERR_NOENT);
    }
    CHECK(RULE(FORGET).a==0 && RULE(READ).code==LK_ERR_NOENT);
    static const char ok[]="INFER C PASS | signed-byte=ok prefix=ok stale-site=relearned\n";
    lk_write(ok,sizeof(ok)-1);
    lk_exit(0);
}
