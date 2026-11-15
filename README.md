# Minix3-Rust

目标是用 Rust 实现参考 [MINIX3 上游源码](https://github.com/Stichting-MINIX-Research-Foundation/minix) 的微内核操作系统，通过 UEFI 启动，支持 x86-64、AArch64、RISC-V64 和 LoongArch64。

**目前是实验性原型，尚未完成 MINIX3 的系统服务架构；四架构的 UEFI 装载链路已构建并经真实固件验证，但完整用户态启动目前仅在 x86-64 上可用。** 仓库中的服务器、驱动和文件系统 crate 不代表对应功能已经集成或经过运行验证。

## 已验证的运行路径

在 x86-64 QEMU、OVMF、单 CPU、TCG 下，可以从 GPT 磁盘镜像和 UEFI 光盘 ISO 启动，进入用户态 `uinit` / `ush`。自动测试实际执行 `mkdir`、`touch`、`ls`、`uname`、`cd` 和 `pwd`，验证进程启动、fork/exec/wait 的基本路径及 RAM 文件系统读写。

这条路径使用 `kernel/src/usys.rs` 中的系统调用和内核 RAMFS。PM、VFS、RS、VM 等服务器二进制已打包，但尚未组成实际运行的用户态服务系统。当前 IPC 仍是邮箱实现，尚未实现 MINIX 的同步发送队列；已实现按来源保留和合并通知、接收来源过滤以及回复与通知的区分。

跨架构验证范围：

- **x86-64**：完整镜像构建、整项目编译检查及磁盘/ISO 命令级启动测试通过，进入用户态 shell。
- **AArch64**：UEFI 装载器（`aarch64-unknown-uefi` 直接产出 PE32+）经 AAVMF 固件派发执行，内核已开始初始化并进入调度器（手动深跑）；异常入口、上下文切换和用户地址空间加载尚未形成可靠运行链路。
- **RISC-V64、LoongArch64**：Rust 工具链没有对应的官方 UEFI target，装载器按 nt61-core 的方案先交叉链接静态 ELF，再由 `source/tools/efiwrap` 转换为带 DIR64 重定位 `.reloc` 节的 PE32+ EFI。两者均已通过真实 EDK2 固件（QEMU RISCV_VIRT / LoongArch virt）验证：固件派发 `.efi`、装载器运行、内核横幅出现；手动深跑分别到达页表初始化和调度器。RISC-V64 内核基址从 0x80000000 上移至 0x84000000（固件在 DRAM 起始驻留）；LoongArch64 跳过了 QEMU virt 未实现的 EXTIOI 寄存器访问。

编译检查通过不代表已在该架构上运行。SMP、多架构用户进程隔离、持久化根文件系统、网络和系统服务故障恢复均未完成系统级验证。

安全边界也尚不完整：部分系统调用仍直接访问用户传入的指针，exec 的分配失败路径尚未完整回滚。shell 测试通过不能证明进程隔离或不可信程序执行安全。

## 构建与运行

需要 Rust nightly（含 rust-src 和对应 target）、Cargo、`cpio`、Python 3、QEMU 和 UEFI 固件。本次验证使用 `rustc 1.102.0-nightly (9c5648833 2026-11-10)`。

在仓库根目录执行：

```bash
bash build.sh x86_64
bash tools/qemu/run.sh x86_64

# 使用光盘 ISO 启动
MEDIA=iso bash tools/qemu/run.sh x86_64

# 实际启动并检查 shell 命令，失败返回非零状态
python3 tools/qemu/smoke.py x86_64 --media disk --timeout 60
python3 tools/qemu/smoke.py x86_64 --media iso --timeout 60
```

默认使用 TCG、单 CPU、1 GiB 内存。可通过 `FIRMWARE` 指定固件路径，或用 `ACCEL=kvm CPU=host` 切换 x86 加速。运行器对磁盘使用临时写入快照。

构建产物位于 `build/x86_64/`：

- `system/`：暂存的用户程序及 EFI 文件树。
- `initramfs.cpio`：真正的 newc CPIO，不包含重复的 EFI 文件树。
- `image.img`：GPT 磁盘，包含 FAT32 ESP 和空的 MINIX v3 数据分区。
- `image.iso`：含 El Torito EFI 引导映像的光盘 ISO；不是可直接作为 USB 磁盘使用的 hybrid ISO。

MINIX 数据分区使用 1 KiB 块、64 字节 inode 和 64 字节目录项，包含空根目录。它尚未作为运行系统的根分区挂载；当前运行时文件更改保存在 RAMFS 中，重启会丢失。

构建失败会返回非零状态，并保留上一次成功构建。四个架构均使用内置 UEFI 装载器：x86-64/AArch64 用官方 `*-unknown-uefi` target 直接产出 PE32+，RISC-V64/LoongArch64 用 `*-unknown-none` 链接静态 ELF 后经 `source/tools/efiwrap` 转换（含 DIR64 `.reloc` 重定位节）。`EFI_BOOTLOADER` 环境变量仍可覆盖内置装载器，但不再是必需。镜像工具会核验 EFI 架构和应用类型。

注意：`bash build.sh <arch>` 的完整镜像构建目前仅 x86-64 可用；非 x86 平台的用户程序和内核可以编译，但暂存的驱动集合仍含 x86 专用端口 I/O 实现（如 `ata`），全量暂存会在这些驱动上编译失败（见“后续关键工作”第 5 条）。只构建装载器可用 `bash build.sh efi <arch>`，产物在 `build/<arch>/efi/BOOT*.EFI`。

## 检查与测试

```bash
# 分开检查裸机程序、宿主机工具和 EFI 加载器
bash build.sh check x86_64

# 目前可运行的宿主机测试；integration 尚未修复
cargo test --manifest-path tests/Cargo.toml --workspace --exclude tests-integration

# GPT/CRC 与 EFI 头校验测试
(cd source && cargo test -p isoimage)

# ELF→PE32+ 转换器（riscv64/loongarch64 装载链路）单元测试
(cd source && cargo test -p efiwrap)

# 单独核验其他架构内核；不代表完整系统构建通过
(cd source && cargo check -p kernel --features smp --target aarch64-unknown-none)
(cd source && cargo check -p kernel --features smp --target riscv64gc-unknown-none-elf)
(cd source && cargo check -p kernel --features smp --target loongarch64-unknown-none)
```

四架构的 UEFI 启动可用 `tools/qemu/efi-boot.py` 做可重复验证：它构建最小 GPT 测试磁盘（ESP 内含内置装载器 .efi、空 initramfs 和内核 ELF），在真实固件下启动，并要求串口同时出现装载器横幅和内核横幅：

```bash
python3 tools/qemu/efi-boot.py aarch64      # 同样支持 x86_64/riscv64/loongarch64
```

宿主机测试新增了对实际共享 ELF 解析器、固件内存范围筛选和内核 IPC 邮箱实现的回归检查。其余已有测试中有较多常量和模型测试，不能替代 QEMU 系统测试。`tests/integration` 当前仍引用不存在的接口，完整测试工作区尚不能通过；这里明确排除它，不能据此宣称全部测试通过。启动日志保存在 `logs/`。

## 与上游的关系及后续关键工作

本次参考上游提交 `4db99f4012570a577414fe2a43697b2f239b699e`，重点对照了 `minix/kernel/main.c`、`table.c`、`proc.c`、`minix/servers/rs/main.c`、`minix/fs/mfs/{super,type,mfsdir}.h` 和 `minix/usr.sbin/mkfs.mfs/mkfs.c`。

要达到完整 MINIX3 系统，仍需完成以下依赖链：

1. 实现同步 IPC、阻塞/唤醒、端点生命周期及权限检查，使 SENDREC 可以等待目标回复。
2. 按实际依赖启动 RS、PM、SCHED、VFS、VM、DS、文件系统和驱动，把系统调用交给相应用户态服务。
3. 完成每个架构的异常入口、上下文保存/恢复、页表隔离、用户内存访问和 exec 失败清理。
4. 接通真实块设备与文件系统。现有 MFS 服务的超级块、inode、目录和块 I/O 仍有不兼容及未完成实现，不能因镜像分区格式正确就认定 MFS 服务可用。
5. 替换非 x86 平台上的端口 I/O 驱动，打通非 x86 的全量镜像构建，并在四架构上建立可重复的完整启动（进入用户态）及服务集成测试；RISC-V64/LoongArch64 的 EFI 装载链路已经完成并经固件验证。
6. 在上述基础上实现并验证 RS 恢复、信号、权限、网络、SMP 和持久化数据一致性。

## 源码布局

`source/crates/bootloader` 是 UEFI 装载器；`arch` 封装架构代码；`kernel` 包含当前实际执行路径；`common` 提供共享格式和协议；`servers`、`fs`、`drivers` 是待集成的服务和设备代码；`userspace` 包含运行中的 ulib/uinit/ush 及其他程序；`source/tools/isoimage` 生成启动镜像，`source/tools/efiwrap` 把静态 ELF 转换为 PE32+ EFI 应用（riscv64/loongarch64 装载链路）；`tools/qemu` 提供真实启动运行器、smoke 测试和四架构 EFI 启动验证（`efi-boot.py`）。

## License

MIT
