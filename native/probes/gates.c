/* A single acyclic edge. The same reader may run first only when
 * the 32-bit cell is ready. No condition address goes into CONTEXT. */
#include "longkernel.h"
#define CHECK(x) do {if (!(x)) {static const char msg[]="FAIL " #x "\n"; \
    lk_write(msg,sizeof(msg)-1); lk_exit(1);}} while (0)
#define RULE(action,i) lk_rule(LK_RULE_##action,i,0,0,0,0)
#define COND(action,i) lk_condition(LK_CONDITION_##action,i,0,0,0,0)
#define CELL ((volatile uint32_t *)(LK_SHARED+60))

static _Noreturn void seed(lk_word initial,lk_word id){
    (void)id;
    lk_lock(0);
    *CELL=initial;
    lk_unlock(0);
    lk_exit(42);
}
static _Noreturn void writer(lk_word arg,lk_word id){
    (void)arg; (void)id;
    lk_lock(0);
    *CELL=42;
    lk_unlock(0);
    lk_exit(42);
}
static _Noreturn void reader(lk_word arg,lk_word id){
    (void)arg;
    lk_lock(0);
    lk_word x=*CELL;
    lk_emit(x,id);
    lk_unlock(0);
    lk_exit(x);
}
static void setup(lk_word value,int first){
    CHECK(!lk_reset().code);
    CHECK(lk_spawn(seed,value,1,0,0).a==1);
    CHECK(lk_finish(LK_POLICY_FIXED).a==LK_STOP_FINISHED);
    CHECK(lk_spawn(reader,0,first?9:1,0,0).a==2);
    CHECK(lk_spawn(writer,0,first?1:9,0,0).a==3);
}
static void run(lk_word value,int first,lk_word route,lk_word count){
    setup(value,first);
    lk_reply_t out=lk_context(LK_POLICY_FIXED,44,LK_CONDITION_MAX_STEPS,0,LK_ANY,42);
    CHECK(!out.code && out.c==count && out.b==count);
    lk_reply_t result=COND(LAST,0), item=COND(MATCH,1);
    CHECK(!result.code && result.a==route && item.d==value);
    lk_word optional=(value==42);
    CHECK(result.d==optional);
    CHECK((route==LK_CONDITION_HIT?item.a:item.b)==
        (optional?LK_CONDITION_OPTIONAL:LK_CONDITION_REQUIRED));
    lk_reply_t chosen=lk_graph_info(LK_GRAPH_TRIAL,out.b);
    if(route==LK_CONDITION_HIT){
        CHECK(chosen.a==LK_GRAPH_DIRECT);
        CHECK(chosen.d==(optional && first));
    }else{
        CHECK(chosen.a==LK_GRAPH_CONFIRM);
        CHECK(lk_graph_info(LK_GRAPH_LAST,0).a==LK_GRAPH_CLASSIFIED);
    }
    CHECK(lk_graph_info(LK_GRAPH_NODE,2).e==(optional?0:4));
    CHECK(lk_commit().a==1);
    CHECK(lk_take().b==42 && lk_take().code==LK_ERR_NOENT);
    CHECK(RULE(STATS,0).a==1);
}
__attribute__((section(".text.entry"),noreturn))
void _start(void){
    CHECK(lk_info(1).c & LK_FEATURE_CONTEXT);
    setup(0,1);
    CHECK(lk_infer(LK_POLICY_FIXED,44,60,0,LK_ANY,42).a==LK_GUARD_RECOVERED);
    CHECK(RULE(LAST,0).a==LK_RULE_LEARNED);
    CHECK(COND(LAST,0).code==LK_ERR_NOENT);
    run(0,0,LK_CONDITION_DISCOVER,4);
    run(42,0,LK_CONDITION_DISCOVER,3);
    run(42,1,LK_CONDITION_HIT,1);
    run(42,0,LK_CONDITION_HIT,1);
    run(0,1,LK_CONDITION_HIT,1);
    run(7,1,LK_CONDITION_DISCOVER,4);
    CHECK(COND(STATS,0).a==3);
    lk_reply_t field=COND(FIELD,0);
    CHECK(field.a==(lk_word)CELL && field.b==4 && field.c==7);
    CHECK(lk_condition(LK_CONDITION_FIELD,0,1,0,0,0).code==LK_ERR_NOENT);
    CHECK(lk_condition(LK_CONDITION_PUT,0,LK_CONDITION_OPTIONAL,1UL<<32,0,0).code==LK_ERR_ARG);
    /* Import a deliberately incorrect prediction. It must be rolled
     * back, retested and corrected, with one visible real receipt. */
    CHECK(lk_condition(LK_CONDITION_PUT,0,LK_CONDITION_OPTIONAL,0,0,0).a==3);
    run(0,1,LK_CONDITION_RETRY,5);
    run(0,1,LK_CONDITION_HIT,1);
    lk_reply_t stats=COND(STATS,0);
    CHECK(stats.a==3 && stats.c==8 && stats.d==4 && stats.e==1);
    CHECK(RULE(FORGET,0).a==0 && COND(STATS,0).a==0);
    static const char ok[]="GATES C PASS | cold=3 hits=4 retried=1 committed=8 stale=0\n";
    lk_write(ok,sizeof(ok)-1);
    lk_exit(0);
}
