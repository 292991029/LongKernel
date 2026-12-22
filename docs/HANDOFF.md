# LongKernel 工程交接文档（Handoff）

> 2026-12-22 更新 · **Native v1.15.0 / SDK 1.15.0 / ABI 1.15**（70 个操作号）
> 仓库：https://github.com/292991029/LongKernel（`03dcdd8` 对应第 16 节。本轮接续第 18 节的 1.14.0 工作树）

## 1. 项目定位

LongKernel 是一个面向 **RISC-V 64 位（RV64IMAC / Sv39 / Sstc / QEMU `virt` 128 MiB / 1–4 核）** 的极小裸机微内核（无标准库、零外部 crate 依赖）。它面向**受控执行、反例重放与事务性分支试跑**：

- 独立 ELF 控制面与执行面分离（U 态控制器 + 最多 2 份外部工作 ELF / `LKB1`、带输入的 `LKB2` 或运行时 `LOAD`）；
- 硬件级 COW 快照、有向 Happens-Before 因果局部回滚与事务提交（`EMIT` / `COMMIT`）；
- 8 份执行历史各自持有冻结的记录、编号和预算。原分支销毁后，仍可按目标重建工作。
- 8 个常驻执行分支分别拥有身份、运行现场和累计预算，可以从另一分支复制、暂停、检查、销毁或采纳。
- 内核根据已发生的读写、同步和消息顺序判断哪些成果可以合回主线。控制程序可以查询证据和顺序，选择应用，最后显式提交。
- 用 `BRANCH_DERIVE` 可以从一项成果向前找齐需要的计算。内核从当前主线重建，复用旧计算、派发需要重跑的任务，按现场读地址变化修订依赖。结果有独立分支 ID。
- 在 `PARTIAL` 模式下，同一条执行分支内也能按因果关系取舍。任务可以只保留已经完成的前缀，在主线上继续运行。
- 多核并行分叉试跑与真实 CLINT M→S IPI 早停（`RACE | FIRST | BUG`）；
- 零插桩黑盒 64 位字级数据竞态检测（Trap-and-Emulate + 字级读写历史 + RV64A `.aq`/`.rl`）；
- 事务性 `virtio-blk`（VirtIO-MMIO v2）+ PLIC + 掉电写子集注入（`CRASH`）与跨重启持久化校验；
- 内核按共享读写证据建立依赖图，遇到环就从同一检查点比较候选顺序，控制程序读取证据、保存规则并提交输出。
- 宿主侧纯 Python ELF64 + DWARF v4/v5 源码级反例符号化报告（`kernel.py report`）。

## 2. 版本演进速览

| 版本 / ABI | 主要内容 |
|---|---|
| v0.1（保留） | 单核教学/实验内核（`kernel/`、`abi/`、`desk/`、`user/`、`host/`、`lab.py`） |
| v1.0 / v1.1 | Native 内核独立化、CLINT IPI `wfi`、Sv39 ASID + 内核 W^X、128 位 COW 缓存 `DIGEST`、DPOR `hunt.rs` |
| v1.2 / ABI 1.2 | 受控共享页与向量时钟竞态检测、黑盒 `checker.rs` + `racer.c`、64 位时钟、按页精确冲突记录（`TRACE 5/6/7`）、`shared.rs` 回归（已推送至 `origin/main` @ `d35f170`） |
| **v1.3 / ABI 1.3** | **`SHARED` Trap-and-Emulate + 64 位字级竞态检测 + RV64A 原子与 `.aq`/`.rl` 同步 + 字级局部回滚 + `subpage.rs`（`feature::SUBPAGE = 1024`）** |
| **v1.4 / ABI 1.4** | **现代 VirtIO-MMIO v2 `virtio-blk` + PLIC 外部中断 + 分支私有 `DiskState` + `BLK_READ`/`BLK_WRITE`/`BLK_FLUSH`/`DISK(INFO\|CRASH\|PENDING)` + `crash.rs` 掉电崩溃检查与重启验证 + `native/tools/report.py` 源码级 DWARF 报告** |
| **v1.5 / ABI 1.5** | 跨启动重放 `record/replay/analyze`、回滚依赖与对照实验、按需共享访问历史和分支磁盘页。新增 `INPUT`、`ADVANCE`、`CAUSE`、`SNAP_STATS`，旧 44 个操作号保持原值 |
| **v1.6 / ABI 1.6** | `GUARD` 有界自动回滚、试跑与采纳，`ATTEMPT` 查询各次执行。外部 C 与 Rust 均可使用，保留之前 48 个操作号 |
| **v1.7 / ABI 1.7** | `ADAPT` 在派发前尝试过去成功的顺序，`HINT` 管理有界记录。由外部控制程序选择匹配范围并跨启动保存 |
| **v1.8 / ABI 1.8** | `INFER` 比较失败、成功和对照路径，`RULE` 交换独立于任务号和优先级的读写约束 |
| **v1.9 / ABI 1.9** | `GRAPH` 绑定多条读写约束，消环试验和读值对照由内核生成。`GRAPH_INFO` 提供图、决策与证据 |
| **v1.10 / ABI 1.10** | `CONTEXT` 学习每条依赖的适用条件，按当前共享值组图。`CONDITION` 供外部查看、导入与导出 |
| **v1.11 / ABI 1.11** | 执行分支成为内核对象，新增 `BRANCH_CREATE`、`BRANCH_RUN`、`BRANCH_INFO` 和 `BRANCH_CTL`，原有 58 个操作号保留 |
| **v1.12 / ABI 1.12** | `BRANCH_MERGE` 与 `MERGE_INFO` 支持多条执行分支的依赖判定、合并、冲突定位和兼容子集选择，保留原有 62 个操作号 |
| **v1.13 / ABI 1.13** | 在原有 64 个操作号上增加可选的部分合并、片段状态、因果前驱和根因查询 |
| **v1.13.1 / ABI 1.13** | 修复满队列观察、零值写入回滚与轮转锁交接，副核交还轨迹记录区，缩减派发镜像。见第 17 节 |
| **v1.14.0 / ABI 1.14** | 新增 `BRANCH_DERIVE` 和 `DERIVE_INFO`。按目标提取、增量重算和依赖修订，见第 18 节 |
| **v1.15.0 / ABI 1.15** | 执行历史独立于分支生存。新增 `HISTORY_CREATE`、`HISTORY_INFO`、`HISTORY_CTL`、`HISTORY_DERIVE`，见第 19 节 |

## 3. 核心模块地图

当前调用示例见 [执行历史手册](../native/sdk/HISTORY.md)、[增量执行手册](../native/sdk/DERIVE.md)、[执行分支手册](../native/sdk/BRANCH.md)、[INFER 手册](../native/sdk/INFER.md)、[ADAPT 手册](../native/sdk/ADAPT.md) 和 [GUARD 手册](../native/sdk/GUARD.md)，项目中的通用运行命令见第 5 节。

- **共享底层（同时服务 0.1 与 Native，改动后须跑 `python lab.py lint`）**
  - `kernel/src/start.S`：M/S 切换、每核栈、CLINT IPI 转发 `m_ipi_trap`（`LK_HARTS` 条件编译）。
  - `kernel/src/arch.rs`：Sstc 定时器、CLINT IPI、ASID `sfence.vma`、`EXTERNAL` / `set_external` / `sip` / `wait_plic`。
  - `kernel/src/fdt.rs`：解析 `initrd`、`timebase`、`harts`、`memory`、以及 `plic@*` 与 `virtio_mmio@*`。
  - `kernel/src/uart.rs`：串口输出与关机。
- **Native 内核（`native/src/`）**
  - `main.rs`：入口、Hart 0 初始化 VirtIO/PLIC、70 个 ABI 操作号分发、`disk_cmd`。
  - `branches.rs` 负责分支表、现场切换、资源计费、整组采纳和销毁。`execute.rs` 统一收尾。`emulate.rs`、`history.rs` 和 `disk.rs` 预先计算涉及的物理页。
  - `branches/journal.rs` 维护派发归属、各现场的顺序、压缩摘要和后续覆盖证据。`branches/images.rs` 保存和回收私有块、共享操作及任务上下文。
  - `branches/archive.rs` 管理独立历史 ID、引用、配额和查询。和字级竞态记录 `history.rs` 分开管理。
  - `branches/derive.rs` 管理推导、试跑和清理。`derive/plan.rs` 逆向追踪输入。`derive/replay.rs` 验证旧输入、重建内核效果、处理真实陷入与依赖修订。`derive/view.rs` 保存最近一次调用的报告。
  - `branches/merge.rs` 负责收集候选、排序和查询。`merge/compare.rs` 检查冲突和方向。`merge/install.rs` 在副本上核对任务、输出、计时和等待状态，再接入实际页引用。
  - `branches/merge/partial.rs` 在主线副本上裁剪和处理死锁。`partial/flow.rs` 追踪丢失的生产者，`search.rs` 枚举候选顺序，`install.rs` 预演并接入保留的变化，`view.rs` 返回片段和原因。
  - `memory.rs`：分核页池与两类元数据页统计、COW 引用计数、SplitMix64 页哈希缓存、W^X 内核页表、ASID、`read_insn`、`ensure_shared_writable`、`read_task`/`write_task`。
  - `emulate.rs`：`SHARED` 区域 RV64I/RVC/RV64A 访存 Trap-and-Emulate（严格屏蔽 `frame.x[0]`，因 `x[0]` 存放 hart 号）。
  - `group.rs` 管理任务调度、64 位向量时钟、分支磁盘和状态指纹。指纹包含可观察的设备基础数据。
  - `history.rs` 按 1024 个字分别记录每个任务的普通与原子读写历史，并分开记录两个 32 位半字的释放时钟。每页可放 9 个字的历史。同核保存只增加页引用，跨核才导入副本，计算指纹只扫描活跃字。
  - `rules.rs` 比较读写证据、匹配任务角色、保存条件规则。`emulate.rs` 在诊断路径中仅替换一次读回值。`execute.rs` 在普通选择将违反规则时才改派。
  - `rules/graph.rs` 计算依赖的传递闭包、枚举可消环的最少排除项、对照失败读值并核验最终复跑。`guard.rs` 管理试验之间的回滚。
  - `rules/conditions.rs` 记录有证据的先读条件，按入口共享字节匹配。`rules/graph.rs` 选择可放开的边并在预测失败时从原检查点重新试验。
  - `hints.rs` 管理调度经验的键、计划和计数。`guard.rs` 选择自动试跑的候选，保存每次尝试和最终主线。`execute.rs` 负责停止条件，`parallel.rs` 导入跨核现场。
  - `versions.rs` 处理 COW 快照、因果回滚和提交顺序。`versions/relations.rs` 为 `CAUSE`、`AFFECTED` 和局部 `RESTORE` 提供同一张依赖图。先确认输出队列可用，再向设备提交，成功后才发布消息和推进批次。
  - `ipc.rs`：工作任务 syscall（锁、RPC、`EMIT`、`BLK_READ`/`BLK_WRITE`/`BLK_FLUSH`）。
  - `execute.rs`：派发边界、定时器、共享访存陷入分流、`event::BLK_*` 筛选。
  - `parallel.rs`：副核隔离试跑、`RACE | FIRST | BUG` 与 CLINT IPI 早停取消。
  - `trace.rs`：1024 条轨迹环、`TRACE(seq, 0..7)`。
  - `virtio.rs`：Hart 0 专属现代 VirtIO-MMIO v2 驱动 + PLIC（静态 `.bss` DMA 环，零 `Pool` 占用）。
  - `disk.rs`：16 扇区（8 KiB）分支私有 Overlay + 8 条 `pending` 写缓冲 + `flush`/`crash`/`commit_to_hardware`。
- **工具与 SDK**
  - `native/sdk/src/numbers.rs`：ABI 常量单一事实源（所有常量必须是数字字面量，供 `header.py` 正则提取）。
  - `native/tools/header.py`：生成 `native/sdk/include/longkernel.h`。
  - `native/sdk/build.py`：独立 C11/Rust 构建与 `LKB1`、`LKB2` 打包（支持 `--debug` 保留 DWARF）。
  - `native/tools/report.py`：纯 Python ELF64 + DWARF v4/v5 源码符号化报告（`python kernel.py report ...`）。
  - `native/probes/replay.rs` 在 U 态解释 `LKRUN1`。`native/tools/session.py`、`replay.py` 和 `causal.py` 在宿主保存镜像、核对轨迹、运行对照。
  - `native/tools/verify.py`、`replay_test.py`、`learning_test.py`、`inference_test.py`、`graph_test.py`、`context_test.py`、`merge_test.py`、`slice_test.py`、`derive_test.py`、`release_test.py` 和 `package.py` 负责 QEMU 启动审计、重放实验、打包与离线试装。

## 4. 关键不变量与防坑清单

1. **绝不在 S 态置 `sstatus.SIE = 1`**：`start.S` 通过 `sscratch == 0` 识别内核态陷入并直接 `fatal_trap`。S 态等 PLIC 必须用 `sie.SEIE = 1` + `wfi` + 兜底定时器 + `plic_claim`/`plic_complete`（见 `arch::wait_plic`）。
2. **绝不直接读写 `frame.x[0]`**：`frame.x[0]` 在 S 态存的是 `hart_id`，仿真器一律走 `read_reg`/`write_reg`。
3. **`header.py` 与 `verify.py` 硬约束**：
   - `numbers.rs` 常量必须写成纯数字字面量，不要用 `1 << N`；
   - `native/sdk/README.md` 与 `native/README.md` 首行版本与 ABI 必须和 `Cargo.toml` / `numbers.rs` 一致；
   - `native/sdk/README.md` 表格列出 70 个操作号，名称与编号需和公开头文件对应。
4. 独立包离线试装需要本地 QEMU、Rust 和 Zig 的安装缓存。Windows 首次编译 C 探针时若出现 `Unexpected`，先检查临时目录和 Zig 缓存的访问权限。
5. **内存预算**：
   - 保留原 48 MiB 地址范围。主核有 6400 页，三个副核各 1962 页，末尾两页未分配。主核上限为 `3 × 484 + 44 + 20 + 17 × (2 + 160 + 114 + 3) = 6259` 页，余 141 页。每个副核只需容纳一个试跑组。
   - 常驻内核 `.bss` + `.stack` 必须 `<= 0x80e0_0000`（`__elf_staging`），链接器 `ASSERT` 自动守门。
   - 主核可以同时持有主线、8 份快照和 8 个常驻分支。每组访问历史最多 114 页，分支磁盘最多 3 页。交换区借用冻结分支的页地址，在另一核上写入前必须导入本核页池。
6. 局部回滚使用 `History::restore_word`。只恢复受影响任务的读写记录，回退写入时还需恢复对应字的释放时钟。
7. 设备提交失败时尝试写回原始扇区，补偿失败则停用设备。真实断电不具备多扇区原子性保证。设备完成看已用环，运行时限由宿主设定。
8. 分支运行前交换 `Group`、`History`、输出序号和主线快照上下文。每条退出路径都经 `stop_run` 完成计费并换回原主线。暂停和等待期间不计费。`ADOPT` 只接管选中的引用，`COMMIT` 成功后才使其余分支和快照失效。
9. `Pool.claims` 统计实际分配量。增加新写路径时需要同时审视指令的完整分配成本与实际执行结果。共享访问要计入数据页和发生变化的历史页。多个字或扇区落到同一页时只收一次。
10. 修改工作组的路径必须维护合并历史。精确记录不到的路径调用 `fence_main`。创建、丢弃、恢复、采纳和合并要同步更新历史归属。跨代重排还要传递读旧值先于写入的证据。合并摘要独立于轨迹、字级竞态记录和学习规则。
11. 合并预览不持有页引用。应用前从最新主线重新规划，所有可能返回冲突的检查都要在转移引用前完成。硬件提交和输出交付仍由 `COMMIT` 控制。
12. 部分合并对每个选中的事件单独更新主线归属。不能把来源的所有归属位一起迁移，否则后代会误认被舍弃的工作已经在主线。已共享的覆盖仍会切断失效生产者，旧写也不能越过这次覆盖重新生效。
13. 保存上下文时清空私有页引用，恢复时按 64 字节块重建相应前缀。共享读写以实际顺序记录，原子访问保留读、写、获取和发布属性。未完成的存储不能写进记录。用户态可通过 `LINK` 从输出追到真正的读写派发，时钟中断可能使二者分成多行。
14. 增量执行会暂时持有来源的记录下标。写入新行之前检查剩余空间，禁止在这期间重排记录。撤销尝试后仅保留修订输入、诊断和累计费用。只有不可变的用户访存与私有块记录可以跨代共享，内核调用必须按当前状态重建。
15. 历史只持有日志中的行和只读序号。禁止把历史位用作分支槽下标、时序证明目标或者可写端。日志压缩同时搬移条目和镜像。历史持有的行即使已成为共同前缀，也须保持可读。
16. 历史预算按整次正式请求结算，包含所有作废尝试的真实派发。提交消息后要记录发生变化的任务。全组重置清空历史，保留发号计数器。

## 5. 常用验证命令

```powershell
python native/tools/header.py
python kernel.py fmt
python kernel.py lint
python lab.py lint
python kernel.py test
python kernel.py report --harts 4 -o build/native/checker-report.md
python kernel.py pack
python kernel.py run archive --prebuilt --harts 4
python kernel.py run archive-c --prebuilt
python kernel.py run archivelife --prebuilt --harts 4
python kernel.py run archivepool --prebuilt
python kernel.py run archivedisk --prebuilt --fail-write 1
python -m native.tools.derive_test --archive --full -o build/native/archive-full-1.15.0.json
python -m docs.examples.history_trace_115
python kernel.py run docs/examples/history_limits_115.rs --no-build --harts 4
python kernel.py run derive --prebuilt --harts 4
python kernel.py run derive-c --prebuilt
python kernel.py run extract --prebuilt --harts 4
python kernel.py run reroute --prebuilt --harts 4
python kernel.py run derivedisk --prebuilt --harts 4 --fail-write 15
python -m native.tools.derive_test --full -o build/native/derive-full-1.15.0.json
python kernel.py run docs/examples/derive_routes_114.rs --no-build --harts 4 --timeout 240
python kernel.py run docs/examples/derive_cost_114.rs --no-build --harts 1
python kernel.py run slice --prebuilt --harts 4
python kernel.py run prefix --prebuilt --harts 4
python kernel.py run prune-c --prebuilt
python kernel.py run slicedisk --prebuilt --harts 4 --fail-write 2
python kernel.py run slicequeue --prebuilt --harts 4 --fail-write 15
python kernel.py run history --prebuilt --harts 4
python kernel.py run docs/examples/rollback_sweep_113.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python kernel.py run docs/examples/slice_queue_113.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --fail-write 15 --timeout 180
python kernel.py run docs/examples/slice_generations_113.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python kernel.py run slicemulti --prebuilt --harts 4
python kernel.py run docs/examples/slice_phases_113.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python kernel.py run docs/examples/slice_orders_113.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python kernel.py run docs/examples/slice_capacity_113.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python -m native.tools.slice_test --full -o build/native/slice-full-1.15.0.json
python kernel.py run merge --prebuilt --harts 4
python kernel.py run combine-c --prebuilt
python kernel.py run mergeorder --prebuilt
python kernel.py run mergedag --prebuilt --fail-write 15
python kernel.py run mergecap --prebuilt --harts 4
python kernel.py run mergeio --prebuilt --fail-write 1
python kernel.py run docs/examples/merge_sweep_112.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python kernel.py run docs/examples/merge_layers_112.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python -m native.tools.merge_test --full -o build/native/merge-full-1.15.0.json
python kernel.py run branch --prebuilt --harts 4
python kernel.py run budget-c --prebuilt --harts 4
python kernel.py run branchcap --prebuilt --harts 4
python kernel.py run branchdisk --prebuilt --fail-write 1
python kernel.py run branchlife --prebuilt --harts 3
python kernel.py run branchsync --prebuilt --harts 2
python kernel.py run docs/examples/branch_sweep_111.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 120
python kernel.py run retry --prebuilt --fail-write 1
python kernel.py run resume --prebuilt --harts 4
# 连续四次启动使用同一个新文件。更换实验时另选文件名。
python kernel.py run switch --prebuilt --harts 4 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 1 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 2 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 3 --conditions build/native/switch.json
python kernel.py run gates-c --prebuilt --harts 4
python kernel.py run docs/examples/condition_sweep_110.rs --kernel dist/native/LongKernel-rv64.elf --harts 4
python kernel.py run docs/examples/conditional_pairs_110.rs --kernel dist/native/LongKernel-rv64.elf --harts 4
python kernel.py run knot --prebuilt --harts 4 --rules build/native/knot.json
python kernel.py run knot --prebuilt --harts 1 --rules build/native/knot.json
python kernel.py run knot --prebuilt --harts 2 --rules build/native/knot.json
python kernel.py run split --prebuilt --harts 4
python kernel.py run join-c --prebuilt --harts 1
python kernel.py run docs/examples/ring_sweep_19.rs --kernel dist/native/LongKernel-rv64.elf --harts 4
python kernel.py run precedence --prebuilt --harts 4 --rules build/native/precedence.json
python kernel.py run precedence --prebuilt --harts 1 --rules build/native/precedence.json
python kernel.py run refute --prebuilt --harts 4
python kernel.py run infer-c --prebuilt --harts 1
python kernel.py run relay --prebuilt --harts 4 --hints build/native/relay.json
python kernel.py run relay --prebuilt --harts 1 --hints build/native/relay.json
python kernel.py adapt dist/native/checks/priorities.lkr --hints build/native/orders.json --harts 4 -o build/native/cold.json
python kernel.py adapt dist/native/checks/priorities.lkr --hints build/native/orders.json --harts 1 -o build/native/warm.json
python kernel.py rescue dist/native/checks/initialization.lkr --harts 4 -o build/native/init.rescue.json
python kernel.py replay dist/native/checks/counterexample.lkr --harts 1
python kernel.py analyze dist/native/checks/crash.lkr -o build/native/crash.md
python kernel.py run overlay --prebuilt --harts 4 --fail-write 1
python -m native.tools.replay_test --rounds 3 -o build/native/cross-boot-matrix-1.15.0.json
python -m native.tools.release_test
```

## 6. 1.4 复测中值得保留的例子

| 检查项 | 改动前的表现 | 复测结果 |
|---|---|---|
| [共享历史](../native/probes/history.rs) | 32 个读者记录与 8 个释放记录用尽后，无关字误报，真实同步丢失。两个相邻的 32 位标志还可能错误同步 | 40 个多读者字、12 个标志、相邻标志、普通覆盖写和多个写者的掩码均通过。另测满 1024 字后的快照恢复与四核采纳 |
| [失败重试](../native/probes/retry.rs) | 第二个扇区写入报错，控制器仍可取到 123，快照恢复后读到 77，重试已是批次 2 | 首次返回 `STATE`，`TAKE` 返回 `NOENT`，恢复后读到 0。重试后读到 77，批次 1 仅发布一条 123 |
| [设备等待](../native/src/virtio.rs) | QEMU 指令计时模式在宿主刷盘时可能跨过 4096 次虚拟唤醒，把正常刷新判为超时 | 以设备完成状态为准，故障注入在单核与四核分别连续运行 100 次，均成功 |
| [反例定位](../native/probes/checker.rs) | 缩减时可能接受另一处竞态，多个镜像的同一虚拟地址可能对应不同源码 | 缩减时核对任务和整条冲突记录。报告以镜像号与 PC 联合定位，竞态缩为 4 步，锁环缩为 6 步 |

本轮分别用 `python kernel.py report --harts 1` 和 `--harts 4` 获取两条路径。单核依次派发 1、1、2、2，四核依次派发 2、1、1、2。任务 2 的让出可以发生在任务 1 加锁之前或解锁之后，两条路径都在任务 2 读取 [racer.c 第 18 行](../native/probes/racer.c#L18) 时命中同一条指令。这个例子适合用作“同一处冲突能否由多条路径触发”的对照实验。不要把以上具体派发顺序写成所有运行必须满足的断言。

## 7. 1.5 的分工与复测边界

该版本的历史发行物有 [Native 包](../dist/LongKernel-native-1.5.0.zip) 和 [独立 SDK](../dist/LongKernel-SDK-1.5.0.zip)。在工程根目录执行 `python kernel.py replay dist/native/checks/counterexample.lkr --harts 1` 即可用单核重放四核录制的两个反例。

| 本地复测 | 结果 |
|---|---|
| 旧发行压缩包内的 `checks/report.json` | 35 份独立 ELF，54 次常规启动加 33 次重放和分析启动。含 3 次预期拒绝以及对动作顺序、冲突对端和工作镜像变化的检测 |
| [跨启动矩阵](../build/native/cross-boot-matrix.json) | 5 份归档、7 个场景、1 至 4 核、3 轮共 84 次，全部匹配。此次 13 次的计时抢占数与录制不同，此数可随运行变化 |
| [跨版本快照对照](../build/native/snapshot-bench.json) | 内核静态载入范围从 10.05 MiB 降至 2.56 MiB。1 个与 1024 个共享字各进行 128 轮无修改保存和恢复，历史数据页复制数均为零 |
| [旧程序复测](../build/native/compat-1.4.json) | 把 1.4.0 包内原有的程序直接放到 1.5 内核上运行，41/43 通过。两份原版 hello 自行退出。新版 C、Rust hello 分别在 1.4 与 1.5 上通过 |

`build/` 下为本地实测记录。随发行包携带的反例、分析报告和串口记录在 `dist/native/checks/`。

- 在 1.5 版本中，S 态提供启动输入、推进、快照、依赖和提交等机制。调度搜索、缩减和重放控制器在 U 态，归档、符号化和改变路径的实验放在宿主。对外约定见 [重放协议](../native/sdk/REPLAY.md)。
- 归档从入口和已知输入重建。换核数重放时要比较每一步的事件和逻辑指纹。严格的 `PICK` 会观察每次计时抢占，`ADVANCE` 把中间的抢占次数另列。核号、时间和轨迹号仍可由工作程序观察，不能承诺任意任务跨核一致。
- `CAUSE` 给出的是回滚所需的直接依赖。同字多写和磁盘队列会保守关联。报告中的改变派发、关闭一次性错误、改变掉电掩码是另行运行的对照实验。
- 1.4.0 原版 hello 两个示例自行要求 ABI 次版本恰为 4。新版示例使用主版本与功能位协商。独立客户端升级建议见 [SDK 手册](../native/sdk/README.md)。

## 8. 1.6 的自动恢复

[Native 1.6.0](../dist/LongKernel-native-1.6.0.zip) 和 [独立 SDK 1.6.0](../dist/LongKernel-SDK-1.6.0.zip) 使用 [ABI 1.6](../native/sdk/README.md)。[GUARD 接口说明](../native/sdk/GUARD.md) 解释了参数、退出值和新消息两种判据、错误与外部提交约定。

- 入口是 `GUARD` 请求。一次用户调用涵盖建快照、执行首选顺序、恢复、试跑、采纳。未开启时原有派发语义保持不变。工作任务的失败由 S 态处理，不涵盖 S 态或控制器自身崩溃。
- 最多四条路径，每条至多 255 次派发，加一条 `RECOVER` 记录仍能留在 1024 项轨迹环。`ATTEMPT` 索引各条尝试，`HEAD().a` 属于主线，`HEAD().d` 继续记录失败分支。多核按批内计划编号决定赢家。
- 临时占用一个快照槽，不生成可见编号。现有局部快照的依赖在每次重跑前精确还原，有此类快照时使用主核顺序试跑。普通多核试跑将获选状态导回主核，并重新编号轨迹。`COMMIT` 始终留给调用者。
- 预设计划短前缀按事件推进。定时中断计入步数，不能吃掉一次任务选择。遇到早期存在多个候选的情况，默认搜索尝试不同就绪任务。`relay.rs` 是保留这个选择的回归例。
- `native/probes/common/wire.rs` 由归档回放和 `guarded.rs` 共享。`native/tools/rescue.py` 先在原内核复现，再在受测内核验证首条轨迹并读取内核给出的分支决定。`--kernel` 仅改变第二次启动的镜像。`initialization.lkr` 提供会通过的异常和竞态对照，`counterexample.lkr` 同时有可恢复锁环和未能恢复的竞态。

| 复测 | 输出 |
|---|---|
| [常规测试报告](../dist/native/checks/report.json) | 43 份独立 ELF，73 次基础启动、39 次重放与分析、24 次对比归档与自动恢复。基本测试包括 3 次预期拒绝 |
| [自动恢复报告](../dist/native/checks/recovery.md) | 6 个场景分别在 1 核与 4 核运行。每种配置 3 个通过换序恢复，3 个耗尽后还原 |
| [原始轨迹](../dist/native/checks/recovery.json) | 受测版本与镜像指纹、执行核、候选计划、停止原因和逐次派发 |
| [连续恢复和保留输出](../dist/native/checks/transcript.txt) | 1 到 4 核各连续恢复 96 轮，验证旧批次未读消息、输出序号和资源占用 |
| [跨版本自动恢复](../build/native/guard-matrix-1.6.json) | 1.5 四例和 1.6 六例，各以 1 至 4 核重复三轮。120 组对照共 240 次启动，48 组按预期采纳第 2 条，72 组按预期回到入口。同一反例的重复结果只用于检查一致性 |
| [跨启动重放](../build/native/cross-boot-matrix-1.6.json) | 6 份归档、9 个场景、4 档核数各三轮，108 次匹配。14 次定时器切分数与录制不同 |
| [实时钟复测](../build/native/guard-wall.json) | `rescue`、`resume`、`relay`、`salvage-c` 分别用 1 至 4 核的多线程 TCG 跑 8 轮，128 次通过 |
| [1.5 旧程序](../build/native/compat-1.5.json) | 直接拿 1.5.0 包中已有的二进制程序，在本版镜像上重跑 54 个原用例，全部符合预期 |
| [快照复测](../build/native/snapshot-bench-1.6.json) | 与 1.4.0 对照，1 个与 1024 个共享字分别做 128 轮不修改数据的快照保存、整组恢复、丢弃，历史数据页复制数均为 0 |

内核文件由 1.5 的 82,592 字节增到 86,688 字节。ELF 可载入段覆盖的静态地址范围由 2,686,976 字节增至 2,756,608 字节，增加 68 KiB，包含主核暂存旧依赖所用的空间。48 MiB 页池和公开快照槽数保持原值。

离线试装在带中文和空格的新目录验证了仅用 QEMU 启动、从源码重建、独立 SDK 编译及再次运行。共享底层的旧实验 `python lab.py test` 也通过，完成 137 次运行和 153 条命令。所有硬件行为仅在 QEMU 的 RV64 virt 机器验证。

- 只有同时保留 1.4.0 发行包时才能执行 `python -m native.tools.bench --runs 15 -o build/native/snapshot-bench-1.6.json` 跨版计时。结果包含启动 QEMU 的成本，快照自身的复制量应读取 `SNAP_STATS`。

## 9. 1.7 的跨启动调度经验

[Native 1.7.0](../dist/LongKernel-native-1.7.0.zip) 和 [独立 SDK 1.7.0](../dist/LongKernel-SDK-1.7.0.zip) 增加 [`ADAPT` 和 `HINT`](../native/sdk/ADAPT.md)。原有 50 个操作的调用方式不变。查看 1.6 及更早的报告请以对应版本 ZIP 中的 `dist/native/checks` 为准，工作区这一目录随打包更新。

- 内核仅在 `ADAPT` 入口查询经验。控制程序指定一个计划、非零阶段号、预算、目标与可选 `SIMILAR`。预测先在主核执行，失败回到入口，再用原计划的真实轨迹生成候选。每条最多 204 次派发，总尝试数最多 5。`ATTEMPT` 对应实际尝试顺序，`HINT(LAST)` 单独给出原计划的停止原因。只有原计划遇到可观察的故障、竞态、死锁或结果不符，并采纳了另一计划时才新增记录。
- 经验在任务组快照之外，`RESET` 不清空。保留最多 16 个键与计划。内核不选择文件名或写设备。`native/probes/common/hints.rs` 在 U 态导入导出，`native/tools/hints.py` 用 JSON 按内核镜像分开保存。`run --hints` 需配套程序。`adapt` 可用短归档，命中不预先复现反例。原 `rescue` 路径仍强制复现原故障。
- 默认匹配含逻辑指纹，`SIMILAR` 允许循环内不同数据共用相同调度建议。命中只代表该计划满足这一次的检查，不能证明原顺序仍有错或已修复源码。任务判据、发布结果和跨启动保留策略归外部控制器。

| 实验 | 结果 |
|---|---|
| [基础与回归测试](../dist/native/checks/report.json) | 44 份独立 ELF，75 次基础启动、45 次重放与分析、24 次自动恢复对照、36 次调度经验实验，共 180 次启动 |
| [调度经验](../dist/native/checks/learning.md) | 运行中连续处理 96 个请求，空表时回滚 2 次。换核数重启后直接命中 96 次。8 个归档场景双向切换单核和四核，10 组命中、6 组仍耗尽。人为改错的建议被替换 |
| [实时钟](../build/native/adaptive-wall-1.7.json) | 4 次从空表开始，32 次携带记录启动，覆盖 1 至 4 核。后者共 3072 个请求，全部一次通过且 QEMU 记录中没有非法指令 |
| [跨启动重放](../build/native/cross-boot-matrix-1.7.json) | 7 份归档共 11 个场景，1 至 4 核各三轮，132 次匹配。15 次定时器切分数量与原始记录不同 |
| [兼容旧程序](../build/native/compat-1.6.json) | 用 1.7 内核运行 1.6 归档中的原始 ELF，73 项基础测试结果符合预期 |
| [旧归档上的调度学习](../build/native/adapt-old-1.7.json) | 用 1.5 的 4 个场景与 1.6 的 6 个场景进行双向换核对照，共 40 次启动。20 组中有 8 组在第二次启动直接命中，其余 12 组两次都耗尽 |

本版内核 ELF 为 90,784 字节，比 1.6 增加 4 KiB。可载入段覆盖的静态地址范围为 2,764,800 字节，增加 8 KiB。每项调度经验为 24 字节，不含计数器和最后一次决策记录。`python lab.py lint` 和 `python lab.py test` 均通过，旧实验完成 137 次运行和 153 条命令。在带空格和中文的新目录离线试装两个发行包，验证了只用 QEMU 启动、从源码重建、独立 SDK 编译运行和跨启动恢复经验。所有执行结果均来自 QEMU RV64 virt。

## 10. 1.8 的可迁移读写约束

[Native 1.8.0](../dist/LongKernel-native-1.8.0.zip) 与 [独立 SDK 1.8.0](../dist/LongKernel-SDK-1.8.0.zip) 使用 ABI 1.8，新增 [INFER 和 RULE](../native/sdk/INFER.md)。原有 52 个操作号保持不变。工作区里的 `dist/native/checks` 由当前版本生成，过去版本的记录在对应版本 ZIP 内。

- `rules.rs` 为同一入口的原路径和获选路径比对字节范围、读写指令、读写者和数值。候选关系必须来自异常或退出值不符。同一位置和任务的原始失败要能在只改变一次读取返回值的对照分支上复现。没有同一前缀、没有唯一写入来源或有多个候选时不从这些证据学习。
- `guard.rs` 先保留赢家，`Versions::swap_trial` 交换入口与获选组，包括已有局部快照的关系图。`output_serial` 同步交换，结束后交换回来并释放槽。`ATTEMPT(i,2)` 标记普通、约束和诊断路径。末条路径可能是诊断，采纳编号始终读返回值 `b`。上限为 6 条路径 × 170 次派发，另有 1 条恢复事件。
- 角色以程序模板、启动入口、参数和当前程序位置匹配。规则表最多 16 条，每条 40 字节。每次最多应用一条，默认不参与其他操作。只在调度将要选读者且指定写入还没有发生时改派写者。外部控制程序用 `RULE` 导入导出并显式提交结果。`--rules` 文件绑定内核镜像，`--hints` 保留 1.7 的计划协议，两张表独立。
- `native/probes/precedence.rs` 演示跨核重启和任务换号。`refute.rs` 证实值随结果变化也可能由 RPC 决定。`infer.c` 用同一函数、不同参数区分角色，覆盖显式前缀、带符号字节、失效站点及再次学习。`native/tools/inference_test.py` 读取 QEMU 陷入日志，对照真实交付消息。

| 实验 | 结果 |
|---|---|
| [常规测试报告](../dist/native/checks/report.json) | 47 份独立 ELF。83 次基础启动，45 次重放和分析，24 次恢复对照，36 次调度经验对照，32 次约束推断，共 220 次启动 |
| [跨启动推断](../dist/native/checks/inference.md) | 计数时钟和实时钟，各从 1 至 4 核的每种布局独立学习一次，再分别换去其他三种布局。8 次学习导出的规则完全相同。24 次复用均首次通过，没有非法指令陷入 |
| [旧客户端](../build/native/compat-1.7.json) | 1.7 的 75 项原版程序测试都在 1.8 镜像上得到预期结果 |
| [重放矩阵](../build/native/cross-boot-matrix-1.8.json) | 7 份归档共 11 个场景，各用 1 至 4 核跑三轮。132 次匹配。15 次定时器切分数量与归档有别 |
| [独立 SDK 遍历示例](examples/order_sweep_18.rs) · [本地实测](../build/native/order-sweep-1.8.json) | 每次只用两任务学习一次。随后测试 2 至 8 个任务中读写者的 168 种编号排列，分别使用固定优先级、优先级继承、轮转、最早截止时间优先。每轮 672 次全部通过，其中 429 次需要改派，243 次原生顺序已符合。两种时钟、四种核数共 8 轮。已返回的消息序号和回收后的占用页数也分别核对 |

额外的遍历示例在工作区 `docs/examples` 中，可用 `python kernel.py run docs/examples/order_sweep_18.rs --kernel dist/native/LongKernel-rv64.elf --harts 4` 复测。各次仅改变这个受控程序的调度条件，无法据此推断其他负载的命中率。

内核 ELF 为 103,072 字节，比 1.7 增加 12 KiB。可载入段的静态地址范围为 2,793,472 字节，增加 28 KiB。页池和快照槽数不变。`python lab.py lint` 和 `python lab.py test` 通过，共 137 次运行和 153 条命令。在带中文和空格的新目录离线试装两个 1.8 包，验证只装 QEMU 时启动、从源码重建后运行 220 次启动测试、独立 SDK 编译和跨启动传递规则。仅在 QEMU RV64 virt 上验证。

## 11. 1.9 的动态依赖图与冲突试验

[Native 1.9.0](../dist/LongKernel-native-1.9.0.zip) 与 [独立 SDK 1.9.0](../dist/LongKernel-SDK-1.9.0.zip) 使用 ABI 1.9。新增 [GRAPH 和 GRAPH_INFO](../native/sdk/GRAPH.md)，保留前 54 个操作号。1.9 的原始报告以该版 ZIP 中的 `dist/native/checks` 为准。

- `INFER` 负责学习单条关系。`RULE(MERGE)` 按阶段、读者、地址和宽度合入，使一个读者能有多个不同的输入。`PUT` 仍整体替换该阶段和读者的记录。`GRAPH` 只绑定当前阶段与目标下可唯一匹配的就绪角色，最多 8 个任务、16 条边。组图、动态改派、冲突试验与删除决策均在内核中。用户态控制程序负责验收条件、`COMMIT` 与跨启动导入导出。
- 找出所有环上的边，比较移除边数最少的候选。一次最多暂时放开两条边，上限八种方案。九种及以上、需要三条及以上时直接报告 `LIMIT` 并回退。仅一个候选通过也必须核实实际写入来源和读写逆序，对其他候选分别做读值对照，再无干预复跑并核对轨迹和逻辑状态。多解或证据不足不删规则。已删除的规则可从上次 `GRAPH_INFO(ENTRY, i)` 找回。
- 各次试验从同一个检查点在主核串行执行。图调度遇到定时器中断后仍派发同一任务到下一次事件，继续计步和计时，避免两次试验在写入后、发消息前插入不同的等待事件。总计最多 17 条路径，每条最多 60 次派发。普通 `RUN` 仍沿用原策略。
- 淘汰只说明当前数据、目标与预算下有证据支持另一种顺序。规则表不随工作组回滚，删除发生在确认之后、外部提交之前。输入含义变化时，请由调用方分配不同阶段或存储不同的表。

| 验证 | 结果 |
|---|---|
| [基础与专项](../dist/native/checks/report.json) | 50 份独立 ELF，95 次基础启动。计入重放、恢复、调度经验、读写推断和图试验共 256 次启动 |
| [跨启动消环](../dist/native/checks/graph.md) · [原始记录](../dist/native/checks/graph.json) | 两种时钟、四种起始布局，共 8 组三次启动。3 条同时可行时不删，换输入后每组 3 个候选、2 个失败对照、1 次确认，再次换核后只需 1 次执行 |
| [独立八任务环](examples/ring_sweep_19.rs) · [本地记录](../build/native/ring-sweep-1.9.json) | 计数与实时钟、1 至 4 核共 8 轮，轮换任务编号、优先级与过时规则在表中的八个位置。64 个环共 512 个候选、448 个读值对照、64 次确认，逐一核对传递前驱和 512 条提交消息。每轮另测九个候选超限、同一角色重复、写者缺少输入时的回滚 |
| [原版 1.8 客户端](../build/native/compat-1.8.json) | 用 1.8 归档中的未重编译程序在 1.9 镜像上复测，83 项均符合预期 |
| [跨启动重放](../build/native/cross-boot-matrix-1.9.json) | 7 份归档中的 11 个场景，各用 1 至 4 核跑三轮，132 次匹配，其中 13 次定时器切分数量与归档不同 |

内核 ELF 为 111,264 字节，比 1.8 增加 8 KiB。可载入段的静态地址范围为 2,822,144 字节，增加 28 KiB。两个发行包经离线试装，覆盖仅 QEMU 启动、独立 C/Rust SDK 重编译、带中文与空格的目录以及源码重建后的 256 次启动。旧实验框架通过 `python lab.py lint` 与 `python lab.py test`，共 137 次运行、153 条命令。八任务环补充用例位于工作区 `docs/examples`，重现命令见第 5 节。以上测试均在 QEMU RV64 virt 完成。

## 12. 1.10 的条件依赖图

[Native 1.10.0](../dist/LongKernel-native-1.10.0.zip) 与 [独立 SDK 1.10.0](../dist/LongKernel-SDK-1.10.0.zip) 发布 [ABI 1.10](../native/sdk/README.md)，新增 [CONTEXT 和 CONDITION](../native/sdk/CONTEXT.md)，前 56 个操作号不变。旧 `GRAPH` 仍可删除过时规则，`CONTEXT` 在同一个表上按入口条件暂时放开规则。

- `INFER` 学习写者、读者和对应读写指令。`CONTEXT` 只在试验及确认完成后记录先读证据。保留的边要有真实写入来源，放开的边在初次学习时要实际先读。失败的早读需要用单读值对照复现。无环时可单独测试一条未知边，已匹配的可选边足以消环时也可以继续局部试验。
- 每条条件匹配目标单元和最多两个同一读者直接从入口读取的辅助字段，逐字节精确相等。表上限 48 条。过多输入、被改写的辅助值和不完整轨迹不能用来学习该边。所有匹配的必需边无环、其余边确定可选时，一次直接执行。失败从同一检查点重试，预测与实验分开记账。最多 18 次尝试，每次至多 56 次派发，主核串行执行。命中后仍验收实际结果。
- `CONDITION(READ)` 返回的规则索引只在当前表序下适用，内核中按规则身份关联。规则整体替换或删除时清除其条件，重排相同记录保持条件。`--conditions` 是独立控制程序选择的持久化协议，宿主只负责传递和检查数据。成功确认先于显式 `COMMIT`。原 `--rules` 不包含条件。
- 条件只反映已观测的字节组合，未对任意控制流、私有变量或未观测输入作推断。不同任务可以同时保有相反方向的依赖。相同阶段、读者和字节范围仍遵循 `RULE(MERGE)` 的单一写者约定。

| 验证 | 结果 |
|---|---|
| [基础与专项](../dist/native/checks/report.json) | 52 份独立 ELF，103 次基础启动。计入重放、恢复、调度学习与图试验共 288 次启动 |
| [跨启动条件图](../dist/native/checks/context.md) · [逐次记录](../dist/native/checks/context.json) | 6 组各 4 次启动，改变任务布局、表序、时钟和无关内容。先分别学到 A、B 就绪，再首次合并成 A+B 就绪并切回 A。后两次都一次通过，旧规则没有删除 |
| [三对双向约束](examples/conditional_pairs_110.rs) · [本地记录](../build/native/conditional-pairs-1.10.json) | 六条规则先合并。空条件下整图超出两条边的预算。分别学习三对任务，得到 12 个条件。全图再次组装，八种方向组合、四种策略、两个时钟与四种核数共 256 次直接通过 |
| [七任务组合](examples/condition_sweep_110.rs) · [本地记录](../build/native/condition-sweep-1.10.json) | 只用七种单一就绪现场，学习 28 个条件。每个读者需要同时满足两个标志。实测 127 种非空集合、四种策略、两个时钟与四种核数，共 4064 次直接通过，检查 28,448 条提交消息和各任务传递前驱。全不就绪时回滚 |
| [八任务容量检查](../build/native/limit-check-1.10.json) | 工作区附加试验覆盖空表 16 次尝试、错误预测 17 次尝试和下一次直接命中。超过 48 条时挤出最早写入的条件，清除条件保留原始规则 |
| [旧客户端](../build/native/compat-1.9.json) | 直接运行 1.9 发行包中的二进制程序，95 项符合预期 |
| [跨启动重放](../build/native/cross-boot-matrix-1.10.json) | 7 份归档、11 个场景、1 至 4 核各三轮，132 次匹配，其中 14 次定时器切分数量与原归档不同 |

内核 ELF 119,456 字节，较 1.9 增加 8 KiB。可载入段的静态地址范围 2,850,816 字节，增加 28 KiB。`python lab.py lint` 和 `python lab.py test` 通过，计 137 次运行、153 条命令。`docs/examples` 的组合遍历与 `build/native` 下的附加记录只在工作区中，两个发行包均附带 `switch.rs`、`gates.c` 和条件表传输示例。两包在带中文和空格的新目录内离线试装成功，包括仅 QEMU 启动、独立 C 与 Rust 编译、从源码重建并完成 288 次启动。全部测试基于 QEMU RV64 virt，未在实体板上验证。

## 13. 1.11 的常驻执行分支

[内核发行包](../dist/LongKernel-native-1.11.0.zip) 与 [独立 SDK](../dist/LongKernel-SDK-1.11.0.zip) 采用 [ABI 1.11](../native/sdk/README.md)。新接口见 [执行分支手册](../native/sdk/BRANCH.md)。已有 58 个操作号保持原值，新增 0x4c3b 至 0x4c3e。保留原学习算法。

- 分支表由主核持有。一个分支拥有工作组、任务寄存器与内存、同步关系、访问历史、输出序号、待发消息、虚拟块设备状态、父 ID 和来源轨迹头。控制程序选择何时运行哪个分支，内核负责分段执行和累计计费。执行分支与 `RACE` 的短期副核试跑分开。每个 ID 仅在一次启动内有效。
- 分支从主线或另一个分支复制。子分支共享初始物理页，获得控制程序明确指定的新预算。父分支销毁后子分支保留原父 ID。累计预算包括派发次数、经过时间、新分配页数和新增暂存消息。继承的待发消息仍占用每任务的队列容量。超时在陷入边界计量，可能略超上限。
- `BRANCH_CTL(ADOPT)` 替换主线，释放被选中的 ID，保留其余分支，旧快照仍可整组恢复。`COMMIT` 成功才清理所有旧分支和快照。上批未读或写盘出错时保留分支。设备写入失败只做尽力补偿。`RESET` 在卸载镜像前清空分支表，ID 计数继续增长。
- 补上首次派发前的副核初始化等待。1.10 发行包的 `budget.elf` 在旧内核三核和四核指令计时模式下触发原计时断言。副核装载 ELF 与主核第一次运行共用计时来源。修正后，旧版同一份 ELF 在新内核的四种核数下均通过。另用未剥离程序每种核数重复十轮。常规回归现覆盖全部四种核数。

| 验证 | 结果 |
|---|---|
| [全量回归](../dist/native/checks/report.json) | 58 份外部 ELF，154 次基础启动含 3 次预期拒绝，另有 185 次重放、分析、恢复及调度专项，共 339 次 |
| [分支用例](../dist/native/checks/branches.md) · [证据](../dist/native/checks/branches.json) | 基础回归中的 6 份分支程序分别用两种时钟和 1 至 4 核运行，共 48 次。包含出错后隔离、父子续跑、128 次槽位复用、队列忙与写盘出错重试、页及消息额度耗尽、满载 8 个快照与 8 个分支 |
| [七任务程序](examples/branch_sweep_111.rs) · [本地记录](../build/native/branch-sweep-1.11.json) | 每个任务追加一位数字并暂存一次输出。遍历 5040 个顺序，共创建 13699 个对象，同时最多 8 个。保留第 3991 号直到它的原记录被覆盖，再采纳并提交。8 种配置都只发布 `3 → 31 → 314 → 3142 → 31426 → 314265 → 3142657`，峰值 95 页，重置回到 51 页 |
| [原子操作附加测试](../build/native/branch-atomic-1.11.json) | 8 种配置下，无保留的 `sc.d.rl` 失败时新增 0 页。`amoadd.d.aqrl` 需要两页，给足后从同一 PC 重试。执行到一半暂停并采纳，主线接续得到 42，子分支用量仍为 0 |
| [旧客户端](../build/native/compat-1.10.json) | 1.10 发行包内的旧程序在新发行镜像上运行，103 次基础启动符合预期 |
| [跨启动重放](../build/native/cross-boot-matrix-1.11.json) | 7 份归档、11 个场景、1 至 4 核各三轮，132 次匹配，本轮计时中断切分次数也一致 |

内核 ELF 131,744 字节，较 1.10 增加 12 KiB。可载入段覆盖的静态地址范围为 3,063,808 字节，增加 208 KiB。页池总量仍为 48 MiB。`python lab.py lint` 和 `python lab.py test` 通过，计 137 次运行与 153 条命令。附加遍历、原子操作、旧版本兼容和三轮重放的结果存放在工作区，不计入 339 次发行回归。所有执行证据来自 QEMU RV64 virt，未在实体板上验证。

两个压缩包已在路径含空格和中文的新目录中通过离线试装。验证了仅用 QEMU 运行预编译程序、从源码重建内核并重跑 339 次启动、独立 SDK 编译 C 和 Rust 客户端，以及将 6 份分支客户端分别交给预编译内核运行。内核包共 228 个文件，SDK 包共 83 个文件。

## 14. 1.12 的执行分支合并

[内核与预编译 ELF](../dist/LongKernel-native-1.12.0.zip) · [独立 SDK](../dist/LongKernel-SDK-1.12.0.zip) · [合并协议](../native/sdk/MERGE.md) · [实验说明](../native/实验说明.md)

`BRANCH_MERGE=0x4c3f` 与 `MERGE_INFO=0x4c40` 都只向控制程序开放。另有 Rust `merge_set` 和 C `lk_merge_set` 传入 1 至 8 个分支 ID。原有 62 个操作号保持原值。学习算法没有改动。

- 主线、8 个快照和 8 个分支分别占用归属掩码的一位。按归属聚合最多 64 份执行摘要。复制时继承，合并时取并集，丢弃后合并归属相同的摘要。完整恢复重建主线已经包含的工作。历史不充分时保留现场并拒绝跨越该边界。只用主核，作用域是本次启动。
- 两端只比较各自新增的变化。同一共享字里不同字节可以各自写入。即使写后又恢复原值，也不能当作没写过。静态数据的私有页、寄存器、任务的等待和唤醒、锁及向量时钟、磁盘缓冲、消息和 elapsed 需要一并接入。竞态检查仍然是 64 位字级，合并时只替换实际改写的 32 位半字释放时钟。
- 严格预览为默认。`SERIAL` 保持旧读先于相应写入。`BEST` 以完整来源为单位，在最多 255 种组合中优先保留更多已变化任务，再比较消息、来源数和掩码。`APPLY` 当场重算，先用借用的任务视图检查输出和死锁。通过后每个选中来源增加一条 `BRANCH_MERGE` 事件，主线和来源各有一个可追溯的头。输入 ID 用后失效，其他来源保留。`COMMIT` 仍是发布边界。
- 回归中查到两种只看最终状态会遗漏的依赖。其一，把读旧值的分支排到写者之前，保存合并结果，整组回滚后只采用写者。此时再次导入保存结果应拒绝，即使读者没有消息。内核把旧读证据随尚存的写者副本传递。其二，另一把锁上的新等待者会通过优先级继承改变锁交接。实际对照从任务 3 改选任务 2，内核现在沿全部竞争者的反向等待链检查优先级和期限。

| 验证 | 本轮记录 |
|---|---|
| [常规启动](../dist/native/checks/report.json) | 69 份外部 ELF。234 次基础启动含 3 次预期拒绝。185 次原有专项，8 次合并图对照，共 427 次 |
| [合并矩阵](../dist/native/checks/merges.md) · [原始记录](../dist/native/checks/merges.json) | 10 个常规客户端各 8 次，已计入 234。跨代实验每次检查 500 个前缀。满载实验中 8 个分支写完 8192 字节，逻辑指纹与直接执行相同，按序交付 64 条消息。总占用从 84 页到峰值 1424 页，重置后回到 84 页 |
| [四任务全图重跑](../build/native/merge-all-1.12.json) | 对 12 个可能的读写关系枚举 4096 张图。每种配置 543 张可全选，3553 张有环。8 种配置合计 32768 次判定、95272 条消息。常规矩阵把这 4096 张图分配给不同启动 |
| [八分支批量对照](examples/merge_sweep_112.rs) · [记录](../build/native/merge-sweep-1.12.json) | 每种配置各比较 512 组任务数、读写关系和消息数不同的候选。用户态逐步重演 86883 个前缀，选中 1431 条来源、2318 项任务变化和 3611 条新增消息。每组检查落选 ID、发布顺序和资源回收 |
| [交叠历史](examples/merge_layers_112.rs) · [记录](../build/native/merge-layers-1.12.json) | 4 个原始工作分别组成 3 个历史交叠的来源及一条主线。每种配置 2048 组，6144 次单来源检查。396 组全选、817 组部分选中、835 组没有可选来源。独立核对旧读、输出顺序和去重计时 |
| [旧版兼容](../build/native/compat-1.11.json) | 使用 1.11.0 包内原有客体和本轮内核运行 154 个基础案例，含 3 次预期拒绝 |
| [跨启动重放](../build/native/cross-boot-matrix-1.12.json) | 7 份归档、11 个场景、1 至 4 核、3 轮共 132 次匹配，计时中断切分次数一致 |

内核 ELF 为 164,512 字节，可载入段覆盖 3,252,224 字节，分别比 1.11 增加 32 KiB 和 184 KiB，原有 48 MiB 页池未扩大。`python lab.py lint` 与 `python lab.py test` 通过，137 次运行、153 条命令。四任务全图重跑、八分支批量、交叠历史、兼容性和三轮重放为额外工作区实验，不累计到 427 次中。所有验证均在 QEMU RV64 virt 上完成。测试覆盖限定的内存和设备模型，未验证实体板或外部 I/O 的断电原子性。

[离线试装记录](../build/native/release-test-1.12.txt)来自 `python -m native.tools.release_test`。在含空格与中文的新路径先仅用 QEMU 启动预编译 ELF，再离线重建并跑完 427 次启动。独立 SDK 编译和运行了两段手册示例、10 个常规合并客户端及带 4096 张图输入的独立对照客户端。内核包 260 个文件，SDK 包 97 个文件。

## 15. 1.13 的分支内部因果裁剪

[内核包](../dist/LongKernel-native-1.13.0.zip) · [独立 SDK](../dist/LongKernel-SDK-1.13.0.zip) · [接口与限制](../native/sdk/PARTIAL.md) · [实验说明](../native/实验说明.md)

- `BRANCH_MERGE` 加 `PARTIAL` 后，内核在每个候选的实际执行顺序里查找冲突及受影响的后续工作。直接覆盖可以替换失效的生产者。已合入的共同覆盖仍会生效，先前被覆盖的写入不能在下一次合并中越过它。锁、RPC、等待者优先级、块队列和时钟观察也参与判断。原有调度学习算法保持不变。
- `MERGE_INFO` 可以查询 `CUT`、`PIECE`、`LINK`、`DETAIL`、`TOTAL` 及 `PARTIAL_LIMITS`。报告按值保存，索引不依赖来源是否仍存活。应用前重算，按需恢复任务前缀和访问历史，主线工作固定在前。被采用的来源 ID 整体消耗，即使只贡献了一个片段。发布消息和提交设备写入仍须显式 `COMMIT`。
- 最细边界是记录的派发。内核不拆开一次派发内的指令，也不推断用户数据中未被内核观察到的意义。中断前没有共享写入、同一任务在同一次调用中立即续跑时，可随失败动作一起撤回。缺少个别派发的状态时从该处裁剪。某条来源缺少整段历史时保守拒绝。明细区有 512 项，另存 32768 次共享访问、16384 个 64 字节块和 1024 份任务上下文。
- `BEST` 搜索不同的来源排列。5 条以内能够枚举每种来源顺序，6 至 8 条最多试 256 种顺序。不会枚举任意的片段组合或跨来源逐指令交错。相同归属、顺序和资格的全部候选只算一次，优先给较小 ID 记账。单看轨迹头无法作等价判断，`CREATE` 改变轨迹头，`START` 能在相同头下改变任务。

| 验证内容 | 结果 |
|---|---|
| [正式启动记录](../dist/native/checks/report.json) · [部分合并实验](../dist/native/checks/slices.md) · [原始数据](../dist/native/checks/slices.json) | 80 份独立 ELF，314 次基础启动含 3 次预期拒绝、80 次整条合并和 80 次部分合并。加 185 次原有专项、8 次整条合并图对照和 8 次部分合并图对照，共 515 次 |
| [7 个独立任务](../native/probes/slice.rs) · [保留前缀](../native/probes/prefix.rs) | 一份分支的 8 个工作中有 1 个已经与主线冲突，接收其余 7 个。另一个任务写满 16 个私有页的不同位置，丢弃会得到 666 的后缀，两次从早期状态续跑都得到 42。最终交付 99、10、32、42 |
| [六任务全图](../build/native/slice-full-1.13.json) | 每种配置分别检查 32768 张前向依赖图。8 种配置、16 次启动共检查 262144 例。保留 376008 个任务，排除 262144 个直接冲突和 934712 个下游任务。78120 例没有独立成果。另以图可达性核对了全部参考输入 |
| [真实时间复测](../build/native/slice-repeat-1.13.json) | 10 个部分合并程序在 1 至 4 核各运行 8 轮，合计 320 次启动。每次检查退出码和串口断言，保留客户端及内核镜像摘要 |
| [多段续跑](examples/slice_phases_113.rs) · [独立重跑记录](../build/native/slice-phases-1.13.json) | 每种配置 4096 组，每组 4 个任务各 3 段。保留 28106 条消息，7261 个任务部分完成，53 组没有可保留工作。整组恢复后直接运行期望前缀，再与合并及继续执行后的两个逻辑指纹分别对照。最终核对每种配置 49152 条消息 |
| [三来源顺序](examples/slice_orders_113.rs) · [记录](../build/native/slice-orders-1.13.json) | 每种配置 2048 组，以用户态独立枚举 12288 个次序。核对 6243 个保留任务和 3111 个部分采用的来源。562 组比按编号直接处理保留更多任务 |
| [满载接入](examples/slice_capacity_113.rs) · [记录](../build/native/slice-capacity-1.13.json) | 同时保留 8 份快照与 8 个分支。一次分别导入 8 份条带写，一次从同一份工作的 8 个副本中只计 7 个新任务。两轮均覆盖 8192 个共享字节，核对 128 条有序消息。物理峰值 1553 页，重置后回到 85 页 |
| [等价来源去重](../build/native/slice-duplicates-1.13.json) | 同一四核满载 ELF 交替测试优化前后的两个镜像，各计时模式每版 5 次。整次 QEMU 启动耗时中位数，`wall` 从 2.8069 秒降至 0.5133 秒，`count` 从 5.0174 秒降至 0.7824 秒。含启动、验证和其他并行测试负载，只说明这一组大量重复来源的样本 |
| [1.12.0 程序兼容性](../build/native/compat-1.12.json) · [旧四任务图](../build/native/merge-all-1.13.json) | 不重新编译上一版客户程序，重跑 234 个基础用例，含 3 次预期拒绝。原 64 个 ABI 操作号保持原值。旧四任务图在 8 种配置下共检查 32768 例、95272 条消息 |
| [旧八分支选择](../build/native/merge-sweep-1.13.json) · [交叠历史](../build/native/merge-layers-1.13.json) | 每种配置分别 512 组、2048 组，结果与上一版相同。两组测试启动基线为 53、54 页，峰值 126、86 页，运行期间相对基线增长仍是 73、32 页 |
| [跨启动重放](../build/native/cross-boot-matrix-1.13.json) | 7 份归档、11 个场景、1 至 4 核、3 轮共 132 次匹配，计时中断切分次数一致 |

表中全图重跑、真实时间复测、工作区附加程序、旧客户端兼容性及三轮重放不累计进 515 次。`python lab.py lint` 与 `python lab.py test` 通过，共 137 次运行、153 条命令。镜像采用 RV64IMAC，内核 ELF 为 197280 字节，可载入段覆盖 7974912 字节。相对 1.12 增加 32768 字节文件体积和 4722688 字节载入范围。因每个末级页表映射 2 MiB，覆盖内核需要的末级页表从 2 页增至 4 页。48 MiB 物理页池未扩大。以上均在 QEMU `virt` 下验证，尚未验证实体板或设备跨扇区断电原子性。

[离线试装记录](../build/native/release-test-1.13.txt)来自 `python -m native.tools.release_test`。在含中文和空格的新路径先仅用 QEMU 启动预编译镜像，再离线构建并跑完 515 次启动。独立 SDK 另外编译并启动了两份手册的 4 段示例、20 个常规合并客户程序和两种输入图对照程序。内核包 295 个文件，独立 SDK 包 112 个文件。

[验证清单](../build/native/verification-1.13.json)包含内核镜像、两个发行包、正式报告、离线试装记录和 11 组补充实验的 SHA-256 摘要。优化前后的重复来源对照分别保留两个镜像的摘要。

## 16. 1.13.0 审查修复与底层加固（2026-12-20）

保留 ABI 1.13 全部 64 个操作号、现有探针语义与 `.lkr` 重放兼容性，修复代码审查发现的 P0/P1 问题并完成栈帧与 `.bss` 瘦身：

- **硬件与并发语义修复**
  - **RVWMO IPI 唤醒屏障**（`kernel/src/start.S`、`native/src/parallel.rs`）：接收端 `m_ipi_trap` 写 `CLINT_MSIP` 后补 `fence io, rw`，`wait()`/`wait_all()` 在 `clear_ipi()` 与 `phase.load(Acquire)` 之间补 `fence(SeqCst)`。
  - **精确 `LR`/`SC` 预留与 `.aq`/`.rl` 透传**（`native/src/group.rs`、`native/src/emulate.rs`、`native/src/history.rs`）：以 `(lr_offset, lr_width)` 替代 `lr_word` 做精确地址和宽度匹配，写入按字节区间重叠失效，完整保留 `LR.rl` / `SC.aq`。在 `native/probes/subpage.rs` 新增错位地址（`lr.w` + `sc.w +4`）与错宽（`lr.w` + `sc.d`）回归断言。
  - **VirtIO-MMIO v2 PLIC 清中断与规范复位**（`native/src/virtio.rs`）：等待 `used.idx` 循环内及时 claim/complete 杂散或非目标中断（仅 `c == st.irq` 时清设备中断并累加 `plic_irqs`），校验 `used.ring` 完成描述符 ID 为 `0`，`init()` 增加复位等待并在置 `ST_DRIVER_OK` 前检查容量、失败路径写 `ST_FAILED`。
  - **其他底层修复**：`kernel/src/uart.rs` `print()` 加自旋锁防止并发 panic 交错输出；`native/src/parallel.rs` 拒绝无 `FIRST` 的 `policy::BUG` 并改用 `wrapping_sub`；`native/src/execute.rs` 定时器改用 `wrapping_add`；`native/src/memory.rs` 增加 `Pool::index` 边界断言并在 `Shared::import` 开头释放旧页。
- **`CONTEXT`、合并因果与指纹一致性**
  - **`CONTEXT` 失败预测淘汰**（`native/src/rules/conditions.rs`、`native/src/rules/graph.rs`）：新增 `forget_pattern`，在 `RETRY` 结束时清理未覆盖或字段掩码不同的失败预测条目，避免坏条件永久滞留。
  - **防止失败 syscall 污染合并日志**（`native/src/ipc.rs`）：将 `d.call()` 与 `d.queue()` 下沉至参数/状态校验通过后执行。
  - **`policy::RR` 锁交接保守标记**（`native/src/ipc.rs`）：存在 `>= 2` 个等待者且策略为 `RR` 时标记 `d.observed = true`，防止无关 `cursor` 变化导致合并错序。
  - **局部回滚零页回收**（`native/src/versions.rs`）：`RESTORE` 后若快照未分配的共享页被清成全零则立即释放帧，保证 `DIGEST(0)` 规范性。
  - **部分合并冲突地址**（`native/src/branches/merge/partial.rs`）：保留更小的冲突地址而不被后续更大地址覆盖。
- **栈崖消除、栈底金丝雀与 O(1) `Flow::reset`**
  - 将 `Report`、`Draft`、两个工作 `Delta` 及 `seen` 移出栈帧并就地复用 `.bss` 静态区，`main.rs` 在每核 128 KiB 栈底写入 `STACK_CANARY` 并在 `handle_trap` 入口校验。
  - `native/src/branches/merge/partial/flow.rs` 以 `gen` / `shared_gen` 替代每次全量清零 `shared[8192]`。
- **`.bss` 结构瘦身（零功能与容量损失）**
  - `parallel::LANES` 由 `[Lane; 4]` 改为 `[Lane; 3]`（去掉闲置的 `LANES[0]`）；
  - `Trace` 改为按核分配（Hart 0 为 `1024`，副核为 `257`）；
  - `Pool::refs` 按核分配且 `Pool::hashes` 仅 Hart 0 持有；
  - `branches::images` 的 `PatchArena` 改用结构数组（消除每槽 12 B 对齐填充），`Context` 改用不含 `Pages` 的 `SavedTask`。

| 指标 | 修复前（v1.13.0 原版） | 修复后（v1.13.0 加固版） | 变化 |
|---|---:|---:|---:|
| `.bss` | 7,251,968 B (7,082.0 KiB) | 5,909,968 B (5,771.5 KiB) | **-1,342,000 B (-1.28 MiB / -18.5%)** |
| 常驻内核末尾地址 | `0x8079b000` | `0x80654000` | **-1.28 MiB** |
| `Slices::evaluate` 栈帧 | 39,104 B (38.2 KiB) | 2,704 B (2.6 KiB) | **-93.1%** |
| `Core::branch_merge` 栈帧 | 28,528 B (27.9 KiB) | 3,184 B (3.1 KiB) | **-88.8%** |
| 峰值调用链（`handle_trap→branch_merge→evaluate→order`） | 70,144 B (68.5 KiB) | ~8,416 B (~8.2 KiB) | **-88.0%** |
| 内核剥离镜像大小 | 197,280 B | 201,376 B | +4 KiB（1 页对齐） |

验证结果：`python native/tools/header.py`、`python kernel.py fmt`、`python kernel.py lint`、`python lab.py lint` 全 0 警告；`python lab.py test` 通过（137 次运行 / 153 条命令）；`python kernel.py pack` 全量通过（**314 次基础启动、80 份外部 ELF、515 次总启动**），并刷新 `dist/LongKernel-native-1.13.0.zip`（295 文件，2,632,104 B）与 `dist/LongKernel-SDK-1.13.0.zip`（112 文件，227,814 B）。

## 17. 1.13.1 的因果记录、局部恢复与内存占用（2026-12-21）

[内核包](../dist/LongKernel-native-1.13.1.zip) · [独立 SDK](../dist/LongKernel-SDK-1.13.1.zip) · [部分合并语义](../native/sdk/PARTIAL.md) · [验证清单](../build/native/verification-1.13.1.json)

本节以第 16 节的加固版为基线。第 15 节的验证清单记录更早的同名发行物。核对基线时以加固版内核镜像的 SHA-256 `16c2e5e8f6d31a40705ef42ec9b2bff8bbafba2dffa62f17c531726c8ee11c30` 为准。两份 1.13.0 压缩包保留。当前 `dist/native` 目录随 1.13.1 更新。

### 同一份外部程序在两版内核上的结果

四核下分别使用 `count` 和 `wall`。三个新断言在加固版都能触发，在 1.13.1 都通过。见[镜像和客户端摘要、串口输出](../build/native/before-after-1.13.1.json)。

| 场景 | 1.13.0 加固版 | 1.13.1 |
|---|---|---|
| [满队列观察](../native/probes/slicequeue.rs) | 写满 8 项的任务被撤销后，另一个任务仍能把基于 `FULL` 的消息 666 带回主线。局部回滚也漏掉该任务 | `CAUSE` 报告 `DISK`，失败请求不增加扇区掩码。先前写入被裁掉时返回 `FLOW_QUEUE`，主线刷空共同队列时返回 `QUEUE`。独立消息 42、55 保留，重新执行写入时队列长度为 1 |
| [同页独立零值写入](../native/probes/history.rs) | 按内容清理全零页会丢掉保留任务已分配的页，两个共享页的用例中 `DIGEST(0).e` 从 14 变成 12 | 用快照之后的写入者判断哪些页可以整体恢复，其余页按字回退。访问历史最后一个不同的字恢复后可以共享原页。指纹、页数、保留快照内容与直接执行一致 |
| [轮转锁交接](../native/probes/slicesync.rs) | 两名等待者竞争时，无关任务先执行会导致 `OBSERVED`，整条和部分合并均遭拒绝 | 释放前调度器已将游标推进到当前任务的下一位。解锁与退出交接均保留任务 1 和 2，和直接执行指纹相同。新增等待者仍触发锁冲突 |

`FULL` 只观察容量。两个任务可以观察同一满队列，丢弃其中一个观察也不改变后续刷新。无效地址或扇区号在检查容量前返回 `RANGE`。局部恢复沿用保守的整条磁盘队列关系，部分合并仍以派发为最细边界。没有增加系统调用，也未修改调度学习算法。

### 空间和生命周期

| 指标 | 1.13.0 加固版 | 1.13.1 |
|---|---:|---:|
| 剥离后的内核 ELF | 201,376 B | 205,472 B |
| `.bss` | 5,909,968 B | 5,380,704 B |
| 载入段覆盖范围（含栈） | 6,635,520 B | 6,111,232 B |
| `__kernel_end` | `0x80654000` | `0x805d4000` |
| 每核用于内核映射的末级页表 | 4 页 | 3 页 |

- [副核交接](../native/src/parallel.rs)在发布 `DONE` 前转交整个轨迹缓冲区，下一次收到 `PREPARE` 才取回。主核环保存 1024 条。每个副核有 256 条，覆盖一次试跑最大派发数。序号仍从 1 开始。满载之后再跑 1 步和 0 步，旧尾部不可读，采纳时只接入本次实际派发。
- [派发镜像](../native/src/branches/images.rs)用枚举保存互斥的整组锁状态或 512 字节的扇区。写完扇区立即退出时可一次释放 8 把锁并唤醒 7 个任务。各任务验证整扇区，交接后的指纹与直接执行一致。保留 512 条明细、32768 次共享访问、16384 个私有块、1024 份任务上下文，48 MiB 页池不变。
- [共享区原子操作](../native/probes/subpage.rs)增加四字节预留的正反例。偏移 3 的单字节写入会让 SC 失败，偏移 4 的写入允许成功。没有新 LR 的下一次 SC 失败。计时器中断仍可清除预留。

### 验证记录

- [正式报告](../dist/native/checks/report.json)覆盖 81 份独立 ELF。322 次基础启动含 3 次预期拒绝、80 次整条合并、88 次部分合并。加原有 185 次专项与两类图各 8 次启动，共 523 次。
- [离线试装](../build/native/release-test-1.13.1.txt)在含中文和空格的新目录中先只用 QEMU 启动，再从源码重建并跑完 523 次启动。Zig 在沙箱内冷编译 `budget.c` 报 `Unexpected`，使用本地离线缓存在沙箱外复测通过。独立 SDK 验证含 C 与 Rust 手册示例、21 个合并示例和两种图对照程序。
- [兼容性输入](../build/native/abi-compat-1.13.1/inputs.json)与[兼容性报告](../build/native/abi-compat-1.13.1/checks/report.json)直接使用 1.13.0 加固版的 80 个原始 ELF 和归档中的调试模块，另加本轮的 `slicequeue`。全部 523 次通过。旧版 314 个基础用例的参数和顺序都保留，C 头文件与 Rust 操作号文件无变化。
- [六任务前向图](../build/native/slice-full-1.13.1.json)在 1 至 4 核和两种时钟下分别遍历全部 32768 张图，共 262144 例，保留 376008 个任务，排除 934712 个下游任务。[四任务图](../build/native/merge-full-1.13.1.json)共 32768 例，核对 95272 条消息。[跨启动重放](../build/native/cross-boot-matrix-1.13.1.json)共 132 次匹配。
- [局部回滚枚举](examples/rollback_sweep_113.rs)覆盖 4 种初始页分配、3 种写入模式和 63 个非空回退集合，每种配置 [756 组](../build/native/rollback-sweep-1.13.1.json)。[队列枚举](examples/slice_queue_113.rs)覆盖所有合法的起始长度及追加数量，每种配置 [45 组、180 次预览](../build/native/slice-queue-1.13.1.json)。两项均与只执行保留工作的结果比较。
- [代数回绕](examples/slice_generations_113.rs)先留下失效写入，再用无关分支推进计数器。每种配置连续 [131072 次预览](../build/native/slice-generations-1.13.1.json)，两次越过 16 位计数范围后，独立读者仍可合入，主线在预览期间不变。
- [前缀续跑](../build/native/slice-phases-1.13.1.json)、[三来源排列](../build/native/slice-orders-1.13.1.json)、[八分支选择](../build/native/merge-sweep-1.13.1.json)和[交叠历史](../build/native/merge-layers-1.13.1.json)的保留结果与上版对照一致。[满载实验](../build/native/slice-capacity-1.13.1.json)同时使用 8 份快照、8 个分支，覆盖 8192 字节和 128 条消息。峰值 1552 页，重置后 84 页。
- [72 次针对性启动](../build/native/regression-1.13.1.json)重复验证队列、交接与恢复。[352 次真实时间复测](../build/native/slice-repeat-1.13.1.json)在 1 至 4 核各跑 8 轮全部 11 个部分合并示例。[80 次多核专项](../build/native/trial-repeat-1.13.1.json)覆盖 48 次反复交换与采纳、32 次试跑、竞态、取消和原子操作检查。

[验证清单](../build/native/verification-1.13.1.json)收录两版内核的大小和摘要、当前两个发行包、正式报告、离线记录、兼容性输入与报告，以及 15 组共 736 次补充启动。其中 6 次故意在加固版上复现问题。附加测试、离线试装和旧客户端复测均单独计数。早期实验内核通过 `python lab.py lint` 和 `python lab.py test`，计 137 次运行、153 条命令。以上均为 QEMU `virt` 实验结果，未在实体板验证。

## 18. 1.14.0 按目标提取与增量执行

[SDK 调用和边界](../native/sdk/DERIVE.md) · [内核入口](../native/src/branches/derive.rs) · [独立 Rust 程序](../native/probes/derive.rs) · [独立 C 程序](../native/probes/derive.c)

### 控制权与生命周期

外部程序调用 `BRANCH_DERIVE(source,goal,key,detail,max_steps,budget_us)`。`PLAN` 只预览原执行的依赖。正式构建从最新主线复制工作组，在主核按原先的相对顺序处理。结果占一个普通分支槽，有新的 ID。主线和来源仍在原位。需要继续运行时按原分支接口设置预算并恢复，需要接纳时显式采纳或合并。`COMMIT` 仍是消息与设备写入的发布点。

`DERIVE_INFO` 返回每个片段的原事件、复用或重做决定、遇到的首个不同字节、指向消费者的证据、目标标记与实际计费。报告不借用分支资源。删除来源和结果、采纳、合并与提交后仍可查原报告，下一次有效请求或 `RESET` 会替换它。控制器继续通过寄存器和 `ecall` 发起操作。工作任务无权执行这两个操作。

### 内核所做的判断

- [逆向选择](../native/src/branches/derive/plan.rs)接受整段、某次输出、某值及标签、任务正常退出、共享地址区间、成功回复或扇区。按字节找最后的生产者，追踪任务前缀、锁、捐赠、RPC、已刷入批次、队列占用与可观察时钟。一次任务派发有多个输入时全部参加选取。仅保留其中一个后继作为可查询的路径示例。
- [正向重建](../native/src/branches/derive/replay.rs)按访问次序比较输入。同一段内读到自己的写时用本段新值。缺少原子读改写的前值时重新派发。每当读值改变或任务续接状态已改变，就通过原调度、页表和陷入路径进入 U 态执行。重做过的任务后续片段也重做。其他任务可以在输入重新相同的位置恢复复用。
- [共享记录](../native/src/branches/images.rs)按引用计数保留只读操作链和私有块增量。任务上下文、等待关系、交接、返回值、输出编号、块缓冲和竞态证据按当前现场建立。`REUSE` 轨迹指回原事件，真实计费以 `COST` 为准。原有 512 行、32768 次共享操作、16384 个私有块与 1024 份上下文的容量不变，额外记录至多 4096 个原子前值。
- [改变地址](../native/probes/reroute.rs)时，按目标构建会撤销本轮，用实际读集合修订依赖，重新从主线开始。步数和时间连续计费，最多 8 次修订。写地址集合或事件形状对不上、历史不够、必要任务与主线独立推进的任务重叠、资源不足等情况保守拒绝。全局轨迹、已发 ID 和累计分配计数保留失败尝试的痕迹。
- 构建表示在当前主线之后执行选中的工作。原有写入可能覆盖主线数据。它与 `PARTIAL` 的兼容性语义不同。提取保留产生目标的整个执行前缀和随附效果，粒度受派发与合并记录限制。没有跨启动复用任意用户执行镜像的约定。

### 实测边界和开销

| 内核 | 1.13.1 | 1.14.0 |
|---|---:|---:|
| 去符号 RV64 ELF 字节数 | 205472 | 221856 |
| `.text` 字节数 | 180224 | 196608 |
| `.bss` 字节数 | 5380704 | 5501312 |
| `.stack` 字节数 | 524288 | 524288 |
| 从 `0x80000000` 起的静态映射末端 | `0x805d4000` | `0x805f6000` |

内核静态范围增加 136 KiB。主核分支表仍有 8 个槽，工作页池范围仍为 48 MiB。[满载对照](../build/native/slice-capacity-1.14.0.json)同时持有 8 份快照、8 个分支、8192 字节和 128 条消息，峰值 1552 页，重置后 84 页。

[计费程序](examples/derive_cost_114.rs)用任务 1 做整数除二，任务 2 读入结果后执行指定轮数的依赖运算。以任务 2 退出为目标。每组直接执行和增量执行配对 9 次，逐次比较逻辑指纹与页数。下表是单核 `count` 模式每组 9 次的中位计时单位。直接执行取 `BRANCH_RUN.f`，不含创建空分支的时间。增量执行取 `DERIVE_INFO(COST,0).d`，含选取依赖和建分支。两列都不含预先取得来源分支的成本。

| 轮数 | 输入变化 | 直接执行 | 增量执行 | 增量执行实际派发 |
|---:|---|---:|---:|---:|
| 0 | 10 → 11 | 2352 | 6655 | 1 |
| 2048 | 10 → 11 | 4155 | 6655 | 1 |
| 120000 | 10 → 10 | 118087 | 6756 | 0 |
| 120000 | 10 → 11 | 118087 | 8180 | 1 |
| 120000 | 10 → 12 | 118087 | 124538 | 12 |

[八组核数和时钟配置的记录](../build/native/derive-cost-1.14.0.json)包括全部 648 对测量。长计算能保留时可节省派发。短计算或全部重做时，检查和建分支可能更贵。`wall` 受宿主负载、翻译缓存和运行顺序影响。这组数据只反映本地 QEMU 上这个例子，未测真实硬件性能。

### 额外程序

- [动态读地址](examples/derive_routes_114.rs)遍历四项指针表的全部 256 种内容和 16 组入口变更。目标先读第一个位置，再由该值决定第二个位置。另有一个任务预先覆盖四个位置并发出 777，后来的盲写使这份工作可以整个略过。每种配置 4096 组中，1216 组不需修订、1152 组修订一次、1728 组修订两次。核对任务集合、修订数、输出与直接派发的逻辑指纹。[共 32768 组](../build/native/derive-routes-1.14.0.json)。
- [跨版本工作程序](examples/derive_modules_114.rs)以 1.14 控制程序装入 1.13.1 原包的 `racer-c.elf` 和 `consumer.elf`，无需修改工作程序。相同输入时零派发即可提取。输入改变后，C 写者和 Rust 读者重新运行，输出从 1 变为 2。换用 `observer.elf` 并提供一个字节启动输入，旧程序要求读到 1，重做时的用户态异常只令新分支构建失败。[共 16 次](../build/native/derive-modules-1.14.0.json)。
- [共同前缀](examples/derive_prefix_114.rs)先在分支发一条消息，再让主线通过采纳或整条合并拥有同一前缀。按任务内序号提取第二条，跨多次完整快照恢复再次求值。全量有冲突时，只求目标仍可成功。工作组有新进展后以整条或部分合并接收结果，依次收到 `7,99,55,66,新中间值,目标值`。[8 次启动、96 组、576 条消息](../build/native/derive-prefix-1.14.0.json)。

### 直接启动与发布

在已配置 QEMU 的工程目录内，以下命令直接把内核放在 `-kernel`，把外部控制程序交给 `-initrd`。入口分别是 `0x80000000` 和 `0x40000000`。两份 RV64 ELF 各自独立链接，不依赖宿主 Python 进行内核决策。

```powershell
.\.tools\qemu\qemu-system-riscv64.exe -machine virt -cpu 'rv64,sstc=true' -accel 'tcg,thread=single' -smp 4 -m 128M -bios none -nodefaults -no-reboot -display none -monitor none -nic none -serial stdio -kernel dist/native/LongKernel-rv64.elf -initrd dist/native/probes/derive.elf -icount 'shift=3,sleep=off'
```

[直启记录](../build/native/bare-derive-1.14.0.log)中，原输入为 10。再次写入 10 时全部 39 次派发可复用。改为 11 时复用 37 次、真实派发 2 次，结果仍为 42。改为 12 时复用 2 次、真实派发 37 次，结果改为 50。每轮的独立结果 55 都保留。另在[正式报告](../dist/native/checks/report.json)单核、四核 `count` 下，QEMU 对任务 5 的 `YIELD` 指令各记录 224 次实际陷入，与三轮原始执行、三轮直接对照和一轮真实重做吻合。

- [Native 包](../dist/LongKernel-native-1.14.0.zip) 325 项，[独立 SDK](../dist/LongKernel-SDK-1.14.0.zip) 124 项。核对压缩包 CRC、原始文件和包内文档链接。内核和用户 ELF 均为静态链接的 RISC-V 可执行文件。正式测试共 603 次启动，其中 394 次基础启动含 72 次新增场景与 3 次预期拒绝，原有重放、恢复、学习及条件图共 185 次，三类图各另用 8 次启动。
- [离线试装](../build/native/release-offline-1.14.0.log)在带中文与空格的新目录内通过。先只安装 QEMU 运行预编译镜像，随后从源码重建并重跑 603 次启动，最后单独编译 SDK 中的例子、手册 C 和 Rust 完整示例以及三组图对照。首次在沙箱内冷编译 `budget.c` 时 Zig 报 `Unexpected`，改用同一批本地缓存在沙箱外完成复测。
- [兼容性输入](../build/native/abi-compat-1.14.0/inputs.json)取 1.13.1 发行包内的 81 份原始 ELF 和归档调试模块，另加 10 个新程序。[兼容性回归](../build/native/abi-compat-1.14.0/checks/report.json)通过 603 次启动。保留先前 322 个基础用例的参数与顺序。原有 C 头文件的 74 个内联函数内容不变，既有常量中只变更了 `ABI_MINOR`。原始 1.13.1 串口记录和报告仍在[上一版归档](../dist/LongKernel-native-1.13.1.zip)内。
- [增量执行全部前向图](../build/native/derive-full-1.14.0.json)在 `count` 和 `wall`、1 至 4 核各遍历同一批 32768 种六任务拓扑。共 262144 个实例。1196856 个入选任务中，825656 个需要重做，371200 个可以完全复用。另用[216 次多线程启动](../build/native/derive-repeat-1.14.0.json)按不同顺序重复执行 9 个独立程序。该枚举只覆盖指定的前向图与计算函数。
- [整条合并](../build/native/merge-full-1.14.0.json)共 32768 例，核对 95272 条消息。[三轮跨启动重放](../build/native/cross-boot-matrix-1.14.0.json)复核 7 份归档的 11 个场景，1 至 4 核合计 132 次匹配。
- [局部回滚](../build/native/rollback-sweep-1.14.0.json)、[磁盘队列](../build/native/slice-queue-1.14.0.json)、[代数回绕](../build/native/slice-generations-1.14.0.json)、[前缀续跑](../build/native/slice-phases-1.14.0.json)、[三来源排列](../build/native/slice-orders-1.14.0.json)、[八分支选择](../build/native/merge-sweep-1.14.0.json)和[交叠历史](../build/native/merge-layers-1.14.0.json)的结果汇总均与 1.13.1 对应记录一致。早期实验内核通过 `python lab.py lint` 和 [`python lab.py test`](../build/native/legacy-1.14.0.log)，137 次运行、153 条命令。
- [原部分合并全图复测](../build/native/slice-full-1.14.0.json)完成 16 次启动、262144 个图实例。保留 376008 个任务，排除 934712 个下游任务，78120 个实例无可合入工作，均与上一版一致。

[1.14.0 验证清单](../build/native/verification-1.14.0.json)记录两版内核的段大小、当前内核和压缩包摘要、真实陷入计数、兼容性输入、离线试装以及 17 组补充测试的报告路径和摘要。补充测试合计 508 次启动，与正式测试、旧客户端复测、直接启动和离线试装分开计数。所有结果来自 QEMU `virt`。实体板和真实掉电行为仍未验证。

## 19. 1.15.0 执行历史独立于分支

### 19.1 对象语义

控制程序用 [HISTORY_CREATE](../native/sdk/HISTORY.md) 保留当前有序执行记录。新对象持有自己的 ID、来源编号、冻结时的末轨迹号、任务数、行顺序和预算。原分支可以继续、被销毁或被采纳。`HISTORY_DERIVE` 返回以当前主线为基础的独立结果分支。历史可以先于结果分支释放。主核负责所有权、依赖分析、工作任务的真实派发及计费。SDK 通过 `ecall` 提供操作，宿主不参与复用判断。

| 控制程序的操作 | 内核保存或释放的内容 |
|---|---|
| `MEASURE` | 返回当前行数、逻辑字节、原派发数、任务掩码、输出数和末轨迹号。没有占位或发号 |
| 正式创建 | 检查各项额度后，在原日志中登记一个独立的只读观察者并保存顺序。历史 ID 从 `0x8000000000000001` 起发放 |
| 暂停和恢复 | 暂停时仍可预览与检查。用尽构建次数的对象需要上调累计上限才能恢复正式使用 |
| 构建 | 先用历史的剩余派发额度约束单次上限，随后使用同一套反向选取和重算逻辑。一次正式请求只扣一次次数，失败与被撤销的派发同样计费 |
| 提交 | 释放分支和快照，历史继续持有明细。记录已发布输出的任务，避免重放越过其消息清空边界。旧历史仍能为独立任务提供证据 |
| 释放与重置 | 删除一份历史只取消该持有者。最后一个引用消失后回收记录链。`RESET` 释放所有历史并保留本次启动的编号高水位 |

### 19.2 内核实现和资源边界

[对象表](../native/src/branches/archive.rs)与[分支表](../native/src/branches.rs)分别有 8 个槽。历史不持有 `Group`、任务页、共享页、访存历史页或块设备缓冲页。[日志](../native/src/branches/journal.rs)区分 17 个可变化的现场和 8 个只读历史。每行额外保存 8 个 16 位序号。压缩时先聚合未保留的单独所有者，必要时划出所有受保护的行，只汇总其余内容。记录位置变化不影响冻结顺序。预览不压缩。正式构建若需先腾出日志空间，会放弃借用的下标并重新规划。

[执行镜像](../native/src/branches/images.rs)按行、访存、原子输入、上下文和 64 字节私有块的布局计量。对象按逻辑大小独立计费。全局按不同的行计费，底层数据链的更多共享不会放宽限额。192 行上限为活动工作、64 行摘要和下一次重建留下空间。其余四类辅助存储分别只允许历史占用一半。主线输入变化仍可能引发重算或拒绝。

[推导入口](../native/src/branches/derive.rs)在控制程序让出 CPU 时解析一次来源。即使新读地址引发多轮修订，也只使用原先解析的历史身份。正式完成后统一结算，不依赖来源分支是否存在。`DERIVE_INFO` 保留最近一次报告，读取报告不需要任何仍有效的槽位下标。

本次 RV64 链接结果的内核静态范围从 `0x80000000..0x805f6000` 变为 `0x80000000..0x805fa000`，增加 16 KiB。工作页池仍为 48 MiB。历史生命周期止于本次启动内的工作组，跨启动的反例归档仍通过原来的 [LKRUN1](../native/sdk/REPLAY.md) 路径处理。

### 19.3 单独对照

- [四核直启](../build/native/bare-archive-1.15.0.log)使用 QEMU 的 `-bios none`、`-kernel` 和 `-initrd` 直接加载内核和外部 ELF。样例保留 6 行共 22078 个逻辑字节。销毁来源后工作页使用量回到创建分支之前。相同输入零派发复用得到 42，修改输入后一次只准重做一步的尝试被拒绝。补足预算后得到 44。三次构建请求中两次成功，共计四次真实派发。
- [陷入对照程序](examples/history_trace_115.rs)在一个任务内让出 64 次。销毁来源分支后分别从历史提取 0、1、8、32 次。再分两组测试主线是否修改输入并追加一次提取。[脚本](examples/history_trace_115.py)从 QEMU 机器日志按任务的让出指令地址独立统计用户态 `ecall`。[32 次启动](../build/native/history-trace-1.15.0.json)中，不改输入始终为 64 次，改输入再提取为 128 次。只统计这一条指令，复用仍要花费内核时间。
- [额度边界程序](examples/history_limits_115.rs)分别保留 16384 个普通读、2048 个原子旧值和 8192 个私有补丁块。每一项单独达到上限时可以保留并零步复用，多一项时返回 `FULL`，已有对象和编号计数不变。[8 次启动](../build/native/history-limits-1.15.0.json)。各类上限同时生效。试用连续写入测访存上限时，`count` 模式先到达 212 行，超过行上限。因此单独测访存数量时使用连续读取。
- [跨版本工作程序](examples/history_modules_115.rs)把 1.14 发布包里的 `racer-c.elf` 与 `consumer.elf` 或 `observer.elf` 装入 1.15 内核。创建历史后立即销毁原分支。输入相同时可以零步提取，改变输入后输出从 1 变成 2。另一组的旧工作程序在读到 2 时主动报错，候选被回收，主线不变。[16 次启动](../build/native/history-modules-1.15.0.json)。
- [部分合并与历史](examples/history_partial_115.rs)先把独立输出 99 合回主线，销毁来源，再用历史按不同输入重算被舍弃的路径。分别在中途提交和最后一起提交，确保 99 只发布一次。另测原来的写者不能再插入已接受的后续覆盖之后。恢复到覆盖之前的完整快照后，同一历史又能零步提取旧值 66。[8 次启动](../build/native/history-partial-1.15.0.json)，每次覆盖 16 种输入和两种提交时机。

用 `python -m docs.examples.history_checks_115` 可以重跑以上额度、部分合并、外部工作程序和陷入对照，共 64 次启动。脚本使用本地 1.14.0 发布包和 `python kernel.py pack` 生成的 1.15.0 镜像。报告在 `build/native`。各组实验单独计数。

### 19.4 发布验证

- [Native 包](../dist/LongKernel-native-1.15.0.zip) 342 项，[独立 SDK](../dist/LongKernel-SDK-1.15.0.zip) 132 项。逐项核对 CRC、工作树来源和包内 Markdown 相对链接。内核 ELF 为 231456 字节。两包只含本地文件，未上传。
- [正式回归](../dist/native/checks/report.json)使用 97 个外部 ELF，共 651 次 QEMU 启动。434 次基础启动包含 [40 次新增历史实验](../dist/native/checks/histories.md)和 3 次预期启动拒绝。四种图对照各另用 8 次启动，其他重放、恢复和调度对照共 185 次。
- [历史图对照](../dist/native/checks/histories.json)把 32768 张六任务前向图分配到两种计时模式与一至四核。每图创建历史、删除来源、改变主线输入、按目标构建、核对计费、释放历史并验证独立结果。149607 个入选任务实例中，103207 个需要重做，46400 个可全部复用。核对任务集合、结果和直接派发的逻辑指纹与页数。与[来源仍然存活时的结果](../dist/native/checks/derivations.json)一致。
- [旧客户端兼容](../build/native/abi-compat-1.15.0/checks/report.json)从 [1.14.0 发布包](../dist/LongKernel-native-1.14.0.zip)取得 91 个原始 ELF 与配套调试模块，加上 6 个新程序，另跑 651 次启动。[输入摘要](../build/native/abi-compat-1.15.0/inputs.json)记录两组客户端的出处。原 394 个基础用例参数和顺序都保留，既有 76 个 C 内联函数不变。旧常量中只有 `ABI_MINOR` 改变。
- [早期实验内核](../build/native/lab-1.15.0.log)通过 `python lab.py lint` 和 `python lab.py test`，137 次运行，153 条命令。
- [离线重建镜像比较](../build/native/offline-images-1.15.0.json)在带空格和中文的目录中逐份比较 ELF。内核和 15 份客户程序与原包逐字节一致。另 82 份 Rust 客户程序带有源码路径，例如断言文件名。只对这 82 份程序在重编译时将源码根路径映射回原目录，[全部 82 份一致](../build/native/offline-remap-1.15.0.json)。默认编译仍会带入路径，换目录构建时不能假定所有示例文件的摘要相同。
- [全图扩展对照](../build/native/archive-full-1.15.0.json)在 `count` 和 `wall` 两种模式、1 至 4 核的每一种组合下各遍历同样的 32768 张图。32 次启动、262144 个图实例中共选中 1196856 个任务，825656 个需要重算，371200 个完全复用。逐组核对每个任务集合、输出、逻辑指纹与页数。此处的复用比例只描述上述工作负载。
- [离线试装](../build/native/release-offline-1.15.0.log)用本地工具缓存，在新的中文路径内先用 QEMU 运行预编译镜像，再安装离线编译器并[从源码重跑 651 次启动](../build/native/offline-tests-1.15.0.json)。用例参数及四组图对照汇总与正式回归一致。独立 SDK 的手册 C 和 Rust 完整程序、新增的五个基本探针与历史图对照也通过。沙箱内的 Zig 冷编译报 `Unexpected`，用本机同一工具链完成编译与离线验证。

[验证清单](../build/native/verification-1.15.0.json)汇总内核布局、ABI 兼容、三个 651 次启动的独立回归、压缩包摘要、直启记录和补充对照。补充对照由 64 次场景实验和 32 次全图启动组成。功能与计时验证使用 QEMU `virt`，没有在实体板上验证，也没有测试真实断电原子性。
