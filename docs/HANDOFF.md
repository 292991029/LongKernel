# LongKernel 工程交接文档（Handoff）

> 2026-12-20 更新 · **Native v1.13.0 / SDK 1.13.0 / ABI 1.13**（64 个操作号）
> 仓库：https://github.com/292991029/LongKernel（基线提交 `d35f170` 为 `v1.2.0`）

## 1. 项目定位

LongKernel 是一个面向 **RISC-V 64 位（RV64IMAC / Sv39 / Sstc / QEMU `virt` 128 MiB / 1–4 核）** 的极小裸机微内核（无标准库、零外部 crate 依赖）。它面向**受控执行、反例重放与事务性分支试跑**：

- 独立 ELF 控制面与执行面分离（U 态控制器 + 最多 2 份外部工作 ELF / `LKB1`、带输入的 `LKB2` 或运行时 `LOAD`）；
- 硬件级 COW 快照、有向 Happens-Before 因果局部回滚与事务提交（`EMIT` / `COMMIT`）；
- 8 个常驻执行分支分别拥有身份、运行现场和累计预算，可以从另一分支复制、暂停、检查、销毁或采纳。
- 内核根据已发生的读写、同步和消息顺序判断哪些成果可以合回主线。控制程序可以查询证据和顺序，选择应用，最后显式提交。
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

## 3. 核心模块地图

当前调用示例见 [执行分支手册](../native/sdk/BRANCH.md)、[INFER 手册](../native/sdk/INFER.md)、[ADAPT 手册](../native/sdk/ADAPT.md) 和 [GUARD 手册](../native/sdk/GUARD.md)，项目中的通用运行命令见第 5 节。

- **共享底层（同时服务 0.1 与 Native，改动后须跑 `python lab.py lint`）**
  - `kernel/src/start.S`：M/S 切换、每核栈、CLINT IPI 转发 `m_ipi_trap`（`LK_HARTS` 条件编译）。
  - `kernel/src/arch.rs`：Sstc 定时器、CLINT IPI、ASID `sfence.vma`、`EXTERNAL` / `set_external` / `sip` / `wait_plic`。
  - `kernel/src/fdt.rs`：解析 `initrd`、`timebase`、`harts`、`memory`、以及 `plic@*` 与 `virtio_mmio@*`。
  - `kernel/src/uart.rs`：串口输出与关机。
- **Native 内核（`native/src/`）**
  - `main.rs`：入口、Hart 0 初始化 VirtIO/PLIC、64 个 ABI 操作号分发、`disk_cmd`。
  - `branches.rs` 负责分支表、现场切换、资源计费、整组采纳和销毁。`execute.rs` 统一收尾。`emulate.rs`、`history.rs` 和 `disk.rs` 预先计算涉及的物理页。
  - `branches/journal.rs` 维护派发归属、各现场的顺序、压缩摘要和后续覆盖证据。`branches/images.rs` 保存和回收私有块、共享操作及任务上下文。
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
  - `native/tools/verify.py`、`replay_test.py`、`learning_test.py`、`inference_test.py`、`graph_test.py`、`context_test.py`、`merge_test.py`、`slice_test.py`、`release_test.py` 和 `package.py` 负责 QEMU 启动审计、重放实验、打包与离线试装。

## 4. 关键不变量与防坑清单

1. **绝不在 S 态置 `sstatus.SIE = 1`**：`start.S` 通过 `sscratch == 0` 识别内核态陷入并直接 `fatal_trap`。S 态等 PLIC 必须用 `sie.SEIE = 1` + `wfi` + 兜底定时器 + `plic_claim`/`plic_complete`（见 `arch::wait_plic`）。
2. **绝不直接读写 `frame.x[0]`**：`frame.x[0]` 在 S 态存的是 `hart_id`，仿真器一律走 `read_reg`/`write_reg`。
3. **`header.py` 与 `verify.py` 硬约束**：
   - `numbers.rs` 常量必须写成纯数字字面量，不要用 `1 << N`；
   - `native/sdk/README.md` 与 `native/README.md` 首行版本与 ABI 必须和 `Cargo.toml` / `numbers.rs` 一致；
   - `native/sdk/README.md` 表格列出 64 个操作号，名称与编号需和公开头文件对应。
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

## 5. 常用验证命令

```powershell
python native/tools/header.py
python kernel.py fmt
python kernel.py lint
python lab.py lint
python kernel.py test
python kernel.py report --harts 4 -o build/native/checker-report.md
python kernel.py pack
python kernel.py run slice --prebuilt --harts 4
python kernel.py run prefix --prebuilt --harts 4
python kernel.py run prune-c --prebuilt
python kernel.py run slicedisk --prebuilt --harts 4 --fail-write 2
python kernel.py run slicemulti --prebuilt --harts 4
python kernel.py run docs/examples/slice_phases_113.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python kernel.py run docs/examples/slice_orders_113.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python kernel.py run docs/examples/slice_capacity_113.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python -m native.tools.slice_test --full -o build/native/slice-full-1.13.json
python kernel.py run merge --prebuilt --harts 4
python kernel.py run combine-c --prebuilt
python kernel.py run mergeorder --prebuilt
python kernel.py run mergedag --prebuilt --fail-write 15
python kernel.py run mergecap --prebuilt --harts 4
python kernel.py run mergeio --prebuilt --fail-write 1
python kernel.py run docs/examples/merge_sweep_112.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python kernel.py run docs/examples/merge_layers_112.rs --kernel dist/native/LongKernel-rv64.elf --harts 4 --timeout 180
python -m native.tools.merge_test --full -o build/native/merge-all-1.13.json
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
python -m native.tools.replay_test --rounds 3 -o build/native/cross-boot-matrix-1.13.json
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
