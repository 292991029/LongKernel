# LongKernel SDK 1.15.0 · 让下一次调度用上过去的经验

当任务 1 先读数据会出错，任务 3 先初始化就能通过时，内核可以记住“先派发 3，再按固定优先级继续”。下次在**第一次派发之前**就试这个顺序。内核只记一个调度计划。每一次都从当前入口实际执行，检查本次调用指定的目标。

控制程序负责划出能重试的区间，选择哪些请求可以共用经验，决定何时发布结果和保存经验。内核负责查表、调度、回滚、复核和采纳。普通 `RUN` 与 [GUARD](GUARD.md) 都不查表，也不会训练这张表。

任务编号或优先级变化时，旧计划可能失效。需要从实际读写中推断先后约束可使用 [INFER](INFER.md)，两张表独立。

## 重启两次看区别

在 Native 工程根目录执行。第一次用一个尚不存在的 JSON 路径，第二次沿用同一路径。两个命令各启动一台新虚拟机，无需反例文件。

```powershell
python kernel.py run relay --prebuilt --harts 4 --hints build/native/relay.json
python kernel.py run relay --prebuilt --harts 1 --hints build/native/relay.json
```

`relay` 在一个任务组里连续接收 96 个不同的序号。第一次进入函数和下一轮从循环继续时，指令位置不同，各学一次。第一次启动有 2 个请求需要回滚，其余 94 个请求直接通过。第二次从第一个请求起就选中任务 3，96 个请求各尝试一次。两次各提交 96 条消息。省略 `--hints` 可以在同一次启动里依次比较普通 `GUARD`、从空表学习、重建任务组后再用已有记录。

也可以在有短调度反例的 `.lkr` 上试。以下两个场景使用同一组任务、同一段出错的指令前缀，任务优先级有别。第一轮学到两个不同的计划。第二轮会看到两条 `PREDICTED`。

```powershell
python kernel.py adapt dist/native/checks/priorities.lkr --harts 4 --hints build/native/orders.json -o build/native/cold.json
python kernel.py adapt dist/native/checks/priorities.lkr --harts 1 --hints build/native/orders.json -o build/native/warm.json
```

`adapt` 默认使用随包的内核和 `guarded`，经验文件默认为 `build/native/schedule-hints.json`，结果默认为归档同目录的 `.adapt.json`。它核对入口指纹，每个场景仅启动一次受测内核。命中时跳过原顺序，冷启动或猜错后核对原顺序的反例。想完全重放原故障可用 [replay 或 rescue](REPLAY.md)。`--case` 可选单个场景。

## 在外部程序里使用

先用 `INFO(1)` 协商主版本并检查 `feature::ADAPT`（位值 131072）。工作任务不能替控制程序训练或导入。下面两段代码演示控制程序已创建任务、即将进入一个可重试区间时的调用。独立 SDK 的完整示例在 `examples/relay.rs`、`examples/lessons.rs` 和 `examples/salvage.c`，Native 的相同文件在 `native/probes/`。

```rust
use lk::{self as k, guard, hint, policy};

// 任务 1 必须新发出本轮的序号 n。77 是调用方为这个阶段分配的编号。
let r = k::adapt(policy::FIXED, hint::SIMILAR | 77, 64, 0, guard::UNTIL_EMIT | 1, n)
    .result().unwrap();
let last = k::hint(hint::LAST, 0, 0, 0).result().unwrap();
if r.a != guard::EXHAUSTED {
    let plan = k::attempt(r.b, 1).result().unwrap().a;
    let hit = last.d != 0 && last.f == 0;
    k::println!("plan={:#x} hit={}", plan, hit);
    // 由调用方复核输出，并在需要时显式 COMMIT。
}
```

```c
#include "longkernel.h"

// 本次所有新退出的任务都应返回 42。使用默认的严格匹配。
lk_reply_t run_phase(void) {
    return lk_adapt(LK_POLICY_FIXED, 7, 64, 0, LK_ANY, 42);
}
lk_reply_t read_counts(void) {
    return lk_hint(LK_HINT_STATS, 0, 0, 0);
}
```

## ADAPT  ·  0x4c2f

`ADAPT(plan,scope,max_steps,budget_us,watch,expected)` 接收**一个直接传值的计划**。计划编码、入口限制、停止条件、回滚范围和时间预算见 [GUARD](GUARD.md)。例如 `0x301` 表示先让任务 3 执行到下一次系统调用或故障，再按固定优先级调度。

- `scope` 的低 63 位是调用方选取的非零编号。把不同语义的阶段分开。修改验收规则时可以改用新编号。最高位 `hint::SIMILAR` 显式开启较宽的匹配。
- 每条路径允许 1 至 204 次派发。最多一次预测、一次原计划、三次候选，去掉重复计划。最多 1020 次派发，另有一条可能的 `RECOVER`。普通 `GUARD` 仍允许每条 255 次、最多四条。
- 猜错先把现场回滚到入口，再在主核上执行原计划，必要时按原轨迹生成候选。过期建议会被删除。若所有尝试失败，任务组仍回到入口。
- 仅当**原计划**实际遇到 `FAULT`、`RACE`、`DEADLOCK` 或 `MISMATCH`，且另一计划通过并被采纳时才学习。只因派发次数或时间用尽、原计划通过、所有计划失败均不会新增记录。

先检查 `code`。成功回包的 `a..f` 沿用 `GUARD`。`CLEAN` 代表第一次尝试通过，可能用的是预测。`RECOVERED` 包含猜错后原计划成功的情况。`EXHAUSTED` 表示本次尝试耗尽。`b` 是采纳编号，没有则为 0。`c` 是实际尝试次数，`d` 是**第一条尝试**的停止原因，`e` 是总派发数，`f` 是耗时。`ATTEMPT(i,0/1)` 按实际顺序从 1 开始编号。`RECOVER` 的对端指向第一条失败路径的末步。要看原计划是否执行，用 `HINT(LAST)`。

## 什么算相似

两种模式都纳入 ABI、阶段编号与模式、原计划、步数和时间预算、观察目标、任务数、程序模板指纹、镜像号、启动入口与参数、当前程序位置、状态、优先级、截止时间、等待对象、待发消息数和锁归属。核数和真实时间不参与匹配。

| 模式 | 额外条件 | 用途 |
|---|---|---|
| 默认 | 逻辑指纹 `DIGEST(0)`、轮转游标和 `expected` | 同一计算的相近入口，优先选此模式 |
| `SIMILAR` | 设备可用性、分支磁盘有效扇区掩码和待写数。原策略是轮转时保留游标。仅在 `UNTIL_EMIT` 下忽略目标值 | 同一循环阶段里数据、序号不断变化的请求 |

`SIMILAR` 省略寄存器内容、内存数据和访问历史等细节。即便目标值未进入键，执行时也必须满足本次目标。两种指纹都可能将不同状态映射到同一项。选择更宽松的匹配可能增加一次无效尝试，还可能在多个合格结果间改变选择。需要特定结果时应当用退出值、消息标记等约束它。

## HINT  ·  0x4c34

`HINT(action,first,second,plan)` 的未用参数填 0。操作名在 Rust 的 `lk::hint` 和 C 的 `LK_HINT_*` 下。表最多 16 项，最近命中、学习或导入的记录排在最前面。满时淘汰末项。每项是两个 64 位键字和一个 64 位计划。

| action | first, second, plan | 回包从 a 到 f |
|---|---|---|
| `STATS=0` | 0, 0, 0 | 项数、容量、完成的 ADAPT 次数、预测直接通过次数、预测失败次数、学习次数 |
| `LAST=1` | 0, 0, 0 | 键高字、键低字、原计划、预测计划、本次学到的计划、原计划停止原因。未预测、未学习或未执行对应字段为 0 |
| `READ=2` | i, 0, 0 | 键高字、键低字、计划。i 从 0 开始，读取不改变顺序 |
| `PUT=3` | hi, lo, plan | 新项数。同键覆盖，计划必须可编码 |
| `FORGET=4` | hi, lo, 0 | 删除后的项数 |
| `CLEAR=5` | 0, 0, 0 | 清空前的项数，同时清除计数器和 LAST |

没有上次结果、读到末尾或删除不存在的键返回 `NOENT`。非法操作或非法导入计划返回 `ARG`。命中后 `LAST.d` 非零且 `LAST.f` 为 0。没有执行原计划时无法断言它这次一定会出错。表归控制程序所有，`RESET`、`RESTORE`、`COMMIT` 均保留经验。要做空表对照可用 `CLEAR`，想阻止学习则调用 `GUARD`。

## 谁保存跨启动经验

内核启动时表为空。控制程序可以用 `READ` 导出，从最旧到最新依次用 `PUT` 导入。存储介质和生命周期由外部决定。随包工具使用以下约定，可自行替换。

1. `--hints` 使用 `LongKernel/hints/1` JSON，`kernel_sha256` 绑定具体内核文件。`entries` 数组最新项在前，每项只有 32 位十六进制字符组成的 `key` 和带 `0x` 的 `plan`。换内核文件另选路径。工具处理完所有请求才替换经验文件，请避免多个写入者同时使用同一路径。
2. 启动输入为八字节 `LKADAPT1`、一个小端 64 位项数和从旧到新的若干组小端 64 位 `(hi,lo,plan)`。`run --hints` 需要配合该协议的控制程序，和 `--input` 互斥。`adapt` 将这段内容附在重放输入后。
3. `common/hints.rs` 通过 `INPUT` 导入，结束时向串口输出一行 `LKHINTS` 统计和每项一行 `LKSLOT`。主机只保存调度经验。它既不保存任务现场，也不复用旧的输出或提交结果。

通过标记只能说明执行满足给定判据。没有检测到错误不等于源码已修复。这里无法恢复任意内核崩溃，无法撤回已发布的外部效果，也不保证所有故障都存在可绕行的顺序。
