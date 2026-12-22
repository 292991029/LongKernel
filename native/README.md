# 龙核 LongKernel Native 1.15.0

在同一个内核现场，只改下一次调度，结果会怎样？

这一版将决定权交给外部程序。启动时，QEMU 把一份独立的控制程序 ELF 交给内核。控制程序可以观察等待关系、创建任务、选择派发、冻结现场、试跑分支、局部恢复，以及选择哪批输出真正生效。

**内核镜像**是 [LongKernel-rv64.elf](../dist/native/LongKernel-rv64.elf)。**外部接口**见 [ABI 1.15 手册](sdk/README.md)。**实测记录**见 [实验说明](实验说明.md)、[原始串口输出](../dist/native/checks/transcript.txt) 和 [QEMU 陷入记录摘要](../dist/native/checks/report.json)。

## 分支销毁以后，结果还能取回来吗？

```powershell
python kernel.py run archive --prebuilt --harts 4
python kernel.py run archive-c --prebuilt
python kernel.py run archivelife --prebuilt --harts 4
python kernel.py run archivepool --prebuilt
python kernel.py run archivedisk --prebuilt --fail-write 1
```

`archive` 在任务 2 和 3 完成时保存历史，让来源继续执行任务 4，再销毁整个分支。物理页使用量回到创建分支之前。凭历史 ID 可以得到早先的 42。主线输入修改后，内核在新分支上重新计算得到 44。释放历史后，结果分支仍能独立采纳。

内核最多同时管理 8 份历史和 8 个执行分支。历史持有可复用的记录，并对保留行数、逻辑字节、构建次数和真实派发单独记账。历史在同一次启动、同一工作组内可用，成功 `COMMIT` 后仍需重新判断任务和输入是否兼容。`RESET` 会释放全部历史。见[历史接口](sdk/HISTORY.md)和[对照实验](../dist/native/checks/histories.md)。

## 输入变了，取出一条消息要重做多少计算？

```powershell
python kernel.py run derive --prebuilt --harts 4
python kernel.py run extract --prebuilt --harts 4
python kernel.py run reroute --prebuilt --harts 4
python kernel.py run derive-c --prebuilt
```

`derive` 先把输入 10 算成 42。改成 11 后，前两项计算重做，整数除二仍得 5，后面包括 32 次让出的计算可以复用。改成 12 后，除二得到 6，下游必须重新运行，最终消息为 50。`extract` 只请求第一条消息，跳过不相关的任务，保留产生它的两份输入。分支停在交付点，续跑才得到 66。

`reroute` 中任务 5 读取的地址依赖其他计算。输入变动后，内核先后替换两个生产者。在 `derive-c` 中 C 调用方先看依赖，再设置派发和时间预算。控制程序无需提供读写表或重做名单。

`BRANCH_DERIVE` 以当前主线为起点，按来源分支的相对执行顺序建立一个独立分支。内核重放可复用的用户计算，重新处理内核调用，必要时把任务送回 U 模式。调用方用 `DERIVE_INFO` 查看每步的输入差异、依赖与计费。选取依赖与实际执行都在主核完成。采纳与发布仍由控制程序显式决定。见[接口手册](sdk/DERIVE.md)和[对照实验](../dist/native/checks/derivations.md)。

## 一条分支里有冲突，哪些成果还能用？

```powershell
python kernel.py run slice --prebuilt --harts 4
python kernel.py run prefix --prebuilt --harts 4
python kernel.py run slicequeue --prebuilt --harts 4 --fail-write 15
python kernel.py run prune-c --prebuilt
```

`slice` 先让同一分支的 8 个任务都完成。主线抢先完成了任务 1。内核只接收任务 2 至 8，检查最终状态与从头执行一致。接着制造一次旧读，沿共享字节找到两层依赖，留下另三个独立结果。`prefix` 进一步保留单个任务在冲突前的寄存器、私有页和消息，在主线上恢复后得到 42。`prune-c` 演示 C 调用方读出冲突源和依赖路径。

在 [slicequeue](probes/slicequeue.rs) 中，一个任务把临时盘的待写队列填满，另一个任务看到 `FULL`，暂存消息 666。主线修改了第一个任务的输入。合并时内核同时舍弃这批写入和消息 666，保留独立消息 42 和 55。参数错误在检查队列之前返回，不会产生这条依赖。

控制程序在 `BRANCH_MERGE` 加 `PARTIAL` 选择部分合并。裁剪和恢复均在内核里完成。预览不改现场，应用时重算，外部发布仍需 `COMMIT`。参见[接口与边界](sdk/PARTIAL.md)、[对照实验](../dist/native/checks/slices.md)。

## 让两条分支的工作同时进入主线

`python kernel.py run merge --prebuilt --harts 4` 运行一个独立的 Rust 控制程序。主线暂存 99，两条分支有共同的祖先消息 7，分别在同一个共享字的不同字节写入 10 和 32。合并后主线任务读出两者，算出 42。最后提交得到 `99,7,10,32,42`。运行 `python kernel.py run combine-c --prebuilt` 看 C 程序如何指定候选集合。

内核根据实际派发记录检查任务、等待关系、锁、共享字节、磁盘扇区和消息顺序。默认预览只接受全部互不影响的分支。控制程序可以允许内核按因果顺序合并、挑出兼容子集，或查询冲突证据。应用计划后仍需 `COMMIT` 才会发布结果。详见[合并手册](sdk/MERGE.md)和[合并实验](../dist/native/checks/merges.md)。

## 把两个执行结果同时留在内核里

同一把锁，任务 1 给共享字加 10，任务 2 加 32。先暂停父分支，复制出左右两个子分支，然后销毁父分支。让左边的任务 1 先拿锁，让右边的任务 2 先拿锁。两边可以交替运行和检查。主线也可以独立推进。

```powershell
python kernel.py run branch --prebuilt --harts 4
python kernel.py run budget-c --prebuilt --harts 2
python kernel.py run branchlife --prebuilt
python kernel.py run branchsync --prebuilt
python kernel.py run branchdisk --prebuilt --harts 4 --fail-write 1
python kernel.py run branchcap --prebuilt --harts 4
```

第一条命令能看到 `chosen=3 receipts=32,42`。两个结果最终都等于 42，但左边暂存了 10、42，右边暂存了 32、42。控制程序选择右边整体替换主线，之后调用 `COMMIT`，才读到两条消息。丢弃、重置或成功提交都会释放相应的分支引用。

[执行分支接口](sdk/BRANCH.md)提供创建、分段运行、查询和控制四个操作。每个 ID 都有自己的寄存器、页面视图、锁、通信、待写磁盘和输出，以及派发次数、运行时间、新分配页数、新增消息数四项累计上限。控制程序明确给子分支分配新额度。主核一次只运行一个现场，分支在控制程序拿回执行权时停止。多核并行短试跑继续使用 `RACE`。本轮保留既有学习算法。

可查阅 [48 次启动的对照表](../dist/native/checks/branches.md)、[完整串口和镜像摘要](../dist/native/checks/branches.json)、[Rust 控制程序](probes/branch.rs) 和 [C 预算示例](probes/budget.c)。

## 同一批任务能否按当前输入选用不同的图

`switch` 的三个任务分别学到了 A → B、B → C 和 C → A。每次选图时三个数据槽都为 0，读者还各自读取一个就绪标志。控制程序没有告诉内核这些标志的地址及含义。

```powershell
python kernel.py run switch --prebuilt --harts 4 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 1 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 2 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 3 --conditions build/native/switch.json
python kernel.py run gates-c --prebuilt --harts 4
```

使用同一份新文件运行前四条命令。第一次 A 已就绪，第二次 B 已就绪。第三次 A 和 B 同时就绪，这是从没见过的输入组合。内核直接组合各自的条件，只留下 B → C。第四次切回 A 就绪，A → B 自动恢复。三条原始规则始终保留。每次的核数只是例程选择输入和任务布局的方式，匹配条件由内核从读者的实际访问中发现。`gates-c` 另演示无环依赖和预测错误后的重新学习。

详见 [条件接口和匹配范围](sdk/CONTEXT.md)、[四次启动的记录](../dist/native/checks/context.md) 和 [Rust 控制程序](probes/switch.rs)。不使用 `--conditions` 时，`switch` 会在一次启动内运行更多对照实验。

## 三条各自成立的规则组成了环，先信哪条

`knot` 让内核分别学到 A → B、B → C 和 C → A，用同一份新文件跨三次启动保存结果。每次 `GRAPH` 都重新匹配角色和读写位置，找出环上的边，选择能消环且改动最少的候选，在同一入口逐个试跑。

```powershell
python kernel.py run knot --prebuilt --harts 4 --rules build/native/knot.json
python kernel.py run knot --prebuilt --harts 1 --rules build/native/knot.json
python kernel.py run knot --prebuilt --harts 2 --rules build/native/knot.json
python kernel.py run split --prebuilt --harts 4
python kernel.py run join-c --prebuilt --harts 1
```

第一次三个槽位都有数据，放开任何一条规则都能通过，保留全部规则。第二次只有 C 对应的槽位已经就绪，A 可以先读。内核核对另外两个候选为何失败，复跑成功才删除 C → A。第三次换一组任务号和优先级，内核沿 C 的依赖找到 A，整条链一次通过。

`split` 展示两组环、证据不足和超出搜索预算的情形。`join-c` 从 C 调用同一接口，让一个读者等两份输入。普通 `RUN` 的调度不变。控制程序决定验收条件、提交与跨启动保存。详见 [接口及边界](sdk/GRAPH.md) 和 [三次启动的记录](../dist/native/checks/graph.md)。

## 任务编号和优先级变化后，能否继续用同一条规则

工作任务先读取了尚未初始化的共享数据。内核从同一个入口找到了通过的路径。为了检查这个数值是否影响结果，内核把已通过的现场放在一边，重跑一次获选计划，只让那次加载指令读回旧值。如果同一个任务在相同位置再次以相同方式失败，内核记下写者、读者、访问位置和字节范围。对照分支始终丢弃。

```powershell
python kernel.py run precedence --prebuilt --harts 4 --rules build/native/precedence.json
python kernel.py run precedence --prebuilt --harts 1 --rules build/native/precedence.json
python kernel.py run refute --prebuilt --harts 4
python kernel.py run infer-c --prebuilt --harts 1
```

前两次启动请使用同一份新文件。四核时任务 3 先写，任务 1 再读。单核时两者变成 2 和 3，无关的任务 1 升到最高优先级，照常先运行。`refute` 让同步回复决定结果，验证读值只与成败相关时不应学习。`infer-c` 演示过期规则如何撤销和更新。详见 [C 和 Rust 接口](sdk/INFER.md)、[换核实测](../dist/native/checks/inference.md)。

## 能否提前避开上一次的故障

在准备好 QEMU 的 Native 根目录执行下面两条命令，首次使用一个新路径。第一次启动从空表学习，第二次换成单核、带同一份经验启动。两次都运行新的任务组，不需要录制反例。

```powershell
python kernel.py run relay --prebuilt --harts 4 --hints build/native/relay.json
python kernel.py run relay --prebuilt --harts 1 --hints build/native/relay.json
```

`relay` 的任务 1 依赖任务 3 先初始化。普通固定优先级会让任务 1 先读。`ADAPT` 在 96 个连续请求里学到两条“先运行 3”的建议，分别对应启动入口和循环续跑。重启后 96 次都只尝试一条路径。见[跨启动实测](../dist/native/checks/learning.md)。

控制程序选择可重试区间、通过条件和哪些请求可共用经验。内核保留最多 16 个键和对应计划，每次从当前状态执行并检查结果。猜错时丢弃旧建议，回到入口再试。`HINT` 允许外部程序自行决定如何保存建议。接口与 `.lkr` 示例见 [ADAPT 和 HINT](sdk/ADAPT.md)。

## 遇到故障后换一条路

在准备好 QEMU 的 Native 根目录运行，可直接使用随包镜像。

```powershell
python kernel.py run resume --prebuilt --harts 4
python kernel.py run relay --prebuilt --harts 4
python kernel.py rescue dist/native/checks/counterexample.lkr --harts 4 -o build/native/rescue.json
```

[resume](probes/resume.rs) 让消费者先于初始化任务运行，一开始就触发用户异常。控制程序只发起一次 `GUARD`，内核自动回到入口、试跑并在消费者发出 42 时采纳仍然存活的分支。下一步是 `YIELD`，随后发出 43，以 44 退出。第二个程序在同一组任务上连续恢复 96 次。最后一条命令重放并试跑归档里的两个反例，锁环可以避开，竞态例在本次搜索中耗尽。换成 [initialization.lkr](../dist/native/checks/initialization.lkr) 可观察用户异常和另一种竞态都被换序避开。

入口与通过条件由调用方指定。`GUARD` 在指定区间内自动重试，每条路径最多 255 次派发，最多试四条。`ATTEMPT` 可读出所有分支。内核只切换可回滚的执行状态，`COMMIT` 仍需调用方明确发起。见 [ABI 与示例](sdk/GUARD.md)、[逐条实测](../dist/native/checks/recovery.md)。

## 重放反例

在已准备好 QEMU 的工程根目录或完整解压目录中，可以直接运行以下命令，无需本地编译器。

```powershell
python kernel.py replay dist/native/checks/counterexample.lkr --harts 1
python kernel.py analyze dist/native/checks/counterexample.lkr --harts 4 -o build/native/analysis.md
python kernel.py record --prebuilt --harts 4 -o build/native/new.lkr
python kernel.py replay build/native/new.lkr --harts 1 --case race
```

第一条命令从新的虚拟机重建两组任务。第二条把每一次派发分别去掉，再枚举固定次数下的调度顺序。后两条重新搜索、录制和跨核数重放。可以直接查阅[竞态与锁环](../dist/native/checks/counterexample.md)、[含无关任务的轨迹](../dist/native/checks/interleave.md)、[双镜像异常](../dist/native/checks/observer.md)、[掉电对照](../dist/native/checks/crash.md)和[设备报错](../dist/native/checks/io-error.md)。

ABI 1.5 增加启动输入 `INPUT`、按事件推进 `ADVANCE`、回滚理由 `CAUSE` 和历史页、磁盘页计数 `SNAP_STATS`。重放控制器在 U 态解释输入，宿主保存文件和比较结果。使用自己的任务时，参见 [SDK 重放协议](sdk/REPLAY.md)。

## 先动一次调度

在工程根目录打开 PowerShell。当前工作区已有本地工具链。新解压的 Windows x64 环境需要 Python 3.11 或以上、7-Zip 和 QEMU。只运行现成镜像时，可以用 `python tools/setup.py --qemu-only` 把 QEMU 解到项目内。工具链已有离线缓存时可加 `--offline`。此目录不需要安装系统服务或准备虚拟硬盘。

```powershell
python kernel.py run one --prebuilt
python kernel.py run search --prebuilt
python kernel.py run race --prebuilt --harts 4
```

第一条命令让两个分支都使用固定优先级。A 正在等 C 的锁，B 忙着计算。第二条路径只给 C 一次机会去执行已经到手的解锁指令，之后仍用固定优先级。观察 `A.finish` 和 `wake=1`。时间单位是 100 纳秒，除以 10000 就是毫秒。

第二条命令从更早的时刻出发。外部程序在 A 等锁期间搜索所有符合规则的单次改动，找出赶在 10 毫秒内完成所需的最少次数。第三条命令从同一现场把三种策略发给三个副核，读回结果，并采纳其中一条继续执行。

### 检查去重、死锁和取消

```powershell
python kernel.py run hunt --harts 4 --prebuilt
python kernel.py run cancel --harts 4 --prebuilt
```

[hunt.rs](probes/hunt.rs) 把普通搜索、状态去重和睡眠集剪枝放在同一个时间片实验里对照。三种方式都应找到退出值 9。它还会测试等待暂停服务和真实锁环，再从三个不同首步试跑同一现场。搜索有深度限制，不能据此断定任意程序都没有并发错误。

[cancel.rs](probes/cancel.rs) 让一个核在另一个核运行到一半时将它抢占。控制程序可以读到被打断的 PC 和消耗的 CPU 时间。试图采纳取消分支会得到 `STATE`，仍可采纳获胜分支。

### 检查共享页竞态

```powershell
python kernel.py run checker --module racer-c --harts 4 --prebuilt
python kernel.py run shared --prebuilt
python kernel.py run shared --harts 4 --prebuilt
python kernel.py run subpage --harts 4 --prebuilt
python kernel.py run history --harts 4 --prebuilt
python kernel.py run retry --fail-write 1 --prebuilt
python kernel.py report native/probes/checker.rs --module native/probes/racer.c --harts 4
```

[checker.rs](probes/checker.rs) 加载独立的 [racer.c](probes/racer.c)，先验证加锁累加和局部回滚，再重放并缩短竞态、锁环的触发路径。搜索与反例缩减由外部程序完成。[shared.rs](probes/shared.rs) 在单核上跨越 65,535 次解锁，四核时验证普通早停和缺陷早停。两种模式都核对同一派发中两个不同页面上的冲突。

[history.rs](probes/history.rs) 检查全部 1024 个共享字、两个同字的 32 位同步标志和跨核保存的读写历史。[retry.rs](probes/retry.rs) 用 `--fail-write 1` 在临时设备上制造一次扇区写错误，观察失败、回退和重试。无需准备镜像。需要跨启动保存结果时，按[实验说明](实验说明.md)准备一份空白测试镜像，再运行 `crash`。

`python kernel.py report --harts 4` 默认编译带调试信息的 `checker.rs` 和 `racer.c`，输出缩减后的重放轨迹。每步标明执行任务、镜像号、事件和源码位置。多个 ELF 可以在相同地址执行不同指令，镜像号用于区分它们。

### 把程序换成你自己的

```powershell
python kernel.py run bridge --module foreign-c --module foreign --harts 4 --prebuilt
python kernel.py run control-c --prebuilt
```

第一行实际加载三份 ELF。控制程序创建一个发送者，依次请求独立的 C 和 Rust 任务。数字 30 变成 42，再变成 54。把任意一个 `--module` 去掉就会得到 42。第二行换上纯 C 控制程序，使用同一个内核做锁等待、依赖跟随、恢复和提交。

在新目录里要从源码构建，可先执行 `python tools/setup.py --with-c`。它将 Rust、RV64 目标、QEMU 和可选 Zig C 编译器放入工程内的 `.tools` 目录。只用 Rust 编写程序可以省去 `--with-c`。已有工具时直接运行下面的命令。

```powershell
python kernel.py build
python kernel.py client native/probes/foreign.c -o build/worker.elf
python kernel.py client native/probes/bridge.rs -o build/controller.elf
python kernel.py run build/controller.elf --module build/worker.elf --no-build --harts 4
```

`client` 只使用 [公开 SDK](sdk/) 和编译器。`--no-build` 跳过内核构建，输入源码时仍编译该程序。`--prebuilt` 则完全跳过编译。将 `--kernel` 指向任意同 ABI 内核 ELF 可以独立替换内核。默认 `run` 从源码启动 `hello.rs`，这是启动工具的默认参数。直接启动内核且不给 `-initrd` 时，内核会报告缺少外部程序并停止。

## 内核负责什么

| 范围 | 执行位置 | 可读代码 |
|---|---|---|
| 启动、特权级切换、寄存器保存、定时器 | M 模式初始化，S 模式接管 | [启动汇编](../kernel/src/start.S)、[硬件接口](../kernel/src/arch.rs) |
| ELF 装载、每任务页表、私有页引用和写时复制 | S 模式 | [memory.rs](src/memory.rs) |
| 等待链、优先级与期限继承、下一次派发和时间预算 | S 模式 | [group.rs](src/group.rs)、[execute.rs](src/execute.rs) |
| 锁、同步消息、异常退出和唤醒 | S 模式 | [ipc.rs](src/ipc.rs) |
| 快照、依赖闭包、输出发布、分支轨迹 | S 模式 | [versions.rs](src/versions.rs)、[trace.rs](src/trace.rs) |
| 有界回滚、自动换序、选择继续执行的分支 | S 模式 | [guard.rs](src/guard.rs)、[execute.rs](src/execute.rs) |
| 常驻分支、预算、按因果关系合并和裁剪 | S 模式 | [branches.rs](src/branches.rs)、[merge.rs](src/branches/merge.rs) |
| 逆向选取依赖、判断复用、重做与按新地址修订 | S 模式 | [derive.rs](src/branches/derive.rs)、[plan.rs](src/branches/derive/plan.rs)、[replay.rs](src/branches/derive/replay.rs) |
| 副核交接、独立试跑、采纳一条结果 | S 模式 | [parallel.rs](src/parallel.rs) |
| 指定任务与输入、搜索规则、选取分支、解释结果 | 独立的 U 模式 ELF | [one.rs](probes/one.rs)、[search.rs](probes/search.rs)、[race.rs](probes/race.rs) |

启动、陷入、串口和设备树解析复用同一工程的底层代码。新的 [内核入口](src/main.rs) 不链接旧实验菜单、命令解释器、文件服务或桌面程序。测试程序与内核通过 `a7` 和 `a0…a6` 交互，替换测试负载不需要改内核的任务表或重新链接。

### 当前边界

- 目前验证的是 QEMU [RISC-V virt](https://www.qemu.org/docs/master/system/riscv/virt.html) 上的 RV64IMAC、Sv39、[Sstc 定时器](https://docs.riscv.org/reference/isa/v20250508/priv/sstc.html)、128 MiB 内存、1 至 4 个 hart。尚未在物理开发板上验证。
- 每个工作组最多 8 个任务、8 把锁、8 个快照。主核另有 8 个常驻执行分支。每个任务最多 16 页可写数据和 4 页栈。总页池仍为 48 MiB，主核占 25 MiB，三个副核各有 1,962 页，剩余 2 页不分配。副核分别运行一份冻结现场。同一个工作组中的多个任务仍按顺序派发。
- 默认 `--clock count` 使用 QEMU 单线程指令计时便于复现实验。`--clock wall` 使用多线程 TCG，受宿主机负载影响。试跑的实际总耗时包含状态复制和等待，分支内的时间单独返回。
- 快照仅覆盖工作组。控制程序、设备、真实时间、已提交输出和完整轨迹不随回退而消失。局部恢复追踪可见的锁、同步消息和共享内存 64 位字级依赖。每组有两张 4 KiB 共享页（1024 个 64 位字），通过 Sv39 陷入仿真跟踪每个字的普通和 RV64A 原子访问。同一 8 字节内的普通读写仍可能被保守地算成冲突。跨核试跑复制可写页，同核普通快照使用写时复制。
- 内核和 SDK 使用相同的发布版本 1.15.0，ABI 使用其中的主次版本 1.15。已接入可选的 VirtIO-MMIO v2 `virtio-blk` 与 PLIC 外部中断，支持分支私有块缓冲、`CRASH(subset_mask)` 掉电注入、硬件 `COMMIT` 落盘，以及宿主侧纯 Python DWARF 源码符号化报告（`kernel.py report`）。
- [共享访问历史](src/history.rs) 按需分配，每个 4 KiB 块容纳 9 个共享字的历史。主线与快照之间共享这些块，首次更改时才复制。分支磁盘同样按需共享两页已刷新扇区和一页待写队列。通过 `SNAP_STATS(0..2)` 可以区分历史与磁盘的实际分配、复制与引用。
- `BLK_FLUSH` 只改变分支内状态。`COMMIT` 负责向设备写入并在成功后发布消息。设备返回错误时会尝试补写旧值。跨扇区真实断电恢复仍依赖上层存储协议。

## 复测和打包

```powershell
python kernel.py lint
python kernel.py test
python kernel.py run native/probes/pages.rs --trace --no-build
python kernel.py pack
```

使用 `python -m native.tools.replay_test --rounds 3` 可独立复测发行包中的 7 份归档。11 个场景分别在 1 至 4 核上重放，共 132 次启动，结果写到 `build/native/cross-boot-matrix.json`。这个命令只需要 Python 和 QEMU。

`test` 先构建外部程序并去掉调试符号，再用同一份发布内核逐项启动。它核对内核与 SDK 的发布版本、ABI 版本、C 头文件、手册和操作号列表，并读 QEMU 日志检查用户调用、计时中断和真实写入缺页。测试报告在 `build/native/checks`。单独传 `--trace` 时日志在 `build/native/trap.log`。`pack` 复跑测试后才把镜像复制进 `dist/native`，再分别生成源码包和 SDK 包。

开发时用 `python kernel.py fmt` 整理内核与 Rust SDK。修改操作号或包装函数后用 `python native/tools/header.py` 更新 C 头。需要完整离线试装时，先在本地准备 `.tools/cache` 再运行 `python -m native.tools.release_test`。它在全新临时目录里依次验证无需编译的启动、源码重建和独立 SDK。
