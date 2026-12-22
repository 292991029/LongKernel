# LongKernel SDK 1.15.0 · 动态依赖图与冲突试验

`GRAPH` 在一次可回滚的调用里，将 [INFER](INFER.md) 学到的规则绑定到当前任务。如果存在环，内核会选择需要比较的调度顺序，用同一入口执行。只有证据足够时才从表中淘汰过时规则。`GRAPH_INFO` 可以查看每个节点、每条边和每次试验。

需要让多种输入下的相反约束长期共存时，使用 [CONTEXT 和 CONDITION](CONTEXT.md)。以下 `GRAPH` 仍会在证据充分时从表中删除规则。

## 跨三次启动看一个环

在 Native 工程根目录用一个新 JSON 路径执行。每次启动都是一台新的虚拟机。

```powershell
python kernel.py run knot --prebuilt --harts 4 --rules build/native/knot.json
python kernel.py run knot --prebuilt --harts 1 --rules build/native/knot.json
python kernel.py run knot --prebuilt --harts 2 --rules build/native/knot.json
```

1. 第一次用三个独立的 `INFER` 请求，分别学出 A → B、B → C、C → A。三个槽位都已经就绪，放开任意一条边均能通过。内核报告 `AMBIGUOUS`，保留三条规则。
2. 第二次换任务编号和优先级，只预置 C 对应的槽位。仅放开 C → A 时全部任务成功。内核还要做两次单独的读值对照和一次不改读值的复跑，才报告 `RETIRED`。控制程序导出剩余两条。
3. 第三次再换布局，内核直接按 A → B → C 的先后关系执行。`GRAPH_INFO(NODE,C)` 同时给出直接前驱 B 和传递前驱 A、B。

演示程序根据导入表的条数选择实验输入。控制程序只初始化数据、创建任务、设置验收标准并读取结果。环的识别、每轮放开哪些约束、对照读值选取和淘汰决定均在内核中。省略 `--rules` 可以一次运行完整的本地对照，包括更换三种预置位置、改变应淘汰的规则及所有顺序均失败的情况。

## 外部调用

`INFO(1).c & feature::GRAPH` 非零代表支持，位值为 524288。操作只供控制程序使用。完整 Rust 示例在独立 SDK 的 `examples/knot.rs` 和 `examples/split.rs`，C 示例在 `examples/join.c`。Native 工程的相同源码位于 `native/probes/`。示例中的 `PHASE` 是由控制程序约定的阶段编号。

```rust
use lk::{self as k, graph as d, guard, policy};
let out = k::graph(policy::FIXED, 19, d::MAX_STEPS, 0, k::ANY, 42)
    .result().unwrap();
let report = k::graph_info(d::LAST, 0).result().unwrap();
if report.a == d::RETIRED {
    for i in 1..=report.b {
        if report.f & k::mask(i) != 0 {
            let edge = k::graph_info(d::EDGE, i).result().unwrap();
            k::println!("retired {} -> {} at {:#x}", edge.a, edge.b, edge.c);
        }
    }
}
if out.a != guard::EXHAUSTED {
    let accepted = k::attempt(out.b, 2).result().unwrap();
    k::println!("accepted trial type {}", accepted.a);
    // 控制程序决定是否 COMMIT，还可通过 RULE(READ) 导出剩余规则。
}
```

```c
#include "longkernel.h"

lk_reply_t run_phase(void) {
    return lk_graph(LK_POLICY_FIXED, 19, LK_GRAPH_MAX_STEPS, 0, LK_ANY, 42);
}

lk_reply_t dependencies(lk_word task) {
    return lk_graph_info(LK_GRAPH_NODE, task);
}
```

## GRAPH · 0x4c37

`GRAPH(plan,scope,max_steps,budget_us,watch,expected)` 使用一个直接编码的计划、非零阶段编号及 [GUARD](GUARD.md) 的验收条件。先通过 [INFER 和 RULE](INFER.md) 学习或导入。选择相同的阶段与目标才能复用。`GRAPH` 可以淘汰有证据表明过时的规则。学习一条新关系仍使用 `INFER`。

1. 每次调用从当前规则表重新绑定。阶段键包含 ABI、阶段编号、验收类型、目标角色及期望值。角色通过程序模板、启动入口、参数和当前指令位置匹配。写者、读者都必须唯一且就绪。缺席、重复或暂停的角色不参与这次组图，表中保留原记录。
2. 将写者指向读者，计算直接与传递依赖。无环时从调度策略原本选中的任务，沿尚未满足的依赖往上找就绪写者。如写者在等锁或同步回复，还会沿真实等待关系找能推进的任务。遇到无法推进的等待或循环时该次尝试失败。无关任务沿用原策略。指定前缀中被推迟的选择不消耗。
3. 只有指定写者在相同指令、地址和宽度上完成写入，才释放对应等待。图调度的每次选择持续到下一个程序事件。中途计时抢占仍计入派发和时间预算。完成时还要核对实际读者从哪一次写入取得数据。多次重叠读取、部分写覆盖、原子访问或观察记录不完整都不能作为通过证据。
4. 如果有环，先枚举仅放开一条边就能消除全部环的方案。不存在时再枚举放开两条边的方案。只试最少边数的完整候选集。超过 8 种，或者至少要放开 3 条，报告 `LIMIT`，不做部分排名。单次试验要求保留的边都有正确写入来源，放开的边确实先读后写。仅仅不强制某条边，实际仍按它执行，不能说明它过时。
5. 唯一通过的候选还需与竞争方案逐一对照。竞争方案必须因特定读取后的异常或结果不符失败，而且每一条待淘汰边都要有仅交换一个排除项的对照。以通过的执行为基础，每次只把一个相应读取的返回值换成该竞争方案里的失败值。之前的共享访问、任务事件和指令位置要吻合，故障必须在同一任务和同一位置以相同方式重现。超时、无法复现或缺少证据时保留原规则。
6. 所有试验都从同一快照出发。最后不改动读值，重跑完整候选，核对事件顺序、所有共享访问和 `DIGEST(0)`。只有确认通过才采纳，并在证据齐全时删除对应规则。多个候选通过时可复跑第一个合格方案以继续工作，保留全部分歧。没有候选、达到搜索上限或确认失败时回到入口，试一次原计划。原计划也失败则恢复入口。

`max_steps` 每条为 1 至 60 次派发。所有图试验在主核串行执行，最多 8 条候选、7 条读值对照、1 条确认、1 条原计划，共 17 次、1020 次派发，保留一条 `RECOVER` 的空间。沿用一个内部快照槽和每条路径最多 32 次普通共享访问的观察上限。回滚涵盖任务内存、待发布消息及序号、分支磁盘、历史和旧局部快照的依赖。诊断轨迹和时间不回退。

先检查 `code`。`a` 为 `CLEAN`、`RECOVERED` 或 `EXHAUSTED`。`b` 为实际采纳的尝试编号，0 表示没有赢家。`c` 为总尝试数，`d` 为首次尝试的停止原因，`e` 为总派发数，`f` 为总耗时。试验路径也计入总数。`RECOVERED` 仅表示采纳了后续路径，淘汰与否请读 `GRAPH_INFO(LAST,0)`。任务输出始终等待控制程序显式 `COMMIT`。


## GRAPH_INFO · 0x4c38

`GRAPH_INFO(action,index)` 使用寄存器返回上次图快照。Rust 常量在 `lk::graph` 中，C 对应 `LK_GRAPH_*`。节点按任务号，边与试验都从 **1** 编号，编号 i 对应位 `1 << (i-1)`。`RULE(READ)` 的表索引仍从 0 开始。图上的边号是本次绑定的局部编号，删除或重排规则后也不会漂移。

| 操作 | index | a 至 f |
|---|---|---|
| `LAST=0` | 0 | 图决策、绑定边数、环上边掩码、候选数、首个通过的放开方案掩码、实际淘汰掩码 |
| `NODE=1` | 任务号 | 直接前驱、全部前驱、直接后继、全部后继、淘汰后的直接前驱、淘汰后的全部前驱，均为任务掩码。成环时传递集合可含自身 |
| `EDGE=2` | 边号 | 写者号、读者号、共享虚拟地址、宽度、写指令 PC、读指令 PC |
| `TRIAL=3` | 尝试号 | 路径类型、放开掩码、已验证掩码、已观察逆序掩码、失败或干预目标边号、改派次数 |
| `DETAIL=4` | 尝试号 | 对照所引用的失败尝试号、失败读值、原成功读值、本次相应读取的轨迹号、是否复现同一失败、停止原因。不适用的字段为 0 |
| `ENTRY=5` | 边号 | 组图时的原规则，前五字与 `RULE(READ)` 一致。可取回被淘汰的规则供检查 |

`LAST.a` 决策与表的关系如下。`LAST.e` 可能含未完成确认的候选，只有 `LAST.f` 表示发生了删除。

| 决策 | 含义 |
|---|---|
| `EMPTY=0` | 没有匹配的边，执行原计划 |
| `APPLIED=1` | 无环且实际读写关系与目标全部吻合 |
| `RETIRED=2` | 具有唯一解、失败对照与复跑证据，已淘汰过时规则 |
| `AMBIGUOUS=3` | 多种候选均通过，保留所有规则 |
| `INCONCLUSIVE=4` | 候选均失败、证据不足或复跑不一致，不淘汰 |
| `LIMIT=5` | 超过图搜索上限，不淘汰 |
| `REJECTED=6` | 无环的约束执行失败或证据失配，回退到原计划，不淘汰 |

`ATTEMPT(i,0/1)` 仍返回结果和轨迹范围。`ATTEMPT(i,2).a` 与 `TRIAL.a` 一致。`DIRECT=3` 为无环执行，`EXPERIMENT=4` 为临时放开约束的候选，`CONTROL=5` 为改变一次读取结果的对照，`CONFIRM=6` 为无干预复跑，`PLAIN=7` 为原计划。`EXPERIMENT` 和 `CONTROL` 永远不具备采纳资格。对照的验证掩码留空，使用 `DETAIL.e` 检查复现结果。

`RESET` 或下一次成功开始 `GUARD`、`ADAPT`、`INFER`、`GRAPH`、`CONTEXT` 会覆盖尝试记录。无记录或编号越界返回 `NOENT`，无效操作返回 `ARG`。`RULE(STATS)` 的计数仍属于 `INFER`，图决策单独查询。

## 作用范围与持久化

`RULE(MERGE,domain,writer,reader,site,pcs)` 按阶段、读者与字节范围更新，允许多个不同输入。旧 `PUT` 保留按阶段和读者整体替换的语义。`--rules` 使用 [INFER 手册](INFER.md) 中的文件格式。内核不读取文件。控制程序显式导入和导出，决定是否跨启动保留淘汰结果。规则表在工作组快照之外，删除发生在 `GRAPH` 完成确认时，先于 `COMMIT`。需要保留其他输入场景的规则时，请区分阶段编号或外部表。

结论只覆盖当前程序、入口条件、验收标准和已测试的候选。某次初始状态已经满足一个前提，能让过去必要的先后顺序变得多余。若初始状态再次变化，可能需要重新学习。该机制无法证明所有调度下的全局因果关系，也不更改程序代码。
