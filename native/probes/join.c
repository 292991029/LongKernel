/* Two independently learned byte ranges feed one reader. All edges come
 * from INFER. Neither the controller nor the host specifies a graph. */
#include "longkernel.h"
#define CHECK(x) do {if (!(x)) { static const char s[]="FAIL " #x "\n"; \
  lk_write(s,sizeof(s)-1); lk_exit(1); }} while (0)
#define RULE(action,i) lk_rule(LK_RULE_##action,i,0,0,0,0)
#define GRAPH(action,i) lk_graph_info(LK_GRAPH_##action,i)
#define CELL ((volatile uint32_t *)(LK_SHARED+32))

static _Noreturn void init(lk_word role,lk_word id){
    (void)id;
    lk_lock(1);
    CELL[role]=21;
    lk_unlock(1);
    lk_exit(42);
}
static _Noreturn void worker(lk_word role,lk_word id){
    lk_word result=42;
    lk_lock(1);
    if(role<2) {
        CELL[role]=21;
    } else {
        result=CELL[0]+CELL[1];
        lk_emit(result,id);
    }
    lk_unlock(1);
    lk_exit(result);
}
static void learn(lk_word writer){
    CHECK(!lk_reset().code);
    CHECK(lk_spawn(init,1-writer,1,0,0).a==1);
    CHECK(lk_finish(LK_POLICY_FIXED).a==LK_STOP_FINISHED);
    CHECK(lk_spawn(worker,2,8,0,0).a==2);
    CHECK(lk_spawn(worker,writer,1,0,0).a==3);
    lk_reply_t out=lk_infer(LK_POLICY_FIXED,107,60,0,LK_ANY,42);
    CHECK(!out.code && out.a==LK_GUARD_RECOVERED && out.d==LK_STOP_MISMATCH);
    CHECK(RULE(LAST,0).a==LK_RULE_LEARNED);
}
__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    CHECK(lk_info(1).c & LK_FEATURE_GRAPH);
    CHECK(GRAPH(LAST,0).code==LK_ERR_NOENT);
    learn(0);
    learn(1);
    lk_reply_t a=RULE(READ,0), b=RULE(READ,1);
    CHECK(a.c==b.c && a.b!=b.b && a.d!=b.d && RULE(STATS,0).a==2);
    CHECK(RULE(CLEAR,0).a==2);
    CHECK(lk_rule(LK_RULE_MERGE,b.a,b.b,b.c,b.d,b.e).a==1);
    CHECK(lk_rule(LK_RULE_MERGE,a.a,a.b,a.c,a.d,a.e).a==2);
    for(lk_word round=0;round<4;round++){
        CHECK(!lk_reset().code);
        CHECK(lk_spawn(worker,round%2,2,200,0).a==1);
        CHECK(lk_spawn(worker,2,9,10,0).a==2);
        CHECK(lk_spawn(worker,1-round%2,1,300,0).a==3);
        lk_word reader=2;
        lk_word plan=lk_guard_plan(1+round,&reader,1);
        lk_reply_t out=lk_graph(plan,107,LK_GRAPH_MAX_STEPS,0,LK_ANY,42);
        CHECK(!out.code && out.a==LK_GUARD_CLEAN && out.b==1 && out.c==1);
        CHECK(GRAPH(LAST,0).a==LK_GRAPH_APPLIED && GRAPH(LAST,0).b==2);
        CHECK(GRAPH(NODE,2).a==5 && GRAPH(NODE,2).b==5);
        CHECK(GRAPH(NODE,1).d==2 && GRAPH(NODE,3).d==2);
        CHECK(GRAPH(TRIAL,1).c==3 && GRAPH(TRIAL,1).f>=4);
        CHECK(lk_attempt(1,2).a==LK_GRAPH_DIRECT);
        CHECK(GRAPH(EDGE,3).code==LK_ERR_NOENT && GRAPH(TRIAL,0).code==LK_ERR_NOENT);
        CHECK(lk_graph(plan,107,61,0,LK_ANY,42).code==LK_ERR_RANGE);
        CHECK(GRAPH(LAST,0).a==LK_GRAPH_APPLIED);
        CHECK(lk_commit().a==1);
        lk_reply_t msg=lk_take();
        CHECK(!msg.code && msg.a==2 && msg.b==42 && msg.c==2);
        CHECK(lk_take().code==LK_ERR_NOENT);
    }
    CHECK(!lk_reset().code && GRAPH(LAST,0).code==LK_ERR_NOENT);
    /* Existing PUT still replaces all prior entries for that reader. */
    CHECK(lk_rule(LK_RULE_PUT,b.a,b.b,b.c,b.d,b.e).a==1);
    static const char ok[]="JOIN C PASS | learned=2 parents=2 policies=4 prefix=kept\n";
    lk_write(ok,sizeof(ok)-1);
    lk_exit(0);
}
