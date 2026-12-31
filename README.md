# 龙核 LongKernel

**当前 Native 内核和 SDK 均为 1.15.0，外部接口为 ABI 1.15。** 直接读 [执行历史对象](native/sdk/HISTORY.md)、[按目标提取与增量执行](native/sdk/DERIVE.md)、[部分合并](native/sdk/PARTIAL.md)、[分支合并](native/sdk/MERGE.md)、[执行分支](native/sdk/BRANCH.md)、[内核入口和运行方法](native/README.md)、[C 与 Rust 接口手册](native/sdk/README.md) 或 [实验记录](native/实验说明.md)。内核单独构建，任务以独立 ELF 交给它。

> 注：仓库仅收录源码与文档，`build/` 与 `dist/` 下的预构建镜像、界面截图及检查报告属于本地构建与运行产物（未纳入 Git）。首次在本地运行下方 `--prebuilt` 或反例命令前，请先按 [内核入口和运行方法](native/README.md) 或文末构建步骤生成本地产物。

用 `python kernel.py run archive --prebuilt --harts 4` 看内核保留计算、销毁原分支，再凭历史 ID 取回 42。主线输入变化后，重算得到 44。用 `python kernel.py run archive-c --prebuilt` 查看独立 C 程序如何在采纳结果前释放历史。本地运行后查看生成的 `dist/native/checks/histories.md`。

用 `python kernel.py run derive --prebuilt --harts 4` 看输入从 10 变到 11 和 12 时，内核怎样决定哪些任务需要真正执行。用 `python kernel.py run reroute --prebuilt --harts 4` 看目标不变、读取地址却变了两次时，内核怎样改选依赖。两次调用都由独立 RV64 程序发起。本地运行后查看生成的 `dist/native/checks/derivations.md`。

用 `python kernel.py run slice --prebuilt --harts 4` 观察一个任务与主线冲突时，内核如何保留另外七个任务。在 `prefix` 实验里，同一个任务的早期进度也能留下，回到主线后从保留的寄存器和私有页继续运行。本地运行后查看生成的 `dist/native/checks/slices.md`。

用 `python kernel.py run merge --prebuilt --harts 4` 看内核把两条分支各自写的字节交给主线，合并后任务直接读出 42。共同祖先留下的消息只保留一次。控制程序可先查看冲突和顺序，再决定是否应用和提交。本地运行后查看生成的 `dist/native/checks/merges.md`。

[CONTEXT 和 CONDITION](native/sdk/CONTEXT.md) 允许相互冲突的约束共存。内核从试验中提取每条边的适用条件，再按当前共享数据选图。使用同一个新文件连续启动四次，观察本地生成的 `dist/native/checks/context.md`（首次组合出的依赖图）。

```powershell
python kernel.py run switch --prebuilt --harts 4 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 1 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 2 --conditions build/native/switch.json
python kernel.py run switch --prebuilt --harts 3 --conditions build/native/switch.json
```

[GRAPH 和 GRAPH_INFO](native/sdk/GRAPH.md) 把已学到的写入与读取关系组合成依赖图。A → B → C → A 形成环时，内核自己选择要暂时放开的边，逐个试跑并做读值对照。用一个新文件连续运行下面三次，观察本地生成的 `dist/native/checks/graph.md`（保留分歧、淘汰一条规则、直接按图调度）。

```powershell
python kernel.py run knot --prebuilt --harts 4 --rules build/native/knot.json
python kernel.py run knot --prebuilt --harts 1 --rules build/native/knot.json
python kernel.py run knot --prebuilt --harts 2 --rules build/native/knot.json
```

[INFER 和 RULE](native/sdk/INFER.md) 让内核从失败、成功和一次隔离对照中推断“先写入再读取”的约束。下面两次启动会改变任务编号和优先级。使用新的 JSON 路径，查看本地生成的 `dist/native/checks/inference.md`（同一条规则如何适配四种布局）。

```powershell
python kernel.py run precedence --prebuilt --harts 4 --rules build/native/precedence.json
python kernel.py run precedence --prebuilt --harts 1 --rules build/native/precedence.json
```

[ADAPT 和 HINT](native/sdk/ADAPT.md) 让内核记住上次通过的调度顺序。下次在第一次派发之前就试它，猜错会回滚。用新文件启动四核，再带同一份经验启动单核，可对照本地生成的 `dist/native/checks/learning.md`（两次启动的实测结果）。

```powershell
python kernel.py run relay --prebuilt --harts 4 --hints build/native/relay.json
python kernel.py run relay --prebuilt --harts 1 --hints build/native/relay.json
```

用 [GUARD 和 ATTEMPT](native/sdk/GUARD.md) 可以让内核在指定的执行区间里自动回滚、换序并采纳通过的分支。先跑 `resume` 看活任务如何接着执行，再用 `rescue` 对照本地生成的 `dist/native/checks/recovery.md`（归档中的锁环与竞态）。

```powershell
python kernel.py run resume --prebuilt --harts 4
python kernel.py rescue dist/native/checks/counterexample.lkr --harts 4 -o build/native/rescue.json
python kernel.py replay dist/native/checks/counterexample.lkr --harts 1
python kernel.py analyze dist/native/checks/counterexample.lkr --harts 4 -o build/native/analysis.md
python kernel.py run cause-c --prebuilt
python kernel.py run snapshots --prebuilt --harts 4
python kernel.py run one --prebuilt
python kernel.py run hunt --harts 4 --prebuilt
python kernel.py run checker --module racer-c --harts 4 --prebuilt
python kernel.py run shared --prebuilt
python kernel.py run subpage --harts 4 --prebuilt
python kernel.py run history --harts 4 --prebuilt
python kernel.py run retry --fail-write 1 --prebuilt
python kernel.py report native/probes/checker.rs --module native/probes/racer.c --harts 4
python kernel.py run cancel --harts 4 --prebuilt
python kernel.py run race --harts 4 --prebuilt
python kernel.py run bridge --module foreign-c --module foreign --harts 4 --prebuilt
```

## 保留的 0.1 实验环境

一套能在时间片边界存档、回退、换策略的 RISC-V 实验内核，外加两个用户程序和一个中文观察台。

**在这台 Windows 电脑上，直接双击 [启动龙核.cmd](启动龙核.cmd)。** 它会离线构建，启动一台 128 MiB、单核、无盘、无网卡的 QEMU 虚拟机。退出窗口就会关闭本次虚拟机。**内存文件、手动存档和进程状态都会随关机消失。** “导出记录”只保存实验数据，不保存虚拟机。

> 本地运行 `python lab.py ui --offscreen-test` 或在图形界面中执行“找最晚切换点”后，会在本地 `build/ui/rescue.png` 生成 11 次分支实验截图。

## 先玩三分钟

1. **01 优先级反转**。点击“找最晚切换点”。A 等着 C 放锁，B 却一直在算。拖动滑块到第 5 片，再挪到第 6 片，看右边 A 的完成时间何时越过 10 毫秒。扫描会另开一台临时虚拟机，原有存档不动。
2. **06 单步与回退**。保持默认 3 片，依次点“前进”“存档”“跑完”“回退”，将策略改为“优先级继承”，再点“跑完”。两行开头都是 `BBB`，A 分别在第 14 和第 7 片结束。指向任意一个格子能看当时哪些任务就绪。
3. **07 内存工作台**。把“龙龙”写入 `memo` 并存档，改成“龙核”并再次写入。点“触发写入缺页”，文件服务恢复后应读到“龙核”。再点“回退并读取”，两个用户进程一起恢复到“龙龙”那一刻。
4. **08 调度器失效**。点最后一行，在第 7 片找到紫色 D。它是陷入忙循环的用户态调度器，内核靠定时器收回 CPU。上一行对应缺页，内核接管得更早。

画面里的“音频”“后台”“采集”是按时间片消耗 CPU 的实验负载。所有格子来自客体串口，音频和图形设备没有接入。默认时间为 QEMU 虚拟时间，不能用它估算真机性能。

## 内核、系统、观察工具各在哪

| 想看什么 | 怎么运行 | 这次实际启动的东西 |
|---|---|---|
| 在窗口里玩 | [启动龙核.cmd](启动龙核.cmd) | Windows 上的 PySide6 控制台，加上虚拟机里的实验内核和 LongDesk |
| 去掉图形界面 | [串口终端.cmd](串口终端.cmd) | `LongKernel`，带调试命令和实验编排，提示符 `lk>` |
| 去掉实验台 | [精简内核.cmd](精简内核.cmd) | `LongCore` 直接执行独立的 `LongDesk.bin`，提示符 `desk>` |
| 同一个精简内核，换一个上层程序 | `python lab.py pulse` | `LongCore` 载入 `Pulse.bin`，数 5 个时钟节拍并关机 |

两份内核共享 [启动汇编](kernel/src/start.S)、[页表](kernel/src/memory.rs)、[调度](kernel/src/task.rs)和[进程通信与恢复](kernel/src/desk.rs)。精简版的 [入口](kernel/src/core.rs) 没有实验菜单。解析 `put`、管理文件的是 [LongDesk](desk/src/files.rs)。[Pulse](desk/src/pulse.rs) 只用时钟页、串口输出和关机调用。运行 `python lab.py sweep` 后可对照本地生成的 `build/sweep/core.txt`（同一份精简内核的两段原始启动记录）。

想读原理可以先看 [内核和系统到底差在哪](docs/内核设计.md)，实测数据见 [实验记录](docs/实验记录.md)。

## 串口玩法

在 `lk>` 下输入 `help` 列出命令。数字省略时会用默认值，超出范围会被夹到允许区间。

| 命令 | 做什么 |
|---|---|
| `compare 10 2 10` | 同一持锁状态分四条路径。参数是 B 计算片数、C 持锁片数、A 期限毫秒数 |
| `run pi 10 2 10` | 单跑一种策略。可选 `fixed`、`pi`、`rr`、`edf` |
| `chain 8 3 10` | A 等 C，C 等 D，观察优先级如何沿等待链传递 |
| `mix 3 1` | 画面每周期 3 片，运行 1 轮。每轮统计前 40 片内到期的作业 |
| `jobs 2 5 3 8 2 10` | 自定义 A、B、C 每次预算和周期。预算 1 到 10 片，周期 4 到 40 片 |
| `pilot 6 3` | 对照固定优先级、用户态调度、调度器缺页、调度器卡死 |
| `service 2 7` | 三次请求，从 7 开始，在第 2 个请求制造缺页。首参数为 0 时不触发 |
| `duel 5` | 两个不主动让出 CPU 的用户任务各跑 5 片 |
| `watch 10 2 10` | 初始化持锁现场并暂停。`step 3`、`mark`、`go`、`back`、`go pi` 可重现分支 |
| `regs B`、`trace`、`mem` | 查寄存器、当前记录、页池用量 |
| `replay rr` | 从最近一次**自动**起点换策略重跑。`back` 回到手动 `mark`，两者互不覆盖 |
| `u help` | 将后面的命令交给 LongDesk。`ureset` 只清空工作台 |
| `clear`、`halt` | 前者释放实验和工作台，后者关机 |

精简版 `desk>` 中直接输入 `help`、`put memo 你好`、`cat memo`、`ls`、`rm memo`、`save`、`load`、`crash`、`info`、`fib 93` 或 `halt`。实验版 `lk>` 下访问这些用户功能要加 `u ` 前缀，关机直接用 `halt`。文件服务提供 8 个槽位，名称最多 20 个 UTF-8 字节，不含空格。实验版一条 `u put` 的文件名与内容合计最多 184 字节。

## 开发与复现

Native RV64 在 GitHub Actions 上使用 Windows x64 干净检出复验。复现命令和覆盖边界见 [CI 与复现说明](docs/CI.md)。

所有命令都在项目根目录运行。本机已有所需环境。程序默认使用项目里的 `.tools`，不会改系统 PATH，也不会安装启动项。

```powershell
python lab.py build
python lab.py run "compare 10 2 10" "halt"
python lab.py core "put memo 你好" "crash" "cat memo" "halt"
python lab.py explore
python lab.py inspect
python lab.py test
python lab.py test --clock wall
python lab.py sweep
python lab.py ui --offscreen-test
python lab.py lint
python lab.py pack
```

- 日常用 `python lab.py smoke` 快速启动。加 `--no-build` 可复用上次编译结果。
- `explore` 生成 11 个切换点的 CSV（`build/rescue/results.csv`）。`inspect` 在 QEMU 外侧记录指令翻译和中断，见 观察摘要（`build/observed/result.json`）。
- `test`、`sweep` 和 `ui --offscreen-test` 由 Windows 端检验串口与界面。`lint` 运行 Rust Clippy。`pack` 会生成并实际启动去掉调试符号的镜像，再写出 `dist/LongKernel-0.1.0.zip`。
- 已导出的时间线放在 `build/captures`。`build/sweep`、`build/ui` 等目录是可重新生成的测试输出。

### 换一台 Windows x64 机器

压缩包带源码和预编译镜像。需要 Python 3.12 或 3.13、curl.exe、7-Zip。这里用过 Python 3.13.8、Rust 1.100.1、QEMU 11.2.0 Windows 构建、PySide6 6.8.2.1 和 pywin32 311。Windows 工具和客体代码相互独立。

```powershell
python tools/setup.py --qemu-only
python lab.py --prebuilt smoke
python lab.py --prebuilt core
```

要从源码构建，执行 `python tools/setup.py` 再执行 `python lab.py build`。安装脚本仅在本目录展开 [Rust 发行组件](https://static.rust-lang.org/dist/2026-11-27/channel-rust-stable.toml) 和 [QEMU 的 Windows 构建](https://qemu.weilnetz.de/w64/)。已有 `.tools/cache` 时可加 `--offline`，7-Zip 不在常见位置时可加 `--seven-zip "完整路径\7z.exe"`。Rust 工作区只依赖本地 `abi`，编译时使用 Cargo 离线模式。

串口不需要 Qt。若要在新机器使用中文界面，可在项目目录创建虚拟环境。pywin32 用于控制台被强制关闭时自动回收本次 QEMU 子进程。

```powershell
python -m venv .venv
.\.venv\Scripts\python.exe -m pip install PySide6-Essentials==6.8.2.1 pywin32==311
.\.venv\Scripts\python.exe lab.py --prebuilt ui
```

### 直接用 QEMU 启动

有支持 Sstc 的 `qemu-system-riscv64` 时，可从项目根目录启动。这里用 `-serial stdio` 适合手敲命令，Windows 批量命令优先用随附的命名管道终端。

```text
qemu-system-riscv64 -machine virt -cpu rv64,sstc=true -accel tcg,thread=single -smp 1 -m 128M -bios none -kernel dist/LongCore-rv64.elf -initrd dist/LongDesk.bin -nodefaults -no-reboot -display none -monitor none -nic none -serial stdio -icount shift=3,sleep=on
```

把 `LongDesk.bin` 换成 `Pulse.bin` 可以看到另一种启动方式。替换为 `LongKernel-rv64.elf` 时可用 `LongDesk.bin` 或省略 `-initrd`，后者还能做抢占与锁实验。精简版需要外部初始程序。

本项目只在 QEMU 的 RISC-V `virt` 单核配置上运行过。没有多核支持、磁盘文件系统、网络协议栈、Linux 应用兼容层或客体图形桌面。保留了实验所需的页表、异常处理和资源计数，未加入登录、权限管理或内核内的校验和模块。
