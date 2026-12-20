/* A standalone C controller using public ABI calls only. */
#include "longkernel.h"
#define CHECK(x) do { if (!(x)) { static const char msg[] = "FAIL " #x "\n"; \
    lk_write(msg,sizeof(msg)-1); lk_exit(1); } } while (0)

static _Noreturn void node(lk_word role, lk_word id) {
    volatile lk_word *sh = (volatile lk_word *)LK_SHARED;
    CHECK(lk_input(0).code == LK_ERR_NOSYS);
    if (role == 1) {
        CHECK(lk_call(2, 37, 0).b == 38);
    } else if (role == 2) {
        lk_reply_t in = lk_recv();
        CHECK(in.a == 1);
        sh[3] = in.b + 1;
        CHECK(!lk_reply(in.a, sh[3], 0).code);
    } else if (role == 3) {
        CHECK(sh[3] == 38);
    } else {
        sh[4] = 99;
    }
    lk_exit(id);
}

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    const lk_word features = LK_FEATURE_CAUSES | LK_FEATURE_SNAP_STATS | LK_FEATURE_BOOT_INPUT;
    CHECK((lk_info(1).c & features) == features);
    lk_reply_t input = lk_input(0);
    CHECK(!input.code && input.a <= LK_INPUT_MAX);
    CHECK(lk_input(input.a).b == 0 && lk_input(input.a+1).code == LK_ERR_RANGE);
    CHECK(lk_input(LK_ANY).code == LK_ERR_RANGE);
    if (input.a) {
        /* Optional protocol fixture. Each byte equals its offset modulo 256. */
        unsigned char buf[67];
        for (lk_word pos=0; pos<input.a;) {
            intptr_t n=lk_read_input(pos,buf,sizeof buf);
            CHECK(n > 0 && n <= (intptr_t)sizeof buf);
            for (intptr_t i=0;i<n;i++) CHECK(buf[i] == (unsigned char)(pos+i));
            pos += n;
        }
    }
    for (lk_word id=1;id<=4;id++) CHECK(lk_spawn(node,id,10-id,0,0).a == id);
    const lk_word m = lk_save().a;
    CHECK(lk_cause(m,1,0).a == 0);
    /* Even the worker's rejected INPUT is an observable call boundary. */
    const lk_reply_t denied=lk_advance(1,16);
    CHECK(denied.a == LK_STOP_EVENT && denied.c == LK_EVENT_OTHER);
    CHECK((intptr_t)lk_trace(lk_head().a,1).d == LK_ERR_NOSYS);
    const lk_reply_t first=lk_advance(1,16);
    CHECK(first.a == LK_STOP_EVENT && first.c == LK_EVENT_CALL);
    CHECK(lk_first_conflict(lk_head().a, first.e).a == 0);
    CHECK(lk_finish(LK_POLICY_FIXED).a == LK_STOP_FINISHED);
    for (lk_word id=1;id<=4;id++) CHECK(lk_task(id).c == id);
    const lk_reply_t a = lk_cause(m,1,2);
    const lk_reply_t b = lk_cause(m,2,3);
    CHECK((a.a & LK_REASON_RPC) && a.f && lk_trace(a.f,0).f == LK_EVENT_RECV);
    CHECK(b.a == LK_REASON_SHARED && b.c == LK_SHARED + 24 && b.f);
    CHECK(lk_cause(m,1,0).a == lk_mask(2));
    CHECK(lk_cause(m,1,3).a == 0 && lk_cause(m,3,2).a == 0);
    CHECK(lk_cause(m,0,1).code == LK_ERR_NOENT);
    CHECK(lk_cause(m,1,5).code == LK_ERR_NOENT);
    CHECK(lk_cause(m,1,4).a == 0);
    CHECK(lk_affected(m,1).a == 7);
    CHECK(lk_snap_stats(1).c == 2);
    CHECK(lk_restore(m,1).a == 7);
    CHECK(lk_cause(m,1,0).a == 0 && lk_cause(m,2,0).a == 0);
    CHECK(lk_task(4).c == 4 && lk_snap_stats(1).c == 1);
    CHECK(lk_finish(LK_POLICY_FIXED).a == LK_STOP_FINISHED);
    CHECK(lk_cause(m,2,3).c == LK_SHARED + 24);
    CHECK(!lk_reset().code && lk_input(0).a == input.a);
    CHECK(lk_cause(m,1,2).code == LK_ERR_STALE && !lk_snap_stats(0).a);
    static const char line[] = "CAUSE C PASS | 1->2 RPC 2->3 shared=0x401e0018 affected=7 unrelated=4\n";
    lk_write(line,sizeof(line)-1);
    lk_exit(0);
}
