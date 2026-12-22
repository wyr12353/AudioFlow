# Changelog

All notable changes to AudioFlow are documented here. / 本项目的重要变更记录于此文件。

## [0.6.6] - 2026-12-23

### 🎛️ AudioFlow DSP 与 PEQ

- **原生 AudioFlow DSP 系统软 EQ（实验性）**：为没有硬件 PEQ 的纯解码、板载声卡与蓝牙耳机提供默认 10 段、最高 32 段的可增减双声道 PEQ，参数实时生效并带 15 ms 平滑过渡；支持 RAM 预览、保存到端点、左右声道独立调校与引擎一键卸载。APO 尚未签名，启用时需一次 UAC；在受保护音频环境中会启用可回滚的 `DisableProtectedAudioDG` 兼容开关，还原设备或卸载时恢复原值。
- **DSP 安装与升级更稳**：安装器按版本化文件名安装引擎 DLL（`AudioFlowApo-<version>.dll`），应用更新不再覆盖正在使用的文件；应用自动选择并注册最新引擎，卸载时清理所有旧版本。
- **重启后的安装闭环**：首次开启兼容开关且当前会话无法验证时，标记“安装未完成”；重启后设备卡片提示该状态，点击修复会自动测试 SFX/MFX/GFX/LFX/EFX 并选出可用槽位（存在原厂 APO 时自动包装）。
- **PEQ 编辑体验**：频点默认启用，工具栏新增“全部启用 / 全部停用”；PEQ 关闭时整页保持锁定；鼠标悬停卡片不再让边缘高亮。

### 🔒 安装、安全与更新

- **主程序恢复标准用户运行**：移除每次启动的管理员提权；安装、更新与日常运行均为 per-user（`%LOCALAPPDATA%\AudioFlow`），更新不再请求 UAC，仅启用/停用软 EQ、安装内置驱动时按需请求。
- **更新器**：校验通过后把 SHA-256 交给自绘安装助手，避免校验后被替换；支持 GitHub 直连与镜像回退，优先读取当前用户 InstallDir。
- **安装器迁移到 Inno Setup**：升级/卸载更可靠；安装失败不再预删主程序；APO 组件仅在端点已还原且 APO 注销后才删除。
- **安全与恢复**：诊断日志模式化脱敏设备路径/GUID/用户名；备份导入限制图片数量与解码前大小；未知音量不再当作 100%，写入失败会回滚；日志轮转失败时截断兜底。

### 🎨 界面与交互

- **HUD 重绘**：扁平化悬浮 HUD、语义化通知类型与更稳的自动隐藏。
- **GPU 背景模糊**：自绘高斯模糊气泡与内联提示，随窗口与主题实时采样。
- **动效与控件**：可拖拽开关、弹簧过渡、平滑滚动与更克制的强调色对比。
- **侧边栏与托盘**：设备快捷操作、托盘菜单重新分组、设置搜索与下拉宽度修正。
- **主题与预设**：自定义主题图片库、常用 EQ 曲线（音乐/游戏）、PNG 分享卡片与 A/B 等响度对比。

### 🐛 驱动与状态修复

- **WalkPlay / TP35 Pro**：修复平坦曲线残留 `-12 dB` 前级导致的音量异常；补齐官方 `LP/HP` 支持与带确认的恢复出厂。
- **读取健壮性**：HID 查询在正常读超时后继续轮询；串口配置失败立即报错避免阻塞；Moondrop 不完整回读不再合成平直曲线；Topping/Fosi/KTMicro 回读更严格。
- **蓝牙与设备识别**：BTHPORT 名称按 UTF-16LE 解码；Topping 异常 profile 数快速失败；设备库匹配规则预归一化，刷新更快。
- **状态一致性**：进程自动切预设失败会重试；live-sync 失败 5 秒后重试；实时预览与已提交曲线正确合并。

### ⚡ 精简与性能

- 移除旧 APO 后台 Host 管线（约 500 行）与无用设备图片 API；合并重复的 pill/fnv1a 实现；把阻塞 IO 移出 UI 线程。

### 📦 安装包与校验

- **Windows x64 安装包**：`AudioFlow_0.6.6_x64-setup.exe`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### 🎛️ AudioFlow DSP & PEQ (English)

- **Native AudioFlow DSP System EQ (experimental)**: Adds an adjustable 10–32 band dual-channel PEQ to pure DACs, onboard audio and Bluetooth headphones, with live parameter updates and a 15 ms smoothed transition, RAM preview, per-endpoint save, independent L/R tuning and one-click engine uninstall. The APO is unsigned, so enabling it needs one UAC prompt; on protected systems it enables a reversible `DisableProtectedAudioDG` compatibility switch that is restored when the endpoint is restored or AudioFlow is uninstalled.
- **Safer DSP install/upgrade**: the installer now ships the engine as a versioned DLL (`AudioFlowApo-<version>.dll`), so app updates never overwrite a file audiodg is using. The app picks and registers the newest engine automatically, and uninstall cleans up every old version.
- **Post-reboot setup completion**: when the compatibility switch was just enabled and activation cannot be verified, the endpoint is marked "Setup pending". After a restart the device card shows that state and Repair tests SFX/MFX/GFX/LFX/EFX to pick a working slot (wrapping an original vendor APO when present).
- **PEQ editing**: bands start enabled and the toolbar adds Enable all / Disable all; the page stays locked while the PEQ toggle is off; hovering a card no longer brightens its border.

### 🔒 Install, Security & Updates (English)

- **Standard-user runtime restored**: removed per-launch elevation; install, updates and normal use are per-user (`%LOCALAPPDATA%\AudioFlow`). Updates no longer request UAC; only enabling/disabling soft EQ or installing the built-in driver does.
- **Updater**: hands the verified SHA-256 to the self-drawn install helper so the file cannot be swapped after verification; supports direct GitHub plus mirror fallbacks and prefers the current user's InstallDir.
- **Inno Setup installer**: more reliable upgrades/uninstalls; a failed install no longer pre-deletes the app; APO assets are removed only after every endpoint is restored and the engine is unregistered.
- **Security and recovery**: diagnostics redact device paths/GUIDs/user names; backup imports cap image count and decoded size; unknown volume is no longer treated as 100% and failed writes roll back; log rotation falls back to truncation.

### 🎨 UI & Interaction (English)

- **HUD refresh**: flatter floating HUD, semantic notice kinds and more stable auto-hide.
- **GPU backdrop blur**: self-drawn Gaussian blur for popovers and inline toasts, sampled live from the window and theme.
- **Motion and controls**: draggable switches, spring transitions, smooth scrolling and more restrained accent contrast.
- **Sidebar and tray**: quick device actions, regrouped tray menu, settings search and dropdown width fixes.
- **Themes and presets**: custom theme image library, curated music/gaming EQ curves, PNG share cards and loudness-matched A/B comparison.

### 🐛 Driver & State Fixes (English)

- **WalkPlay / TP35 Pro**: fixed stale `-12 dB` preamp on flat curves; added official `LP/HP` support and a confirmed factory reset.
- **Read robustness**: HID queries keep polling after a normal read timeout; serial setup fails fast instead of blocking; incomplete Moondrop readback no longer synthesizes a flat curve; Topping/Fosi/KTMicro readback is stricter.
- **Bluetooth and identification**: BTHPORT names decode as UTF-16LE; invalid Topping profile counts fail fast; device-db match rules are pre-normalized for faster refreshes.
- **State consistency**: failed process-trigger applies retry; live-sync retries after 5 seconds; live preview and committed curves merge correctly.

### ⚡ Simplification & Performance (English)

- Removed the dead APO background-host pipeline (~500 lines) and unused device-image APIs; merged duplicate pill/fnv1a helpers; moved blocking I/O off the UI thread.

### 📦 Installer & Verification (English)

- **Windows x64 Installer**: `AudioFlow_0.6.6_x64-setup.exe`
- **SHA-256 Checksums**: `SHA256SUMS.txt`

## [0.6.5] - 2026-12-20

### ✨ 新功能

- **内置常用 EQ 曲线库**：PEQ 调音台新增「常用曲线」气泡菜单，内置 5 套音乐风格曲线（流行 / 古典 / 人声·民谣 / 低音增强 / ACG·电子）与 3 套游戏听声辨位曲线（CS2 / 三角洲行动 / FPS 通用脚步），一键套用到当前 PEQ 草稿；按设备实际滤波类型、频段数量与增益范围自动适配，并给出应用提示。
- **自定义主题背景图片库**：设置 → 外观新增「自定义主题图片」，支持添加多张本地 PNG / JPG / WebP 图片并保存为图库，点击缩略图即可一键切换主页背景（优先于设备照片），可随时切回默认背景或删除已保存图片；当前选中的背景随设置持久化。
- **全新平滑滚动与弹簧动效**：统一引入指数平滑滚动容器与紧凑滚动条，设置页、模态弹窗、气泡菜单与列表滚动更顺滑，并在到达边界时自然传递给外层滚动容器；侧边栏、分段切换、开关、模态进出与标题栏图钉等改用基于物理弹簧的过渡动画，同时遵循系统「减少动态效果」设置。
- **托盘菜单原生重排**：默认输出折叠为带勾选标记的子菜单，增益与滤波状态改为原生单选项，去除 Win32 菜单左侧勾选留白，并收紧长设备名与预设名的截断长度。

### 🐛 修复与优化

- **修复窗口位置与大小记忆失效**：改为按 GPUI 逻辑像素保存客户区矩形，并记住窗口所在显示器的 UUID；启动时按该显示器的可见工作区夹紧尺寸与位置，多显示器 / 副屏、分辨率或 DPI 缩放变化、任务栏位置变化后均可正确恢复；关闭窗口与托盘退出都会保存，旧版物理像素设置自动丢弃一次并升级格式。
- **优化预设应用与状态同步**：应用预设时仅在采样率 / 位深或音量真正变化时才切换音频格式与音量（降低音量先于硬件写入，升高在硬件成功后写入），避免音频流无谓重建与瞬态爆音；应用完成后不再触发耗时数秒的全量端点 / HID 重扫；实时 RAM 预览与硬件状态同步加入更精确的 PEQ 比较与去重。
- **PEQ 调音台与弹窗细节**：PEQ 频响图滚轮微调 Q 取消（滚轮回归页面平滑滚动），保留拖拽调节频率 / 增益与双击归零；常用曲线弹层、气泡锚定壳、模态过渡、频段表格布局、试听信号条、设置页滚动条与标题栏控制按钮统一整理优化。
- **驱动与解析健壮性**：修正并加固 Airoha、飞傲（FiiO）串口帧解析、Fosi SysEx 命令帧、RME、山灵 Gaia、SPP、天使吉米 LUNA、拓品、WalkPlay 等多品牌驱动读写与提交路径；AutoEQ / CSV 解析忽略 NaN / Infinity 等非法数值；备份恢复写入逻辑统一收口，清理死代码与未使用依赖。

### 📦 安装包与校验

- **Windows x64 安装包**：`AudioFlow_0.6.5_x64-setup.exe`
- **SHA-256 校验文件**：`SHA256SUMS.txt`（支持应用内自动更新自动校验）

### ✨ What's New (English)

- **Built-in Curated EQ Preset Library**: New "EQ Presets" popover in PEQ studio with 5 music curves (Pop, Classical, Vocal / Acoustic, Bass Boost, ACG / Electronic) and 3 competitive gaming curves (CS2, Delta Force, FPS Footsteps). One click applies a curve to the current PEQ draft, adapting bands to the device's filter types, band count and gain range.
- **Custom Theme Image Gallery**: Appearance settings add "Custom Theme Images" — save multiple local PNG / JPG / WebP backgrounds into a managed gallery, click any tile to switch the dashboard backdrop instantly (taking precedence over the device photo), reset to the default background or delete saved images. The active choice persists in settings.
- **Smooth Scrolling & Spring Animations**: Exponential wheel-smoothing containers and compact scrollbars across settings, modals, popovers and lists, with natural scroll chaining at boundaries; physics-based spring transitions for sidebar, segmented controls, toggles, modal presence and the title bar pin icon, honoring the system reduced-motion preference.
- **Reworked Native Tray Menu**: Default output is folded into a checked submenu, gain and filter states use native radio items, the Win32 check gutter is removed, and long device / profile names truncate more compactly.

### 🐛 Fixes & Improvements (English)

- **Fixed Window Bounds Persistence**: Window client rects are now saved in GPUI logical pixels together with the display UUID. On launch the rectangle is clamped into that display's visible work area, so secondary monitors, resolution / DPI scale changes and taskbar changes all restore correctly. Bounds save on both window close and tray quit, and legacy physical-pixel bounds are dropped once and migrated to the new format.
- **Smarter Profile Apply & State Sync**: Applying a profile now switches audio format / volume only when they actually differ (lowering volume before hardware writes, raising it after hardware succeeds), avoiding needless stream teardown and transient pops. Post-apply multi-second full endpoint / HID rescans are skipped, and PEQ comparison / deduplication is tightened for live RAM preview and hardware state sync.
- **PEQ Studio & Popup Polish**: Wheel-over-graph Q tuning is removed (the wheel scrolls the page smoothly again), while drag-to-tune and double-click-to-zero remain. Unified anchored popover shells, modal transitions, band table layout, test-tone bar, settings scrollbars and title bar buttons.
- **Driver & Parsing Hardening**: Refined read / write / commit paths for Airoha, FiiO serial frame parsing, Fosi SysEx command frames, RME, Shanling Gaia, SPP, Tanchjim LUNA, Topping and WalkPlay; AutoEQ / CSV parsing now ignores non-finite values such as NaN and Infinity; consolidated atomic backup restore writes and removed dead code and unused dependencies.

### 📦 Installer & Verification (English)

- **Windows x64 Installer**: `AudioFlow_0.6.5_x64-setup.exe`
- **SHA-256 Checksums**: `SHA256SUMS.txt` (automatically verified by the built-in updater)

## [0.6.3] - 2026-12-19

### ✨ 新功能

- **内置 WHQL 签名 `libusb-win32 v1.4.0.2` 一键过滤驱动**：天使吉米（LUNA AT / LUNA / SPACE）与山灵 / ONIX / EarFun A 代小尾巴支持在设备卡片与设置中一键安装/卸载驱动，免装第三方软件或手动配置 Zadig；主程序保持非管理员运行，提权助手严格校验硬编码解码器 `VID:PID` 白名单与临时结果文件路径。
- **左右独立双声道 PEQ 与实时频谱（RTA）**：支持 RME ADI-2、Equalizer APO 等设备切换联动 / 左 / 右声道独立调校与互拷；PEQ 调音台集成 WASAPI 回环实时频谱与峰值电平监控，并支持单段 Solo 独奏与表格内联数字编辑。
- **全局快捷键与无焦点悬浮 HUD**：支持 7 组全局热键（切换默认输出、开关 PEQ、切换增益、静音、音量增/减、显示/隐藏主窗口）及任意场景预设热键，带冲突检测；原生 Win32 `UpdateLayeredWindow` 悬浮 HUD 不抢占全屏游戏或输入焦点，支持位置与停留时长自定义。
- **进程/游戏前台自动切预设**：支持「仅前台窗口触发」、多预设优先级排序与退出无损恢复。
- **全面个性化与精细设备管理**：新增 6 套自定义主题强调色、记忆侧边栏折叠状态、跳过启动动画、自定义设备别名（全局同步至侧边栏、仪表盘、托盘、HUD 与分享卡片）、按设备独立隐藏/恢复、音量提示音开关、热键音量步进（`1% / 2% / 5%`）、悬浮 HUD 停留时长（`1.2s–3.0s`）、后台硬件轮询开关，以及 PEQ 默认参考目标曲线、A/B 默认响度匹配与默认 RTA 开关。
- **完善 GitHub 项目文档**：重写中英及多语言 README，新增 `CONTRIBUTING.md`、`SECURITY.md` 与 PR 模板。

### 🐛 修复与优化

- 拆分 `audioflow-core` 与 `audioflow-gpui` 核心模块，恢复迁移过程中的界面细节与设置页跨分组逐项搜索。
- 强化硬件写入失败后的状态回读与回滚，修复 RME ADI-2 切回单声道 PEQ 及保存关闭状态的一致性问题。
- 全局热键改为独立串行工作线程执行，并在切换增益后同步更新未保存 PEQ 草稿中的非 PEQ 字段。
- 优化仅前台触发规则时的进程监控开销，避免不必要的全量进程快照。

### 📦 安装包与校验

- **Windows x64 安装包**：`AudioFlow_0.6.3_x64-setup.exe`
- **SHA-256 校验文件**：`SHA256SUMS.txt`（支持应用内自动更新自动校验）

### ✨ What's New (English)

- **Built-in WHQL-Signed `libusb-win32 v1.4.0.2` Filter Driver**: One-click driver install/uninstall directly inside AudioFlow for Tanchjim (LUNA AT / LUNA / SPACE) and Shanling / ONIX / EarFun A-Gen EP0 dongles — no third-party suites or manual Zadig setup required. The main app remains non-elevated while the single-shot UAC helper enforces a strict DAC `VID:PID` allowlist and canonical temp-directory validation.
- **Dual-Channel (L/R) PEQ & Live WASAPI RTA Spectrum**: Independent Left/Right PEQ editing with L↔R copy on supported devices (RME ADI-2, Equalizer APO), real-time loopback FFT spectrum overlay, peak metering, per-band Solo audition, and inline numeric table editing.
- **Global Hotkeys & Non-Activating Floating HUD**: 7 system global hotkeys (Cycle Output, Toggle PEQ, Cycle Gain, Toggle Mute, Volume Up/Down, Show/Hide Main Window) plus per-profile hotkeys with live conflict detection, paired with a native Win32 layered HUD that never steals focus.
- **Foreground-Only Process Triggers & Priority Ordering**: Trigger scene profiles on app launch or foreground focus with automatic restoration on exit.
- **Expanded Personalization & Device Management**: Added 6 accent color presets, remembered collapsed sidebar, optional startup splash skip, custom device aliases (synced across sidebar, dashboard, tray, HUD & share cards), per-device hiding/restoring, volume chime toggle, volume hotkey step (`1% / 2% / 5%`), HUD duration (`1.2s–3.0s`), live hardware polling toggle, and PEQ studio defaults (target curve, A/B loudness match, RTA).
- **Updated GitHub Documentation**: Rewrote READMEs across all 8 languages and added `CONTRIBUTING.md`, `SECURITY.md`, and PR templates.

### 🐛 Fixes & Improvements (English)

- Modularized `audioflow-core` and `audioflow-gpui` views/actions, restored migrated UI polish, and added cross-section per-item Settings search.
- Hardened hardware write failure reconciliation/rollback and fixed RME ADI-2 linked-mode sync and disabled-state commit handling.
- Moved global hotkey execution onto a dedicated worker thread and synced non-PEQ hardware updates even when an unsaved PEQ draft is open.
- Skipped full process snapshots in `process_watcher` when only foreground-only profile triggers are configured.

### 📦 Installer & Verification (English)

- **Windows x64 Installer**: `AudioFlow_0.6.3_x64-setup.exe`
- **SHA-256 Checksums**: `SHA256SUMS.txt` (automatically verified by the built-in updater)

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
