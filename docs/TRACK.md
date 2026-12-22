# LongKernel — Core Kernel Track（内核本体打磨线）

- **基线版本**：`v1.15.0`（`main` 分支，ABI 1.15，70 个操作号，tag `v1.15.0`）
- **本地工作目录**：`d:\plugins\LongKernel-core`（git worktree 检出 `core-kernel`）
- **姊妹探索线**：`learning-lab`（`d:\plugins\LongKernel-learn`）

## 定位与目标

本分支专注打磨 **LongKernel 确定性执行与增量计算微内核本体**，核心机制包括：

- 任务调度、多核并行试跑与早停（`RUN` / `ADVANCE` / `PICK` / `FOLLOW` / `RACE` / `ADOPT`）
- 物理页引用计数、COW 快照与局部回滚（`SAVE` / `RESTORE` / `AFFECTED` / `CAUSE` / `DIGEST`）
- 执行分支、因果合并、部分切片合并（`BRANCH` / `MERGE` / `PARTIAL`）
- 目标驱动反向切片与字节级增量重算（`DERIVE`）
- 零工作页占用的独立不可变历史对象（`HISTORY`）
- 字级向量时钟竞态检测与事务型 VirtIO-blk 块设备（`SHARED` / `DISK`）

## 后续路线图（优先顺序建议）

1. **真实 U-mode 应用验货（Dogfooding）**
   - 不改内核一行代码，用 ABI 1.15 写出 1–2 个代表作（如：崩溃一致性可验证的 Mini-KV / WAL 引擎、零侵入增量构建管线、或真实并发原语 Loom 式模型检测器），暴露真短板。
2. **ABI 2.0 内核瘦身（机制与策略分离）**
   - 评估将 `GUARD` / `ADAPT` / `HINT` / `INFER` / `RULE` / `GRAPH` / `CONTEXT` / `CONDITION` 等启发式学习策略迁出 S 态（留在 `learning-lab` 探索，或重构为用户态控制器库）。
   - 收敛到约 30–35 个正交内核原语，压降 S 态代码体量与维护成本。
3. **打穿三个内核硬核瓶颈**
   - **自适应访存追踪（Fast/Slow Path）**：独占/只读共享页直通硬件页表，仅在共享冲突或录制窗口降级到 Sv39 Trap-and-Emulate，解除 8 KiB（2 页）性能与容量瓶颈。
   - **跨启动持久化 `HISTORY`**：将不可变执行历史序列化到块设备，支持跨重启复用计算结果。
   - **解除静态微缩上限**：将 `JOURNAL`（当前占 ~3.93 MiB `.bss`）等大结构改为从物理页池按需分页分配，放开 8 任务 / 16 私有页 / 192 行历史等硬上限。
4. **文档拆分与真实硬件移植**
   - 将 `docs/HANDOFF.md` 拆为精简的当前架构规范与 `docs/CHANGELOG.md` 演进史。
   - 面向真实 RV64 开发板（Sv39/Sstc）完成首批 bring-up，脱离纯 QEMU TCG `-icount` 假设。

## 必须守住的工程基线

- **内存与页表边界**：当前 `__kernel_end = 0x805fa000`，距 `0x80600000`（6 MiB）边界仅剩 24 KiB；跨界会增加每核 1 张叶子页表。
- **代码质量**：`python kernel.py lint` 与 `python lab.py lint` 保持 0 警告。
- **底层不变量**：
  - S 态禁止打开 `sstatus.SIE = 1`（`start.S` 将 `sscratch == 0` 视为 `fatal_trap`）。
  - 禁止直接读写 `frame.x[0]`（承载 `hart_id`）。
  - 修改共享底层 `kernel/src/{start.S,arch.rs,uart.rs,fdt.rs}` 时须同步跑通 `python lab.py lint` 与 `lab.py test`。

## 与姊妹分支的协作

- 通用底层 Bug 修复可优先提交到本分支或 `main`，再由 `learning-lab` 通过 `git cherry-pick` 按需同步。
