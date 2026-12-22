# LongKernel SDK 1.15.0 · 依赖图的适用条件

`INFER` 学习“某次读取需要先等某次写入”。`CONTEXT` 进一步回答“这一轮还要不要等”。内核从先读试验中提取实际的入口读值，单独记在每条依赖上。不同现场可启用同一张规则表的不同子图。`CONDITION` 让独立控制程序检查和导出这些条件。

## 从未一起出现过的两个输入

在 Native 工程根目录使用同一份新的 JSON 文件依次执行。每条命令会启动一台新的 QEMU。

```powershell
python kernel.py run switch --prebuilt --harts 4 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 1 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 2 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 3 --conditions build/native/switch.json
```

外部例程 `switch.rs` 按核数选择演示数据，改变任务编号、优先级和共享页上的无关内容。程序的 A、B、C 各读取前一位的输出，当自己的就绪标志为 1 时也可使用初值。三个数据槽在每次选图前均为 0。标志地址和含义仅存在于任务逻辑里，控制程序没有把标志或指定的调度顺序传给 `CONTEXT`。

| 核数 | 就绪任务 | 本次保留的约束 | 执行次数 | 条件总数 |
|---|---|---|---:|---:|
| 4 | A | A → B、B → C | 6 | 3 |
| 1 | B | B → C、C → A | 6 | 5 |
| 2 | A、B | B → C | 1 | 5 |
| 3 | A | A → B、B → C | 1 | 5 |

第一次先用三次 `INFER` 学到一张环。前两次各比较三条候选、做两次旧值对照、无干预确认一次。B → C 在两次试验中积累的是同一个条件。第三次组合出新的图。第四次切回第一种现场。三条原始规则始终保留。核数只用于选择演示数据，不参与匹配。

独立 SDK 内的 `examples/switch.rs`、`examples/common/conditions.rs` 和 `examples/gates.c` 可作为完整客户端。省略 `--conditions` 时，Rust 示例还会验证七种非空就绪组合、无解回滚、多个可行候选与错误预测修正。C 示例演示单条无环依赖，先读能否通过取决于 32 位单元当前是否为 42。

## CONTEXT · 0x4c39

先检查 `INFO(1).c & feature::CONTEXT`（1048576）。操作只供控制程序调用。单独使用 `RULE`、`INFER` 和 `GRAPH` 的旧客户端仍按原有协议运行。要让冲突的规则长期共存，组图时选择 `CONTEXT`。旧 [GRAPH](GRAPH.md) 仍然会在证据充分时删除原始规则。

`CONTEXT(plan,scope,max_steps,budget_us,watch,expected)` 接受 [GUARD](GUARD.md) 的单个计划与验收条件。`scope` 是非零阶段编号，与 [INFER](INFER.md) 学习时一致。每条路径最多 56 次派发。每次调用只使用一个内部检查点，在主核串行执行。最多 1 次预测、8 次候选、7 次读值对照、1 次无干预确认和 1 次原计划，共 18 条路径、1008 次派发，另留 `RECOVER` 记录。普通调度和其他模式的限额不变。

`code` 为 0 时，`a..f` 依次是结果（`CLEAN`、`RECOVERED`、`EXHAUSTED`）、采纳的尝试编号、总尝试数、首条停止原因、总派发数、总耗时。采纳编号为 0 时没有赢家。任务消息和分支磁盘写入等外部显式 `COMMIT`。实验和改变读值的对照路径永远不会成为提交来源。

### 如何发现条件

1. 按阶段、验收目标、程序模板和角色绑定规则。只有唯一且就绪的读写者才参与，任务号和优先级不参与匹配。内核从入口共享页读取各条件指定的字节，无须任务标注。对同一条规则，任一完整匹配的条件都可生效。匹配到相反结论时按未知处理。
2. 当每条边都有判断，并且仅保留 `REQUIRED` 后无环，直接按图派发。`OPTIONAL` 允许两种顺序，策略仍可先选写者。内核检查真实的读写来源并验收执行结果。若预测失败，回到入口重新试验。失败的预测单独计数，不混入候选集。
3. 当已知的可选边足以消环时，保留这些判断，从未知边中选一条，其余边暂时维持。无环图也按这种方法试验。先让读者在指定写入前读取，再让写者先写。如果两个顺序都通过，复跑前一条，证明写入前的原值在该条件下足够。若先读失败而先写成功，再只替换一次成功路径上的加载结果，要求复现同一失败才认定必须等写入。每次只试一条未知边，后续遇到同一现场可继续学习其他边。
4. 其余有环情况沿用 [GRAPH 的消环试验](GRAPH.md)，逐一比较最小消环方案。如仅一个通过，对其他路径的失败读值分别做对照。确认时重跑获选路径，核对共享访问、程序事件与逻辑状态。多种消环方案都通过、证据不足或超限时不增加条件。即使只有一个候选，也不会凭一次偶然成功推断必要性。
5. 一条条件由读者在**先读路径**中实际从入口读到的字节构成。第一个字段是依赖所在的字节范围，最多再记两个由同一读者读取的共享输入，按地址排序并去重。每个字段按 1、2、4 或 8 字节的原始位精确相等匹配，全部满足才命中。同一共享页上的其他字节不参与。若额外读取来自运行期间的写入，字段过多或部分重叠，该边不记条件。共享访问上限仍为每条路径 32 次，原子访问和不完整证据不能用于分类。

例如某个输入初值总为 0，同一读者另读一个就绪字节。对照可以分别得到 `(原值=0, 就绪=0) → REQUIRED` 和 `(原值=0, 就绪=1) → OPTIONAL`。这些条件是当前程序、阶段、目标与所试顺序下的观察。内核不会把 0 和 42 外推为“所有非零都可以”，也不保证条件中的每个辅助字节都有独立因果作用。私有内存、外部设备与未读取的字段不在匹配范围内。

## CONDITION · 0x4c3a

Rust 使用 `k::condition(action,first,second,third,fourth,fifth)` 和 `lk::condition` 常量。C 使用 `lk_condition` 与 `LK_CONDITION_*`。未使用的参数填 0。条件行、规则表项与字段从 **0** 开始。`GRAPH_INFO` 和 `MATCH` 的边号从 **1** 开始，掩码沿用 `1 << (i-1)`。

| action | 参数 | 返回值 |
|---|---|---|
| `STATS=0` | 无 | 条件数、容量 48、完成调用数、预测直接通过数、预测失败后重新试验数、已记录的学习次数（含同条件刷新） |
| `READ=1` | 行号 | 当前 `RULE(READ)` 的规则索引、编码 tag、三个原始值、0 |
| `PUT=2` | 规则索引、tag、三个原始值 | 导入或替换完全相同的一组输入，返回条件数 |
| `FORGET=3` | 行号 | 删除该行，返回剩余数 |
| `CLEAR=4` | 无 | 只清除条件与计数，返回原行数 |
| `LAST=5` | 0 | 路径类型、入口必需掩码、入口可选掩码、本次图实际放开的掩码、学习到的必需掩码、学习到的可选掩码 |
| `MATCH=6` | 本次图的边号 | 入口判断、本次学习判断、tag、三个值。若得到新证据，后四字返回新条件，否则为入口匹配的条件 |
| `FIELD=7` | 行号、字段号 | 共享虚拟地址、字节宽度、原始值、判断、0、0。不存在的字段返回 `NOENT` |

`LAST.a` 为 `DISCOVER=0`（没有直接采用预测）、`HIT=1`（一次图执行通过）或 `RETRY=2`（预测失败，已重新试验）。是否采纳仍以 `CONTEXT` 回包为准。判断常量为 `UNKNOWN=0`、`REQUIRED=1`、`OPTIONAL=2`。

`tag` 的低 8 位是判断。其后两个 24 位段各存一个辅助字段的 `((address - SHARED) << 8) | width`，未用的段、值与最高 8 位填零。主字段从原规则得到。可直接用 `READ` 的前五个返回字重新 `PUT`，导入时先恢复对应规则并确认当前索引。表项以完整规则身份关联，规则重排不影响匹配。条件表满时挤出最早写入的条件。删除或替换规则会清理相应条件，`RULE(CLEAR)` 清空两表。

`GRAPH_INFO(LAST,0)` 仍给出完整绑定图的环和试验数量。新增 `CLASSIFIED=7` 表示至少一条边得到有证据的条件。`CONTEXT` 的淘汰掩码始终是 0。`NODE` 的前四字描述原图，最后两字是本次放开边后的直接、传递前驱。`ATTEMPT(i,2)` 和 `GRAPH_INFO(TRIAL,i)` 报告每次尝试。`LAST`、`MATCH` 与图记录一起被下一次成功开始的 `GUARD`、`ADAPT`、`INFER`、`GRAPH`、`CONTEXT` 或 `RESET` 覆盖。

## 编程与跨启动

以下调用放在控制程序已导入规则、创建任务之后。阶段编号和验收条件应与学习时相同。

```rust
use lk::{self as k, condition as c, guard, policy};
let result = k::context(policy::FIXED, 20, c::MAX_STEPS, 0, k::ANY, 42)
    .result().unwrap();
let view = k::condition(c::LAST, 0, 0, 0, 0, 0).result().unwrap();
k::println!("route={} released={:#x} trials={}", view.a, view.d, result.c);
if result.a != guard::EXHAUSTED {
    // 控制程序可继续检查本轮轨迹，再决定是否提交。
}
```

```c
#include "longkernel.h"
lk_reply_t select_graph(void) {
    return lk_context(LK_POLICY_FIXED, 20, LK_CONDITION_MAX_STEPS, 0, LK_ANY, 42);
}
lk_reply_t inspect_input(lk_word row, lk_word field) {
    return lk_condition(LK_CONDITION_FIELD, row, field, 0, 0, 0);
}
```

条件与规则保存在工作组快照之外，`RESET`、`RESTORE`、`COMMIT` 不清表，重启后从空表开始。学习结果在成功确认时写入，早于控制程序提交。跨启动存储由调用方选择。`--conditions` 使用独立的 `LongKernel/conditions/1` JSON，绑定内核镜像，和 `--rules`、`--hints` 分开。每条规则附带 `conditions` 列表，其中 `when` 记录输入的地址、宽度和原始值，`order` 为 `required` 或 `optional`。条件值可能包含实际任务数据，示例只在显式指定文件时导出。

`LKCOND01` 通过 `INPUT` 按小端 64 位字传输。起始 8 字节是魔数，随后一字为规则数。按由旧到新的顺序，每条先传 `RULE(READ)` 的前五字和一字条件数，随后传该规则从旧到新的各条件，每条依次是 tag 和三个值。示例客户程序通过 `MERGE` 恢复规则后将本组条件挂到最新规则（索引 0）。同一规则内部的顺序保持不变。跨规则写入先后在导入后按规则分组，满表后可能影响下一次挤出的条目。宿主只传递表和检查格式，图的匹配与试验由内核完成。
