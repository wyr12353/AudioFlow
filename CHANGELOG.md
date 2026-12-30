# Changelog

All notable changes to AudioFlow are documented here. / 本项目的重要变更记录于此文件。

## [Unreleased]

## [0.8.6] - 2026-12-31

### ✨ 界面重构、悬浮 HUD 升级与交互动效精修

- **设置页与 PEQ Studio 布局重构**：
  - 将设置页重新归纳为 7 大分类，精简自解释选项的冗余说明，并将「原生硬件驱动支持清单」收纳为可点击进入的二级页面，外层更简洁清爽；
  - 重构 PEQ Studio 顶部工具栏为固定两行布局（「还原 / 保存」锁定右上角，窗口缩放不再整行错位挤压），将「存至耳机库」移至频段表底部操作区；「自动拟合」弹窗升级为 4×2 目标曲线网格并补齐交互过渡动画。
- **悬浮 HUD 视觉升级与布局锁定**：
  - 保持原有 `352 × 56 dp` 外观尺寸，显著放大内部图标、标题、音量百分比与胶囊徽章字号，新增双层解析 SDF 投影、磨砂玻璃高光描边与 8 类提示的定制矢量图标徽章；
  - 锁定百分比槽位、右侧 `68 × 26 dp` 徽章槽位及中英文统一光学基线，任意内容切换均不再导致元素晃动或位移。
- **动效、侧边栏与视觉细节精修**：
  - **侧边栏收起/展开优化**：锁定文字、胶囊标签与底部按钮的展开态宽度并禁止收缩重排，收起前半段经 `smoothstep` 快速平滑淡出，折叠态默认设备绿点错峰淡入，选中指示条按行索引同步跟随，彻底消除收起时的文字与控件挤压；
  - **圆形主题切换动效优化**：保留点击处扩散的 GPU 圆形揭开动效，首帧精确从半径 `0` 起步（消除 DWM 材质切换引起的首帧跳变）并同步标题栏日/月图标切换时机；
  - **输入框光标与暗色弹窗精修**：恢复标准 530ms 亮灭闪烁的白色光标并进一步加快平移速度（临界阻尼弹簧 `6000 / 154.92`）；去除暗色模式下设置/PEQ 弹窗与标题头的偏蓝底色，还原中性深灰质感；为启动动画中心图标新增轻柔双层投影。

### 🛡️ 硬件驱动、AudioFlow DSP 与全栈稳定性加固

- **飞傲 FiiO KA17 硬件回读加固与失败恢复卡片**：
  - `FiioDriver` 强制要求双向 HID 集合（拒绝仅输出集合），适配 KA17 33 字节输入报告、跳过无响应的 `0x0B` 固件查询并按官方节奏加入 `15ms` 命令间隔与重试；默认 BYPASS / 原厂预设模式下容错放行 PEQ 查询，同时将核心 PEQ 读取优先于可选辅助控制并按独立预算限流；
  - 沉浸式与 Bento 仪表盘均新增「硬件状态读取失败」恢复卡片（展示脱敏错误原因与「重新检测 / 打开设备探测仪」按钮），硬件回读异常时不再呈现大片空白。
- **多品牌协议与底层传输深度加固**：
  - **Topping**：修复立体声联动 `apply_peq_ram` 未同步写右声道、PEQ 关闭（`-1`）时 `read_state` 失败以及上传组装器重复尾帧导致的槽位偏移，并校验 RX CRC-16/MODBUS；
  - **Fosi / SMSL / RME / miniDSP / Nothing / Qudelix / Moondrop / HiBy / Shanling**：修复 Fosi FPS/SMSL 禁用频段误报回读不匹配、DS3 `0x9E` 传输兼容与 ZH1 关闭态同步；修复 RME `midiOutReset` 掩盖发送超时；修复 Nothing 响应最小长度边界、FiiO SPP 帧长上限与 Qudelix 多包计数变化卡死；补齐 miniDSP 校验和验证与型号地址精确匹配；
  - **HID / BLE / 串口底层**：合并重叠 I/O 封装并修复 `IOCTL_HID_GET_FEATURE` 参数与同步完成字节计数、USB 字符串超时后晚到结果晋升缓存、WinRT BLE 异步超时上限与 8N1 串口 `DCB` 全位清零。
- **AudioFlow DSP（软 APO）与更新器加固**：
  - 软 APO 实时心跳支持同开机周期内空闲保活（不再误回落为「等待音频服务加载」）；修复 `AudioFlowApo.cpp` 静音尾音淡变期缓冲区重叠拷贝 UB、空闲持续输出 `BUFFER_VALID` 导致的待机功耗问题及 Convolver IR 临时异常误杀全部 DSP；`endpoint-manager.ps1` 补齐 `RestoreAll` 孤儿 COM 清理与 `RefreshEngine` 升级刷新；
  - 更新器全面加固：随机私有暂存目录（保留 `SY`/`BA`/`OW` 权限）、可取消校验与全阶段超时预算、`%TEMP%` 陈旧暂存清理、注册表 `InstallDir` 优先启动及后台线程卸载清理；修复 `device_images` 校验改为轻量读头避免 UI 线程重复加载大图，并支持 8K 壁纸（64MP 上限）。

### 📦 发行包与校验

- **Windows x64 安装包**：`AudioFlow_0.8.6_x64-setup.exe`
- **Windows x64 便携版**：`AudioFlow_0.8.6_x64.zip`
- **Windows ARM64 安装包**：`AudioFlow_0.8.6_arm64-setup.exe`
- **Windows ARM64 便携版**：`AudioFlow_0.8.6_arm64.zip`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### ✨ UI Polish, HUD Redesign & Full-Stack Hardening (English)

- **Settings & PEQ Studio Reorganization**: Reorganized Settings into 7 clean categories with trimmed descriptions and a drill-down Supported Drivers sub-page; locked PEQ Studio into a 2-row toolbar (`Revert / Save` pinned top-right) with `Save to Headphones` moved to the band table footer, and upgraded Auto-Fit with a 4×2 target grid and smooth animations.
- **Redesigned Floating HUD**: Kept the compact `352 × 56 dp` outer capsule while enlarging interior typography, volume bar, and bespoke vector icon medallions with analytical 2-layer SDF shadow and locked geometric slots so nothing jitters across content changes.
- **Sidebar Collapse, Theme Ripple & Input Polish**: Locked sidebar label/badge/footer containers to their expanded widths with `flex_shrink_0` and smooth early fade-out so collapsing never squishes text or pills; stamped circular theme ripple start time on frame 0 and locked title-bar icon timing for zero launch jump; refined caret to crisp 530ms white blinking with faster critically-damped glide; neutralized dark-mode popover/modal blue tint; added a subtle 2-layer drop shadow to the startup splash icon.
- **FiiO KA17 & Multi-Driver Reliability**: Hardened `FiioDriver` bidirectional HID matching, 33B input sizing, `15ms` KA17 pacing, BYPASS/factory-slot tolerance, and PEQ-first query budgeting, plus added a Hardware Read Failed recovery card to both dashboards. Fixed stereo-linked writes and PEQ-off `-1` handling on Topping, disabled-band verification on Fosi FPS / SMSL, RME `midiOutReset` timeout masking, Nothing SPP frame bounds, miniDSP checksum & address matching, overlapped HID feature I/O, and bounded WinRT BLE discovery.
- **AudioFlow DSP (Soft APO), Updater & Core Hardening**: Kept idle APO runtime active within the current boot session; fixed `AudioFlowApo.cpp` silent-tail crossfade overlapping `memcpy` UB, idle silence-floor gating (`BUFFER_SILENT`), and transient Convolver IR error handling; hardened updater staging directories, cancellation, stale temp cleanup, and header-only image validation (preserving 8K/64MP support).

## [0.8.5] - 2026-12-30

### 🐛 关键热修复与体验优化

- **修复 Windows 10 22H2 安装 AudioFlow DSP（软 APO）失败**：`endpoint-manager.ps1` 此前对 `HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Audio` 及备份目录调用了 `New-Item -Force`（PowerShell 注册表提供程序会尝试先删除整棵子项树再重建，在 Win10 22H2 上触发 `ArgumentException: 该子项不存在，因此无法删除子项目录树`，且在多设备安装时会误删其他设备的备份键）。现已改为幂等的 `.NET RegistryKey.CreateSubKey`（`Ensure-RegistryKey`）并直接通过 `Set-RegistryValueExact` 写入 `DisableProtectedAudioDG`，并补充回归测试防止此类破坏性写法回流。
- **修复飞傲 FiiO KA17（`2972:0093`）真机未枚举原生 HID 控制通道的问题**：统一底层 Windows HID 枚举过滤（`win_hid::enumerate_filtered`）与驱动探测层的 `is_standard_input_hid_caps` 口径，保留键鼠屏蔽的同时不再误杀 KA17 的 `usage_page=0x0001 / usage=0x0000 (33B)` 控制集合，使其可正常直连原生 10 段硬件 PEQ 与完整控制台。
- **修复最小化/隐藏托盘后恢复窗口时自定义主图短暂闪烁**：新增 `ensure_photo_loaded_sync` 在托盘、热键及任务栏恢复的首帧绘制前同步预热当前设备的自定义主图，并为最小化/隐藏时的显存与内存释放增加 `1.5s` 宽限期，兼顾常驻后台的低内存占用与恢复窗口零闪烁。
- **输入框光标平移速度精调**：将临界阻尼弹簧参数由 `(2100.0, 91.65)` 进一步收紧至 `(3100.0, 111.35)`（约 `68ms` 无过冲利落收尾），打字与方向键移动更加跟手。

### 📦 发行包与校验

- **Windows x64 安装包**：`AudioFlow_0.8.5_x64-setup.exe`
- **Windows x64 便携版**：`AudioFlow_0.8.5_x64.zip`
- **Windows ARM64 安装包**：`AudioFlow_0.8.5_arm64-setup.exe`
- **Windows ARM64 便携版**：`AudioFlow_0.8.5_arm64.zip`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### 🐛 Critical Hotfixes & Polish (English)

- **Fixed AudioFlow DSP (Soft APO) Install Failure on Windows 10 22H2**: Replaced destructive `New-Item -Force` calls on registry paths in `endpoint-manager.ps1` (which invoked `DeleteSubKeyTree` on `HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Audio` and `$BackupRoot`, failing with `ArgumentException` on Win10 22H2 and risking wiping sibling endpoint backups) with an idempotent `.NET RegistryKey.CreateSubKey` helper (`Ensure-RegistryKey`) and `Set-RegistryValueExact`, backed by a regression test.
- **Fixed FiiO KA17 (`2972:0093`) Real-Hardware HID Enumeration**: Unified `win_hid::enumerate_filtered` with `is_standard_input_hid_caps` so standard mice/keyboards remain skipped while KA17's `usage_page=0x0001 / usage=0x0000 (33B)` vendor control collection passes through to `FiioDriver::probe()` for native 10-band PEQ and full hardware controls.
- **Eliminated Custom Hero Photo Flash on Minimize/Tray Restore**: Added `ensure_photo_loaded_sync` to warm the active device's custom hero photo before the first restored frame paints across tray, hotkey, and taskbar restore paths, plus a `1.5s` grace period before releasing background caches so quick minimize/restore bounces are instantaneous while long tray hides retain the full memory/VRAM savings.
- **Crisper Input Caret Glide**: Tightened the critically-damped caret spring to `(3100.0, 111.35)` (~68 ms settle, zero overshoot) for snappier typing and navigation feel.

## [0.8.4] - 2026-12-30

### 🎧 新增硬件驱动、机型与控制台深度适配（设备库 185→202 型号、31→33 品牌）

- **双木三林 SMSL（新品牌）**：新增 `smsl` USB HID 驱动，支持 **SU-3** / **D150**（`20B1:0016–0018` 或品牌门控的 `152A:889B`），最高 32 段浮点 PEQ（`8 / 16 / 24 / 32` 动态档位 `0xB3`/`0xB4`，8 段档位下编辑器仍开放完整 32 段网格，启用高段保存时自动切档并经 ACK 校验），按 `0x91` 动态生成用户槽位，`0x92` Flash 保存（8s 超时与状态校验）与 `0x9D` 开关 ACK 校验，禁用段使用 `type=0` 并保留频段增益/频点/Q 与带宽。
- **云姬 YUNJI（新品牌）**：新增 `yunji_xuanrun` 驱动，支持 **43198 Pro / 43198 Ultra / You Got Me**（基于内置 WHQL 签名 `libusb0` 过滤驱动一键安装），提供 60 级硬件音量、DAC 滤波、高低增益、声道平衡、LED 指示灯与防爆音控制，并可搭配 AudioFlow DSP 软 EQ。
- **飞傲 FiiO 扩展与全量硬件控制台接入**：
  - 新增 **DM15 / DM15 R2R** 双通道支持（HID `2972:0153/0154/0163/0164` 10 段 PEQ + 名称门控串口 `1A86:55D3`）；
  - 新增无 PEQ 旧代小尾巴驱动 `fiio_legacy`，覆盖 **KA5**（`C7 A5` EP0）及 **KA13 / KA11 / Q11**（XMOS 16B HID）硬件控制 + AudioFlow 软 EQ 混合模式；
  - 深度补全 **KA17 / KA15 / BTR17 / QX13 / JA11 / Melody / Tiny / Retro Nano** 等机型的扩展硬件控制台选项（屏幕亮度/旋转/主题/自动息屏、UAC 版本、同轴 S/PDIF、最大音量限制、音量阶数、按键模式、麦克风检测、设备语言等），主页控制台自动归组展示「设备与屏幕设置」。
- **弗西 Fosi Audio 扩展**：新增 **ZH1 / ZH3 / C1 / C3** 支持并强化 **DS3**（固件 ≥ 1.4.15 自定义槽动态 32 段、`0xA6` 固件与 `0x91` 模式数读取、RBJ Q / 架式补偿）；C1 / C3 采用 10 段 FPS PEQ（`0xB9` / `0xC6` 直写即时生效，切模式 `0xB7` 经 `0xB8` 回读确认、模块开关 `0xB5` 经 `0xB6` 验证）。
- **拓品 Topping 扩展**：新增 **D900**（10 段 PEQ、10 个 Profile 槽位、`Q ≤ 15`、输出模式/电平/相位/静音）与 **DX1 II** 硬件控制（8 档 DAC 滤波 `0x7300`、输出/输入/Line Out 路由、亮度、自动待机、硬件静音等）。
- **艾巴索 iBasso 扩展**：新增 Family B **DC07 Ultra**（DAC x4/x6 模式、三态 DRE、HPF、S/PDIF、±10 平衡，排除 UAC1）与 Family A **D18（Crotalus）**（10 段 PEQ、独立 DAC 增益 + 三档耳放增益、±10 平衡、录音开关）。

### ✨ 全新自绘更新体验、动效体系与界面精修

- **自绘静默更新安装窗口（隐藏 Inno Setup）与下载进度卡片重构**：
  - 设置页「更新与关于」下载进度区重做为全宽规范卡片，展示版本演进胶囊（`v旧 → v新`）、实时等宽下载量与平滑网速（`MB / MB · MB/s`）、GPU 绘制 7px 流光胶囊进度条、三步进度条（下载 → 校验 → 安装）以及取消下载 / 重试 / 关闭按钮；
  - 新增 `--self-update-ui` 独立自绘 GPUI 安装窗口，自动继承当前主题、强调色、Mica/Mica Alt/Acrylic 材质与语言，暂存独立 `audioflow-updater.exe` 避免被安装脚本误杀并解除主程序占用，经 PE + SHA-256 双重校验后通过 `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-` 完全静默驱动 Inno Setup，安装完成后自动拉起新版（失败时提供语义化诊断、重试与传统安装向导回退）。
- **全应用过渡动效体系升级**（全部遵循系统“减少动态效果”设置，静止零空转开销）：
  - **页面与子页切换**：主页面 / PEQ / 设置之间采用干净无重叠的快速淡出淡入过渡；设置分组与设备切换保留方向感平滑位移动效；修复切回主页时左上角内圆角闪烁直角的问题，并将设置页侧栏与标题栏转折统一为主页面同款 D3D11 内圆角；
  - **悬浮与提示气泡**：在 vendored GPUI 中新增全局悬浮进/出平滑插值（背景、描边、文字、透明度、阴影及 `MouseExitEvent`）与 Tooltip 渐显滑入动效，统一毛玻璃提示样式；
  - **输入框焦点与平滑光标**：全应用所有单行输入框与多行文本域统一接入焦点蓝边出现/消失过渡动画，并替换为唯一一根常亮中性灰光标，基于临界阻尼弹簧实现跟手无过冲的平滑平移；
  - **复选框与主题强调色**：所有复选框（场景预设、AutoEQ、耳机库、硬件校验、PEQ 频段开关等）新增底色/边框渐变与 GPU 矢量勾号描边收放动画；设置页切换主题强调色时，全界面所有控件（开关、滑块、侧栏、按钮、复选框、焦点描边、PEQ 曲线与色点外圈）同步做 `280ms` 平滑跨色渐变。
- **实用细节增强**：
  - 侧边栏设备右键菜单新增「官方驱动与固件」直达入口（覆盖 18 个已知音频品牌官网白名单，仅在需要 ASIO/DSD 或固件升级时作为轻量辅助）；
  - 设置 → 外观新增「设备名称护底」开关（默认关闭），开启后在主页左上角设备名称与标签后方添加同材质毛玻璃护底，提升浅色/复杂背景图下的可读性；
  - 优化 PEQ 返回主页响应速度：`AudioMeterEngine::stop()` 改为非阻塞分离退出、`TestToneEngine::stop()` 空闲短路，消除从 PEQ 切回主页时的卡顿延迟。

### 🛡️ 协议层、设备安全与全栈审查修复

- **只写设备二次确认链路恢复**：修复 `write_only` 机型（EarFun、Edifier、miniDSP、WalkPlay BLE）因能力标志矛盾而隐藏保存按钮、拖动即直写硬件的问题；现在实时预览统一检查 `!write_only`，编辑保留在草稿，确认后通过 `ConfirmWriteOnlyCommit` 一次性写入。
- **Fosi / Topping / SMSL / WalkPlay / iBasso / Moondrop 协议保真与加固**：
  - Fosi 禁用段编码改为 `FT_BYPASS` 保留原参数，Feature Report 轮询按命令/槽位/段号精确匹配并经 `refresh_capabilities` 同步动态 32 段与槽位范围；
  - Topping 上传组装器按真实 Profile 序号归位并在帧号回退时重开序号块，杜绝跨块杂交曲线与槽位错位；
  - SMSL 轮询遇真实 HID I/O 错误立即返回；WalkPlay 回读保真 LP/HP；iBasso Family C 滤波按官方 `standard` 顺序修正；Moondrop Echo-BP 前级范围修正为 `-80..0 dB`；`HidChannel` 使用独立事件避免并发读写交叉唤醒。
- **全栈代码审查修复**：修复超长重复耳机 ID 潜在死循环、绑定预设回退与 TOCTOU 竞态、`apply_peq_ram_dual` 实时同步竞争、全局热键耳机安全音量上限、托盘残留幽灵图标、更新取消后迟到进度事件竞态、模态框焦点陷阱、PEQ 频段重置/复制未遵循分段上下限归一化及 PEQ 忙碌态总开关防并发点击等 30+ 处边界缺陷。

### 🌍 RME 分段能力建模、文案与 8 语种本地化

- **8 语种全量词条对齐（797 键）**：驱动自定义控件、工作模式、下拉选项、PEQ 槽位标签、设备列表刷新提示、官方驱动入口、设备名称护底及自绘更新窗口全部通过键位在 8 种语言 JSON 中解析（总计 **797** 键 100% 对齐），并新增全目录 `probe()` 与源码引用双回归测试确保零缺键。
- **RME ADI-2 分段滤波器与范围**：按上游协议精细建模 Band 1 / Band 5 / Band 2–4 / Bass & Treble 的滤波类型、Q 值与频率上限，统一约束表格、下拉、滚轮、图表与预设重拟合路径。
- **文案一致性与依赖更新**：软 DSP 段数说明统一为 **1–32 段可调（默认 10 段）**，AutoEQ 数量口径统一为 `8,850+`，重导出 `docs/AudioFlow_支持设备列表.xlsx`；升级 `gpui-kit` 至 `1.1.0`、`tray-icon` 至 `0.29.0`。

### 📦 发行包与校验

- **Windows x64 安装包**：`AudioFlow_0.8.4_x64-setup.exe`
- **Windows x64 便携版**：`AudioFlow_0.8.4_x64.zip`
- **Windows ARM64 安装包**：`AudioFlow_0.8.4_arm64-setup.exe`
- **Windows ARM64 便携版**：`AudioFlow_0.8.4_arm64.zip`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### 🎧 New Hardware Drivers, Models & Console Controls (English)

- **SMSL (New Brand)**: Added the `smsl` USB HID driver for **SU-3** / **D150**, with up to 32-band PEQ (`8 / 16 / 24 / 32` dynamic tiers via `0xB3`/`0xB4`; full 32-band grid exposed with ACK-verified tier switching on save), dynamic `0x91` user slots, verified `0x92` flash saves and `0x9D` toggle ACKs, and `type=0` band bypass preserving parameters.
- **YUNJI (New Brand)**: Added the `yunji_xuanrun` driver for **43198 Pro / 43198 Ultra / You Got Me** (via bundled WHQL-signed `libusb0` filter driver), supporting 60-step hardware volume, DAC filters, gain, channel balance, LED, and de-pop controls alongside AudioFlow Soft EQ.
- **FiiO Expansion & Deep Hardware Console Controls**:
  - Added **DM15 / DM15 R2R** dual-transport support (HID 10-band PEQ + brand-gated serial `1A86:55D3`);
  - Added `fiio_legacy` driver for non-PEQ dongles **KA5** (`C7 A5` EP0) and **KA13 / KA11 / Q11** (XMOS 16B HID) with hybrid AudioFlow Soft EQ;
  - Expanded console controls across **KA17 / KA15 / BTR17 / QX13 / JA11 / Melody / Tiny / Retro Nano** (screen brightness/rotation/theme/timeout, UAC version, S/PDIF coaxial, max volume limit, volume steps, HID key mode, mic detection, language), grouped cleanly under "Device & Display Settings".
- **Fosi Audio, Topping & iBasso Expansion**: Added **Fosi ZH1 / ZH3 / C1 / C3** and enhanced **DS3** (firmware-gated 32-band custom slots); added **Topping D900** and **DX1 II** hardware controls; added **iBasso DC07 Ultra** and **D18 (Crotalus)**. The built-in catalog grows to **202 named models across 33 brands**.

### ✨ Custom Self-Update Window, Motion System & UI Polish (English)

- **Custom-Drawn Silent Installer Window & Redesigned Update Progress Card**:
  - Redesigned Settings -> Updates download progress into a full-width card with `vCurrent -> vTarget` badge, live byte count and EMA speed (`MB / MB · MB/s`), GPU-painted 7px animated progress bar, 3-step stepper (Download -> Verify -> Install), and Cancel / Retry / Dismiss controls;
  - Added standalone `--self-update-ui` GPUI installer window matching the user's theme, accent, Mica/Mica Alt/Acrylic backdrop, and locale; stages `audioflow-updater.exe` so Inno Setup runs completely hidden (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-`) after PE + SHA-256 verification, auto-relaunches the updated app, and provides Retry + Classic Installer fallback on error.
- **App-Wide Motion & Interaction System** (all honoring OS `reduce_motion` with zero idle CPU usage):
  - **Page & Sub-Page Transitions**: Crisp non-overlapping fade-through transitions across Device / PEQ / Settings and directional sub-page slides; eliminated top-left concave corner square flash during transitions and unified Settings sidebar-titlebar corner geometry with the main page;
  - **Hover & Tooltip Transitions**: Added smooth hover-in/hover-out style interpolation (`bg`, `border`, `text`, `opacity`, `shadow`, plus `MouseExitEvent`) and tooltip fade/glide animations in vendored GPUI;
  - **Animated Inputs & Gliding Caret**: Added smooth focus-border fade-in/out across every text input and textarea, plus a single steady neutral-gray caret gliding via a critically-damped spring;
  - **Checkboxes & Accent Color Cross-Fade**: Added GPU-stroked checkmark draw-in/out and fill transitions to all checkboxes, and a smooth `280ms` global accent color cross-fade across all controls when changing accent presets in Settings -> Appearance.
- **Quality-of-Life & Responsiveness**:
  - Added whitelisted "Official Drivers & Firmware" links for 18 known audio brands in the sidebar device context menu;
  - Added an optional "Device Title Backdrop" toggle in Settings -> Appearance (off by default) for frosted legibility over bright/busy custom photos;
  - Made `AudioMeterEngine::stop()` non-blocking and short-circuited idle `TestToneEngine::stop()` to eliminate lag when navigating back from the PEQ editor.

### 🛡️ Protocol Reliability, Safety & Full-Stack Audit Fixes (English)

- **Write-Only Save Confirmation Restored**: Fixed contradictory capability flags on write-only devices (EarFun, Edifier, miniDSP, WalkPlay BLE) so edits stay in draft until confirmed via `ConfirmWriteOnlyCommit`.
- **Cross-Driver Hardening**: Preserved Fosi disabled band params via `FT_BYPASS` and synced dynamic 32-band/slot capabilities via `refresh_capabilities`; fixed Topping profile upload ordinal alignment and non-increasing frame-index resets; propagated immediate SMSL HID I/O errors; preserved WalkPlay LP/HP readback; fixed iBasso Family C filter order, Moondrop Echo-BP preamp range (`-80..0 dB`), and per-I/O overlapped events in `HidChannel`.
- **Full-Stack Audit Fixes**: Resolved 30+ edge-case bugs including duplicate 96-char headphone ID loop, bound profile fallback/TOCTOU, `apply_peq_ram_dual` live-sync contention, global hotkey headphone safe cap, tray ghost icon, late `UpdateProgress` race after download cancellation, modal focus trap, PEQ band reset/copy limit normalization, and PEQ busy-state toggle guards.

### 🌍 RME Per-Band Modeling, Localization & Dependencies (English)

- **All 8 Locales Synchronized (797 Keys)**: Localized all driver extra controls, work modes, select options, PEQ slot labels, device-refresh toasts, official support links, title backdrop toggle, and self-updater UI across all 8 locale files (**797** keys in parity), backed by catalog-wide `probe()` and source-reference regression tests.
- **RME ADI-2 Per-Band Modeling & Copy Consistency**: Enforced per-band filter types, Q ranges, and frequency limits across all editing paths; unified Soft DSP copy (**1–32 adjustable bands, 10 default**) and AutoEQ count (`8,850+`); regenerated `docs/AudioFlow_支持设备列表.xlsx`; updated `gpui-kit` to `1.1.0` and `tray-icon` to `0.29.0`.

## [0.8.3] - 2026-12-28

### ⚡ 内存与显存占用大幅优化

- **图库缩略图专用降采样缓存**：设置页自定义图片库与主页「更换照片」弹窗改用专用单线程串行解码队列（上限 `360×220`、24 张 LRU 缓存），彻底避免为小缩略图解码 2K/3K 原图并永久驻留内存与 D3D11 纹理；Bento 布局封面图同步切至受控背景缓存。
- **修复大图与分享图 GPU 纹理泄漏**：收敛主页背景缓存上限（2 张、`≤ 1920×1200`）并建立统一退役队列，LRU 淘汰、窗口缩放、替换/删除图片及关闭分享卡片弹窗时立即通过 `window.drop_image` 释放对应的 D3D11 独立大纹理。
- **AutoEQ 8,850+ 索引按需懒加载**：启动时不再预先反序列化整份本地索引常驻内存；打开 AutoEQ 弹窗时从本地缓存秒读并正确回填缓存曲线数量，关闭弹窗或隐藏至托盘后自动释放内存。
- **最小化到托盘主动瘦身**：窗口隐藏至系统托盘时自动释放背景图、缩略图、模糊缓存、分享预览图与 AutoEQ 索引，销毁无用 GPU 纹理并调用 Win32 `SetProcessWorkingSetSizeEx` 修剪闲置工作集，实测高图库场景下的常驻内存占用直降近 80%；恢复窗口时无缝重载（含分享卡片预览自动恢复）。

### 📦 发行包与校验

- **Windows x64 安装包**：`AudioFlow_0.8.3_x64-setup.exe`
- **Windows x64 便携版**：`AudioFlow_0.8.3_x64.zip`
- **Windows ARM64 安装包**：`AudioFlow_0.8.3_arm64-setup.exe`
- **Windows ARM64 便携版**：`AudioFlow_0.8.3_arm64.zip`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### ⚡ Memory & GPU Footprint Optimization (English)

- **Dedicated Downsampled Thumbnail Cache**: Custom Image Library tiles in Settings and the Dashboard Photo Picker modal now decode thumbnails via a single serial background worker (capped at `360×220`, 24-entry LRU) instead of decoding full-resolution 2K/3K photos into GPUI's permanent asset cache; Bento layout hero photos also reuse the bounded photo cache.
- **Fixed GPU Texture Leaks for Photos & Share Cards**: Tightened the hero photo cache (2 entries, `≤ 1920×1200`) with a unified retired-image queue so LRU evictions, window resizes, image updates/deletions, and closing or updating the Share Card preview immediately free D3D11 textures via `window.drop_image`.
- **On-Demand AutoEQ Index Loading**: Stopped eagerly deserializing the 8,850+ AutoEQ index into RAM on startup; the cached index now loads on demand when opening the AutoEQ modal (populating the cached count immediately) and releases memory when closing the modal or hiding to the tray.
- **Active Tray-Hide Memory Trimming**: Hiding the main window to the system tray now releases hero photos, thumbnails, blurred backdrops, share card previews, and the AutoEQ index, drops unused GPU textures, and trims idle pages via Win32 `SetProcessWorkingSetSizeEx` (cutting memory usage by ~80% in image-heavy setups) while restoring seamlessly when reopened.

## [0.8.2] - 2026-12-28

### ✨ 界面焕新与交互体验

- **主页自定义图片选择弹窗**：点击主页「更换照片」现弹出统一图库选择窗口，可直接从已上传的自定义图片库中切换、恢复默认背景或从本地设备上传新照片（带并发操作保护）。
- **场景预设与耳机调音库融合浮层**：主页顶部合并为统一预设浮层，内置带弹性滑块动画的「场景预设 / 耳机调音库」双标签切换，并与全局控件圆角及动效样式对齐。
- **沉浸式主页布局与视觉层次精调**：
  - 优化自定义图片封面裁剪与卡片区默认下移高度，大小窗口下均可完整展示背景主体；
  - 标题区与预设按钮随滚动贴合至卡片区上方即平稳停靠，消除滚到底部时的来回抖动；
  - 移除深/浅色模式下的过重磨砂护底与雾状遮罩，为主页卡片、设置大卡片及所有弹窗/浮层/右键菜单/Toast 统一无描边柔和阴影层次；
  - 侧边栏选中态去除描边，底部操作区改用撑满宽度的分隔线。
- **原生 D3D11 左上角内圆角与连续内描边**：
  - 在 `gpui_renderer_d3d11` 新增单通道 1/4 圆 SDF 遮罩（`paint_concave_corner_fillet`），标题栏与侧边栏拐角在任意滚动位置及 Mica / Mica Alt / Acrylic / 纯色材质下均保持平滑内圆角与 1px 连续内描边；
  - 修复冷启动开屏淡入时左上角内圆角短暂闪烁直角的问题。
- **侧边栏设备右键菜单重构**：将 VID / PID、固件版本与厂商信息从主页标题区移至侧边栏设备右键菜单，收窄菜单宽度、放大设备名层级并移除冗余的「刷新设备列表」条目。
- **采样率弹窗自动定位**：打开采样率 / 位深切换浮层时自动滚动定位到当前选中格式，无需从顶部翻找。

### 🐛 修复与文案完善

- **圆角与弹窗细节修复**：
  - 修复自定义图片缩略图（图片库与选择弹窗）在竖图/方图比例下底角直角溢出的问题；
  - 修复弹窗底栏底角直角溢出的问题；
  - 修复删除图片后 Toast 提示在打开确认弹窗时从右下角跳至右上角的问题。
- **8 语种文案与文档一致性审查**：
  - 清理已废弃的 `deviceMenuRefresh` 键（8 语种保持 652 键完全对齐）；
  - 统一 8 语种下「默认背景 / 自定义图片」术语，修正简/繁中文 `libusb0ReadyHint` 中「自动启用」的误导性表述，并在 AudioFlow DSP 简介中补齐分区卷积器（FFT Convolver）说明；
  - 统一德语敬语（`Sie`）、法语撇号（`’`）与英文引号（`"`）规范，并同步更新 8 语种 README。

### 📦 发行包与校验

- **Windows x64 安装包**：`AudioFlow_0.8.2_x64-setup.exe`
- **Windows x64 便携版**：`AudioFlow_0.8.2_x64.zip`
- **Windows ARM64 安装包**：`AudioFlow_0.8.2_arm64-setup.exe`
- **Windows ARM64 便携版**：`AudioFlow_0.8.2_arm64.zip`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### ✨ UI & Interaction Improvements (English)

- **Dashboard Photo Picker Modal**: Clicking "Change Photo" now opens a unified picker modal to select from the saved Custom Image Library, reset to default, or upload a new local photo (with concurrency protection).
- **Unified Scene Profiles & Headphone Library Popover**: Merged dashboard preset controls into a single tabbed popover with a spring-animated segmented pill switcher matching the app's design system.
- **Immersive Dashboard Framing & Visual Elevation**:
  - Improved responsive custom hero photo framing and lowered the default card deck position so photos stay clearly visible across small and maximized windows;
  - Header title and preset buttons track scroll and dock smoothly above the card deck without overscroll bounce;
  - Removed heavy frosted/fog overlays and unified borderless soft elevation shadows across Dashboard cards, Settings cards, modals, popovers, context menus, and toasts;
  - Removed active-device border in the sidebar and stretched the bottom action divider to full width.
- **Native D3D11 Top-Left Concave Corner & Continuous Inner Border**:
  - Added a single-pass quarter-circle SDF fillet (`paint_concave_corner_fillet`) in `gpui_renderer_d3d11` with a continuous 1px inner border across Mica, Mica Alt, Acrylic, and Solid backdrops at every scroll offset;
  - Eliminated the brief square-corner flash during the startup splash fade-in transition.
- **Compact Sidebar Device Context Menu**: Moved device VID/PID, firmware, and manufacturer metadata from the dashboard header into the sidebar right-click context menu with a narrower layout, larger device title, and removal of the redundant "Refresh device list" item.
- **Auto-Scrolled Format Popover**: Opening the Sample Rate / Bit Depth popover now automatically scrolls directly to the currently active format.

### 🐛 Fixes & Localization Polish (English)

- **Corner Clipping & Toast Stability**:
  - Fixed bottom-corner square overflow on custom image library and picker thumbnails for taller/square photos;
  - Fixed modal footer bottom-corner square overflow;
  - Fixed bottom-right toast notifications jumping to the top-right when a modal dialog opens.
- **8-Language Copy & Localization Audit**:
  - Removed the orphaned `deviceMenuRefresh` key across all 8 locale files (652 synchronized keys);
  - Unified custom image / default background terminology across all 8 locales, clarified `libusb0ReadyHint` in Chinese (`zh-CN` / `zh-TW`), and added FFT Convolver to AudioFlow DSP descriptions;
  - Standardized German formal register (`Sie`), French typographic apostrophes (`’`), and English quotation marks (`"`), and updated all 8 localized READMEs.

## [0.8.1] - 2026-12-27

### 🐛 修复与优化

- **0-PEQ 硬件 DAC 混合模式场景预设**：修复 0-PEQ 硬件 DAC 挂载 AudioFlow DSP 混合模式时，套用场景预设仍误报“PEQ 已跳过”的问题。
- **APO 协议版本探活一致性**：`audioflow-apo-host --probe-endpoint` 现同步校验 `ProtocolVersion == PROTOCOL_VERSION`，防止跨协议升级时旧版 APO DLL 误判为已激活。
- **独立 Soft DSP 增强状态与静默唤醒**：仅开启 Soft DSP 音频增强（限幅器 / 平衡 / 声道模式 / BS2B / 等响度 / Convolver）而关闭 PEQ 主开关时，状态徽章、自动静默激活以及限幅器 GR 指示灯现与底层 APO 引擎行为完全对齐。
- **开机自启路径精确核验**：`HKCU\...\Run\AudioFlow` 开机自启检测现比对实际可执行文件路径，避免便携版移动目录或与安装版并存时误报自启状态。
- **便携版更新体验与命名精简**：
  - 便携版压缩包文件名精简为 `AudioFlow_0.8.1_x64.zip` / `AudioFlow_0.8.1_arm64.zip`（更新器优先匹配新后缀并向后兼容旧 `*-portable.zip`）；
  - 便携模式下点击「立即更新」改为经白名单校验后直达对应架构 ZIP 下载链接（缺省回退至 Release 页面）。

### 📦 发行包与校验

- **Windows x64 安装包**：`AudioFlow_0.8.1_x64-setup.exe`
- **Windows x64 便携版**：`AudioFlow_0.8.1_x64.zip`
- **Windows ARM64 安装包**：`AudioFlow_0.8.1_arm64-setup.exe`
- **Windows ARM64 便携版**：`AudioFlow_0.8.1_arm64.zip`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### 🐛 Fixes & Improvements (English)

- **Hybrid 0-PEQ Hardware DAC Profiles**: Fixed scene profiles falsely reporting PEQ as skipped on 0-PEQ hardware DACs running in AudioFlow DSP hybrid mode.
- **APO Probe Protocol Check**: `audioflow-apo-host --probe-endpoint` now verifies `ProtocolVersion == PROTOCOL_VERSION` alongside heartbeat and readiness so stale APO DLLs cannot pass post-upgrade verification.
- **Standalone Soft DSP Enhancements**: Status badges, silent APO activation, and soft limiter GR readout now stay active when any Soft DSP enhancement (Limiter, Balance, Channel Mode, BS2B, Loudness, Convolver) is enabled with PEQ switched off.
- **Exact Autostart Path Verification**: Startup registration checks now compare the `Run\AudioFlow` target against the current executable path, preventing false positives when moving portable builds or running alongside an installed copy.
- **Cleaner Portable ZIP Naming & Update Flow**:
  - Shortened portable archives to `AudioFlow_0.8.1_x64.zip` and `AudioFlow_0.8.1_arm64.zip` (with updater fallback for legacy `*-portable.zip`);
  - Portable update action now opens the matched ZIP download link through the trusted URL allowlist (falling back to the release page).

## [0.8.0] - 2026-12-27

### 💻 Windows ARM64 原生支持与双架构便携 ZIP

- **Windows ARM64 原生支持（与 x64 100% 功能对等）**：
  - 完整适配 `aarch64-pc-windows-msvc` 原生构建、原生 ARM64 AudioFlow APO 编译与 `ApoSmokeTest` COM 冒烟校验；
  - 内置官方 `libusb-win32 v1.4.0.2` 微软 WHQL 签名 ARM64 驱动（`arm64/libusb0.sys`、`libusb0.dll`、`install-filter.exe`，共用 `libusb0.cat`），ARM64 设备同样支持一键安装/卸载 EP0 过滤驱动；
  - 应用内自动更新器支持识别 ARM64 PE 头（`0xAA64`）并按当前 CPU 架构精准匹配对应发行包；
  - GitHub Actions CI 与 Release 升级为 `windows-latest`（x64）+ `windows-11-arm`（ARM64）双架构矩阵，并在打包前强制校验所有产出物的 PE 架构。
- **绿色便携 ZIP 版（x64 & ARM64）**：
  - Release 新增双架构便携版压缩包，内置 `portable.flag` 标记：检测到程序同目录存在该文件时，配置、预设、耳机库与缓存自动写入 `<exe_dir>/data/`，解压即用（删除 `portable.flag` 即恢复使用 `%APPDATA%\AudioFlow`）；
  - 便携模式下自动更新改为引导前往官方 Release 页下载对应架构便携 ZIP，避免误用安装程序覆盖，并在「设置 → 更新与关于」显示 `Portable` 徽章。

### 🎛️ 分区 FFT 卷积器（APO Protocol v5）与系统能效优化

- **低延迟分区 FFT 卷积器（Convolver / `.wav` IR）**：
  - 在 `audioflow-dsp` 中实现纯 Rust 零实时堆分配的均匀分区 Overlap-Save 立体声卷积器（`B = 256`、`N = 512`，相位对齐干湿比延迟线，最高支持 131,072 taps / 8 MB），内置 RIFF/WAVE 解析（16/24/32-bit PCM、32/64-bit IEEE Float 及 `WAVE_FORMAT_EXTENSIBLE`）与增益不变 Catmull-Rom 跨采样率重采样；
  - APO 共享协议升级至 **v5**（新增受 ACL 保护的 `irs/` 共享目录与本地备份、孤立 IR 自动清理），在「AudioFlow 音频增强 DSP」卡片新增卷积器开关、加载/清除 `.wav`、干湿比 Mix 与 `±24 dB` 卷积增益（支持 8 国语言）；
  - *提示：若本机已有端点绑定旧版 v4 APO，更新后在设备卡片点击一次「安装 / 修复到当前设备」即可升级注册引擎至 v5。*
- **零轮询托盘待机与低写入 APO 心跳**：
  - 彻底移除托盘隐藏时的 40 ms 事件轮询与 50 ms 托盘命令轮询，改用零依赖 `AsyncSignal` / `AsyncChannel` 事件驱动阻塞桥接，托盘常驻时零定时器唤醒；
  - APO 稳态心跳写注册表周期从 1 秒放宽至 5 秒（减少 80% HKLM 写入，保持启动瞬间首次心跳秒级激活），超时窗口在 `audioflow-apo-protocol`、`audioflow-apo-host` 与 `native_apo` 统一对齐为 15 秒。

### 🎨 动效升级、文档焕新与代码重构

- **真帧到帧 GPU 圆形扩散主题切换动画**：在 D3D11 着色器中新增圆形镂空 SDF，切换深浅色前抓取实时窗口帧，实现无闪烁、无缝闭合、可中途平滑反向收回的单圆扩散转场（无连续点击残影，支持 `reduce_motion`）。
- **模块化拆分与 8 语种 README 焕新**：将 `modals.rs`、`widgets.rs`、`app/mod.rs`、`walkplay.rs`、`shanling.rs` 5 个超大单文件无损拆分为职责清晰的子模块目录；更新全部 8 语种 README 首屏 4K 宣传图及 ARM64 / 便携 ZIP / 卷积器说明。

### 📦 发行包与校验（四版本全覆盖）

- **Windows x64 安装包**：`AudioFlow_0.8.0_x64-setup.exe`
- **Windows x64 便携版**：`AudioFlow_0.8.0_x64-portable.zip`
- **Windows ARM64 安装包**：`AudioFlow_0.8.0_arm64-setup.exe`
- **Windows ARM64 便携版**：`AudioFlow_0.8.0_arm64-portable.zip`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### 💻 Native Windows ARM64 & Dual-Arch Portable ZIPs (English)

- **Native Windows ARM64 Support (Full Feature Parity with x64)**:
  - Full `aarch64-pc-windows-msvc` native build, native ARM64 AudioFlow APO DLL compilation and `ApoSmokeTest` COM verification;
  - Bundled official `libusb-win32 v1.4.0.2` Microsoft WHQL-signed ARM64 filter driver (`arm64/libusb0.sys`, `libusb0.dll`, `install-filter.exe` sharing `libusb0.cat`) for one-click EP0 driver installation on ARM64;
  - In-app updater accepts ARM64 PE headers (`0xAA64`) and strictly matches the running CPU architecture;
  - GitHub Actions CI & Release upgraded to dual-architecture `windows-latest` (x64) + `windows-11-arm` (ARM64) matrices with mandatory PE machine header verification.
- **Portable ZIP Distributions (x64 & ARM64)**:
  - Ships with a `portable.flag` marker so settings, presets, headphone library, and caches are stored in `<exe_dir>/data/` (delete `portable.flag` to revert to `%APPDATA%\AudioFlow`);
  - In portable mode, the updater directs users to the official GitHub Release page for the matching portable ZIP instead of launching the installer, and displays a `Portable` badge in Settings → Updates.

### 🎛️ Partitioned FFT Convolver (APO Protocol v5) & Efficiency (English)

- **Low-Latency Partitioned FFT Convolver (`.wav` Impulse Responses)**:
  - Pure-Rust, zero-RT-allocation uniform partitioned overlap-save stereo/mono convolver (`B = 256`, `N = 512`, phase-aligned dry/wet delay line, up to 131,072 taps / 8 MB) with built-in RIFF/WAVE decoding (16/24/32-bit PCM, 32/64-bit IEEE Float, `WAVE_FORMAT_EXTENSIBLE`) and gain-invariant Catmull-Rom sample-rate resampling;
  - Upgraded APO protocol to **v5** (ACL-hardened shared `irs/` folder, local backup, automatic orphan IR cleanup) with aligned UI controls (Toggle, Load/Clear `.wav`, Wet/Dry Mix, `±24 dB` Convolver Gain) localized across all 8 languages;
  - *Note: Endpoints previously bound to APO v4 only need one click on **Install / Repair** in the device card to update the registered engine to v5.*
- **Zero-Polling Tray Idle & Lower APO Heartbeat Writes**:
  - Replaced the 40 ms UI event polling loop and 50 ms tray shell polling loop with zero-dependency `AsyncSignal`/`AsyncChannel` blocking bridges so idle tray wakeups drop to zero;
  - Relaxed steady-state APO heartbeat registry writes from 1 s to 5 s (80% fewer HKLM writes while keeping instant startup heartbeat detection) with a unified 15 s staleness window across protocol, host, and core.

### 🎨 Theme Reveal Animation, Modular Refactor & Docs (English)

- **True Frame-to-Frame GPU Circular Theme Reveal**: Added a D3D11 circular-cutout SDF shader over a live captured window frame with a single continuous reversible reveal state machine (zero flash, zero pinhole, no nested rings on rapid clicks, respects `reduce_motion`).
- **Modular Splits & Updated 8-Locale READMEs**: Split 5 oversized source files (`modals.rs`, `widgets.rs`, `app/mod.rs`, `walkplay.rs`, `shanling.rs`) into cohesive submodule directories and refreshed all 8 localized READMEs with 4K promo hero visuals plus ARM64, Portable ZIP, and Convolver docs.

### 📦 Release Assets & Checksums (English)

- **Windows x64 Installer**: `AudioFlow_0.8.0_x64-setup.exe`
- **Windows x64 Portable ZIP**: `AudioFlow_0.8.0_x64-portable.zip`
- **Windows ARM64 Installer**: `AudioFlow_0.8.0_arm64-setup.exe`
- **Windows ARM64 Portable ZIP**: `AudioFlow_0.8.0_arm64-portable.zip`
- **SHA-256 Checksums**: `SHA256SUMS.txt`

## [0.7.0] - 2026-12-25

### 🎛️ AudioFlow DSP、PEQ 与调音体验

- **AudioFlow DSP 正式移除实验性标签并升级至 APO Protocol v4**：
  - 新增立体声联动防削波软限幅器（`-0.1 dBFS` 护顶）与 PEQ 电平表实时增益衰减（`GR -X.X dB`）指示胶囊；
  - 新增高级音频增强模块：纯衰减 L/R 声道平衡（`-12..+12 dB`）、声道模式（立体声 / 单声道 / 左右互换）、BS2B 耳机交叉馈送（Default / Chu Moy / Jan Meier）与 ISO-226 动态等响度补偿（实时跟踪系统及外部 WASAPI 音量变化）；
  - **0-PEQ 硬件小尾巴 + AudioFlow DSP 混合融合模式**：Tanchjim / Shanling / iBasso 等无硬件 PEQ 的 DAC 在保留全部硬件控制的同时可直接挂载 10–32 段双声道 AudioFlow DSP PEQ 与音频增强。
- **PEQ 曲线图直觉交互与智能重拟合**：
  - 支持悬停/选中频段滚轮调 Q（按住 Shift 微调）、双击空白绘图区加段 / 双击节点归零、右键频段上下文菜单与 `Ctrl+C` / `Ctrl+V` AutoEQ 剪贴板速传；
  - 新增**跨设备智能频段重拟合（Smart Band-Count Refit）**：当导入曲线段数或滤波器类型超出目标设备能力时，自动在 220 点对数网格上重拟合并给出 RMSE 误差提示。
- **独立耳机调音库（Headphone Library）**：独立持久化 `headphones.json` 并升级 ConfigBackup 至 v3；支持按耳机绑定专属安全音量上限覆盖与推荐增益，跨 DAC 一键切换耳机调音而不干扰 DAC 采样率/滤波/功放模式，同步集成至仪表盘浮层、PEQ 工具栏、设置备份页与系统托盘子菜单。

### 🎨 界面一致性、布局适配与架构精简

- **全应用视觉与交互统一**：系统审查并统一前后端架构、控件样式、动画曲线、文字分级与间距对齐；放宽最小窗口尺寸限制以更好适配小屏/分屏；重绘 AudioFlow DSP 未安装状态引导卡片；优化 Bento 仪表盘 Hero 卡片预设按钮组、沉浸模式耳机浮层与采样率弹窗宽度对齐。
- **前后端架构精简**：沉淀共享图形渲染与仪表盘控件模块（`render_common.rs`、`dashboard_controls.rs`、`peq_editor/meter.rs`），减少重复渲染与维护分叉。

### 🔌 社区设备工具、设备库与稳定性

- **社区设备探测仪、硬件实机验证器与 `custom_device_db.json` 热加载**：支持只读多传输控制接口探测与 GitHub 适配报告一键生成、无损硬件自动回读验证与人工确认清单导出，以及 `%APPDATA%\AudioFlow\custom_device_db.json` 型号识别与命名规则热加载。
- **启动防阻塞加固**：重构 HID 枚举顺序（先读取 PreparsedData 跳过非控制集合），对 USB 字符串描述符查询增加单飞缓存与 350 ms 超时冷却，并设置启动屏最大等待上限，彻底修复部分 USB 设备（如 Misiom-Aries Pro 等慢响应固件）阻塞启动界面的问题。
- **设备库、多语言与安装器打磨**：补齐 `tanchjim.rita-at` 蓝牙 SPP 变体；全面审校 8 国语言包、托盘、HUD、8 份 README 与支持设备文档，修复繁体中文错译、外语窄控件截断及未本地化硬编码；为安装器中日韩 `.isl` 补齐 UTF-8 BOM 并实现 8 语 UAC 取消提示。

### 📦 安装包与校验

- **Windows x64 安装包**：`AudioFlow_0.7.0_x64-setup.exe`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### 🎛️ AudioFlow DSP, PEQ & Tuning (English)

- **AudioFlow DSP graduates from experimental & upgrades to APO Protocol v4**:
  - Added stereo-linked soft limiter (`-0.1 dBFS` ceiling) with live Gain Reduction (`GR -X.X dB`) meter capsule;
  - Added Soft DSP Audio Enhancements: attenuation-only L/R channel balance (`-12..+12 dB`), channel mode (Stereo / Mono / L-R Swap), BS2B headphone crossfeed (Default / Chu Moy / Jan Meier), and ISO-226 dynamic loudness compensation tracking live Windows volume;
  - **0-PEQ Hardware DAC + AudioFlow DSP Hybrid Fusion**: 0-PEQ hardware DACs (Tanchjim / Shanling / iBasso) keep all native hardware controls while mounting 10–32-band dual-channel AudioFlow DSP PEQ and audio enhancements.
- **Direct PEQ Graph Interactions & Smart Band-Count Refit**:
  - Added scroll-wheel Q adjustment (Shift for fine control), double-click empty graph to add/activate bands, right-click band context menu, and `Ctrl+C` / `Ctrl+V` AutoEQ clipboard transfer;
  - Added **Smart Band-Count Refit** to automatically refit imported curves onto 220-point log grids with RMSE feedback when source bands or filter types exceed target device limits.
- **Independent Headphone Library**: Persists `headphones.json` (ConfigBackup v3) with per-headphone safe volume cap overrides and recommended gain, accessible from the dashboard popover, PEQ toolbar, Settings backup manager, and system tray submenu.

### 🎨 UI Consistency, Responsive Layout & Architecture (English)

- **Unified Visual System & Responsive Sizing**: Audited and aligned styles, animations, typography hierarchy, and spacing across all views; lowered minimum window dimensions for compact/split-screen layouts; redesigned the unbound AudioFlow DSP setup card; aligned Bento hero preset controls, Immersive headphone popover, and sample-rate format popovers.
- **Streamlined Architecture**: Extracted shared core rendering and dashboard control modules (`render_common.rs`, `dashboard_controls.rs`, `peq_editor/meter.rs`) to eliminate duplicated code.

### 🔌 Community Tools, Device DB & Reliability (English)

- **Community Device Inspector, Live Hardware Verifier & `custom_device_db.json` Hot-Reload**: Read-only multi-transport descriptor scanner with GitHub issue report export, non-destructive live readback verifier with manual checklist export, and hot-reloadable custom device identity/naming overrides.
- **Startup Hang Protection**: Reads HID PreparsedData before string descriptors, adds single-flight cached USB string queries with 350 ms timeout/cooldown, and caps splash wait time so slow HID firmware never stalls startup.
- **Catalog, Localization & Installer Polish**: Added `tanchjim.rita-at` Bluetooth SPP variant, fixed UTF-8 BOMs on CJK/Korean `.isl` installer translations, localized installer UAC prompts across all 8 languages, and audited all 8 UI locales, tray/HUD copy, and documentation.

### 📦 Installer & Verification (English)

- **Windows x64 Installer**: `AudioFlow_0.7.0_x64-setup.exe`
- **SHA-256 Checksums**: `SHA256SUMS.txt`

## [0.6.8] - 2026-12-25

### 🎛️ DSP、PEQ 与稳定性

- 修复 Shelf（LSQ/HSQ）滤波器把 Q 当斜率导致高 Q 时极点落在单位圆、无阻尼自激的问题：统一 DSP / 曲线 / AutoEQ / 硬件系数到同一份 RBJ 计算，Shelf 斜率限制在稳定区间，并补充全参数域稳定性测试。
- 自动前级改为在 220 点网格上做局部峰值精扫，修复窄 Q 峰被低估约 9 dB 导致的削波；EQ 曲线、响度匹配与 AutoEQ 改用端点实际采样率计算。
- Soft EQ 前级范围明确为 -60..0 dB 并迁移历史数据；DSP 增加 NaN/Inf 输入隔离与状态重置、±1.0 输出限幅；试听音发生器所有入口与读取处增加非有限值保护。
- 驱动回读失败不再伪造默认值（Topping/WalkPlay iBasso/FiiO/Moondrop）；Topping 切槽与写入错误不再吞掉；JDS 由增益推断启用状态；FiiO 串口匹配收紧品牌约束。
- RME USB-MIDI 接收缓冲自动回收，支持长 SysEx 状态转储并校验完整性；多台 RME 时拒绝模糊选择端口；LUNA EP0 校验命令回显并拒绝短包。
- 串口/BLE 传输新增保留粘包剩余字节的读取路径，统一覆盖 FiiO、Rita/Mino/ECHO/Edge/Nothing、Shanling GAIA、JDS 与 FiiO/Airoha BLE 协议。
- 修复进程自动切换恢复状态时丢失其他类别快照的问题；带未保存 PEQ 编辑时仅暂停该设备的自动切换，其他设备不受影响。

### 🔒 安全与系统

- APO 安装链路加固：构建时内嵌 APO DLL 与端点脚本 SHA-256；运行时校验脚本与 DLL 哈希；DLL 复制到 `%ProgramData%\AudioFlow\APO` 仅管理员可写目录并在复制前后二次校验，注册只指向受保护副本；移除按文件名选“最高版本”逻辑。
- 快照目录设置显式 ACL（当前用户/SYSTEM/Administrators 完全控制、LOCAL SERVICE 只读）；APO 侧对快照增益与频段参数做范围清洗；GUI 运行时状态要求心跳新鲜；卸载引擎失败时不再继续注销 COM。
- 诊断脱敏覆盖大小写/正斜杠/裸 GUID/USB 路径；AutoEQ 请求增加超时；更新 URL 端口解析错误不再静默回退。

### 🖥️ 界面与状态

- 修复预模糊胶囊底图缺失、hover 被遮挡与自定义照片缩放后模糊错位；Hero 背景视图仅在必要变更时重绘，移除重复 bounds 探针。
- 修复 Solo 预览被全量回读覆盖、跨设备 Profile 清错队列、instant_commit 缓存漂移、dirty 判定不一致、非法单元格输入卡住快捷键；进程自动切换改为 RAM-only 并保留失败重试快照；Profile 跨型号忽略不支持的控件。
- 设置搜索框聚焦时豁免全局快捷键；Alt-Tab 取消热键录制；HUD 换显示器/DPI 不再复用旧坐标并支持 400% DPI；托盘先比较签名再构建菜单。
- 模态框打开时自动获取焦点，Tab/Shift+Tab 焦点圈定在弹窗内，关闭动画结束后恢复主窗口焦点；设置/Profile 保存与备份导入串行化，设置拖动持久化增加合并去抖；APO 状态轮询移至后台线程并缩短设备锁持有时间。
- 全局音量热键由独立 worker 合并处理（连续按键累积步数、不再延迟补发），其他热键使用有界队列；刷新设备与 Profile 应用仅对目标端点持锁，拓扑写锁缩短到设备列表交换阶段，不再阻塞其他设备音量/PEQ。
- 核心事件总线改为按订阅者过滤的定长队列，避免慢消费者无限堆积或为无关事件深拷贝完整硬件状态；备份图片按内容去重并校验像素尺寸，防止压缩炸弹；备份导入失败时回滚已写入的图片与索引。

### 🔧 工程

- 增加 `profiling` 构建 profile（opt-level 3 + 符号）；`dist` 使用 `opt-level = 3` + fat LTO + 单 codegen unit。
- release/APO 构建恢复 unwind 策略，DSP FFI 边界统一 `catch_unwind`，避免 Rust panic 直接终止 `audiodg`；最终 dist GUI 保留 abort 以控制分发体积；C++ APO 退休队列满时不再泄漏处理器。
- release.yml 修复 workflow_dispatch 输入注入、移除 `--clobber`、锁定 Inno Setup 版本并要求校验和。
- CI 同步构建 Release 同款 APO 宿主产物（`AudioFlowApo.dll`、`audioflow-apo-host.exe`、`endpoint-manager.ps1`），去掉 `windows 0.62` 下多余的 `PROPVARIANT` 二次清理，安装器补齐繁体中文与韩文界面。

### 📦 安装包与校验

- **Windows x64 安装包**：`AudioFlow_0.6.8_x64-setup.exe`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### 🔧 Summary (English)

- **DSP, PEQ & Stability**: Unified RBJ shelf-slope stability across DSP/AutoEQ/hardware, 220-point peak scan for Auto Preamp, endpoint sample-rate calculation, NaN/Inf isolation, RME USB-MIDI SysEx buffer handling, sticky-packet serial/BLE framing, and non-forged driver readbacks.
- **Security & System**: Build-time embedded SHA-256 checks for APO DLL and endpoint script, protected `%ProgramData%\AudioFlow\APO` registration, explicit snapshot directory ACLs, and stricter diagnostic redaction.
- **UI, Engineering & CI**: Modal focus trapping, background APO polling, coalesced global volume hotkeys, `dist` fat LTO profile, FFI `catch_unwind` boundaries, Traditional Chinese & Korean installer languages, and Release-parity CI APO builds.

### 📦 Installer & Verification (English)

- **Windows x64 Installer**: `AudioFlow_0.6.8_x64-setup.exe`
- **SHA-256 Checksums**: `SHA256SUMS.txt`

## [0.6.7] - 2026-12-24

### 🎛️ AudioFlow DSP 与 PEQ

- **APO 探针与端点管理重构**：修正 APO 生命周期判定，probe 仅在 ControlLoop 写入 heartbeat 且通过 `LockForProcess` 后才标记 EngineReady；端点管理器改为统一紧凑 GUID 解析、仅清理目标端点运行态、优先尝试已有原厂 APO 槽位再回退默认槽位，并在恢复时清理孤儿项；修正 PowerShell 参数转义、UTF-8 日志、超时与进程树回收，避免安装无响应、状态长期停留在“正在配置 AudioFlow DSP”或误报成功。
- **软 EQ 状态与交互修复**：PEQ 开关与设备状态实时同步，关闭 PEQ 时正确显示“已关闭”而非等待引擎；设置页按设备列出软 EQ 安装、移除、修复与原厂 APO 禁用操作，并保留全局引擎卸载；设备移除后不再残留“DSP 已启用”；等待音频服务时自动通过静音音频激活（每个端点每会话仅尝试一次），并修复由此导致的音频/界面反复中断、后台光标转圈与重复刷新提示。
- **安装与更新**：安装器对同版本 DLL 做 SHA-256 比较，内容一致时跳过替换，仅在字节变化时提权结束 audiodg 后再更新；移除自绘应用内更新窗口与旧更新 helper，统一到系统安装流程。

### 🔌 内置 USB EP0（libusb0）驱动

- **精确挂载与共享 PID 防护**：提权助手改为依据当前播放端点的 USB ContainerId 与设备实例 ID 精确安装/卸载过滤驱动，不再使用 VID:PID 通配符；共享 PID `20B1:301F` 额外校验产品名为 Shanling UA1s，避免误挂到 EH50、EH3、H2 等设备，多台同型号设备也不会互相影响。
- **补全设备识别与入口**：刷新设备时扫描 USB PnP ContainerId 补齐未匹配端点的 VID/PID/产品名，并补齐山灵 / ONIX / EarFun 的名称回退；设置页会列出所有可安装或可卸载的 EP0 设备，不再只显示一台。
- **可靠性与安全加固**：提权助手的 staging 目录改到受保护的 System32 临时目录；增加父进程 120 秒超时与 `install-filter.exe` 60 秒超时并回收进程；安装/卸载后校验设备 `UpperFilters` 与 libusb0 驱动接口真实加载状态；保留已有厂商的 `libusb0.sys` / `libusb0.dll` 不覆盖，WHQL catalog 按文件 hash 幂等注册并报告失败。

### 🎨 界面与交互

- **全应用视觉统一**：按既有设计 token 重绘仪表盘、设置页、更新页、PEQ 编辑器、弹窗与控件；统一圆角、字体字号、间距、控件高度与对齐方式，沉淀共享按钮、徽章、进度条、设置行与下拉选项组件；适配不同窗口尺寸（设置侧栏宽度与内容边距、仪表盘与 Bento 布局响应式换行/堆叠）。
- **自研 GPU 背景模糊修复与扩展**：修复 D3D11 backdrop composite 的混合方式（由 alpha 混合改为替换合成），解决侧边栏前景残留、右键菜单和气泡模糊不生效的问题；状态胶囊、设备悬停名称提示、右键菜单、玻璃按钮与气泡均使用真实 GPU 背景模糊并保留描边。
- **可读性与细节**：按背景相对亮度自动计算前景对比色，修复强调色按钮与分段控件文字变黑的问题；统一 PEQ 拖动手柄 HUD、弹窗关闭按钮及进度展示细节。

### 🔧 工程、依赖与修复

- 升级 `windows` / `windows-core` 至 0.62、CI 升级 `actions/checkout` v7；裁剪 vendored GPUI 示例、测试与图片资源；新增 Dependabot 与安全扫描工作流；清理无用 i18n 键并修正设备库路径与文档。
- 修复多处驱动与状态一致性细节，包括 Tanchjim 硬件 PEQ 未实现操作不再返回伪成功、Blur 标记相关编译告警等。

### 📦 安装包与校验

- **Windows x64 安装包**：`AudioFlow_0.6.7_x64-setup.exe`
- **SHA-256 校验文件**：`SHA256SUMS.txt`

### 🎛️ AudioFlow DSP & PEQ (English)

- **APO probe and endpoint-manager overhaul**: Lifecycle reporting now requires both a ControlLoop heartbeat and a successful `LockForProcess` before EngineReady is set; the endpoint manager uses one compact GUID parser, clears runtime state only for the target endpoint, tries existing vendor APO slots before default slots, and removes orphan entries on restore. PowerShell argument quoting, UTF-8 logs, timeout handling and process-tree cleanup were fixed so installs no longer hang or stay stuck on "Configuring AudioFlow DSP" with false success.
- **Soft EQ state and interaction fixes**: PEQ switch state now syncs with device status so turning PEQ off shows "off" instead of "waiting for engine"; Settings lists per-device soft EQ install, remove, repair and original-APO disable actions alongside the global engine uninstall; removing a device no longer leaves a stale "DSP enabled" state; waiting for the audio service now auto-activates with silent audio once per endpoint per session, fixing repeated audio/UI dropouts, spinning cursor and refresh toasts.
- **Install and update**: The installer compares same-version DLL SHA-256 and skips replacement when identical, only elevating to stop audiodg when bytes differ; the custom in-app update window and old update helper were removed in favor of the standard installer flow.

### 🔌 Built-in USB EP0 (libusb0) Driver (English)

- **Exact targeting and shared-PID safety**: The elevated helper now installs/removes the filter by the playback endpoint's USB ContainerId and device instance IDs instead of VID:PID wildcards; shared PID `20B1:301F` additionally verifies the product name is Shanling UA1s so EH50/EH3/H2 and other devices are never touched, and multiple identical DACs stay independent.
- **Complete device discovery and entry points**: Device refresh scans USB PnP ContainerIds to fill missing VID/PID/product identity and adds name fallbacks for Shanling / ONIX / EarFun; Settings lists every installable or removable EP0 device instead of only one.
- **Reliability and security hardening**: Elevated staging moved to a protected System32 temporary directory; added a 120 s parent timeout and 60 s `install-filter.exe` timeout with process cleanup; install/uninstall now verify the target `UpperFilters` and that the libusb0 driver interface actually loaded; existing vendor `libusb0.sys` / `libusb0.dll` files are preserved, and WHQL catalog registration is hash-idempotent and reports failures.

### 🎨 UI & Interaction (English)

- **Unified application visuals**: Redrew the dashboard, Settings, Updates, PEQ editor, modals and controls around the existing design tokens; unified corner radii, typography, spacing, control heights and alignment; shared button, badge, progress bar, settings row and dropdown option helpers; added responsive layouts for window sizes (Settings sidebar width/content padding and responsive Dashboard/Bento stacking).
- **Custom GPU backdrop blur fixes and rollout**: Fixed D3D11 backdrop composite blending (replacement instead of alpha blending) so sidebar foreground ghosting and sidebar context-menu/tooltip blur failures disappear; status capsules, sidebar device tooltips, context menus, glass buttons and popovers now use real GPU backdrop blur while keeping borders.
- **Readability and polish**: Foreground colors are now derived from background relative luminance, fixing dark text on accent buttons and segmented controls; unified PEQ drag HUD, modal close buttons and progress presentation.

### 🔧 Engineering, Dependencies & Fixes (English)

- Upgraded `windows` / `windows-core` to 0.62 and CI `actions/checkout` to v7; trimmed vendored GPUI examples, tests and images; added Dependabot and security scanning workflows; removed dead i18n keys and fixed device-db paths and docs.
- Fixed driver/state consistency details, including Tanchjim's unimplemented hardware-PEQ operations no longer returning false success, and blur-marker compile warnings.

### 📦 Installer & Verification (English)

- **Windows x64 Installer**: `AudioFlow_0.6.7_x64-setup.exe`
- **SHA-256 Checksums**: `SHA256SUMS.txt`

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
