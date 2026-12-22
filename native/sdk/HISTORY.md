# LongKernel SDK 1.15.0 · 执行历史对象

要释放一个分支的现场，又想保留其中的计算，可以先取得历史 ID，再删除分支。以后指定目标，内核以当时的主线为起点，读取历史中的执行证据，并把结果放进一个新分支。历史本身永远停在创建时的位置。

控制程序检查 `INFO(1).c & feature::HISTORY`，位值为 33554432。四个操作只向控制程序开放。Rust 名称在 `lk::history`，C 名称以 `LK_HISTORY_` 开头。完整例子在 SDK 包的 `examples/archive.rs` 和 `examples/archive.c`。

## 三类对象各自保留什么

| 对象 | 持有内容 | 可以做的事 | 结束条件 |
|---|---|---|---|
| 完整快照 | 一个可恢复的工作组现场 | 用 `RESTORE` 改变主线 | 删除、提交或重置 |
| [执行分支](BRANCH.md) | 可运行的工作组、页引用、待提交输出和预算 | 调度、续跑、比较、采纳、合并 | 删除、采纳、合并消耗、提交或重置 |
| 执行历史 | 一段有序的执行记录、必要的寄存器和内存变化、读写与调用证据 | 检查、按目标提取、用新输入重算 | `HISTORY_CTL(DROP)`、`RESET` 或本次启动结束 |

历史不占分支槽，也不单独持有任务页、共享页或块设备页。历史引用的记录位于内核固定容量的日志池。释放最后一个引用者才会回收对应记录。`MEMORY` 报告的是工作页使用量，历史的计量见 `HISTORY_INFO`。历史保留的是当前工作组内可重用的证据。跨启动的反例重放另见[重放协议](REPLAY.md)。

## 先估算，再创建

`HISTORY_CREATE(source,rows,bytes,uses,steps,flags)` 的操作号为 `0x4c43`。

- `source` 是有效分支 ID，或 0 表示主线。在要保留的操作发生**之前**，应先创建分支或保存完整快照，使内核开始跟踪。没有观察者时执行过的主线工作无法补录。内核保留来源当前仍可见的全部记录，可能包含与主线或快照共享的前缀。
- `flags=MEASURE` 时四项预算均传 0。返回 `a..f = 行数、逻辑字节、原始派发数、涉及任务掩码、历史中的输出条数、来源末轨迹号`。没有新 ID，也没有预留空间。来源继续运行后应重新估算。
- 正式创建用 `flags=0`，或 `SUSPEND` 表示先暂停。`rows` 和 `bytes` 分别是保留行数与逻辑字节上限，可以直接使用估算结果。`uses` 限制累计正式请求次数，`steps` 限制累计真实派发次数。两者都允许为 0。返回 `STATUS` 六个字段。
- 来源没有记录或分支处于 `branch::LIMITED` 时返回 `STATE`。只剩汇总、存在无法解释的变化或必需明细已失去时返回 `STALE`。预算不足返回 `RANGE`，全局余量不足返回 `FULL`。失败不会分配身份或驱逐旧历史。

主线、分支和快照的后续变化不会向现有历史追加内容。原分支仍能正常运行，后续工作需要另行捕获。历史 ID 的最高位为 1，低 63 位在本次启动内单调递增。槽位可以重复使用，已发出的编号不会重新发放。未知编号返回 `NOENT`，已经释放的历史编号返回 `STALE`。不要把历史编号传给 `BRANCH_*`。

## 查询和管理

`HISTORY_INFO(id,part,index)` 的操作号为 `0x4c44`。`LIST` 和 `ROW` 从 0 开始，其他查询的 `index` 传 0。超出范围返回 `NOENT`。任务掩码的最低位为任务 1。

| id | part | a | b | c | d | e | f |
|---|---|---|---|---|---|---|---|
| 0 | `STATS` | 存活数 | 槽数 | 被持有的不同记录行 | 行上限 | 已发编号总数 | 各对象逻辑字节之和 |
| 0 | `LIST` | 第 index 个存活对象的 ID | 状态 | 来源 ID | 来源末轨迹号 | 工作组任务数 | 涉及任务掩码 |
| 0 | `POOL` | 不同行 | 对应逻辑字节 | 访存项 | 原子旧值项 | 任务上下文 | 私有补丁块 |
| 0 | `CAP` | 全局行上限 | 0 | 访存项上限 | 原子旧值项上限 | 上下文上限 | 私有补丁上限 |
| 历史 ID | `STATUS` | ID | 状态 | 来源 ID | 来源末轨迹号 | 工作组任务数 | 涉及任务掩码 |
| 历史 ID | `LIMITS` | 行上限 | 字节上限 | 尝试上限 | 派发上限 | 0 | 0 |
| 历史 ID | `USAGE` | 行数 | 逻辑字节 | 正式请求数 | 真实派发数 | 成功构建数 | 构建累计时钟滴答 |
| 历史 ID | `COST` | 行数 | 逻辑字节 | 访存项 | 原子旧值项 | 任务上下文 | 私有补丁块 |
| 历史 ID | `ROW` | 执行任务 | 原事件 | 原轨迹号 | 涉及任务掩码 | 原派发数 | 原事件对象 |

`LIST` 按槽位枚举，删除后序号可能移动。`ROW` 按冻结时的执行顺序排列，在日志压缩后保持不变。任务非零、事件为 0 表示启动任务。任务为 0 表示仅用于记账或提交边界的记录。连续的部分计时器停顿和让出可以合成一行。原轨迹号只供追溯，环形轨迹回绕后仍可凭历史 ID 使用留下的记录。

`HISTORY_CTL(id,action,rows,bytes,uses,steps)` 的操作号为 `0x4c45`。除 `SET_LIMITS` 外四个预算字段都传 0。

| action | 效果 |
|---|---|
| `PAUSE` | 变为 `PAUSED`，可以检查或预览 |
| `RESUME` | 恢复到 `READY`，若次数已耗尽则为 `LIMITED` |
| `SET_LIMITS` | 设置四项绝对上限，任何一项低于已用量都返回 `RANGE`，保持原上限 |
| `DROP` | 释放这个对象，返回 `a=剩余历史数`。已有的结果分支仍可运行 |

重复暂停或重复恢复返回 `STATE`。前三项成功时返回 `STATUS`。调整预算保留全部已用量和暂停标志。暂停优先显示。次数耗尽的对象仍能预览，增加次数后可继续使用。派发额度用尽时仍允许完全复用。

## 用历史构建结果

`HISTORY_DERIVE(id,goal,key,detail,max_steps,budget_us)` 的操作号为 `0x4c46`。沿用[增量执行](DERIVE.md)中的目标、`PLAN`、拒绝原因和 `DERIVE_INFO` 表。可按任务退出、消息、固定值、共享字节、回复、扇区或全部新增工作提取。`REQUEST.a` 记录历史 ID。两个派生入口共用最近一份报告。

1. `goal | PLAN` 时两个预算必须为 0。内核只分析旧证据，不改主线，不消耗次数或派发。暂停或次数用尽仍可预览。
2. 正式调用需要 `READY`。参数或状态错误用 `code` 返回，不计费。经过参数检查的正式请求扣一次，包含 `EMPTY` 和 `REFUSED`。输入地址改变触发的多轮尝试只算一次，所有真实派发都累计。`COST.a` 给出单次上限和剩余派发额度中的较小值。`budget_us` 仍限制本次计算用时。
3. 先检查 `code`，再检查 `a`。只有 `a=derive::BUILT` 时 `b` 才是独立结果分支 ID。`d` 为复用行数，`e` 为真实派发数，`f` 为拒绝原因。`REFUSED` 时临时候选已回收。`DERIVE_INFO(WORK,0)` 可读复用、重做和跳过的任务。
4. 控制程序自行决定继续、删除、合并或采纳。只有显式 `COMMIT` 才会发布主线输出。成功提交会清理分支与快照，并保留历史。已共享的执行不会再次导入，已发布消息的任务在提交边界记录状态变更。与之冲突的旧延续会被拒绝。独立任务仍可复用。提交失败时保留原现场。

## 调用示例

把下面的完整示例保存到解压后的 SDK 目录，执行 `python build.py demo.rs -o demo.elf` 或 `python build.py demo.c -o demo.elf`。运行方式见 [SDK 入口](README.md)。两个程序都在提取前销毁来源，在采纳前释放历史。任务 2 的第一条消息为 42，第二条消息 99 留在被舍弃的后续执行里。

```rust
#![no_std]
#![no_main]

fn extract(src: usize) -> usize {
    use lk::{branch as b, derive as d, history as h};
    let q = lk::history_create(src, 0, 0, 0, 0, h::MEASURE);
    if q.code != 0 { return 0; }
    let hold = lk::history_create(src, q.a, q.b, 1, 128, 0);
    if hold.code != 0 { return 0; }
    let dropped = lk::branch_ctl(src, b::DROP, 0, 0, 0, 0);
    let result = if dropped.code == 0 {
        let r = lk::history_derive(hold.a, d::EMIT, 2, 1, 128, 1_000_000);
        if r.code == 0 && r.a == d::BUILT { r.b } else { 0 }
    } else { 0 };
    lk::history_ctl(hold.a, h::DROP, 0, 0, 0, 0);
    result
}

extern "C" fn worker(_: usize, tid: usize) -> ! {
    if tid == 2 {
        lk::emit(42, tid).result().unwrap();
        lk::emit(99, tid).result().unwrap();
    }
    lk::exit(0)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    assert_ne!(lk::info(1).c & lk::feature::HISTORY, 0);
    for _ in 0..2 { lk::spawn(worker, 0, 1, 0, false).result().unwrap(); }
    let s = lk::branch_create(0, 128, 1000000, 64, 8, 0).result().unwrap().a;
    assert_eq!(lk::branch_run(s, lk::policy::FIXED, 0, 0, lk::ANY, 128).a, lk::stop::FINISHED);
    let result = extract(s);
    assert_ne!(result, 0);
    lk::branch_ctl(result, lk::branch::ADOPT, 0, 0, 0, 0).result().unwrap();
    assert_eq!(lk::commit().result().unwrap().a, 1);
    assert_eq!(lk::take().result().unwrap().b, 42);
    lk::println!("HISTORY MANUAL RUST PASS");
    lk::exit(0)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { lk::exit(1) }
```

```c
#include "longkernel.h"
static lk_word extract(lk_word src) {
    lk_reply_t q = lk_history_create(src, 0, 0, 0, 0, LK_HISTORY_MEASURE);
    if (q.code) return 0;
    lk_reply_t hold = lk_history_create(src, q.a, q.b, 1, 128, 0);
    if (hold.code) return 0;
    lk_word result = 0;
    if (!lk_branch_ctl(src, LK_BRANCH_DROP, 0, 0, 0, 0).code) {
        lk_reply_t r = lk_history_derive(hold.a, LK_DERIVE_EMIT, 2, 1, 128, 1000000);
        if (!r.code && r.a == LK_DERIVE_BUILT) result = r.b;
    }
    lk_history_ctl(hold.a, LK_HISTORY_DROP, 0, 0, 0, 0);
    return result;
}
static _Noreturn void worker(lk_word arg, lk_word tid) {
    if (tid == 2 && (lk_emit(42 + arg, tid).code || lk_emit(99, tid).code)) lk_exit(1);
    lk_exit(0);
}
__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    if (!(lk_info(1).c & LK_FEATURE_HISTORY)) lk_exit(1);
    for (int i = 0; i < 2; ++i)
        if (lk_spawn(worker, 0, 1, 0, 0).code) lk_exit(1);
    lk_word s = lk_branch_create(0, 128, 1000000, 64, 8, 0).a;
    if (lk_branch_run(s, LK_POLICY_FIXED, 0, 0, LK_ANY, 128).a != LK_STOP_FINISHED) lk_exit(1);
    lk_word result = extract(s);
    if (!result || lk_branch_ctl(result, LK_BRANCH_ADOPT, 0, 0, 0, 0).code) lk_exit(1);
    if (lk_commit().a != 1 || lk_take().b != 42) lk_exit(1);
    static const char msg[] = "HISTORY MANUAL C PASS\n";
    lk_write(msg, sizeof(msg) - 1);
    lk_exit(0);
}
```

## 容量边界

- 8 个历史槽独立于 8 个分支槽。全局最多保留 512 行中的 192 行，还限制为 16384 项访存、2048 项原子旧值、512 份上下文、8192 个 64 字节补丁块。其余空间供活跃工作、摘要和候选使用。创建时检查所有上限。`CAP.b=0` 表示全局按各类资源管理。
- 每份历史按整行计费，包括行本身、访存与原子输入、任务上下文以及私有补丁及其索引。字节数由当前内核的数据结构决定，建议调用 `MEASURE`。两个对象共享同一行时，各自按完整逻辑大小记账。`POOL` 对相同行去重，两个不同行底层共享材料时仍分别计算，可能高估物理占用。
- 日志压力下，内核会先压缩未保留的行。创建正式候选时也可能触发压缩。保留历史保证能继续读取原记录。主线改变、其他证据不足、工作组变化、分支槽用尽或重算超预算时，构建仍可能被拒绝。
