# LongKernel SDK 1.15.0 · 执行分支

分支销毁前可以用 [HISTORY_CREATE](HISTORY.md) 保留其中的执行证据。

分支是一份由内核长期保存、可以单独推进的工作组。使用前检查 `INFO(1).c & feature::BRANCH`，位值为 2097152。本页的四个调用只向控制程序开放。合并多个分支时，另见[因果合并](MERGE.md)和[部分合并](PARTIAL.md)。Rust 使用 [lk](src/lib.rs) 和 `lk::branch`，C 使用 [longkernel.h](include/longkernel.h) 和 `LK_BRANCH_*`。返回值沿用 [ABI 1.15](README.md) 的 `code` 与 `a..f`。

需要在新输入上继续利用已有计算时，用[增量执行](DERIVE.md)请求一个结果分支。这个分支占用同一张分支表，可以正常查看、续跑、丢弃或采纳。

## 从同一把锁开始

在内核发行包根目录运行 `python kernel.py run branch --prebuilt --harts 4`。任务 1 在锁内给共享字加 10，任务 2 加 32。两个分支从同一个暂停的父分支复制而来。

| 分支 | 第一次派发到加锁 | 继续到结束 | 可见输出 |
|---|---|---|---|
| 左 | 任务 1 拿到锁 | 暂存 10、42 | 未采纳，提交时释放 |
| 右 | 任务 2 拿到锁 | 暂存 32、42 | 采纳后仍不可读，提交后按顺序读出 32、42 |

父分支在两个子分支运行前就销毁了。主线也可以继续运行，再选其中一条路径替换自己。下面是控制程序已创建两个任务后的关键调用。

```rust
use lk::{self as k, branch as b, policy as p, stop};

let parent = k::branch_create(0, 120, 500_000, 64, 8, b::SUSPEND).result().unwrap().a;
let fork = || k::branch_create(parent, 120, 500_000, 64, 8, 0).result().unwrap().a;
let (left, right) = (fork(), fork());
k::branch_ctl(parent, b::DROP, 0, 0, 0, 0).result().unwrap();
for (id, tid) in [(left, 1), (right, 2)] {
    k::branch_run(id, p::ONCE, 0, tid, k::ANY, 60).result().unwrap();
    let r = k::branch_run(id, p::FIXED, 0, 0, k::ANY, 60).result().unwrap();
    assert_eq!(r.a, stop::FINISHED);
}
assert_eq!(k::branch_info(left, b::COMPARE, right, 0).result().unwrap().a, 0);
k::branch_ctl(right, b::ADOPT, 0, 0, 0, 0).result().unwrap();
assert_eq!(k::commit().result().unwrap().a, 2);
```

完整程序见 Native 的 `native/probes/` 或独立 SDK 的 `examples/`。`branch.rs` 演示选择分支，`budget.c` 演示预算不足后如何继续。C 调用名为 `lk_branch_create`、`lk_branch_run`、`lk_branch_info`、`lk_branch_ctl`，参数顺序与 Rust 相同。

## 身份和复制

`BRANCH_CREATE(parent,steps,us,pages,outputs,flags)` 为 0x4c3b。`parent=0` 取当前主线，其他值取已有分支。`flags=0` 按现场自然状态创建，`SUSPEND=1` 请求暂停。主线必须已创建至少一个任务。成功返回 `STATUS`，其中 `a` 是新 ID。

- 同一次启动最多同时持有 8 个分支，另有 8 个主线快照。ID 从 1 递增，销毁和 `RESET` 均不复用 ID。已释放返回 `STALE`，未签发返回 `NOENT`，槽位满返回 `FULL`。重启后旧 ID 不可用。
- 子分支继承任务寄存器、私有页、共享页、锁与 RPC、访问历史、组时间、剩余时间片、待提交输出及虚拟盘现场。页内容按写时复制共享。父分支的暂停标志、累计用量、上次停止原因和预算都不传给子分支。即使父分支暂停或用尽预算，控制程序也可以明确分配一笔新预算创建子分支。
- 任务号属于工作组。定位一个执行中的任务要同时给出分支 ID 和任务号。控制程序、已发布的消息、全局轨迹环、学习表和主线快照不随分支复制。分支只在本次启动内存活。

## 运行与计费

`BRANCH_RUN(id,strategy,kind,actor,object,max_steps)` 为 0x4c3c。仅 `READY` 可以运行。主核同步执行这一段，返回时控制程序和主线恢复原位。分支在两次调用之间不会后台运行。旧的 `RACE` 仍供副核并行试跑使用。

- `FIXED`、`PI`、`RR` 和 `EDF` 沿用 `RUN` 的筛选规则。`kind=0` 关闭匹配，`actor=0` 匹配所有任务，`object=ANY` 匹配任意对象。
- `ONCE` 和 `FOLLOW` 要求 `kind=0`，`actor` 为具体任务号。前者按 `ADVANCE` 推进该任务到首个非定时器事件，后者按 `FOLLOW` 推进锁或 RPC 等待链。单次步数为 1 到 65535，`ONCE` 最多 256。
- 成功返回停止原因、最后的任务号、事件、对象、本次派发次数和本次计时单位。`code=0` 只说明调用成功。请区分 `stop::FAULT`、`stop::DEADLOCK` 和 `stop::QUOTA=14`。单次切片结束可返回 `STEPS`，剩余总预算足够时可以继续。最后一次派发完成全部任务时，完成状态优先。显式事件刚好耗尽预算时可同时看到 `EVENT` 和 `STATUS.f` 中的限制位。

| 预算 | 创建时的范围 | 累计方式 | 限制位 |
|---|---|---|---|
| steps | 1 到 4294967295 | 每次派发计 1，包括计时中断与被拒绝的派发 | `STEPS=1` |
| us | 1 到 60000000 微秒 | 每段执行的实际时间，包含调度和陷入开销，排除控制程序停留时间。每微秒 10 个计时单位 | `TIME=2` |
| pages | 0 到 4294967295 | 新分配的 4 KiB 物理页，包括私有写时复制、共享页、访问历史和磁盘缓冲。释放后不退还 | `PAGES=4` |
| outputs | 0 到 64 | 新成功暂存的 `EMIT` 条数。每任务仍最多暂存 8 条，含继承的消息 | `OUTPUTS=8` |

步数和时间按剩余总额限制本次运行。Sstc 在中断和陷入边界结算，实测时间可能略超上限。页和消息只在需要新增时检查，额度为零仍能做不消耗该资源的工作。继承的页和消息不重复计费。额度是累计上限，不预留物理内存。分支被采纳后预算停止计费，后续执行归主线。

当一次受控共享写、块操作、私有页写时复制或 `EMIT` 需要的资源不足，内核保留当前 PC，返回 `event::QUOTA=26`，对象为缺少的资源位。`LIMITS.e/f` 给出这次操作需要的页数和消息数。增加上限后从原处重试，之前完成的操作仍然有效。已有足够额度时，失败的普通系统调用仍按原有约定返回错误。

## 读取现场

`BRANCH_INFO(id,part,index,detail)` 为 0x4c3d。无用参数填 0，以下返回值依次对应 `a..f`。任务掩码第 0 位对应任务 1。

| part | 参数 | 返回值 |
|---|---|---|
| `STATS=0` | ID 0 | 存活数、容量、已发出的最大 ID、每微秒计时单位、最大步数、最大微秒数 |
| `LIST=1` | ID 0，index 从 0 开始 | 按当前槽位顺序枚举存活对象，返回 STATUS。不要缓存序号 |
| `STATUS=2` | 存活 ID | ID、父 ID、状态、就绪掩码、暂停标记、限制位组合 |
| `LIMITS=3` | 存活 ID | 步数、微秒、页、消息四项上限，最近一次运行因额度不足而停下的操作所需页数和消息数 |
| `USAGE=4` | 存活 ID | 派发次数、计时单位、新分配页数、新暂存消息数、运行调用次数、含继承在内的全部待发消息数 |
| `HEAD=5` | 存活 ID | 当前轨迹头、复制时的来源轨迹头、组累计时间、全部任务掩码、尚未启动的任务掩码、轮转游标 |
| `TASK=6` | index 为任务号 | 与主线 `TASK` 相同 |
| `REG=7` | index 为任务号，detail 为寄存器号 | 与 `REG` 相同，32 表示 PC |
| `DIGEST=8` | index 为模式 | 与 `DIGEST` 相同，0 为逻辑状态，1 含时间 |
| `LAST=9` | 存活 ID | 上次运行结果。还没运行过则返回 `NOENT` |
| `COMPARE=10` | index 为另一个 ID，0 表示主线，detail 为模式 | 两个指纹是否相同、本方两个字、对方两个字、就绪掩码异或。指纹不含分支身份、预算等控制信息，匹配不能证明状态完全相同 |
| `DISK=11` | 存活 ID | 私有覆盖层扇区掩码、待写条数 |
| `LINKS=12` | index 为任务号 | 与 `LINKS` 相同 |
| `OWNER=13` | ID 0，index 为轨迹序号 | 该记录所属的分支 ID，普通记录为 0。记录被覆盖后返回 `STALE` |

内核保留 1024 条全局轨迹。`BRANCH_CREATE=24` 和 `BRANCH_ADOPT=25` 的事件对象均为分支 ID，`peer` 分别记录父 ID 和原主线头。分支派发沿用 `TRACE(seq,0..7)`。轨迹覆盖不销毁分支，销毁分支也不抹去尚可读取的轨迹。

## 改变生命周期

`BRANCH_CTL(id,action,first,second,third,fourth)` 为 0x4c3e。无用参数填 0，前四项动作返回 `STATUS`。

| action | 效果 |
|---|---|
| `PAUSE=1` | 暂停一个未终止的分支。重复暂停返回 `STATE` |
| `RESUME=2` | 清除暂停标志。等待任务或缺少额度时仍无法派发 |
| `START=3` | first 为要从 `PARKED` 启动的任务号，仅改变该分支 |
| `SET_LIMITS=4` | 四个参数依次指定新的绝对上限，累计用量保留。不能调到已用量以下。计时超出旧上限时允许维持旧上限，继续执行仍须覆盖实际已用时间 |
| `ADOPT=5` | 整组替换主线并消耗该 ID。返回 ID、新主线头、被采纳分支原头、被替换的主线头、剩余分支数、就绪掩码 |
| `DROP=6` | 释放这个对象，返回剩余分支数。子分支保持原父 ID 并继续独立存在 |

状态按优先级依次为 `FAULT=6`、`FINISHED=5`、`DEADLOCK=7`、`LIMITED=3`、`PAUSED=2`、`WAITING=4`、`READY=1`。前三个是终态。`WAITING` 可通过启动休眠任务继续。`LIMITED` 可以调高预算。请同时读取暂停标志和限制位，排除多项限制叠加的情况。

`FAULT`、`DEADLOCK` 和 `LIMITED` 拒绝采纳。暂停、等待、就绪和完成的分支可以采纳。采纳会替换整个主线，旧的副核试跑结果和主线快照的局部依赖关系失效，旧快照仍能整组恢复。要保留原主线，可在采纳前先为它创建分支。

**采纳和提交分开进行。** `ADOPT` 不发布消息，也不向设备提交。成功 `COMMIT` 发布主线输出并释放全部旧分支和快照，即使本批没有输出也一样。若上批还未读完，`BUSY` 保留现场。设备报错也保留分支与消息，内核会尝试恢复已写扇区。若补偿失败则停用设备，物理写入没有跨扇区断电原子保证。`RESET` 释放所有分支后再卸载运行时镜像，保留已发布队列。
