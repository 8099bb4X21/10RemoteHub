# 参与开发

1.0 的代码在 `v1/`（Rust + Tauri，前端 React）。需要 Rust stable、Node.js 与 pnpm。

- 测试：在 `v1/` 执行 `cargo test --workspace`；前端在 `v1/apps/desktop` 执行 `pnpm install`、`pnpm test` 与 `pnpm build`（含类型检查）。
- Windows 安装包：在 Windows 上执行 `v1/apps/desktop/packaging/windows/build_setup_exe.ps1 -VbCableZip <官方 VB-CABLE 压缩包>`（先跑全部测试再打包）。
- macOS：`v1/apps/desktop/packaging/macos/build_release_mac.sh` 编译两种架构，`build_setup_pkg.sh` 打安装包；Mac 包里的 libusb 用 `build_libusb.sh` 按 macOS 12 从官方源码编译。
- 依赖有变化时运行 `python3 v1/scripts/third_party_notices.py`，更新随安装包附带的第三方许可清单。
- 两个打包脚本都会把本机路径从程序里替换掉（`--remap-path-prefix`），发布前用 `strings` 检查程序里没有个人路径。

测试默认采用临时配置和模拟设备；不要在自动测试中接管 USB、安装驱动、改变默认麦克风或发送真实按键。实机与模拟验证分开，离屏通过不代表真机功能通过。

修复请附复现步骤、影响平台和对应回归测试。提交前检查差异，不提交录音、个人配置、完整日志、设备序列号、蓝牙地址、密钥、构建产物或第三方闭源库。截图用示例配置；新增素材注明作者、来源和许可。第三方代码保留原始版权与许可，不把第三方许可证改写为项目 MIT。

新依赖说明用途、许可与实际打包范围；修改驱动接管、补键组件、默认音频路由或更新流程时，增加失败、退出和恢复测试。

普通问题可以提交公开 issue。安全漏洞按 [SECURITY.md](SECURITY.md) 处理。PR 描述说明问题、修复后行为、已执行验证以及未验证部分。
