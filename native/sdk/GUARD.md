# LongKernel SDK 1.15.0 · 自动回滚和采纳

`GUARD` 让控制程序划出一段可以重试的执行过程。内核在入口保存任务组，执行首选计划。遇到异常、竞态、互相等待或调用方指定的结果不符时，它从同一入口试其他顺序。合格的路径直接成为当前任务组。控制程序只调用一次 `GUARD`，中途无需自己恢复、选择或采纳分支。

使用前检查 `INFO(1).c & feature::GUARD`。Rust 接口见 [lk](src/lib.rs)，C 接口见 [longkernel.h](include/longkernel.h)。C、Rust 和自行发起 `ecall` 的客户端共用 [ABI 1.15](README.md)。

希望下次直接试上次绕开故障的顺序，可以改用 [ADAPT 和 HINT](ADAPT.md)。`GUARD` 始终先跑调用者给出的首选计划。

## 从一个活任务继续

假设任务 1 要用任务 2 初始化的值。先运行 1 会触发用户异常。成功条件是 **本次运行中任务 1 成功调用一次值为 42 的 EMIT**。以下代码放在已创建两个任务的控制程序中。

```rust
use lk::{self as k, guard as g, policy};
let r = k::guard(&[policy::FIXED], 64, 0, g::UNTIL_EMIT | 1, 42)
    .result().unwrap();
match r.a {
    g::CLEAN | g::RECOVERED => {
        let accepted = k::attempt(r.b, 1).result().unwrap();
        k::println!("last={} hart={}", accepted.c, accepted.d);
        // 可选择继续执行，也可由控制程序决定何时提交。
    }
    g::EXHAUSTED => {
        let original = k::attempt(1, 0).result().unwrap();
        k::println!("stop={} task={}", original.a, original.b);
    }
    _ => unreachable!(),
}
```

在 `resume.rs` 里，任务 1 在错误顺序先发出 666 再触发非法指令。替代路径先让任务 2 初始化。采纳时任务 1 仍就绪，保存的 PC 已越过发出 42 的 `ecall`。下一次推进得到 `YIELD`。再次等 42 不会匹配旧消息，等 43 才成功。最终 `COMMIT` 发布 42、43 各一次，任务退出值为 44。

C 也可以给出两个明确的计划。这个片段要求所有在此期间退出的任务返回 42，并让全部活动任务执行完。

```c
const lk_word prefix[] = {2};
const lk_word plans[] = {
    LK_POLICY_FIXED,
    lk_guard_plan(LK_POLICY_FIXED, prefix, 1)
};
lk_reply_t r = lk_guard(plans, 2, 64, 0, LK_ANY, 42);
if (!r.code && r.a == LK_GUARD_RECOVERED) {
    lk_reply_t original = lk_attempt(1, 0);
    lk_reply_t chosen = lk_attempt(r.b, 1);
    /* original.a 为原停止原因，chosen.b、chosen.c 为获选路径首尾 */
    (void)original;
    (void)chosen;
}
```

SDK 包内的 `examples/salvage.c`、`examples/resume.rs` 和 `examples/relay.rs` 可以独立编译。在 Native 包中相同源码位于 `native/probes/`。从 Native 根目录直接运行已编译的示例。

```powershell
python kernel.py run resume --prebuilt --harts 4
python kernel.py run salvage-c --prebuilt
python kernel.py run rescue --prebuilt --harts 4
python kernel.py run relay --prebuilt --harts 4
python kernel.py run guarddisk --prebuilt --fail-write 1 --harts 4
```

## 如何定义合格

`GUARD(plans,count,max_steps,budget_us,watch,expected)` 的操作号为 `0x4c2d`。Rust 包装函数从切片推导 `count`。每条路径必须在预算内达到指定条件，且没有检测到的共享内存数据竞态、未处理的工作任务异常或等待环。

| watch | expected 的含义 | 通过条件 |
|---|---|---|
| `0` | 必须为 0 | 所有活动任务正常退出，允许不同返回值 |
| `tid` | 该任务的退出值 | 该任务按要求退出，其他活动任务也正常结束 |
| `ANY` | 本次所有新退出任务的退出值 | 每个退出值都吻合，所有活动任务结束 |
| `UNTIL_EMIT \| tid` | 这次调用中新发出的值，使用 `EMIT(value,tag)` 的第一个参数 | 该任务刚成功发出目标值，立即停在这一点，允许其他任务尚未完成 |

`UNTIL_EMIT` 是最高位。只有新成功入队的输出可以作为标记。输出值相同但任务不同、失败的 `EMIT` 或旧队列条目都不算。其他值可以先出现。应用应选择能表达本阶段完成的标记。已暂停的 `PARKED` 任务不会被自动启动，也不要求它们退出。开始时应至少有一个就绪任务，任务组不能已处于故障或闭合等待环。单独指定的目标任务必须存在且未退出、未暂停。

`plans` 指向控制程序内一至四个互不相同的 64 位字。最低 8 位是 `FIXED=1`、`PI=2`、`RR=3` 或 `EDF=4`。从第 8 位起，每 4 位一个任务号，最低位的任务先执行，最多 14 个。任务号在 1 到 8 之间且必须已创建，尾部填零，不能在中间插零。可用 `guard_plan` 或 `lk_guard_plan` 编码。指定任务持续到下一次系统调用或故障。定时器抢占计入派发次数，继续同一任务，前缀耗尽后按策略派发。若指定的任务未就绪，或到达成功点时仍有未用完的前缀，则本条计划不可执行。

- 传一个计划时，首条失败后内核根据轨迹的就绪集合生成候选。带前缀时优先尝试去掉前缀。较早就有多个替代任务时优先尝试不同任务，只有一个时尝试在故障前和较早处换人，也会尝试改用轮转或固定优先级。没有其他选择时可能只跑一次。
- 传二至四个计划时严格采用调用方给出的列表。首条成功就返回。单核按序尝试，存在可局部恢复的旧快照时也由主核按序跑，以保留旧快照的依赖信息。其他情况使用副核分批并行，等待该批停止后按计划编号选第一个通过者。同一批其他候选也计入尝试次数。
- `max_steps` 为每条路径 1 至 255 次派发。`budget_us` 为每条路径 0 至 60000000 微秒，0 关闭时间限制。受定时器和陷入粒度限制，整体时长还包括快照、回滚、派发、跨核交接等开销。

## 返回值和追踪

先检查 `code`。调用条件不满足会返回负值，例如参数范围错误 `RANGE`、计划错误 `ARG`、目标不存在 `NOENT`、状态错误 `STATE`、快照槽已满 `FULL`。为入口现场临时借用 8 个槽中的一个，不消耗外部快照编号。启动失败保留上次尝试记录。

`code=0` 代表内核完成了判断。**还需检查 `a`**。

| GUARD 回包 | 含义 |
|---|---|
| `a` | `CLEAN=1` 首次成功。`RECOVERED=2` 采纳了替代路径。`EXHAUSTED=3` 所有已试路径均失败，当前组回到入口 |
| `b` | 采纳的尝试编号，从 1 开始。没有则为 0 |
| `c` | 实际运行的计划数，含首条和已执行的同批候选 |
| `d` | 首条路径的停止原因 |
| `e` | 所有尝试的派发次数之和，最多 1020 |
| `f` | 本次内核处理的计时单位数，含重试与回滚开销。`HEAD().b` 只随当前采纳的路径推进 |

`ATTEMPT(index,part)` 的操作号为 `0x4c2e`。`index` 范围是 1 至上一次 `GUARD`、`ADAPT`、[`INFER`](INFER.md)、[`GRAPH`](GRAPH.md) 或 [`CONTEXT`](CONTEXT.md) 回包的 `c`。越界返回 `NOENT`，无效部分返回 `ARG`。

| part | `a` | `b` | `c` | `d` | `e` | `f` |
|---|---|---|---|---|---|---|
| 0 | 停止原因 | 最后执行者 | 最后事件 | 事件对象 | 派发次数 | 该路径耗时 |
| 1 | 编码计划 | 首条轨迹号 | 末条轨迹号 | 执行 hart | 最终就绪掩码 | 最终未结束掩码，不含暂停任务 |

若未派发，首尾序号都为 0。一次尝试内的轨迹连续，首步的父序号指向入口。`RECOVERED` 在获选末步后追加 `RECOVER=23`。`TRACE(head,0).b` 指向获选末步，`TRACE(head,1).a` 是赢家编号，`.b` 是原失败路径的末步，`TRACE(head,3).f` 是获选路径的执行核。耗尽时恢复原先的 `HEAD().a`，全局轨迹序号继续增长。`ATTEMPT` 保留到下次成功启动 `GUARD`、`ADAPT`、`INFER`、`GRAPH`、`CONTEXT` 或执行 `RESET`。旧轨迹仍受 1024 条环形容量约束。成功启动 `GUARD`、`ADAPT`、`INFER`、`GRAPH` 或 `CONTEXT` 会使先前手工 `RACE` 的候选失效。

| 停止原因 | 含义 |
|---|---|
| `FINISHED=4`、`REACHED=13` | 通过退出条件或到达本次要求的消息标记 |
| `STEPS=2`、`BUDGET=3` | 派发次数或时间用尽。恰好在最后允许的一步完成可以通过 |
| `BLOCKED=5` | 无任务就绪，存在未启动的任务，当前没有闭合等待环 |
| `FAULT=6` | 工作任务发生未处理的异常。用 `TRACE(last,2)` 读取指令位置、原因与地址 |
| `RACE=9` | 本次派发观察到共享内存数据竞态。用 `TRACE(last,5)` 查看第一次冲突 |
| `MISMATCH=10` | 退出值不符或指定任务在目标消息出现前就退出 |
| `DEADLOCK=11` | 锁或同步调用形成等待环，或仍有未结束任务却无人就绪且无法通过 `START` 推进 |
| `UNAVAILABLE=12` | 无法按给定顺序完整执行指定前缀 |

## 哪些状态可以回滚

任务寄存器、私有页、共享页、同步状态、访问历史、待发布消息、消息序号、待写与已刷新到分支的扇区均随路径恢复。旧局部快照的依赖只保留获选路径的影响。已提交的消息继续可读，诊断轨迹与真实时间持续前进。

`GUARD` 只采纳内核中的执行状态。`COMMIT` 仍由控制程序明确发起，之后由 `TAKE` 读取发布结果。已经写到设备或被外部消费的效果无法靠任务快照撤回。对磁盘提交失败的处理见 [块设备接口](README.md)。

调用方需要事先选好入口和判据。内核无法从任意 S 态崩溃、控制程序自身崩溃或掉电中继续。没有检测到竞态、任务正常退出或到达标记都不能证明业务逻辑正确。仅靠更换顺序也无法修复必现错误。一次搜索耗尽不说明所有可能顺序都失败。

## 对归档反例试跑

```powershell
python kernel.py rescue dist/native/checks/counterexample.lkr --harts 4 -o build/native/rescue.json
python kernel.py rescue dist/native/checks/counterexample.lkr --case cycle --harts 1
python kernel.py rescue dist/native/checks/initialization.lkr --harts 4 -o build/native/initialized.json
python kernel.py rescue dist/native/checks/counterexample.lkr --case cycle --kernel dist/native/LongKernel-rv64.elf -o build/native/compare.json
```

`counterexample.lkr` 里有一个可避开的锁环和一个未找到合格路径的竞态。`initialization.lkr` 中的 `missing-init` 和 `early-read` 分别重现异常和竞态，并通过先初始化再读取来恢复。两份工作 ELF 是 `racer.c` 和 `consumer.rs`。也可以用 `python kernel.py record --prebuilt --module racer-c --module consumer --plan native/probes/plans/initialization.json -o build/native/init.lkr` 自己录制。

每个场景先使用归档内核、控制器和原始输入重新启动并严格重放，随后使用当前 Native 包的内核与 `guarded.elf` 另起一次虚拟机。第二次启动直接使用归档工作 ELF 和初始数据，由内核自动生成候选。工具核对初始逻辑指纹、首条计划的任务与指令位置、事件和故障细节。若已在计时抢占处观测到目标竞态，则以冲突指令、地址、方向和对端为准。触发点变化会使命令失败。

此命令支持以竞态、等待环或工作异常为目标、最多 14 个完整 `ADVANCE` 或未被定时器截断的 `PICK` 动作的记录。含启动、掉电、提交等控制动作的记录继续用 [replay 或 analyze](REPLAY.md)。默认采用全部活动任务正常退出作为通过条件，最终状态仅用于本次实验，不执行 `COMMIT`。需要指定退出值或提前续跑时可直接调用上述接口。

`--kernel 路径` 只替换第二次启动使用的内核，目标需要提供 `GUARD` 和对应的 ABI。默认使用 Native 包的 `dist/native` 镜像。只有源码时自动构建，`--prebuilt` 禁止构建。使用 `--no-build` 选择已在本地编译好的内核，并重新编译驱动程序。原始和实际受测内核的 SHA-256 随每个场景保存，便于比较同一版本号下的不同构建。

默认结果是归档旁的 `.rescue.json`，格式 `LongKernel/rescue/1`。`cases[].summary` 为内核决策，`paths` 为计划、执行核、停止原因与逐次派发，`tasks` 为实验结束时的任务状态。`RESCUE PASS` 表示实验与核对完成，每个场景的 `decision` 分别报告 `RECOVERED` 或 `EXHAUSTED`。
