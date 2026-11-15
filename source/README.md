# Minix3-Rust source workspace

Rust 重写 MINIX3 的实验性源码工作区，目标架构为 x86-64、AArch64、RISC-V64 和 LoongArch64。**系统尚未完整实现，也未完成四架构 UEFI 启动。**

实际能力、已验证范围、上游参考版本、构建命令和未完成工作统一记录在[项目根目录 README](../README.md)。请以该文档及实际 QEMU 测试结果为准。

从仓库根目录构建与测试：

```bash
bash build.sh x86_64
bash build.sh check x86_64
python3 tools/qemu/smoke.py x86_64 --media disk --timeout 60
python3 tools/qemu/smoke.py x86_64 --media iso --timeout 60
cargo test --manifest-path tests/Cargo.toml --workspace --exclude tests-integration
```

在本目录检查单个内核与宿主机镜像工具：

```bash
cargo check -p kernel --features smp --target x86_64-unknown-none
cargo check -p kernel --features smp --target aarch64-unknown-none
cargo check -p kernel --features smp --target riscv64gc-unknown-none-elf
cargo check -p kernel --features smp --target loongarch64-unknown-none
cargo check -p bootloader --target aarch64-unknown-uefi
cargo test -p isoimage
```

这些内核检查通过不意味着整项目在相同架构上可运行。当前可靠的命令级启动测试仅覆盖 x86-64；全量非 x86 构建仍包含未移植的驱动。PM、VFS、VM、RS 等服务尚未接入实际启动路径，现有内核 RAMFS 系统调用也尚未替换为用户态服务协议。
