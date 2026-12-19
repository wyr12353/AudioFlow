# Changelog

All notable changes to AudioFlow are documented here. / 本项目的重要变更记录于此文件。

## [0.6.2] - 2026-12-19

### ✨ 新功能

- 启动时显示纯色启动遮罩与居中应用图标，完成图标淡入、加载等待、图标淡出和遮罩淡出后再进入主界面。
- 所有可读硬件设备支持后台状态同步；WalkPlay 控制项使用轻量快轮询，PEQ 与设备特有扩展使用全量回读，其他 HID、串口、BLE、SPP 与 libusb 设备按传输能力限速。
- 增加自适应同步策略：窗口隐藏时暂停，仅快速轮询当前选中设备，其他设备与空闲设备自动降频，检测到外部变化后短时加速。
- 恢复 AutoEQ 自定义目标 CSV、6/8/10/16 kHz 拟合上限、分享卡片复制图片、Soft EQ 下载/本地安装入口与更新发布页入口。

### 🐛 修复

- 修复所有自绘滑块无法拖动、拖出控件后中断以及缺少键盘操作的问题。
- 修复自绘下拉菜单与模态背景的鼠标 hover、点击和滚动穿透。
- 修复 PEQ 滚轮调整同时滚动页面、频点拖出图表后状态残留，以及滚动嵌套穿透。
- 修复系统音量双向同步迟钝、拖动期间外部回显抢占和拖动定时任务堆积。
- 修复托盘右键菜单被长设备名撑宽，并在硬件状态同步后及时刷新。
- 恢复 AutoEQ 搜索防抖，以及格式切换、默认输出、PEQ 槽位和曲线还原等操作反馈。

### ⚙️ CI 与发布

- GitHub Actions 组合使用 Swatinem `rust-cache` 与 sccache：PR 只恢复缓存，`main` 保存开发缓存，版本标签保存 Release 缓存，避免无状态 runner 重复编译 GPUI 依赖和挤占缓存配额。
- CI 与 Release 关闭增量编译和调试信息，减少缓存体积与链接压力；过程宏保持默认优化级别，Release 使用 thin LTO、16 个 codegen units，并在 Windows 上通过 `rust-lld` 链接。
- Clippy 与测试统一使用 `--workspace --all-targets`，复用相同 feature set 和构建产物；移除被全目标测试覆盖的重复 `cargo build` 检查，并在日志中输出 sccache 命中统计。
- Release 工作流只查询对应提交是否已有成功的 CI 结果，不再在发布前重复编译并运行一遍 Clippy/测试，只保留一次 Release 构建和安装包打包。

### 📦 安装包与校验

- **Windows x64 安装包**：`AudioFlow_0.6.2_x64-setup.exe`
- **SHA-256 校验文件**：`SHA256SUMS.txt`（支持应用内自动更新自动校验）

### ✨ What's New (English)

- Added a solid-color startup splash with a centered app icon. The icon fades in, loading completes, then the icon and overlay fade out before entering the main interface.
- Added background state synchronization for all readable hardware devices. WalkPlay controls use lightweight fast polling, PEQ and device-specific extensions use full readback, and other HID, serial, BLE, SPP, and libusb devices are rate-limited according to transport capabilities.
- Added an adaptive synchronization policy: pause while the window is hidden, fast-poll only the selected device, lower the polling rate for other and idle devices, and temporarily accelerate after external changes are detected.
- Restored AutoEQ custom target CSV import, 6/8/10/16 kHz fitting limits, share-card image copy, Soft EQ download and local installation entry points, and the update release-page link.

### 🐛 Fixes (English)

- Fixed custom sliders that could not be dragged, lost interaction when the pointer left the control, or lacked keyboard operation.
- Fixed mouse hover, click, and scroll pass-through on custom dropdown menus and modal backdrops.
- Fixed PEQ wheel adjustments also scrolling the page, residual state after dragging a frequency point outside the graph, and nested scroll pass-through.
- Fixed sluggish two-way system-volume synchronization, external echo updates interrupting active drags, and accumulated drag timers.
- Fixed long device names widening the tray context menu and refreshed it promptly after hardware-state synchronization.
- Restored AutoEQ search debouncing and feedback for format switching, default output changes, PEQ slot switching, and curve restoration.

### ⚙️ CI & Release (English)

- Combined Swatinem `rust-cache` with sccache in GitHub Actions: pull requests only restore caches, `main` saves the development cache, and version tags save the release cache, avoiding repeated GPUI compilation on stateless runners and overconsuming cache quota.
- Disabled incremental compilation and debug information in CI and Release builds to shrink caches and reduce linker pressure; procedural macros retain their default optimization level, and Release builds now use thin LTO, 16 codegen units, and `rust-lld` linking on Windows.
- Aligned Clippy and tests on `--workspace --all-targets` so both reuse the same feature set and build artifacts, removed the redundant `cargo build` preflight covered by all-target tests, and added sccache hit statistics to workflow logs.
- Release jobs now verify that the commit already has a successful CI run instead of recompiling and rerunning Clippy/tests during publishing, leaving one Release build and installer packaging pass.

### 📦 Installer & Verification (English)

- **Windows x64 Installer**: `AudioFlow_0.6.2_x64-setup.exe`
- **SHA-256 Checksums**: `SHA256SUMS.txt` (automatically verified by the built-in updater)

## [0.6.1] - 2026-12-19

### 🐛 修复

- Windows 原生文件选择与保存对话框改为在独立线程执行，避免对话框消息循环在 GPUI 回调中重入正在借用的应用实体，修复打开或保存文件时可能卡死、崩溃的问题。
- 同时加入单对话框互斥与异步结果回传，覆盖设备图片、分享卡片 PNG、本地 Equalizer APO 安装包、AutoEQ 文本导入导出与实测 CSV，以及配置备份导入导出。

### 📦 安装包与校验

- **Windows x64 安装包**：`AudioFlow_0.6.1_x64-setup.exe`
- **SHA-256 校验文件**：`SHA256SUMS.txt`（支持应用内自动更新自动校验）

### 🐛 Fixes (English)

- Moved native Windows file selection and save dialogs to a dedicated thread to prevent their message loop from re-entering an application entity that was still mutably borrowed by a GPUI callback. This fixes freezes and crashes when opening or saving files.
- Added single-dialog exclusion and asynchronous result delivery across device photos, share-card PNG exports, local Equalizer APO installers, AutoEQ text import/export and measured-CSV import, and configuration backup import/export.

### 📦 Installer & Verification (English)

- **Windows x64 Installer**: `AudioFlow_0.6.1_x64-setup.exe`
- **SHA-256 Checksums**: `SHA256SUMS.txt` (automatically verified by the built-in updater)

## [0.6.0] - 2026-12-19

### 🏗️ 架构迁移

- 桌面宿主和界面从 Tauri v2 + React 19 完整迁移为纯 Rust 原生应用，使用 GPUI 与 `gpui-kit`，移除 Node.js、pnpm、Tauri CLI 和 WebView2 运行依赖。
- 源码重组为 `audioflow-core` 与 `audioflow-gpui` 两个工作区 crate，分别承载设备、音频与持久化逻辑和原生界面、平台集成。
- 测试音发生器改用原生 Rust 音频引擎，不再依赖浏览器 Web Audio。

### 🎛️ 设备与状态

- 保留 USB HID、USB-MIDI、USB 串口、蓝牙 SPP、蓝牙 BLE 和 `libusb0` 驱动链路及现有设备协议。
- 设备拓扑刷新与单端点写入拆分：不同设备可并行操作，拓扑变更仍与所有端点写入互斥。
- PEQ、音量和硬件控件滑块改为每端点单驱动任务与最新值合并，避免拖动期间堆积后台任务。
- 写入代数与设备身份检查会丢弃迟到响应；切换设备或拔出设备后，旧任务不再污染当前界面。
- 多步硬件写入失败后回读设备真实状态，回读失败时不再继续把旧缓存当作当前状态。
- 硬件控件写入失败只恢复该次请求涉及的字段，不覆盖尚未保存的 PEQ 草稿。

### 🛡️ 可靠性

- PEQ 写入在进入驱动前拒绝 NaN、Infinity 等非法参数。
- Equalizer APO 配置与持久化存储采用两阶段提交，存储失败时回滚已生成的运行时配置。
- 原子文件写入改用每次唯一的暂存文件，修复并发写同一路径时互相截断临时文件的问题；AutoEQ 配置缓存同步改用原子写。
- 热插拔安全音量、默认输出切换或场景恢复失败后不再误标记为完成。
- BLE 通知改用有界队列，避免异常设备持续通知造成无界内存增长。
- 释放后的设备锁与端点锁不再长期保留。

### 🔒 隐私

- 诊断报告复制时默认移除序列号、HID 实例路径、端点标识和用户数据目录，并从日志中清除对应敏感值。

### 📦 兼容性

- 用户设置和场景配置继续使用 `%APPDATA%\AudioFlow`，原生版会复用 v0.5.x 已有数据。
- Windows 安装包继续使用 NSIS 生成，并附带 `SHA256SUMS.txt` 完整性校验文件。

### 📦 安装包与校验

- **Windows x64 安装包**：`AudioFlow_0.6.0_x64-setup.exe`
- **SHA-256 校验文件**：`SHA256SUMS.txt`（支持应用内自动更新自动校验）

### 🏗️ Architecture Migration (English)

- Migrated the desktop host and interface from Tauri v2 + React 19 to a pure Rust native application built with GPUI and `gpui-kit`, removing Node.js, pnpm, Tauri CLI, and WebView2 runtime dependencies.
- Reorganized the source into two workspace crates: `audioflow-core` for device, audio, and persistence logic, and `audioflow-gpui` for the native interface and platform integration.
- Replaced the browser Web Audio test-tone generator with a native Rust audio engine.

### 🎛️ Devices & State (English)

- Preserved the USB HID, USB-MIDI, USB serial, Bluetooth SPP, Bluetooth BLE, and `libusb0` driver paths and existing device protocols.
- Separated device-topology refreshes from per-endpoint writes so different devices can operate in parallel while topology changes remain mutually exclusive with all endpoint writes.
- Changed PEQ, volume, and hardware-control sliders to a single driver task per endpoint with latest-value coalescing, preventing background task buildup during drags.
- Added write-generation and device-identity checks to discard late responses so old tasks cannot affect the current interface after switching or unplugging devices.
- Added hardware readback after failed multi-step writes so stale cache values are no longer presented as current when readback also fails.
- Limited failed hardware-control recovery to the fields touched by that request, preserving unsaved PEQ drafts.

### 🛡️ Reliability (English)

- Rejected invalid PEQ values such as NaN and Infinity before they reach a driver.
- Added two-phase persistence for Equalizer APO configuration and stored settings, rolling back generated runtime configuration if storage fails.
- Changed atomic writes to use a unique staging file per operation, fixing concurrent writes truncating each other's temporary file; AutoEQ configuration caching now uses atomic writes as well.
- Prevented failed hot-plug safe-volume limits, default-output switches, or profile restoration from being marked as completed.
- Switched BLE notifications to a bounded queue to prevent unbounded memory growth from a noisy device.
- Released abandoned device and endpoint locks instead of retaining them indefinitely.

### 🔒 Privacy (English)

- Redacted serial numbers, HID instance paths, endpoint identifiers, and the user data directory from copied diagnostic reports, including matching sensitive values in recent logs.

### 📦 Compatibility (English)

- Settings and scene profiles continue to use `%APPDATA%\AudioFlow`, allowing the native edition to reuse existing v0.5.x data.
- Windows installers continue to be produced with NSIS and include a `SHA256SUMS.txt` integrity file.

### 📦 Installer & Verification (English)

- **Windows x64 Installer**: `AudioFlow_0.6.0_x64-setup.exe`
- **SHA-256 Checksums**: `SHA256SUMS.txt` (automatically verified by the built-in updater)
