# LongKernel — Learning Lab Track（调度学习机制探索线）

- **基线版本**：`v1.15.0`（`main` 分支，ABI 1.15，70 个操作号，tag `v1.15.0`）
- **本地工作目录**：`d:\plugins\LongKernel-learn`（git worktree 检出 `learning-lab`）
- **姊妹探索线**：`core-kernel`（`d:\plugins\LongKernel-core`）

## 定位与目标

本分支专注探索 **自主恢复、并发调度学习与规则推理机制**，围绕现有原语开展实验：

- 自动回滚与多计划试跑（`GUARD` / `ATTEMPT`）
- 跨启动经验迁移与错误建议淘汰（`ADAPT` / `HINT`）
- 基于共享内存读写角色的约束推断（`INFER` / `RULE`）
- 动态依赖图组合与环路消解试验（`GRAPH` / `GRAPH_INFO`）
- 基于入口共享值的条件化规则选择（`CONTEXT` / `CONDITION`）

## 核心研究问题与方向

1. **规则泛化与可迁移性**
   - 验证推断出的先后约束在任务换号、负载变化、多核争用下能否稳定泛化，界定“误判率 vs 探索开销”边界。
2. **冲突试验设计（Conflict Experiment Design）**
   - 改进有环依赖图上的最小诊断实验生成，降低不必要的试跑次数。
3. **跨启动经验共享与遗忘策略**
   - 探索 `HINT` / `RULE` / `CONDITION` 经验表的评分、衰减、失效与压缩机制，避免旧环境经验污染新负载。
4. **内核态 vs 用户态边界对比实验**
   - 核心科学问题：学习策略**必须留在 S 态**才能获得决定性收益吗？还是基于 `BRANCH` / `TRACE` / `CAUSE` / `DERIVE` 在 **用户态控制器库** 中实现反而更灵活、更易扩展且不膨胀特权级？
   - 本分支可同时保留内核内实现与用户态等价实现，做定量的延迟、陷入次数与表达力对比。

## 与姊妹分支的协作

- 共享底层（如 `kernel/src/`、访存仿真、并发原语、编译脚本）的通用 Bug 修复应从 `core-kernel` 或 `main` 通过 `git cherry-pick` 按需同步到本分支，避免长期分叉后难以对照实验结果。
- 涉及破坏性 ABI 变更或大规模实验时，保持 `docs/TRACK.md` 与实验记录更新，确保每组结论可独立复现。
- 修改共享底层 `kernel/src/{start.S,arch.rs,uart.rs,fdt.rs}` 时同样须保持 `python lab.py lint` 与 `python kernel.py lint` 0 警告。
