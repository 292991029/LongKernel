# LongKernel SDK 1.13.0 · 跨启动重放

本接口适用于从程序入口和已知输入可以重建的任务。内核提供启动字节、单次派发、按事件推进、轨迹、依赖和快照。独立的 `replay.rs` 控制器负责重建任务。宿主上的 `kernel.py` 负责记录、打开文件、选择实验和报告偏差。工作 ELF 不需要链接控制器。

## 随包示例

以下命令在 Native 工程根目录运行。只需完整解压 Native 包和准备 QEMU，即可重放 `.lkr`。不需要原工程的编译器或历史构建目录。

```powershell
python kernel.py record --prebuilt --harts 4 -o build/native/demo.lkr
python kernel.py replay build/native/demo.lkr --harts 1 --trace
python kernel.py analyze build/native/demo.lkr --case race -o build/native/race.md
python kernel.py rescue build/native/demo.lkr --case cycle --harts 4
```

默认录制使用 `checker.rs` 与 `racer.c`，搜索并缩减竞态、锁环两条路径。宿主再启动独立重放控制器，检查初始状态和每步观察值，全部匹配才写入归档。去掉 `--prebuilt` 可从源码编译带调试行号的工作程序。只有相应 ELF 含调试信息时才记录源码行号。发行包的 `dist/native/checks/counterexample.lkr` 保留了这份信息。

`replay` 按归档中的输入重新派发，逐步比较动作、任务、事件、镜像、指令地址、冲突地址与读写方向、对端掩码、就绪集合、等待关系和逻辑指纹，并核对最终任务及回滚依赖。首处不一致会使命令失败。未指定 `--harts` 时沿用录制核数。可用 `--case` 选择场景，`--trace` 保存独立 QEMU 机器日志。默认结果保存在相邻的 `.replay.json`。

[`adapt`](ADAPT.md) 使用与 `rescue` 相同的短反例入口。每个场景只启动一次受测内核，优先选择以前通过的调度顺序。控制程序可通过 `--hints` 指定独立的 JSON 经验文件。`.lkr` 格式不变。

`rescue` 对短的派发路径做两次启动。归档内核先证实原反例，再交给当前内核的 `GUARD` 自动试跑和采纳。命令会核对首条路径确实触发同一故障，默认写入 `.rescue.json`。支持范围、参数与返回字段见 [自动回滚和采纳](GUARD.md)。

`analyze` 先验证原路径，再做对照实验并写出 Markdown 和相邻的 JSON。对于仅含派发的路径，如果不同排列数不超过 120，就固定每个任务的派发次数与自身动作顺序，枚举所有交错。其他路径尝试交换相邻任务。每条路径还会逐一删除一个选择。删除一次选择不会跳过任务内部的一条指令。相同动作序列只执行一次，多个删除位置可能对应同一对照。出现无法派发的任务时会标出该步。未命中只说明给定输入和步数下的结果。

报告还列出完整路径中能区分目标是否出现的跨任务顺序。只有在复现组和其他完整路径组都非空、两组的先后关系完全相反时才会列出，无法执行完的排列不进入比较。这里的第几个动作按任务自身编号。

同一步先出现冲突后又触发异常时，`ip` 指向首次冲突，`tail_ip` 保留最后一次陷入的位置，异常和退出目标使用后者。每一步还会记录已刷新扇区掩码 `overlay`、待写长度 `pending` 和队列 `queue`。队列从低位开始每 4 位编码一个扇区号。分析器根据实际写、刷新、掉电和提交事件还原每个读操作的来源，并逐步核对这些字段。掉电会终止起始快照的局部依赖记录，扇区的来源仍可由事件追踪。

## 给自己的 ELF 写一个实验

在 Native 目录中，示例位于 `native/probes/`，单独 SDK 包中位于 `examples/`。SDK 包可以先用 `python build.py examples/racer.c --debug -o worker.elf` 生成工作程序，再将这个 ELF 交给完整宿主。

```powershell
python kernel.py record --prebuilt --module racer-c --plan native/probes/plans/interleave.json -o build/native/noise.lkr
python kernel.py analyze build/native/noise.lkr
python kernel.py record --prebuilt --module storage --plan native/probes/plans/crash.json -o build/native/crash.lkr
python kernel.py analyze build/native/crash.lkr
python kernel.py record --prebuilt --module storage --plan native/probes/plans/io-error.json --fail-write 1 -o build/native/io.lkr
python kernel.py analyze build/native/io.lkr
python kernel.py record --prebuilt --module racer-c --module observer --plan native/probes/plans/observer.json -o build/native/pair.lkr
python kernel.py replay build/native/pair.lkr --harts 2
python kernel.py record --prebuilt --module racer-c --module consumer --plan native/probes/plans/initialization.json -o build/native/init.lkr
python kernel.py rescue build/native/init.lkr --harts 4
```

可将 `--module racer-c` 换为现成的 `--module worker.elf`。去掉 `--prebuilt` 时还可以传入 `.rs` 或 `.c` 源文件。第二个 `--module` 对应镜像 2。镜像 0 始终由 U 态控制器使用。使用 `--plan` 时，录制器直接执行给出的计划，跳过搜索。以下示例可保存为 UTF-8 JSON 文件。

```json
{
  "cases": [{
    "name": "race",
    "tasks": [
      {"image": 1, "arg": 0, "priority": 6},
      {"image": 1, "arg": 1, "priority": 5}
    ],
    "actions": [{"advance": 2}, {"advance": 1}, {"advance": 1}, {"advance": 2}],
    "goal": {"kind": "race", "task": 2, "peers": 1}
  }]
}
```

- 每份计划有 1 至 32 个场景，每个场景有 1 至 8 个任务和 1 至 256 个动作。任务按数组位置从 1 编号。`image, arg, priority, deadline, parked` 的缺省值依次为 `1,0,1,0,0`，含义同 `spawn_image`。
- 一个整数或 `{"pick":2}` 表示对任务 2 进行一次严格派发。`{"advance":2}` 表示持续选择任务 2 直到下一次调用或异常，最多 64 次派发。中间的计时抢占照常计费、进入轨迹，报告单独列出次数。超限会中止这一条路径。两种动作可以混用。
- `{"start":2}` 启动预先暂停的任务。`{"crash":2}` 保留第 2 次待写数据，掩码最低位对应第一次待写。可用 `{"commit":0}` 提交，用 `{"take":0}` 取一条消息。
- `goal.kind` 可选 `race`、`cycle`、`fault`、`commit-error` 或 `exit`。前四类在省略目标时取首个发现的异常。要观察普通退出，需明确指定 `kind=exit`、`task`，可带 `value`。指定的其他字段也必须匹配。若同一路径中有多次同类观察，取第一个完整匹配目标的事件。每次动作最多报告一次首次冲突。没有命中目标时，录制失败。
- `"disk":"blank"` 是计划的顶层选项，用于准备空白临时盘。也可以通过命令行指定 `--disk` 取已有测试镜像的前 16 个扇区。录制只读取它的 8 KiB 可见内容，之后每次都在临时副本运行。`--fail-write 1` 单独使用，在临时空白盘制造一次指定扇区写错误。三个选项互斥。普通 `run --disk` 仍会把设备变化写回指定镜像。
- 对照试验会枚举当前 `crash` 的其他合法掩码。一次性错误另有关闭注入的对照。涉及提交或取件的变体分别启动新虚拟机，避免复用不可回滚的设备副作用和已发布消息。

## 二进制输入协议 LKRUN1

只希望自己写宿主时，可以跳过归档层。把下列小端机器字流作为普通的 `LKB2` 输入交给 `replay.rs`。内核只负责传递字节。每个数字均为 `u64`。

| 部分 | 内容 |
|---|---|
| 头部 | 8 字节 `4c 4b 52 55 4e 31 00 00`、任务数、试验数、保留值 0 |
| 按编号排列的任务 | 镜像号、参数、优先级、期限、暂停标志各一个字 |
| 每轮试验 | 一个动作数，其后每个动作占两个字，依次为公开 ABI 的操作号和参数 |
| 对应动作 | `0x4c16` PICK、`0x4c2c` ADVANCE、`0x4c11` START 的参数均为任务号。`0x4c29` 仅表示 CRASH，参数为掩码。`0x4c25` COMMIT、`0x4c26` TAKE 的参数填 0 |

完整输入不超过 65,536 字节，每批至多 256 次试验。控制器在第一轮前创建快照，后续轮次整组恢复到此快照。成功提交会使快照失效，取件也不能撤销，包含这两种操作时每批只放一轮。控制器在串口以 `LKBEGIN`、`LKSTEP`、`LKGRAPH`、`LKROW`、`LKEDGE`、`LKSTATE`、`LKEND` 输出每轮记录。可参考 Native 源码中的 `native/tools/replay.py`。

## 自定义搜索控制器

`record 控制器.elf --module 工作程序.elf` 可以读取自定义搜索器的输出。每个场景按以下约定输出，变量用空格分隔。提供的 `checker.rs` 是一个完整示例。

1. 每个工作任务一行 `LKTASK 场景 task=1 image=1 arg=0 priority=6 deadline=0 parked=0`。任务号从 1 开始连续递增。
2. 根状态一行 `LKROOT 场景 digest=…`。指纹串是 `DIGEST(0)` 的 a、b 依次以 16 个小写十六进制字符输出，共 32 个字符。
3. 每步一行 `REPLAY 场景 step=1 task=1 image=1 event=4 op=19500 ip=0x40000026 conflict=0 addr=0x0 page=0 write=0 peers=0 object=0 digest=…`。字段取实际返回值，示例仅展示格式。`op` 为 PICK 或 ADVANCE 的操作号。命中竞态时 `ip` 取首次冲突指令，其他步骤取最后陷入指令。命令会检查独立重放是否与这些观察值相符。
4. 初始任务必须能由给定的 ELF 和参数从入口新建。需要精确控制外部事件时可用显式计划。

## 读取结果

`replay`、`analyze` 和发行包内的示例结果 JSON 共用 `LongKernel/result/1` 格式。顶层 `command` 区分两种操作，`recorded_harts` 与 `harts` 分别给出记录和复测的核数。镜像序号从 1 开始，对应 `modules` 的第一个元素。源码位置以 `镜像号/0x指令地址` 为键查 `locations`，没有调试信息时可以为空。

每个 `cases[]` 项提供 `name`、`tasks`、`actions`、命中目标 `witness` 和实际观察 `run`。可通过 `run.steps`、`run.timer_cuts`、`run.rows`、`run.edges`、`run.states` 读取时间线、中间抢占次数、回滚集合、依赖证据和最终任务状态。`run.graph=0` 意味着起始快照的局部依赖已经失效。

分析结果另外包含 `sectors`、`trials`、`orders` 和 `order_conditions`。每条对照的 `result` 为 `same`、`other`、`absent` 或 `unavailable`，最后一类表示动作序列无法执行完。顺序对中的 `before` 和 `after` 均为从 1 编号的 `[任务号, 该任务的动作序号]`。

## 记录的边界

`.lkr` 是 ZIP 容器，包含 `manifest.json`、`kernel.elf`、`driver.elf`、`image-1.elf`，以及可选的 `image-2.elf` 和 `sectors.bin`。清单版本为 `LongKernel/replay/1`，记录镜像标识、环境版本、核数、时钟模式、注入点、任务、动作、观察值及可用的源码位置。归档包含实际程序和可见的磁盘数据，向他人分享前请留意这些内容。

重放从入口重建程序状态，不包含断电前的整个机器内存、物理时钟或任意外设输入。计时模式 `count` 更便于重复。依赖核号、绝对轨迹编号、宿主时钟或精确打断位置的任务仍可能产生偏差。逻辑状态指纹忽略组时钟和 CPU 计数，任务若主动把时间写入寄存器或内存，这些值仍会参与比较。操作对应的全局轨迹号在本次启动内验证，跨启动比较使用动作位置。
