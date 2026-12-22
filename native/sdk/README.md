# LongKernel SDK 1.15.0 · ABI 1.15

这个 SDK 用来编写运行在 RV64 用户态的程序。内核和调用方通过整数寄存器与 `ecall` 通信，双方可以独立编译。C 和 Rust 使用同一套 70 个操作号。执行分支的用法和资源计费见[分支手册](BRANCH.md)，让内核判断依赖并合入兼容结果见[因果合并](MERGE.md)。单条分支内部的取舍、依赖路径和续跑见[部分合并](PARTIAL.md)。指定目标、复用旧计算和按需重新派发见[增量执行](DERIVE.md)。销毁分支后继续复用见[执行历史对象](HISTORY.md)。

| 想做什么 | 入口 |
|---|---|
| 让相互冲突的规则按入口条件共存 | [CONTEXT 和 CONDITION](CONTEXT.md) |
| 组合多条约束，试验矛盾的先后关系 | [GRAPH、GRAPH_INFO 和冲突处理](GRAPH.md) |
| 从失败和成功的读取推断可换任务编号的约束 | [INFER 和 RULE](INFER.md) |
| 让内核在第一次派发前用上已有经验 | [ADAPT、HINT 与跨启动示例](ADAPT.md) |
| 让内核在一段执行中自动回滚、试跑并继续 | [GUARD、ATTEMPT 与 C、Rust 示例](GUARD.md) |
| 在外部程序里记录和重放反例 | [启动输入、计划与 JSON 结果](REPLAY.md) |
| 写一个 C11 程序 | [longkernel.h](include/longkernel.h) |
| 写一个无标准库的 Rust 程序 | [lk](src/lib.rs) |
| 用汇编或另一种语言接入 | [操作号、特性位与枚举值](src/numbers.rs) |
| 生成独立 ELF 或组合启动文件 | [build.py](build.py) 和 [user.ld](user.ld) |

## 先跑一个程序

控制程序在 U 模式启动，编号为 0。它能查询任务、驱动调度、分出多条执行路径和选定结果。工作任务可以计算、同步、收发消息和暂存输出。当控制程序在运行时，工作任务都停在内核掌握的边界。控制程序的寄存器和栈留在所有快照之外。

下面的 C 文件可以直接保存成 `first.c`。

```c
#include "longkernel.h"

static void work(lk_word arg, lk_word id) {
    lk_emit(arg + 1, id);
    lk_exit(0);
}

__attribute__((section(".text.entry"),noreturn))
void _start(void) {
    if (lk_info(LK_ABI_MAJOR).code) lk_exit(1);
    lk_reply_t t = lk_spawn(work, 41, 10, 0, 0);
    if (t.code || lk_finish(LK_POLICY_FIXED).a != LK_STOP_FINISHED) lk_exit(2);
    if (lk_commit().a != 1) lk_exit(3);
    lk_reply_t msg = lk_take();
    if (msg.code || msg.a != t.a || msg.b != 42) lk_exit(4);
    lk_write("42\n", 3);
    lk_exit(0);
}
```

在完整工程的根目录，运行 `python kernel.py run first.c`。内核已经编译过时，可以加 `--no-build`。要分别交付两个 ELF，可以运行下面的命令。

```powershell
python kernel.py client first.c -o first.elf
python kernel.py run first.elf --kernel dist/native/LongKernel-rv64.elf
```

### 单独使用 SDK 包

解压出的 `LongKernel-SDK` 包括 `examples/`。完整源码树中的相同样例在 `native/probes/`。编译器由调用方提供。Rust 需要装好 `riscv64imac-unknown-none-elf` 的 `core`，C 默认使用支持 RISC-V 的 Clang 和 LLD。也可以通过 `RUSTC`、`LK_CLANG`、`LK_LLD` 指定可执行文件，或把 `LK_ZIG` 设为 Zig 0.14.1 的路径以使用 `zig cc`。C 接口只依赖编译器提供的 `stdint.h`、`stddef.h` 和 GNU 风格内联汇编。无需宿主机的 C 运行库。

```powershell
python build.py examples/bridge.rs -o controller.elf
python build.py examples/foreign.c -o worker.elf
python build.py --bundle controller.elf worker.elf -o trial.lkb
```

把内核镜像和 `trial.lkb` 放在当前目录，安装 QEMU 后可用一行命令启动。此例的最后一行应含 `BRIDGE PASS` 和 `reply=42`。

```text
qemu-system-riscv64 -machine virt -cpu rv64,sstc=true -accel tcg,thread=single -smp 4 -m 128M -bios none -nodefaults -no-reboot -display none -monitor none -nic none -serial stdio -kernel LongKernel-rv64.elf -initrd trial.lkb -icount shift=3,sleep=off
```

单个调用程序可以直接交给 `-initrd`。同一个 `controller.elf` 还可以搭配 `foreign.rs` 编译出的另一个工作镜像。两个都传入时会返回 54。内核只解析启动参数和 ELF。它不认识示例的消息格式。

## 入口、映像与内存

- 使用 RV64IMAC、小端、LP64、静态 `ET_EXEC`。入口用 `_start`，由 [链接脚本](user.ld) 放入代码段。程序须通过 `exit` 结束。没有进程启动库、堆、动态链接器、TLS 或浮点上下文。标准寄存器名称见 [RISC-V psABI](https://riscv-non-isa.github.io/riscv-elf-psabi-doc/)。
- 启动控制程序时，`a0…a3` 是 ABI 主版本、次版本、虚拟核数、随启动文件传入的附加镜像数。工作任务从注册的函数或另一份 ELF 入口开始，`a0` 为调用方给的参数，`a1` 为任务号。初始 `sp` 为 `0x40200000`。Rust 入口可写成 `extern "C" fn(arg: usize, id: usize) -> !`。
- 只加载 `PT_LOAD`，按 [ELF 程序头](https://gabi.xinuos.com/elf/07-pheader.html) 的文件长度拷贝并将其余内存清零。要求每段虚拟地址按 4 KiB 对齐，段间不共页，权限为 R、RX 或 RW。段必须落在 `[0x40000000, 0x401e0000)`。最多 16 页可写数据，另有 4 页独立栈。工作任务从原始模板初始化，不能把控制程序栈上的指针当作共享内存。
- `0x401e0000` 到 `0x401e1fff` 是 2 页受控共享内存（`SHARED`、`SHARED_PAGES=2`），永不映射进用户页表，由内核通过 Sv39 读写缺页 Trap-and-Emulate（支持 RV64I/RVC 访存与 RV64A 原子指令）在 S 态仿真，并结合 64 位字级（8 字节）向量时钟检测数据竞态与 `.aq`/`.rl` 同步关系。`0x401fa000` 是未映射的保护页。`0x401fb000` 是只读计时页，首个 64 位字给出完整计费时间片数，第二个给出累计 CPU 计时单位，两者在重新派发任务时刷新。`ticks()` 读第一个字，`burn(n)` 等待 n 个完整时间片。这两个辅助函数供工作任务使用。栈占据 `[0x401fc000, 0x40200000)`。
- 一份原始 ELF 就是镜像 0。可选的 `LKB1` 文件以 4 个 ASCII 字节 `LKB1` 开头，再跟三个小端 `u32` 长度，依次对应控制程序及两个附加 ELF。第一个附加 ELF 必须存在，最后一项可以为 0。紧随 16 字节头的是各份完整 ELF 字节，中间不填充。单 ELF 无需此头。
- `LOAD` 也能在运行中复制一份额外 ELF。随启动传入的镜像在 `RESET` 后继续有效。运行时装入的镜像在重置时释放。两种来源共用两个附加名额。

### 可选启动输入

控制器可用 `python build.py --bundle controller.elf worker.elf --input data.bin -o job.lkb` 将任意二进制数据随镜像交付。也可以只传控制器 ELF。完整工程支持 `python kernel.py run controller.elf --module worker.elf --input data.bin`。输入不占用附加镜像槽。

`LKB2` 头为 4 字节 ASCII 魔数和四个小端 `u32`，分别为控制器、第一和第二工作镜像、启动数据的字节数。头长 20 字节，其后顺序紧跟三份 ELF 和数据，无填充。工作镜像可以从末尾开始省略，对应长度填 0。控制器必须存在，数据最多 65,536 字节。没有输入时原始 ELF 和 `LKB1` 仍可用。

只有控制器能读 `INPUT`。无数据或读到末尾时返回 0 字节，超过末尾返回 `RANGE`。数据在本次启动内保持不变，跨 `RESET` 和回滚仍然有效。Rust 的 `lk::read_input(offset, &mut buf)` 返回 `Result<usize, isize>`，C 的 `lk_read_input(offset, buf, n)` 返回实际字节数或负错误码。内核对输入内容不作格式解释。`replay.rs` 只是其中一个使用者。

## 寄存器约定

ABI 1.15 保留 1.14 的全部操作号、参数与返回字段。调用方先用 `INFO(1)` 协商主版本，再按需检查特性位。仅需旧操作的程序可接受较新的次版本。1.4.0 包内的两个 `hello` 示例会要求次版本恰为 4，遇到版本 1.5 至 1.15 会主动退出。新版示例改为查询实际需要的能力。

`a7` 选操作，`a0…a5` 顺序传入六个机器字，未用位置填 0。`ecall` 成功时 `a0=0`，失败时为负的有符号状态。`a1…a6` 对应 `Reply` 或 `lk_reply_t` 的 `a…f`，其他整数寄存器保留。结构体仅由各语言的内联包装生成，不作为跨边界的指针传递。`code` 描述本次调用是否成立，`RUN` 成功返回的 `a` 还要另行解释停止原因。

下表的操作号均为十六进制。C 使用 `lk_` 前缀，Rust 用 `lk::`。`DROP` 包装为 `discard`，`YIELD` 为 `yield_now`。`raw` 可直接使用操作号。任务号从 1 开始，任务掩码为 `1 << (tid-1)`。锁号从 0 开始，锁掩码为 `1 << lock`。除特殊说明外，返回栏从 `a` 依次排列，未列出的字段保留。

### 通用、控制台和工作任务

| 编号 | 操作与输入 | 可调用者 | 成功返回及作用 |
|---|---|---|---|
| 4c00 | `INFO(major)` | 全部 | 主版本、次版本、特性位、时基 Hz、核数、每片计时单位。传 0 探测，传 1 要求兼容主版本 1 |
| 4c01 | `LIMITS()` | 全部 | 工作任务数 8、锁数 8、快照数 8、轨迹容量 1024、每任务暂存输出数 8、私有数据页数 16 |
| 4c02 | `WHO()` | 全部 | 任务号、当前 hart、已计费整片数、任务 CPU 时间、组时间、当前轨迹头 |
| 4c03 | `EXIT(value)` | 全部 | 不返回。工作任务退出并释放锁，控制程序退出令虚拟机关机，0 表示成功 |
| 4c04 | `WRITE(ptr,len)` | 控制 | 写入 UART 的字节数，每次最多 1024 字节。立即可见 |
| 4c05 | `YIELD()` | 工作 | 主动结束本次派发，保留剩余时间片 |
| 4c06 | `LOCK(k)` | 工作 | 锁号。被占用时阻塞，恢复执行时已获得锁 |
| 4c07 | `UNLOCK(k)` | 工作 | 锁号。直接将锁交给选中的等待者 |
| 4c08 | `CALL(peer,value,tag)` | 工作 | 等待回复，返回回复者、值、标签 |
| 4c09 | `RECV()` | 工作 | 发送者、值、标签。有多个待接收请求时选任务号最小者 |
| 4c0a | `REPLY(client,value,tag)` | 工作 | 唤醒正等本任务回复的 client |
| 4c0b | `EMIT(value,tag)` | 工作 | 暂存后该任务的输出数。发布需要控制程序调用 `COMMIT` |
| 4c0c | `BLK_READ(lba,ptr)` | 工作 | 从当前分支磁盘视图读 512 字节到 `ptr`（按需 COW）。无磁盘返回 `OFFLINE` |
| 4c0d | `BLK_WRITE(lba,ptr)` | 工作 | 将 512 字节写入分支 `pending` 写缓冲，返回当前缓冲条数。已有 8 项时返回 `FULL`，仅观察队列容量。实际设备写入由 `COMMIT` 发起 |
| 4c0e | `BLK_FLUSH()` | 工作 | 分支内持久化屏障：将 `pending` 按序合并进 `persisted` 层并返回刷入条数 |

特性位按位或组合。`DISPATCH=1`、`IPC=2`、`COW=4`、`LOCAL=8`、`COMMIT=16`、`HART_RACE=32`、`IMAGES=64`、`EARLY_STOP=128`、`DIGEST=256`、`SHARED=512`、`SUBPAGE=1024`、`DISK=2048`、`SNAP_STATS=4096`、`CAUSES=8192`、`BOOT_INPUT=16384`、`ADVANCE=32768`、`GUARD=65536`、`ADAPT=131072`、`INFER=262144`、`GRAPH=524288`、`CONTEXT=1048576`、`BRANCH=2097152`、`MERGE=4194304`、`PARTIAL_MERGE=8388608`、`DERIVE=16777216`、`HISTORY=33554432`。仅在核数大于 1 时报告 `HART_RACE` 和 `EARLY_STOP`。客户端的 `SEND` 表示尚未被接收，`REPLY` 表示已送达且正等回复。被调用者退出或发生异常时，等它的调用方收到 `PEER`。

### 控制程序管理镜像和任务

| 编号 | 操作与输入 | 返回及作用 |
|---|---|---|
| 4c10 | `SPAWN(pc,arg,priority,deadline,parked,image)` | 新任务号。`pc=0` 使用该镜像的 ELF 入口。`parked=1` 时等待 `START` |
| 4c11 | `START(tid)` | 将未启动任务转为就绪，返回任务号 |
| 4c12 | `TASK(tid)` | 状态、正在等谁、值、CPU 时间、整片数、当前等待对象。值在退出后为退出值，故障后为异常号，通信中可为请求值 |
| 4c13 | `REG(tid,which)` | 所选寄存器、PC、SP、优先级、期限、剩余时间片。`which=0…31` 选整数寄存器，32 选 PC |
| 4c14 | `RESET()` | 清空任务组、执行分支、快照、运行时镜像及未提交输出，返回主核使用页数。保留控制程序、启动镜像、已提交队列和历史轨迹 |
| 4c1a | `READY()` | 就绪掩码、所有任务掩码、轮转游标、暂停任务掩码、死锁标志。下文说明判定条件 |
| 4c1b | `LOAD(ptr,len)` | 新镜像号、入口、私有数据页数、栈页数、当前镜像数、镜像上限。必须能从控制程序地址空间读出完整文件，暂存区 2 MiB |
| 4c1c | `IMAGE_INFO(image)` | 入口、只读或可执行页数、私有数据页数、栈页数、当前镜像数、镜像上限 |
| 4c1d | `PLAN(strategy)` | 下次入选任务、提供优先级或期限的任务、依赖路径掩码、就绪掩码、提供者的优先级和期限。不推进任务。无就绪任务时返回全零 |
| 4c1f | `INPUT(offset)` | 启动数据总字节数、本次读到的字节数、四个小端 64 位数据字。每次最多 32 字节，末尾补零 |
| 4c1e | `LINKS(tid)` | 镜像号、持锁掩码、直接等本任务的任务掩码、本任务正在等谁、待发条数、状态 |

同一镜像内用 `spawn(entry,arg,priority,deadline,parked)`。跨镜像用 `spawn_image(image,arg,priority,deadline,parked)`。任务编号在一次 `RESET` 之前不重用。存在任一快照时，`LOAD` 和 `SPAWN` 返回 `BUSY`。可以先放入暂停的任务再存档，切换分支后分别启动。

任务状态为 `EMPTY=0`、`READY=1`、`PARKED=2`、`BLOCKED=3`、`SEND=4`、`RECV=5`、`REPLY=6`、`DONE=7`、`FAULT=8`。`BLOCKED` 专指等待锁。

### 一次调度何时结束

| 编号 | 操作与输入 | 作用 |
|---|---|---|
| 4c15 | `RUN(strategy,kind,actor,object,max_steps,budget_us)` | 按策略运行，匹配事件、预算、步数或无法继续时返回 |
| 4c2d | `GUARD(plans,count,max_steps,budget_us,watch,expected)` | 自动建快照、执行、试跑和采纳。见下文 |
| 4c2e | `ATTEMPT(index,part)` | 本次 GUARD、ADAPT、INFER、GRAPH 或 CONTEXT 各条路径的结果及轨迹范围，编号从 1 开始 |
| 4c2f | `ADAPT(plan,scope,max_steps,budget_us,watch,expected)` | 优先尝试学到的调度计划，失败后退回原计划和有界搜索。见 [ADAPT](ADAPT.md) |
| 4c34 | `HINT(action,first,second,plan)` | 查询、导入、删除调度建议或清空表。见 [HINT](ADAPT.md) |
| 4c35 | `INFER(plan,scope,max_steps,budget_us,watch,expected)` | 用读写和对照分支学习调度约束，见 [INFER](INFER.md) |
| 4c36 | `RULE(action,first,second,third,fourth,fifth)` | 检查读写角色、证据和规则，导入或删除规则。见 [RULE](INFER.md) |
| 4c37 | `GRAPH(plan,scope,max_steps,budget_us,watch,expected)` | 应用动态依赖图，为环设计试验并确认过时的边。见 [GRAPH](GRAPH.md) |
| 4c38 | `GRAPH_INFO(action,index)` | 查看直接和传递依赖、原规则、各次试验和读值证据。见 [GRAPH_INFO](GRAPH.md) |
| 4c39 | `CONTEXT(plan,scope,max_steps,budget_us,watch,expected)` | 学习适用条件并为当前现场选择依赖图。见 [CONTEXT](CONTEXT.md) |
| 4c3a | `CONDITION(action,first,second,third,fourth,fifth)` | 查看匹配和试验结果，读写条件表。见 [CONDITION](CONTEXT.md) |
| 4c3b | `BRANCH_CREATE(parent,steps,us,pages,outputs,flags)` | 从主线或已有分支复制现场，分配独立身份和预算。见 [执行分支](BRANCH.md) |
| 4c3c | `BRANCH_RUN(id,strategy,kind,actor,object,max_steps)` | 在该分支中同步运行一段，返回六个 RUN 字段 |
| 4c3d | `BRANCH_INFO(id,part,index,detail)` | 枚举、检查、比较分支，查询轨迹归属 |
| 4c3e | `BRANCH_CTL(id,action,first,second,third,fourth)` | 暂停、恢复、启动任务、修改绝对上限、采纳或销毁 |
| 4c3f | `BRANCH_MERGE(first,second,flags)` | 预览或应用多个分支的合并方案。见[因果合并](MERGE.md)与[部分合并](PARTIAL.md) |
| 4c40 | `MERGE_INFO(part,index,other)` | 查询上次合并的来源、读写冲突、执行顺序、新增工作量、片段去留与因果链接 |
| 4c41 | `BRANCH_DERIVE(source,goal,key,detail,max_steps,budget_us)` | 在当前主线基础上按目标逆推依赖，预览或建立独立分支。见[增量执行](DERIVE.md) |
| 4c42 | `DERIVE_INFO(part,index)` | 查询选中片段、输入差异、依赖去向、真实派发、复用和修订记录 |
| 4c43 | `HISTORY_CREATE(source,rows,bytes,uses,steps,flags)` | 估算或保留一个不可变的[执行历史对象](HISTORY.md) |
| 4c44 | `HISTORY_INFO(id,part,index)` | 枚举历史，查看来源、开销、预算、执行行和全局占用 |
| 4c45 | `HISTORY_CTL(id,action,rows,bytes,uses,steps)` | 暂停、恢复、调整累计额度或释放历史 |
| 4c46 | `HISTORY_DERIVE(id,goal,key,detail,max_steps,budget_us)` | 直接从历史预览或构建独立分支，共用 `DERIVE_INFO` |
| 4c2c | `ADVANCE(tid,max_dispatches)` | 持续选择指定就绪任务，直到系统调用、故障或用完给定派发次数。范围 1 至 256 |
| 4c16 | `PICK(tid,budget_us)` | 只让指定的就绪任务执行一次派发 |
| 4c17 | `FOLLOW(waiter,max_steps,budget_us)` | 沿锁和同步调用找到可推进的任务，直到目标就绪或遇到其他停止条件 |
| 4c18 | `HEAD()` | 当前轨迹头、任务组累计时间、环中可读的最早序号、全局最新序号、任务数、快照数 |
| 4c19 | `TRACE(sequence,part)` | 读取一条轨迹的某一部分，见下表 |

`RUN`、`ADVANCE`、`PICK` 和 `FOLLOW` 的返回顺序相同，依次是 **停止原因、最后执行者、最后事件、事件对象、实际派发次数、本次经过的计时单位**。发生工作任务故障时，调用本身仍会成功，停止原因为 `FAULT`。如果启动调用就已满足条件，实际派发次数可能为 0。

- `FIXED=1` 取较大的优先级。`PI=2` 沿锁与同步调用传递优先级。`RR=3` 每次派发后从下一任务开始轮转。`EDF=4` 选较小的期限并沿等待链传递，期限 0 排最后。相同排序值时选较小的任务号。期限是调用方指定的排序值，不触发强制终止。
- `ONCE=5` 与 `FOLLOW=6` 只标识特殊派发。`RUN` 和 `PLAN` 接受 1 到 4。特殊派发遇到锁转交时使用 PI 选择等待者。`FOLLOW` 起始时即发现环返回 `CYCLE`，没有可到达的就绪者返回 `STATE`。
- `kind=0` 关闭事件匹配。`actor=0` 匹配所有工作任务。`object=ANY` 匹配任意对象，`ANY` 为全 1 的 64 位值。`max_steps` 范围为 1 到 65535，`budget_us` 为 0 到 60000000 微秒，0 关闭时间限制。`step(p)` 等价于一步 `RUN`，`finish(p)` 上限为 4096 步，调用者仍需检查停止原因。
- 一次派发持续到用户调用、定时中断或不可恢复的异常。写时复制缺页处理完成后在原定时器下重试同一指令，不新增一次派发。`PICK` 不等于 CPU 指令单步。时间片剩余额会跨短调用保留。时间预算按定时器和陷入边界执行，可能有开销与超时偏差。
- 时基为 10 MHz，1 个计时单位为 100 ns，完整时间片为 10000 单位。组时间包含内核调度开销，排除控制程序观察或选择所耗时间。单任务 CPU 时间从派发前读钟到陷入内核读钟，包含切换和处理写时复制的开销。定时器晚到仍只结束本次时间片。`HEAD().b` 是这一条路径上的累计时间，`RUN().f` 是这一次的增量。

普通派发与手工试跑的停止原因有 `EVENT=1`、`STEPS=2`、`BUDGET=3`、`FINISHED=4`、`BLOCKED=5`、`FAULT=6`、`READY=7`、`CANCELLED=8`、`RACE=9`。最后一步恰好使任务全部结束时，可能先命中步数上限。此时再运行会得到 `FINISHED`。当组内没有就绪任务且还有未结束的任务时，普通 `RUN` 仍返回 `BLOCKED`。`RACE` 表示向量时钟检测到未同步的共享内存字级数据竞态（`event::RACE=18`）。

- `READY().d` 返回可由 `START` 启动的暂停任务掩码。`READY().e` 是死锁标志。就绪集合为空时，若存在闭合的锁或同步调用等待环，标志为 1，即使旁边还有无关的暂停任务。没有环时，只在现有任务全部结束或等待、至少一人在等待且没有暂停任务能启动时按封闭任务组判定为死锁。任务全结束、组为空或仍有就绪任务时返回 0。普通等待暂停服务启动不会触发缺陷竞速。
- `CANCELLED` 表示副核已被早停请求取消。派发之间收到取消时，保留已有轨迹，不增加派发次数。在用户态运行中被核间中断抢占时，最后一次派发记入计时和轨迹，使用事件 17。两者都不能被采纳。

| 事件 | 对象字段 |
|---|---|
| `TIMER=1`、`YIELD=3`、`LIMIT=12` | 0。`LIMIT` 表示定时器按剩余预算提前触发 |
| `EXIT=2` | 退出值 |
| `LOCK=4`、`WAIT=5`、`UNLOCK=6` | 锁号 |
| `CALL=7`、`RECV=8`、`REPLY=9` | 对端任务号。接收时尚无请求为 0 |
| `EMIT=10` | 消息标签 |
| `FAULT=11` | RISC-V 异常号。它强制停止，优先于普通事件匹配 |
| `OTHER=13` | 其他系统调用号，失败的锁操作可能记录锁号 |
| `COW=14` | 预留。真实缺页次数在 `TRACE` 第 1 部分 |
| `ROLLBACK=15`、`ADOPT=16` | 局部回滚的快照号、选中分支的核号。只在轨迹中出现 |
| `CANCELLED=17` | 核间中断打断了一次派发。对象为 0，在 `LANE_TRACE` 中可读陷入 PC、scause 和 CPU 时间。停止原因另用 `stop::CANCELLED=8` |
| `RACE=18` | 作为 `RUN` 和多核 `RACE` 的筛选条件。对象为共享页号 0、1 或 `ANY`。执行者是发现冲突时正在运行的任务，0 表示任意任务 |
| `BLK_READ=19`、`BLK_WRITE=20`、`BLK_FLUSH=21` | 块读、块写（对象为 LBA）与分支持久化屏障（对象为刷入扇区数），支持作为 `RUN` 筛选条件 |
| `RECOVER=23` | 自动采纳。对象为赢家的尝试编号，父记录为获选路径末步，对端字段为原路径末步，见 `ATTEMPT` |
| `CRASH=22` | 控制程序注入掉电写子集，对象为 `subset_mask`（仅轨迹记录） |
| `REUSE=28` | 增量执行复用一段用户计算。对象是来源轨迹号，对端是原事件，链掩码为受影响任务。仅出现在轨迹中 |

匹配共享页冲突时返回 `stop::RACE`。返回字段 `c,d` 和轨迹仍保留结束派发的原事件及对象，例如 `EXIT` 和退出值。即使执行者或共享页不匹配，已观察到的冲突仍可从该步的轨迹读取。

#### 自动恢复一段执行

`GUARD` 从当前任务组出发，先执行首选计划。失败时试其他顺序，赢家直接成为当前组，全部失败时恢复入口。传单个计划可自动生成候选，传二至四个计划则按给定顺序择优。参数、判据与示例见 [GUARD 手册](GUARD.md)。

`ADAPT` 接受一个计划和调用方划定的阶段编号，先尝试以前通过的顺序，猜错会回滚并清除旧建议。`HINT` 供控制程序查询、导出和恢复经验，见 [调度经验手册](ADAPT.md)。`INFER` 观察共享读写，从失败和成功的分支推断先后关系。`GRAPH` 可将学到的约束组合成依赖图，并对冲突进行独立试验。`CONTEXT` 按入口的共享值选择本次适用的约束。五个操作共用 `ATTEMPT` 记录，下一次成功启动其中任一操作都会覆盖它。

回包 `a..f` 分别为结果（1 首次通过、2 换序恢复、3 耗尽）、采纳编号、实际尝试数、首条停止原因、总派发次数与总耗时。`ATTEMPT(i,0)` 读取第 i 条的普通派发结果，`ATTEMPT(i,1)` 读取计划、首尾序号、执行核、就绪和未结束掩码。`INFER`、`GRAPH` 和 `CONTEXT` 还可用 `ATTEMPT(i,2)` 区分普通、带约束和诊断路径。停止原因 `MISMATCH=10`、`DEADLOCK=11`、`UNAVAILABLE=12` 和 `REACHED=13` 用于这些执行方式。获选结果的消息和块写入仍等待显式 `COMMIT`。

#### 选择执行边界

`PICK` 返回一次派发。`ADVANCE` 遇到完整的计时片结束，会在保留该条轨迹、正常扣除预算后再次选择同一个任务。首次系统调用（包括调用失败）返回 `stop::EVENT`，程序故障返回 `stop::FAULT`，用完派发次数仍未遇到这些边界时返回 `stop::STEPS`。`Reply.e` 为实际派发次数，`f` 为本次耗时。它不会把退出或争锁排队后的任务再次派发。

一次 `ADVANCE` 内的中间派发也可能观测到竞态。控制器可立即调用 `lk::first_conflict(lk::head().a, result.e)` 或 `lk_first_conflict(lk_head().a, result.e)`。它从本次连续序号中找出第一个非空的 `TRACE(seq,5)`，没有冲突时返回全零。只对刚完成的单次调用使用这个辅助函数，跨恢复和采纳的路径应沿父序号查询。任务如果依赖精确的计时边界或读取时钟，请使用逐次派发，并核对每步状态。

### 轨迹与分支

`TRACE(sequence,part)` 每次读六个字段。建议先读 `HEAD`，从头沿父序号反向遍历。整组恢复会把头移回旧节点，下一次派发获得全新序号。分支上的前一条记录未必是当前序号减一。环只保留最近 1024 条，旧轨迹可能被覆盖，仍持有的快照可以继续恢复。

| part | a | b | c | d | e | f |
|---|---|---|---|---|---|---|
| 0 | 序号 | 父序号 | 执行者 | 策略 | 执行前就绪掩码 | 事件 |
| 1 | 对象 | 对端 | 唤醒掩码 | 本次陷入的状态码位型 | 消耗完整片为 1 | 写时复制缺页次数 |
| 2 | 派发 PC | 陷入 PC | scause | stval | 起点时间 | 终点时间 |
| 3 | 任务本次 CPU 时间 | 累计整片数 | 之后的就绪掩码 | 优先级来源或追踪目标 | 路径掩码 | hart |
| 4 | 共享页读掩码 | 共享页写掩码 | 首次读故障 PC | 首次写故障 PC | 竞态对端掩码 | 竞态页掩码 |
| 5 | 首个冲突 PC | 缺页地址 | 共享页号 | 读为 0，写为 1 | 此次访问的冲突对端掩码 | 0 |
| 6 + 页号 | 该页首个冲突 PC | 缺页地址 | 共享页号 | 读为 0，写为 1 | 此次访问的冲突对端掩码 | 0 |

第 5 部分按实际缺页顺序选取第一处冲突。指定页筛选时，用第 6 或第 7 部分查看相应页面。没有匹配冲突的部分各字段为 0。`LANE_TRACE` 同样支持这些部分。共享页访存每次都经内核 Trap-and-Emulate 仿真，按 64 位字（8 字节）精确追踪读写集、静默写及冲突地址，消除 4 KiB 假共享与同派发多读漏报。RV64A 原子指令之间不报竞态，带 `.rl`/`.aq` 后缀的写/读可建立同步关系。普通访存以 8 字节为冲突粒度。同一字里的低、高两个 32 位原子标志分别记录发布关系。普通覆盖写会清除被覆盖标志原先的发布关系。

局部回滚的对端字段是快照的轨迹头，路径掩码为实际回退集合。采纳分支的对端字段是原主线头。一个阻塞调用在首次陷入时还没有最终回复，后续唤醒会把返回值写入被唤醒任务的寄存器。可用 `REG(tid,10)` 观察该状态。

### 快照、局部回滚与输出

| 编号 | 操作与输入 | 返回及作用 |
|---|---|---|
| 4c20 | `SAVE()` | 快照号、轨迹头、任务掩码、组时间、当前用页数、快照总数 |
| 4c21 | `RESTORE(mark,mask)` | 实际回退掩码、新轨迹头、组时间、就绪掩码、快照原头。掩码 0 恢复整组 |
| 4c22 | `DROP(mark)` | 放弃快照并释放引用，返回剩余快照数 |
| 4c23 | `MEMORY()` | 主核当前用页、历史峰值、累计复制页、累计写时复制缺页、快照数、页字节数 |
| 4c24 | `PAGE(tid,address)` | 当前私有页的帧编号、引用数、是否共享、槽号。帧编号可复用，不能作指针 |
| 4c25 | `COMMIT()` | 发布条数、批次号、当前轨迹头、写入设备的扇区数。成功后快照和常驻分支全部失效，忙或写盘失败则保留 |
| 4c26 | `TAKE()` | 任务号、值、标签、批次号、批内剩余数、输出顺序号 |
| 4c27 | `AFFECTED(mark,mask)` | 不修改当前状态，预览本次恢复将覆盖的全部任务 |
| 4c28 | `DIGEST(mode)` | 返回 128 位状态指纹、本次新哈希页数、COW 缓存命中页数、已分配的任务私有页与组共享页总数、任务数。`mode=0` 比较逻辑状态，含任务及锁的向量时钟、共享页及其读写历史、磁盘在线状态、基础扇区、分支覆盖层和待写序列。`mode=1` 额外计入轮转游标、组时间、任务累计 CPU 时间、完整片数、剩余时间片和暂存输出序号 |
| 4c2a | `SNAP_STATS(part)` | 主核的访问历史与分支磁盘页统计，详见下文 |
| 4c2b | `CAUSE(mark,from,to)` | 查询有向回滚依赖。传 `to=0` 返回所有直接后继的任务掩码 |
| 4c29 | `DISK(action,arg)` | `action=0`（`INFO`）返回 `online/blocks/persisted_mask/pending_len/plic_irqs/hw_flushes`；`action=1`（`CRASH`）按位掩码 `arg` 注入掉电部分落盘并清空易失状态（保留暂停恢复任务）；`action=2`（`PENDING`）返回第 `arg` 条待刷写项的 `lba` |

#### 查询回滚理由

`CAUSE(mark, from, 0).a` 是直接后继掩码。传入具体的 `to` 可查边的证据，`a` 是原因位集，`b` 是锁掩码，`c` 为首个相关共享字的对齐地址，`d` 和 `e` 分别为两个任务访问过的扇区掩码，`f` 是快照后首次记录这条边的轨迹序号。无边时六项均为 0。持续存在的等待可以只有当前状态或快照依据，此时 `f=0`。旧轨迹出环后仍可查原因，读取对应的 `TRACE` 可能返回 `STALE`。

方向为“回退 from 会一起回退 to”。直接关系可能相互依赖。沿直接后继求并集至不再变化，得到与 `AFFECTED(mark, mask)` 相同的闭包。直接关系用于解释回滚范围。要确定某次派发对特定缺陷的实际影响，还需要改变派发做对照。

| Rust 的 `reason::` 和 C 的 `LK_REASON_` 常量 | 位值 | 含义 |
|---|---:|---|
| `AT_MARK` | 1 | 快照中的等待者回退时需要带上原依赖方 |
| `WAIT` | 2 | 一次加锁尝试被持有者阻塞 |
| `WAKE` | 4 | 唤醒了对方 |
| `RPC` | 8 | 交付了请求或回复 |
| `LOCK` | 16 | 释放后由另一任务获取了同一把锁 |
| `SHARED` | 32 | 前序写入者之后有另一个任务访问同一字 |
| `COWRITE` | 64 | 两个写入者共同使用同一字的快照前值 |
| `DISK` | 128 | 磁盘写入或刷新与其他访问共享一条待写队列。即使扇区不同也会耦合。`BLK_WRITE` 的 `FULL` 可产生依赖，但不增加扇区掩码。参数越界返回的 `RANGE` 不观察队列 |
| `PENDING` | 256 | 当前锁或消息的等待状态仍需随依赖方一起恢复 |
| `PEER` | 512 | 观察到通信对端结束 |

任务编号超出快照范围返回 `NOENT`。局部恢复后会删除已经撤销的边。其他快照失去局部恢复资格时，`CAUSE` 和非零掩码的 `AFFECTED` 一样返回 `STALE`。重新整组恢复目标快照后可从该点重新追踪。

#### 快照的实际成本

以下统计针对主核。计数在启动后累积，跨 `RESTORE`、`COMMIT`、`RESET` 保留。即时占用随引用释放而下降。无效部分号返回 `ARG`。

| 查询 | a | b | c | d | e | f |
|---|---|---|---|---|---|---|
| `SNAP_STATS(0)` | 访问历史实际页数，含快照 | 历史页峰值 | 本核新增引用累计数 | 写时复制历史页累计数 | 从副核导入的历史页累计数 | 单页可跟踪的字数 |
| `SNAP_STATS(1)` | 当前组历史页数 | 其中被快照共享的页数 | 活跃共享字数 | 每份历史目录字节数 | 页字节数 | 共享字上限 |
| `SNAP_STATS(2)` | 分支磁盘实际页数，含快照 | 分支磁盘页峰值 | 本核新增引用累计数 | 写时复制磁盘页累计数 | 从副核导入的磁盘页累计数 | 每页扇区数 |

`MEMORY().a/b` 包括历史页、分支磁盘页和其他页池分配。`MEMORY().c/d` 延续原有任务页与共享数据页口径。用 `SNAP_STATS(0).d` 单独测量历史页复制。同核保存增加历史页引用，首次改变相应访问记录时复制该块。整组恢复只更新目录中有变化的引用，目录完全相同时跳过历史页的引用更新。副核试跑时导入自己的页池，互不写入对方的页。

局部恢复按共享字追踪写入者。若一页中快照之后的写入都已撤销，内核直接恢复原来的页引用或未分配状态。只要有保留的写入，即使写入值是 0，也会保留这页。访问历史完全恢复时可以重新共享快照中的历史页。

`SNAP_STATS(2)` 只统计分支内的两页已刷新扇区和一页待写队列，按需分配。只读基础扇区和设备队列不计入。空磁盘分支占零页。共享队列首次追加只复制待写页。刷新或掉电只修改有选中写入的扇区页，合并结束即释放当前分支对待写页的引用。成功提交释放已刷新扇区页，仍在排队的写入保留。计数器从启动开始累计，`RESET` 不会把峰值和累计值归零。

**搜索去重**应使用 `DIGEST(1)`。两个任务即使寄存器、内存和 PC 相同，也可能离下一次计时中断相差很远。`DIGEST(0)` 只适合比较忽略调度时间的逻辑状态。`hunt.rs` 和 `checker.rs` 共享访问表实现，保留全部 128 位、区分剩余深度，受睡眠集限制的遍历不写入访问表。两种指纹均不包括历史轨迹编号、宿主时钟、物理设备内部状态和累计中断次数，不能作为任意程序未来行为相同的证明。依赖这些观察值的程序应禁用这类剪枝。

**整组恢复**会恢复工作任务的寄存器、私有页、共享页、向量时钟、字级访问历史、分支磁盘、等待关系、锁归属、暂存输出、调度游标和组时间。快照通过页引用和写时复制保留旧内容。内核在第一次写入共享可写页时处理一次写入缺页，并从原 PC 继续。详见 [RISC-V Supervisor 规范](https://docs.riscv.org/reference/isa/v20260120/priv/supervisor.html)。

**局部恢复**从非零任务掩码开始，沿快照中的等待链、锁转交、解锁到后续加锁、消息交付和唤醒关系，找出受影响任务。共享页按 64 位字追踪依赖，写入者只带上读取或共同写入**同一个字**的其他任务及其后继，恢复时通过 COW 仅还原受影响的字与读历史。磁盘依赖目前按整份分支视图保守追踪，回退磁盘写入者或刷新者时，会一并回退快照之后访问磁盘的任务。`AFFECTED` 和 `RESTORE` 使用同一算法，建议先预览集合。

回退时同时恢复受影响任务的访问历史。锁的向量时钟由快照和保留下来的解锁记录重建，即使锁当前空闲也执行。时间戳使用 64 位计数。局部恢复保留当前组时间、轮转游标和无关任务，无法还原共享硬件时间或外设造成的影响。

一次恢复会让其他快照的局部依赖记录失效。`ADOPT` 也会让已有快照失去局部恢复能力。仍可使用 `RESTORE(mark,0)` 整组恢复并重新开始记录该快照的依赖。`DROP`、`RESET` 和成功的 `COMMIT` 才会彻底释放相应快照。

**发布边界**由控制程序决定。工作任务的 `EMIT` 值和标签先留在各自的快照状态里。`COMMIT` 汇集当前分支、按实际暂存顺序排序、废弃所有快照，再由 `TAKE` 逐条取出。上一批未读完时再次提交会得到 `BUSY`。已提交队列跨 `RESET` 保留。丢弃的分支可能让输出序号出现空缺。程序主动重复发送的相同值仍然是两条记录。工作任务的故障不会自动清空其先前暂存的输出，控制程序应在提交前决定恢复还是接受。控制程序直接写出的串口内容、已经取走的记录和外部设备状态均无法回退。

**块设备提交**仅写入分支中已刷入的扇区，尚在 `pending` 中的写入继续等待。`BLK_FLUSH` 合并分支内待写数据，`DISK(CRASH, mask)` 按写入序号选择部分待写数据并重置易失状态，二者都不会直接改动设备。仅当控制程序调用 `COMMIT`，设备写入和支持的刷新操作均成功后，才会更新基础扇区、发布暂存消息、推进批次并丢弃快照。

设备报告失败时，`COMMIT` 返回 `STATE`，原消息、快照和分支覆盖层仍保留。内核尝试将已提交给设备的扇区写回原值。补写失败或设备请求重置时禁用设备，调用方可以通过 `disk_info().a` 查看在线状态。物理掉电可能发生在多个写请求之间，硬件层不具备多扇区原子保证。虚拟机的实际等待上限由启动器的 `--timeout` 控制。

### 同一现场在不同核上试跑

| 编号 | 操作与输入 | 返回及作用 |
|---|---|---|
| 4c30 | `RACE(policies,kind,actor,object,max_steps,budget_us)` | 分支数、从准备到全部完成的时长、主线原头、主线原时间、单分支步数上限、早停获胜核号（无获胜者时为 0） |
| 4c31 | `LANE(hart,part)` | 0 读该分支的 `RUN` 结果。1 读策略、本地头、就绪掩码、组时间、hart、输出序号。`tid+1` 读该任务的 `TASK` 结果 |
| 4c32 | `ADOPT(hart)` | 被选 hart、新主线头、新组时间、分岔前主线头、并入的派发数。采纳已取消的分支返回 `STATE`，主线、快照和其他候选均保留 |
| 4c33 | `LANE_TRACE(hart,sequence,part)` | 读取分支轨迹，字段与 `TRACE` 一致，分支的派发序号从 1 开始 |

四核时可以传入 `FIXED | (PI << 8) | (RR << 16)`。每个低位字节对应一个副核，依次为 1、2、3，不能在中间留空。传单个策略只使用副核 1。位 `32..55` 可选传入各副核的首步指定任务号（通过 `race_seed(lane, tid)` / `lk_race_seed(lane, tid)` 编码）。按位或上 `FIRST`（`0x8000000000000000`）可启用早停竞速。首个达成目标事件（或 `kind=0` 时首个完成）的副核立即通过 CLINT IPI 广播取消其余副核，并在返回字段 `f` 中报告获胜核号。再按位或上 `BUG`（`0x4000000000000000`）启用缺陷搜索。普通 `FIRST` 指定 `kind=RACE` 时，匹配的 `stop::RACE` 即可胜出。`FIRST | BUG` 额外接受故障、数据竞态和满足上述死锁条件的 `BLOCKED`。显式指定 `kind=RACE` 时，两种模式都遵守执行者和共享页筛选。只有暂停任务时不会胜出。主核负责控制，各副核获得独立的可写页副本。每条分支最多 256 次派发，事件与时间预算的语义同 `RUN`。

`RACE` 同步等待所有参与核返回。此时主线还没前进，可以查看所有候选分支。`BUG` 需要同时指定 `FIRST`，单独设置会返回 `ARG`。每条试跑的全部派发记录均可查询，达到上限时有效序号为 1 至 256。`ADOPT` 复制选中的状态，将该分支的轨迹重新编号接入主线并追加采纳事件。采纳、成功启动新试跑、重置、加载或创建任务、启动任务、继续执行、恢复、提交都会让旧分支查询失效。失败的调用保留原候选。控制程序可以直接继续主线来放弃所有候选。

### 错误码

| 值 | 名称 | 含义 |
|---|---|---|
| −1 | `ARG` | 参数、策略、镜像格式或字段组合不支持 |
| −2 | `VERSION` | 不支持所要求的 ABI 主版本 |
| −3 | `STATE` | 当前任务状态无法执行此操作 |
| −4 | `NOENT` | 无此任务、镜像、快照、记录，或提交队列已空 |
| −5 | `FULL` | 任务、镜像、快照或暂存输出已满 |
| −6 | `STALE` | 轨迹已被覆盖、快照被释放、局部依赖失效或分支过期 |
| −7 | `NOSYS` | 操作号未知或该调用者角色不支持 |
| −8 | `BUSY` | 有快照时修改任务组成，或上一批输出尚未取完 |
| −9 | `CYCLE` | 同一任务重复加锁，或 `FOLLOW` 起始时检测到等待环 |
| −10 | `OFFLINE` | 可用副核不足 |
| −11 | `RANGE` | 时间、步数、地址或长度超出范围 |
| −12 | `PEER` | 被调用任务已退出或故障 |

## 选一个样例继续写

| 样例源文件 | 演示内容 |
|---|---|
| `hello.c`、`hello.rs` | ABI 协商、数据段与 BSS |
| `control.c` | 从纯 C 控制锁、跟随依赖、存档、恢复和提交 |
| `bridge.rs`、`foreign.c`、`foreign.rs` | 独立镜像间的简单消息约定，复用相同调用方 |
| `dynamic.rs` | 将 `LK_ELF` 环境变量设为 `foreign.c` 编译出的 ELF 绝对路径，再编译本例。调用程序在运行中加载两个镜像 |
| `one.rs`、`search.rs`、`chain.rs` | 改一次决定、搜索有限决策树、查看锁与消息的混合依赖 |
| `archive.rs`、`archive.c`、`archivelife.rs` | 回收来源分支、资源限额、跨提交复用、换路重算和过期 ID |
| `archivepool.rs`、`archivedisk.rs`、`archivematrix.rs` | 压缩与回收、磁盘提交失败和恢复、销毁来源后的六任务图对照 |
| `derive.rs`、`derive.c`、`extract.rs`、`reroute.rs` | 输入变化后恢复复用、按目标提取、动态切换依赖与固定值要求 |
| `deriveipc.rs`、`derivedisk.rs`、`deriveatom.rs` | RPC、锁、块队列、扇区与原子读改写 |
| `derivelife.rs`、`derivepool.rs`、`derivematrix.rs` | 预算拒绝与清理、跨代复用、六任务图对照 |
| `slice.rs`、`prefix.rs`、`prune.c` | 部分接收、冲突前的私有页和寄存器、C 调用与诊断 |
| `sliceorder.rs`、`slicedag.rs`、`slicemulti.rs` | 覆盖与读取顺序、共同祖先、多来源的取舍 |
| `slicesync.rs`、`sliceatom.rs`、`slicedisk.rs`、`slicequeue.rs`、`slicelife.rs` | RPC、锁、原子操作、块队列与容量观察、故障和记录上限 |
| `slicematrix.rs` | 接收独立生成的六任务图和期望集合，逐图核对 |
| `merge.rs`、`combine.c` | 共同祖先、主线推进、C 与 Rust 的候选名单和应用 |
| `mergeorder.rs`、`mergedag.rs`、`mergematrix.rs` | 读写顺序、有环图、跨代合并、四任务图对照 |
| `mergesync.rs`、`mergerank.rs`、`mergeatom.rs` | RPC、优先级继承、锁交接、原子同步与跨页内存 |
| `mergelife.rs`、`mergecap.rs`、`mergeio.rs` | 回滚与轨迹覆盖、满载合并、磁盘冲突和重试 |
| `branch.rs`、`branchlife.rs` | 父子身份、暂停、采纳、跨轨迹覆盖和 128 次槽位复用 |
| `budget.c`、`branchsync.rs` | 四项预算、跨页写入、复制等待中的 RPC、隔离死锁 |
| `branchcap.rs`、`branchdisk.rs` | 8 分支与 8 快照满载、虚拟盘拒写后重试 |
| `pages.rs`、`capacity.rs`、`budget.rs` | 写时复制、容量边界、计时与轨迹覆盖 |
| `registers.rs` | 手写汇编任务经过用户调用、定时器中断、恢复和跨核继续，逐项核对 x0 到 x31 |
| `rescue.rs`、`salvage.c`、`resume.rs` | 自主换序，分别验证死锁、C 接口和继续执行 |
| `knot.rs`、`split.rs`、`join.c` | 动态组图、跨启动消解矛盾、无法判断时保留规则、读者依赖多个写者 |
| `precedence.rs`、`refute.rs`、`infer.c` | 验证任务换号、误判排除、诊断分支隔离和旧规则纠正 |
| `relay.rs`、`lessons.rs` | 比较 96 个连续请求的首次失败次数，验证误判回滚、经验更新和容量上限 |
| `guardcheck.rs`、`guarddisk.rs`、`guarded.rs` | 自动试跑的边界、磁盘和消息的提交、重放存档里的真实故障 |
| `rollback.rs`、`recover.rs` | 任务子集恢复、故障后重排两条请求 |
| `race.rs`、`storm.rs` | 多核试跑与反复采纳，分别用四核和二到四核运行 |
| `hunt.rs` | 搜索含计时条件的故障，区分暂停和锁环，四核时另测早停 |
| `checker.rs`、`racer.c` | 独立 Rust 控制程序和 C 任务组合，搜索并缩减竞态与锁环反例。编译搜索示例时保留相邻的 `common/search.rs` |
| `shared.rs` | 验证共同写入者回滚、时钟、页号与任务筛选、按页报告指令地址及多核早停 |
| `subpage.rs` | 验证 64 位字级零假共享、同派发多读、静默写、字级局部回滚、RV64A 原子与 `.aq`/`.rl` 同步及四核早停 |
| `cause.c`、`causal.rs` | C 和 Rust 控制器分别查询依赖与快照页统计。可选输入按字节依次填入 0 到 255，循环至所需长度 |
| `snapbench.rs`、`snapshots.rs` | 稀疏与稠密快照、重复恢复、满容量写时复制、四核采纳和回收 |
| `replay.rs` | 用启动数据重建初始任务并按序重放。只使用公开接口，输入格式见[重放协议](REPLAY.md) |
| `storage.rs`、`plans/*.json` | 重放设备报错、掉电子集与有序刷新，对照一条不相关派发的影响 |
| `history.rs` | 检查 1024 个共享字的历史、同字独立原子标志、读写者掩码和分支采纳 |
| `retry.rs` | 搭配 `--fail-write 1` 在临时磁盘模拟写入失败、恢复原值和单次发布 |
| `crash.rs` | 验证事务性 `virtio-blk` + PLIC 外部中断、WAL 掉电子集崩溃检查、硬件 `COMMIT` 与跨重启持久化校验 |
| `cancel.rs` | 验证中断记账、取消分支只读和采纳获胜分支，使用四核计数模式 |
