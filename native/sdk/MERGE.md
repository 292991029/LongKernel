# LongKernel SDK 1.15.0 · 执行分支的因果合并

同一启动内，内核可以把多个[执行分支](BRANCH.md)的工作合并到当前主线。用 `INFO(1).c & feature::MERGE` 检查支持情况。

本页说明默认的整条分支合并。ABI 1.13 增加可选的 `PARTIAL=16`。它允许保留任务在冲突前的进度并追溯被舍弃的依赖。具体语义、`BEST` 的搜索范围及新增报告见[部分合并](PARTIAL.md)。

## 先看主线能得到什么

主线的任务 4 先暂存 99。一个父分支把 7 写进共享区，再分出两个子分支。任务 2、3 都读到 7，在同一个 64 位字的不同字节写入 10 和 32。销毁父分支后，把两条子分支一起合入主线。原来休眠的任务 5 能直接用这两个字节相加。提交后得到 **99、7、10、32、42**，公共的 7 只出现一次。

此例用到的全部指令都来自独立的用户态 ELF。控制程序在主核上发起同步调用。内核分析实际执行留下的证据，按计划接入已经完成的工作，保留各任务继续运行所需的状态。合并本身不重新派发任务，也不发布副作用。

### Rust

下例假定 `left` 和 `right` 是两个存活的分支 ID。`.result()` 检查系统调用是否成功，返回的 `a` 才是合并结论。

```rust
use lk::{self as k, merge as m};

fn merge_pair(left: usize, right: usize) -> bool {
    if k::info(1).c & k::feature::MERGE == 0 {
        return false;
    }
    let ids = [left, right];
    let plan = k::merge_set(&ids, 0).result().unwrap();
    if plan.a != m::READY {
        return false;
    }
    let done = k::merge_set(&ids, m::APPLY).result().unwrap();
    done.a == m::APPLIED
}
```

### C

控制程序可以直接要求内核在所有存活分支中挑出一组兼容结果。这里允许对读写依赖排序。调用返回后，`r.b` 告诉程序选中了哪些候选。

```c
#include "longkernel.h"

static lk_word merge_current(void) {
    if (!(lk_info(1).c & LK_FEATURE_MERGE)) return 0;
    lk_reply_t r = lk_branch_merge(0, 0,
        LK_MERGE_SERIAL | LK_MERGE_BEST | LK_MERGE_APPLY);
    return r.code == 0 && r.a == LK_MERGE_APPLIED ? r.b : 0;
}
```

两段代码都把 `COMMIT` 留给调用方。需要保留落选分支时，先检查、推进或复制它们。成功提交会释放**全部**旧分支和快照。

## 指定候选和策略

`BRANCH_MERGE(first,second,flags)` 占用 `0x4c3f`，仅控制程序可调用。Rust 使用 `lk::branch_merge`、`lk::merge_set`、`lk::merge`，C 使用 `lk_branch_merge`、`lk_merge_set`、`LK_MERGE_*`。`feature::MERGE=4194304`。数值常量以 [numbers.rs](src/numbers.rs) 和 [longkernel.h](include/longkernel.h) 为准。

| 传入参数 | 候选 |
|---|---|
| `(0,0,flags)` | 全部存活分支，最多 8 条 |
| `(id,0,flags)` | 只比较这一条与主线 |
| `(id1,id2,flags)` | 两条不同分支与主线 |
| Rust `merge_set(&ids,flags)` 或 C `lk_merge_set(ids,count,flags)` | 从 1 至 8 个 ID 中选择。封装自动加 `LIST=256`，原始调用的前两个参数变成 RV64 小端字数组地址和元素数 |

候选按 **分支 ID 升序** 排列，索引从 0 开始。候选掩码第 `i` 位代表排序后的第 `i` 项。任务掩码第 `tid−1` 位代表任务 `tid`。两种掩码不可混用。主线固定在所有候选之前，不占候选位。

| 策略位 | 含义 |
|---|---|
| `0` | 严格预览。要求全部候选通过。只更换最近一次报告 |
| `APPLY=1` | 以调用时的最新状态重新计算。通过后一次应用，消耗选中的分支 ID。预览不会冻结输入 |
| `SERIAL=2` | 允许先读旧版本、再写新版本。按依赖拓扑排序，多个可选项取较小 ID。旧读不能插到已执行的主线写入之前 |
| `BEST=4` | 允许跳过不兼容的候选。最多比较 255 个非空子集，依次优先覆盖更多不同任务、带来更多新增消息、纳入更多来源。仍相同取数值较小的候选掩码 |

三项策略位可以按位或。`BEST` 以完整分支为单位，保留落选的分支和预算。它在内核可证明兼容的组合中取优，不拆分一个任务的执行片段。若想对预览选中的精确名单做全选，可从 `ORDER` 取回 ID，去掉 `BEST` 后用 `merge_set` 提交。即使名单相同，内容也会重新检查。

## 看懂结果

合并和 `MERGE_INFO(SUMMARY,0,0)` 返回相同的六个数据字。`code=0` 表示内核完成了判断。

| 数据字 | 含义 |
|---|---|
| `a` | `READY=1` 可应用的预览，`APPLIED=2` 已应用，`CONFLICT=3` 无可用方案，`EMPTY=4` 没有候选或只有已经纳入的工作 |
| `b` | 选中候选掩码 |
| `c` | 合计新增或改变的任务掩码，共同祖先去重 |
| `d` | 新增待提交消息数 |
| `e` | 本次检查遇到的阻碍位合集。`BEST` 成功时也可能非零，例如丢弃一条导致环的分支 |
| `f` | 返回时的主线头序号 |

无效参数走 `code` 错误通道。未知标志、重复 ID、双参数模式中的 `(0,id)` 返回 `ARG`。名单长度越界或数组不可读返回 `RANGE`。未签发 ID 或名单中的 0 返回 `NOENT`，已释放 ID 返回 `STALE`。调用错误保留上一次报告。没有报告时查询返回 `NOENT`。报告按值保存，分支消耗后仍可查，下一次成功完成判断时覆盖，`RESET` 清除。

### 查询证据

`MERGE_INFO(part,index,other)` 占用 `0x4c40`。下表从左至右列出 `a..f`。`i`、`j` 是候选索引。仅 `PAIR` 和 `EVIDENCE` 接受 `MAIN=8` 代表本次判断前的主线。相同的两端返回 `ARG`，索引越界返回 `NOENT`。

| `part` 和参数 | `a` | `b` | `c` | `d` | `e` | `f` |
|---|---|---|---|---|---|---|
| `SUMMARY=0` | 状态 | 选中掩码 | 任务掩码 | 新增消息 | 阻碍位 | 当前报告的主线头 |
| `PLAN=1` | 候选数 | 标志 | 原主线头 | 选中数 | 新增 ticks | 未选中数 |
| `SOURCE=2,i` | 分支 ID | 原分支头 | 相对主线的任务掩码 | 自身或主线阻碍 | 不兼容候选掩码 | 应排在它之前的候选掩码 |
| `PAIR=3,i,j` | 两端的阻碍 | 方向位 | 首个涉及的共享地址 | 涉及任务掩码 | 涉及锁掩码 | 涉及扇区掩码 |
| `EVIDENCE=4,i,j` | 双写首地址 | i 读 j 写首地址 | i 写 j 读首地址 | 双写扇区 | i 读 j 写扇区 | i 写 j 读扇区 |
| `ORDER=5,i` | 第 i 步的 ID | 候选索引 | 本步新增任务掩码 | 本步新增消息 | 本步新增 ticks | 应用事件序号，预览为 0 |
| `EFFECTS=6,i` | 读过的字节数 | 写过的字节数 | 锁掩码 | 交互任务掩码 | 读取扇区 | 写入扇区 |

`PAIR(i,j).b` 中 `BEFORE=1` 表示 i 应在 j 之前，`AFTER=2` 表示相反。方向也可能来自消息顺序。地址为 0 表示没有相应证据。`EFFECTS` 按主线尚未包含的工作统计不同字节。`ORDER` 还扣除前面步骤已经引入的工作，单步可为零。单看一对可能全部通过，合在一起仍可能成环或使整个工作组无法前进。以 `SUMMARY.a` 为准。

### 为什么会拒绝

| 阻碍位 | 判断依据 |
|---|---|
| `STATE=1` | 来源处于 `FAULT`、`DEADLOCK`、`LIMITED`，或主线故障、死锁。暂停本身不构成冲突 |
| `LINEAGE=2` | 已知的共同历史不够，或任务布局、消息前缀不匹配 |
| `TASK=4` | 两侧各自改变了同一个任务，包含被唤醒或收到请求的任务 |
| `IPC=8` | RPC 端点、等锁对象与另一侧的交互或任务状态重叠 |
| `LOCK=16` | 双方都碰过同一把锁，即使最终都释放了它 |
| `WRITE_WRITE=32` | 写入同一共享字节，包括写相同值或先改写再写回原值 |
| `READ_WRITE=64` | 严格模式下有共享内存读写依赖 |
| `DISK_WRITE=128`、`DISK_READ=256` | 写入同一扇区，或严格模式下有扇区读写依赖 |
| `QUEUE=512` | 双方改变了同一待写队列，且有未清空或继承的请求，或无法保留 `BLK_WRITE` 观察到的 `FULL`。对同一满队列的两次只读观察可以合并，各自从空队列开始并完成刷写的独立批次也可以合并 |
| `OBSERVED=1024` | 工作任务用 `WHO` 观察了工作组时间或轨迹头，另一侧又改变了任务 |
| `CYCLE=2048` | 没有满足全部先后约束的顺序 |
| `STALE_READ=4096` | 读旧版本的工作要排到主线已经包含的写入之前 |
| `NO_WORK=8192` | 没有主线尚未纳入的任务变化 |
| `OVERFLOW=16384` | 计时、序号等加法会溢出 |
| `DEADLOCK=32768` | 按方案合成的工作组落入内核的死锁状态 |
| `OUTPUT_ORDER=65536` | 无法保持共同消息的顺序，或必须把新消息插到既有消息之前 |
| `RANK=131072` | 另一侧改变了会影响 PI 或 EDF 锁交接的竞争者或间接捐赠者 |

例如任务 1 写 x，任务 2 读旧 x 后写 y，任务 3 读旧 y 后写 z。严格模式会报告读写重叠。允许 `SERIAL` 后，可按 **3 → 2 → 1** 合并。让任务 1 同时读旧 z 就会形成环。此时要求全选会原样返回，允许 `BEST` 则能纳入其中两条。

## 生命周期与边界

- 只在同一次启动、同一工作组的可追溯历史内合并。内核按实际访问记录两个共享页的字节、16 个块扇区、任务和同步对象。它不推断用户数据的代数性质，也无法观察控制程序在内核外基于结果做出的决定。要求的是已有任务成果可以共存，不要求某个调度策略从头再跑仍得出相同轨迹。
- 分支、主线和整组快照分别标记已包含的工作。分叉复制标记，合并取并集，整组回滚恢复标记。一次合并后再分叉，旧读必须先于写入的约束也会保留。公共工作只计一次时间和输出。1024 条轨迹被覆盖后，这些记录仍可用。详细记录达到上限后优先压缩独占记录最多的来源，必要时按归属压成最多 64 份摘要。归属数量超出摘要容量时，内核隔开无法继续区分的历史，仍可运行分支。
- 在历史之间新增任务、局部回滚、模拟掉电、采纳副核 `ADOPT(hart)` 或走 `GUARD/ADAPT/INFER/GRAPH/CONTEXT` 试验路径，会让跨越该边界的合并保守返回 `LINEAGE`。在新现场创建的分支仍可彼此合并。常驻分支的 `BRANCH_CTL(ADOPT)` 保留该分支的历史。
- 预览和拒绝都不改变主线、预算、分支、消息和轨迹。应用前先检查整个方案，再接入私有页引用、任务和等待状态、向量时钟、锁、共享字节、访问历史和磁盘缓冲。原有消息排在前面，新增消息按方案接续编号。主线清除 LR 预留，后续 SC 可能需要重试。被选中的分支结束计费。
- 每个入选项产生一条 `event::BRANCH_MERGE=27`。`TRACE(seq,0).b` 是上一主线头，`TRACE(seq,1).a/b` 分别是来源 ID 和来源头。`BRANCH_INFO(0,OWNER,seq,0)` 也可读到 ID。原有副核试跑结果和旧快照的局部依赖关系失效，整组快照仍可恢复。
- `COMMIT` 前可继续执行、分叉或整组回滚。上批未读完或提交出错时，剩余分支与待发消息保留。设备部分写入失败时尝试补偿，不保证物理盘跨扇区断电原子性。使用 `RESET` 清空工作组和报告。

## 运行示例

在完整发行包的根目录运行下列命令。独立 SDK 包的源文件在 `examples/`，依赖的公共模块在 `examples/common/`。两种包都提供 [C 和 Rust 编译方法](README.md)。

```powershell
python kernel.py run merge --prebuilt --harts 4
python kernel.py run combine-c --prebuilt
python kernel.py run mergeorder --prebuilt
python kernel.py run mergedag --prebuilt --fail-write 15
python kernel.py run mergerank --prebuilt
python kernel.py run mergeio --prebuilt --fail-write 1
python -m native.tools.merge_test --full -o build/native/merge-all.json
```

`mergedag` 和 `mergeio` 使用临时虚拟盘。最后一条命令为每种计时方式和每种核数各跑 4096 张四任务图，宿主通过枚举执行顺序生成对照输入。`mergematrix` 依赖这份输入，不能空载运行。
