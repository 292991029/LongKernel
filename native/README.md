# 龙核 LongKernel Native 1.2.0

在同一个内核现场，只改下一次调度，结果会怎样？

这一版将决定权交给外部程序。启动时，QEMU 把一份独立的控制程序 ELF 交给内核。控制程序可以观察等待关系、创建任务、选择派发、冻结现场、试跑分支、局部恢复，以及选择哪批输出真正生效。

**内核镜像**是 [LongKernel-rv64.elf](../dist/native/LongKernel-rv64.elf)。**外部接口**见 [ABI 1.2 手册](sdk/README.md)。**实测记录**见 [实验说明](实验说明.md)、[原始串口输出](../dist/native/checks/transcript.txt) 和 [QEMU 陷入记录摘要](../dist/native/checks/report.json)。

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
```

[checker.rs](probes/checker.rs) 加载独立的 [racer.c](probes/racer.c)，先验证加锁累加和局部回滚，再重放并缩短竞态、锁环的触发路径。搜索与反例缩减由外部程序完成。[shared.rs](probes/shared.rs) 在单核上跨越 65,535 次解锁，四核时验证普通早停和缺陷早停。两种模式都核对同一派发中两个不同页面上的冲突。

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
| 副核交接、独立试跑、采纳一条结果 | S 模式 | [parallel.rs](src/parallel.rs) |
| 指定任务与输入、搜索规则、选取分支、解释结果 | 独立的 U 模式 ELF | [one.rs](probes/one.rs)、[search.rs](probes/search.rs)、[race.rs](probes/race.rs) |

启动、陷入、串口和设备树解析复用同一工程的底层代码。新的 [内核入口](src/main.rs) 不链接旧实验菜单、命令解释器、文件服务或桌面程序。测试程序与内核通过 `a7` 和 `a0…a6` 交互，替换测试负载不需要改内核的任务表或重新链接。

### 当前边界

- 目前验证的是 QEMU [RISC-V virt](https://www.qemu.org/docs/master/system/riscv/virt.html) 上的 RV64IMAC、Sv39、[Sstc 定时器](https://docs.riscv.org/reference/isa/v20250508/priv/sstc.html)、128 MiB 内存、1 至 4 个 hart。尚未在物理开发板上验证。
- 每个工作组最多 8 个任务、8 把锁、8 个快照。每个任务最多 16 页可写数据和 4 页栈。每个核使用独立的 12 MiB 页池。副核分别运行一份冻结现场。同一个工作组中的多个任务仍按顺序派发。
- 默认 `--clock count` 使用 QEMU 单线程指令计时便于复现实验。`--clock wall` 使用多线程 TCG，受宿主机负载影响。试跑的实际总耗时包含状态复制和等待，分支内的时间单独返回。
- 快照仅覆盖工作组。控制程序、设备、真实时间、已提交输出和完整轨迹不随回退而消失。局部恢复追踪可见的锁、同步消息和共享页依赖。每组有两张 4 KiB 共享页。同页的不同字段也可能被判为冲突或需要一起回滚。跨核试跑复制可写页，同核普通快照使用写时复制。
- 内核和 SDK 使用相同的发布版本 1.2.0，ABI 使用其中的主次版本 1.2。代码包含页版本、局部回滚和多核试跑实验，尚未提供通用共享内存多处理器调度或完整系统兼容层。

## 复测和打包

```powershell
python kernel.py lint
python kernel.py test
python kernel.py run native/probes/pages.rs --trace --no-build
python kernel.py pack
```

`test` 先构建外部程序并去掉调试符号，再用同一份发布内核逐项启动。它核对内核与 SDK 的发布版本、ABI 版本、C 头文件、手册和操作号列表，并读 QEMU 日志检查用户调用、计时中断和真实写入缺页。测试报告在 `build/native/checks`。单独传 `--trace` 时日志在 `build/native/trap.log`。`pack` 复跑测试后才把镜像复制进 `dist/native`，再分别生成源码包和 SDK 包。

开发时用 `python kernel.py fmt` 整理内核与 Rust SDK。修改操作号或包装函数后用 `python native/tools/header.py` 更新 C 头。需要完整离线试装时，先在本地准备 `.tools/cache` 再运行 `python -m native.tools.release_test`。它在全新临时目录里依次验证无需编译的启动、源码重建和独立 SDK。
