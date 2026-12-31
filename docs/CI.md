# Native 自动检查与复现

CI 在 Windows x64 上从 Git 检出源码，使用 Python 3.13 和仓库的 `tools/setup.py` 解包固定版本的 Rust/RV64 标准库、QEMU 与 Zig 编译器。工具包摘要校验沿用原安装脚本；不依赖未提交的 `build/`、`dist/` 或开发机工具。需要联网下载工具包及 7-Zip（`7z` 可执行文件或常规安装路径）。

在 Windows x64 的干净检出目录，用 PowerShell 运行：

```powershell
python tools/setup.py --with-c
python kernel.py test
python kernel.py run native/probes/hello.rs --no-build --harts 1
```

`test` 自行构建内核并调用独立的 C/Rust ELF；现有验证器检查 SDK 版本和 ABI、实际 QEMU 启动、串口通过标记、陷入记录、反例重放及各分支实验。命令必须以 0 退出。末条命令验证公开 CLI 从源码编译和启动控制程序，输出应含独立一行 `HELLO PASS`。若工具下载、构建、断言、虚拟机超时或通过标记失败，CI 失败，不将其计入通过记录。

CI 在主分支提交和针对主分支的 PR 上运行，也支持手工触发。已有报告可从 Actions 工件下载：`build/native/checks/report.json` 含版本、ABI、启动数量及用例结果，`transcript.txt` 为串口记录。如果执行未完成，报告可能不存在；工件上传不是成功判据。具体实验及输出见 [Native 说明](../native/README.md)。

这项检查限定于 Native RV64 的 Windows 宿主工具、QEMU virt 与现有实验，不验证旧版 GUI、物理开发板、实际生产部署、不同宿主系统，亦不保证所有调度路径正确。CI 通过后才可引用该运行的实际结果；没有运行结果的 PR 不应声称已通过。
