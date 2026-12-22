# LongKernel SDK 1.15.0 · 按目标提取与增量执行

来源分支即将销毁时，先用 [HISTORY_CREATE](HISTORY.md) 独立保留执行历史。以后用 `HISTORY_DERIVE` 请求下文列出的目标，返回值和 `DERIVE_INFO` 相同。

控制程序拿到一个还活着的来源分支后，可以让内核基于**现在的主线**重建它的一项成果。控制程序指定目标和预算。内核根据来源中的实际访存、任务状态和系统调用选出所需的派发，逐段检查输入，必要时把原任务送回用户态运行。结果留在独立分支。

例如任务 3 读输入，任务 4 做整数除二，任务 5 做一段含 32 次让出的计算，任务 6 发消息。输入从 10 改为 11 时，前两步重做，任务 5 仍然读到 5，后续可以复用，消息仍为 42。输入改为 12 时，任务 5 读到 6，消息变为 50。若目标要求得到值 42，这次构建会被拒绝。

## 选择操作

| 想做的事 | 接口 |
|---|---|
| 将可兼容的已有结果放入主线 | [BRANCH_MERGE](MERGE.md)，可选 [PARTIAL](PARTIAL.md) 丢弃冲突和依赖它的后续工作 |
| 看一项成果在原执行里依赖了什么 | `BRANCH_DERIVE(source, goal \| PLAN, key, detail, 0, 0)`，再读 `DERIVE_INFO` |
| 在当前主线上重新求这项成果 | `BRANCH_DERIVE(source, goal, key, detail, max_steps, budget_us)` |
| 查看新分支、放弃、续跑或采纳 | [BRANCH_INFO、BRANCH_CTL、BRANCH_RUN](BRANCH.md) |
| 对外发布主线暂存的消息和已刷入的扇区 | `COMMIT`，消息用 `TAKE` 读取 |

两个新操作只供控制程序调用。先检查 `INFO(1).c & feature::DERIVE`。Rust 常量在 `lk::derive`，C 名称以 `LK_DERIVE_` 开头。任务掩码的第 0 位对应任务 1。`source` 是有效的非零分支 ID。内核只考虑来源相对主线新增的工作，已共享的历史不会再次导入。

## 目标与预算

| goal | key | detail | 终点 |
|---|---|---|---|
| `ALL=0` | 0 | 0 | 全部新增执行 |
| `EMIT=1` | 任务号 | 任务暂存区中从 1 起的序号，0 取最后一次 | 该次成功的消息调用，允许值更新 |
| `TASK=2` | 任务号 | 0 | 任务正常退出，允许退出值更新 |
| `MEMORY=3` | `SHARED` 区内绝对地址 | 正的字节长度 | 范围内每个字节的最后写入，范围不能越界 |
| `REPLY=4` | 客户任务号 | 服务任务号，0 不限定 | 最后一次成功回复该客户，停在回复之后 |
| `SECTOR=5` | 逻辑扇区号 | 0 | 最后改动该扇区的写入或刷新，保留相关队列语义 |
| `VALUE=6` | 消息值 | 标签或 `ANY` | 来源中最后一条匹配消息，重算后该位置仍须匹配 |

`PLAN=256` 是可叠加标志。预览只回答旧执行里的依赖，两个预算必须为 0。它不分配分支槽、不派发任务，也不保证正式构建成功。正式调用重新选取依赖。

正式构建允许 `max_steps=0..65535`，只计真正进入用户态的派发，包括抢占、失败和被撤销的尝试。0 表示只准复用。`budget_us=1..60000000`，从选取依赖开始共用一个期限，派发时也限制定时器。检查发生在内核操作的边界，最后一步与清理可能超出期限。复用仍要花内核时间、分配页并占用记录。

成功时获得从主线分出的新 ID。分支暂停，已结束等状态按[分支手册](BRANCH.md)优先报告。构建费用看 `COST`，以后续跑的初始预算为 `max(1,max_steps)` 步、`budget_us` 微秒、`MAX_PAGES` 页申请、`MAX_OUTPUTS` 条输出。可用 `SET_LIMITS` 调整，再 `RESUME`。采纳会替换主线，若主线已有新进度，可先预览合并或重新构建。

## 返回与查询

`BRANCH_DERIVE` 和 `DERIVE_INFO(SUMMARY,0)` 返回相同的六个字段。先查 `code`。无效参数、越界和过期 ID 等使用常规 ABI 错误，不顶掉上次报告。`code=0` 时仍须看状态。

- `PLANNED=1` 表示已选出来源里的依赖。
- `BUILT=2` 表示新分支已就绪。仅此状态有非零结果 ID。
- `REFUSED=3` 表示拒绝，原因在 `f`。没有可用的半成品。
- `EMPTY=4` 表示找不到相应的新增执行，未分配结果分支。

`DERIVE_INFO(part,index)` 中，行和修订从 0 编号。其余查询传 0。超过范围或无报告返回 `NOENT`。报告只保存最近一次有效请求，`DROP`、合并与 `COMMIT` 后仍可读，`RESET` 清空。报告中的旧 ID、轨迹号可能已过期。

| part | a | b | c | d | e | f |
|---|---|---|---|---|---|---|
| `SUMMARY=0` | 状态 | 结果 ID | 选中任务掩码 | 复用行数 | 累计真实派发 | 拒绝原因或 0 |
| `REQUEST=1` | 来源 ID | goal 含标志 | key | detail | 来源末轨迹 | 入口主线末轨迹 |
| `TOTAL=2` | 来源新增行 | 选中行 | 略过行 | 重做起始行数 | 本轮新增暂存消息 | 拒绝时的行游标或 `NO_PARENT` |
| `WORK=3` | 有复用的执行者 | 有重做的执行者 | 略过行涉及的任务 | 复用行原派发次数之和 | 已启动行数 | 被重做覆盖的行数 |
| `ROW=4` | 行状态 | 执行者 | 原事件 | 原轨迹号 | 本行涉及的任务 | 原派发次数 |
| `LINK=5` | 消费者行号或 `NO_PARENT` | 关系种类 | 资源 | 直接目标为 1 | 产生的末轨迹号 | 本行实际派发次数 |
| `DETAIL=6` | 本行原因 | 差异地址 | 旧字节 | 新字节 | 产生的末轨迹号 | 本行实际派发次数 |
| `COST=7` | 派发上限 | 微秒上限 | 累计真实派发 | 总耗时计时单位 | 累计页申请 | 本轮新增暂存消息 |
| `REPLANS=8` | 修订数 | 上限 8 | 初始任务掩码 | 最终任务掩码 | 已撤销轮次的累计派发 | 0 |
| `REVISION=9` | 原起始行 | 原结束行，含 | 旧任务掩码 | 新任务掩码 | 首个移除的读地址 | 首个新增的读地址 |

`WORK.a,b,c` 均为掩码。一个任务可能有多段，能同时出现在不同列。`TOTAL`、`WORK`、`ROW` 反映最后一轮。`COST` 包含撤销过的尝试，计时频率见 `INFO(1).d`。行状态依次是 `OMITTED=0`、`NEEDED=1`、`STARTED=2`、`REUSED=3`、`REDONE=4`、`COVERED=5`。`START` 在行中以事件 0 表示。连续的私有计算和让出可能合记为一行。重做时相邻抢占允许合并到同一动作，实际派发记在起始行，余行标为 `COVERED`。

沿 `LINK.a` 可从生产者走到目标，`merge::NO_PARENT=65535` 表示没有后继。`LINK.d` 区分目标和无关行。每行只展示一条去向，选取时检查所有输入。关系沿用 `merge::FLOW_*`，直接选中的事件用 `GOAL`，字节和扇区目标也可显示 `FLOW_MEMORY`、`FLOW_DISK`。地址为 0 表示无此差异。扇区差异用 `LBA × 512 + 字节偏移`，可为 0。

| 原因 | 含义 |
|---|---|
| `CHANGED=5`、`DISK=14` | 共享或扇区读值变化，`DETAIL` 给出首个不同字节 |
| `CONTINUATION=6`、`OBSERVED=7` | 此任务的前序状态已改变，或该段通过 `WHO` 观察运行环境 |
| `PROOF=16`、`PATH=17` | 缺少原子读改写的输入记录，或需要沿修订后的地址重跑 |
| `HISTORY=1`、`LINEAGE=2`、`STATE=3`、`COLLISION=4` | 记录不足、来源与主线不可对照、状态不允许或同一任务已有独立进度等冲突 |
| `STEPS=8`、`TIME=9`、`SPACE=10`、`OVERFLOW=15` | 派发、时间、存储容量或逻辑时间范围不足 |
| `DIVERGED=11`、`FAULT=12`、`MISSED=13` | 执行动作无法对齐、重做遇到异常、指定的消息值不再成立 |

前六种局部原因会触发真正执行，包括该次调用最终成功的情况。拒绝时主线、来源、活动分支数量和待提交的外部效果不变。轨迹、累计分配计数及单调分配的编号可以前进。

## 边界

1. 逆向扫描按具体执行顺序找各字节最后一个写者。只写覆盖可截断旧依赖，原子读改写先读后写，同段先写再读的字节使用本段新值。任务的寄存器与私有页前缀、等待与交接、优先级捐赠、消息、磁盘批次与队列容量观察也参加选取。保留一段执行就会保留它自带的效果，例如同一任务更早发出的消息。
2. 重建按照原相对次序在当前主线之后执行。写入可以覆盖主线同地址的新值。内核按原顺序逐字节验证读入，沿用可证明相同的寄存器和私有页计算。锁、回复、输出、块操作等仍在当前现场重新调用。`TRACE` 中的 `REUSE` 表示合成的记录，耗时沿用原段逻辑时间。共享读写掩码、竞态地址和对端按当前现场重算。陷入原因和访存指令 PC 留零。真实派发看 `COST.c`。
3. 任务一旦实际重做，其余片段也保守重做。其他任务若仍读到相同输入，且接收的状态没有改变，可以继续复用。受让出、计时页或抢占时机影响的程序，结果可能随本轮运行而不同。
4. 按目标提取时，如果新的外部共享读地址改变，内核撤销本轮、替换读集合，再从主线开始。最多修订 8 次。写入地址集合、动作种类、消息标签或同步对象等无法对齐时拒绝。`ALL` 已选全部执行，读地址改变不需要重新选取。
5. 记录和分支槽有界，详见[部分合并](PARTIAL.md)和[分支手册](BRANCH.md)。这里没有跨启动保存执行镜像，也不推断函数含义或求全局最小指令集。内核根据实际观察到的执行边界作判断。仅读取旧值的变化也可能触发重做，即使程序随后会把这个值丢掉。

## 两个可独立编译的控制程序

在解压后的 SDK 中，把下面代码分别保存为 `demo.rs` 和 `demo.c`。用 `python build.py demo.rs -o demo.elf` 或 `python build.py demo.c -o demo.elf` 构建。运行方式见[SDK 入口](README.md)。例子只提取第一条消息。零步预算仍可成功，采纳后才提交。

```rust
#![no_std]
#![no_main]
use lk::{self as k, branch as b, derive as d};

extern "C" fn worker(_: usize, _: usize) -> ! {
    k::emit(42, 1).result().unwrap();
    k::emit(99, 2).result().unwrap();
    k::exit(0)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    assert_ne!(k::info(1).c & k::feature::DERIVE, 0);
    let tid = k::spawn(worker, 0, 1, 0, true).result().unwrap().a;
    let src = k::branch_create(0, 32, 1000000, 32, 8, 0).result().unwrap().a;
    k::branch_ctl(src, b::START, tid, 0, 0, 0).result().unwrap();
    let run = k::branch_run(src, k::policy::FIXED, 0, 0, k::ANY, 32);
    assert_eq!(run.result().unwrap().a, k::stop::FINISHED);
    let r = k::branch_derive(src, d::EMIT, tid, 1, 0, 1000000).result().unwrap();
    assert_eq!((r.a, r.e), (d::BUILT, 0));
    assert_eq!(k::derive_info(d::TOTAL, 0).e, 1);
    assert_eq!(k::take().code, k::err::NOENT);
    k::branch_ctl(r.b, b::ADOPT, 0, 0, 0, 0).result().unwrap();
    assert_eq!(k::commit().result().unwrap().a, 1);
    assert_eq!(k::take().result().unwrap().b, 42);
    k::println!("DERIVE MANUAL RUST PASS");
    k::exit(0)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { k::exit(1) }
```

```c
#include "longkernel.h"
static _Noreturn void worker(lk_word arg, lk_word tid) {
    if (lk_emit(42 + arg, tid).code || lk_emit(99, 2).code) lk_exit(1);
    lk_exit(0);
}

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    if (!(lk_info(1).c & LK_FEATURE_DERIVE)) lk_exit(1);
    lk_word tid = lk_spawn(worker, 0, 1, 0, 1).a;
    lk_word src = lk_branch_create(0, 32, 1000000, 32, 8, 0).a;
    if (lk_branch_ctl(src, LK_BRANCH_START, tid, 0, 0, 0).code) lk_exit(1);
    lk_reply_t run = lk_branch_run(src, LK_POLICY_FIXED, 0, 0, LK_ANY, 32);
    if (run.code || run.a != LK_STOP_FINISHED) lk_exit(1);
    lk_reply_t r = lk_branch_derive(src, LK_DERIVE_EMIT, tid, 1, 0, 1000000);
    if (r.code || r.a != LK_DERIVE_BUILT || r.e) lk_exit(1);
    if (lk_derive_info(LK_DERIVE_TOTAL, 0).e != 1) lk_exit(1);
    if (lk_take().code != LK_ERR_NOENT) lk_exit(1);
    if (lk_branch_ctl(r.b, LK_BRANCH_ADOPT, 0, 0, 0, 0).code) lk_exit(1);
    if (lk_commit().a != 1 || lk_take().b != 42) lk_exit(1);
    static const char msg[] = "DERIVE MANUAL C PASS\n";
    lk_write(msg, sizeof(msg) - 1);
    lk_exit(0);
}
```

独立 SDK 的 `examples/` 还包含 `derive.rs`、`derive.c`、`extract.rs` 和 `reroute.rs`。它们覆盖变化的输入、跨页目标、续跑和两次切换依赖的场景。
