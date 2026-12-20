/* A controller using the public C ABI. Check exact stops at a private
 * write, the same EMIT instruction, an exhausted slice and a timer. */
#include "longkernel.h"
#define CHECK(x) do {if (!(x)) {static const char msg[]="FAIL " #x "\n"; \
    lk_write(msg,sizeof(msg)-1); lk_exit(1);}} while (0)
#define INFO(id,op) lk_branch_info(id,LK_BRANCH_##op,0,0)
#define RUN(id,n) lk_branch_run(id,LK_POLICY_FIXED,LK_EVENT_NONE,0,LK_ANY,n)
#define SET(id,s,t,p,o) lk_branch_ctl(id,LK_BRANCH_SET_LIMITS,s,t,p,o)
#define CTL(id,action) lk_branch_ctl(id,LK_BRANCH_##action,0,0,0,0)
static volatile lk_word value;
static _Noreturn void job(lk_word arg,lk_word tid){
    value=arg;
    lk_emit(value,tid);
    lk_emit(value+1,tid);
    lk_exit(value);
}
static _Noreturn void compute(lk_word arg,lk_word tid){
    (void)tid;
    lk_burn(arg);
    lk_exit(42);
}
static _Noreturn void loop(lk_word arg,lk_word tid){
    (void)arg; (void)tid;
    for(;;) lk_yield_now();
}
static void limited(lk_word id,lk_word expected){
    lk_reply_t state=INFO(id,STATUS);
    CHECK(!state.code && state.c==LK_BRANCH_LIMITED && (state.f&expected));
    CHECK(RUN(id,10).code==LK_ERR_STATE);
    CHECK(CTL(id,ADOPT).code==LK_ERR_STATE);
    CHECK(INFO(id,LAST).a==LK_STOP_QUOTA);
}
__attribute__((section(".text.entry"),noreturn))
void _start(void){
    CHECK(lk_info(1).c & LK_FEATURE_BRANCH);
    lk_word base=lk_memory().a;
    CHECK(lk_spawn(job,41,1,0,0).a==1);
    CHECK(lk_branch_create(0,0,1,0,0,0).code==LK_ERR_RANGE);
    CHECK(lk_branch_create(0,1,0,0,0,0).code==LK_ERR_RANGE);
    lk_word id=lk_branch_create(0,60,500000,0,0,0).a;
    CHECK(INFO(id,LAST).code==LK_ERR_NOENT);
    CHECK(RUN(id,20).a==LK_STOP_QUOTA);
    limited(id,LK_BRANCH_PAGES);
    CHECK(INFO(id,USAGE).c==0 && INFO(id,LIMITS).e==1);
    CHECK(SET(id,60,500000,12,0).c==LK_BRANCH_READY);
    CHECK(RUN(id,20).a==LK_STOP_QUOTA);
    limited(id,LK_BRANCH_OUTPUTS);
    lk_word pc=lk_branch_info(id,LK_BRANCH_REG,1,32).a;
    CHECK(lk_trace(INFO(id,HEAD).a,2).b==pc);
    CHECK(INFO(id,USAGE).c>=1 && INFO(id,USAGE).d==0);
    CHECK(SET(id,60,500000,12,1).c==LK_BRANCH_READY);
    CHECK(RUN(id,20).a==LK_STOP_QUOTA);
    limited(id,LK_BRANCH_OUTPUTS);
    CHECK(INFO(id,USAGE).d==1 && INFO(id,USAGE).f==1);
    CHECK(SET(id,60,500000,12,0).code==LK_ERR_RANGE);
    /* The child inherits the pending first message, with fresh credits. */
    lk_word child=lk_branch_create(id,40,500000,12,1,0).a;
    CHECK(INFO(child,USAGE).d==0 && INFO(child,USAGE).f==1);
    CHECK(RUN(child,20).a==LK_STOP_FINISHED);
    CHECK(INFO(child,USAGE).d==1 && INFO(child,USAGE).f==2);
    CHECK(CTL(id,DROP).code==0 && INFO(id,STATUS).code==LK_ERR_STALE);
    CHECK(CTL(child,ADOPT).a==child && lk_commit().a==2);
    lk_reply_t first=lk_take(), second=lk_take();
    CHECK(first.b==41 && second.b==42 && first.f+1==second.f);
    CHECK(lk_take().code==LK_ERR_NOENT && lk_reset().a==base);

    CHECK(lk_spawn(loop,0,1,0,0).a==1);
    id=lk_branch_create(0,3,500000,8,0,0).a;
    CHECK(RUN(id,1).a==LK_STOP_STEPS && INFO(id,USAGE).a==1);
    CHECK(RUN(id,50).a==LK_STOP_QUOTA && INFO(id,USAGE).a==3);
    limited(id,LK_BRANCH_STEPS);
    CHECK(SET(id,2,500000,8,0).code==LK_ERR_RANGE);
    CHECK(SET(id,5,500000,8,0).c==LK_BRANCH_READY);
    CHECK(RUN(id,50).e==2 && INFO(id,USAGE).a==5);
    CHECK(lk_reset().a==base);

    /* lk_burn counts complete 1 ms quanta, the budget uses microseconds. */
    CHECK(lk_spawn(compute,3,1,0,0).a==1);
    id=lk_branch_create(0,200,250,8,0,0).a;
    CHECK(RUN(id,200).a==LK_STOP_QUOTA);
    limited(id,LK_BRANCH_TIME);
    lk_word spent=INFO(id,USAGE).b;
    CHECK(spent>=250*INFO(0,STATS).d);
    CHECK(SET(id,500,1000000,8,0).c==LK_BRANCH_READY);
    CHECK(RUN(id,500).a==LK_STOP_FINISHED);
    CHECK(INFO(id,USAGE).b>spent && lk_branch_info(id,LK_BRANCH_TASK,1,0).c==42);
    CHECK(lk_reset().a==base);
    static const char ok[]="BUDGET C PASS | steps=5 ticks=limited pages=limited emits=41,42 child=independent\n";
    lk_write(ok,sizeof(ok)-1);
    lk_exit(0);
}
