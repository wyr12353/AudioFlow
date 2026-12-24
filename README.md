<p align="center">
  <img src="./docs/banner.jpg" alt="AudioFlow" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>🌐 <a href="./README_EN.md">Read in English (README_EN.md)</a></strong>
</p>

<p align="center">
  <strong>纯 Rust + GPUI 原生 GPU 加速的 Windows 解码耳放 / 小尾巴 / 蓝牙耳机控制中心</strong><br />
  免装臃肿厂商软件 · 零 WebView2 / Electron 依赖 · 一站式掌控 20+ 品牌；设备库 185 个具名型号，协议覆盖 300+ 机型
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">
    <img src="https://img.shields.io/github/v/release/wyr12353/AudioFlow?logo=github&style=flat-square&color=2563eb" alt="Latest Release" />
  </a>
  <a href="https://github.com/wyr12353/AudioFlow/releases">
    <img src="https://img.shields.io/github/downloads/wyr12353/AudioFlow/total?style=flat-square&color=10b981" alt="Downloads" />
  </a>
  <a href="https://github.com/wyr12353/AudioFlow/actions/workflows/ci.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/wyr12353/AudioFlow/ci.yml?logo=githubactions&logoColor=white&label=CI&style=flat-square" alt="CI Status" />
  </a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011%20(x64)-0078d4?style=flat-square" alt="Platform" />
  <img src="https://img.shields.io/badge/UI-GPUI%20%2B%20gpui--kit-24C8DB?style=flat-square" alt="GPUI" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=white&style=flat-square" alt="Rust 2021" />
  <a href="./LICENSE">
    <img src="https://img.shields.io/badge/License-GPL--3.0-97ca00?style=flat-square" alt="License" />
  </a>
</p>

<p align="center">
  <strong>简体中文</strong> ·
  <a href="./docs/README_ZH_TW.md">繁體中文</a> ·
  <a href="./README_EN.md">English</a> ·
  <a href="./docs/README_JA.md">日本語</a> ·
  <a href="./docs/README_KO.md">한국어</a> ·
  <a href="./docs/README_DE.md">Deutsch</a> ·
  <a href="./docs/README_FR.md">Français</a> ·
  <a href="./docs/README_ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 下载最新安装包</a> ·
  <a href="./SUPPORTED_DEVICES.md">📋 完整支持设备清单</a> ·
  <a href="./CHANGELOG.md">📝 更新日志</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 反馈与新设备适配</a>
</p>

---

## 为什么选择 AudioFlow？

市面上的便携小尾巴、桌面解码耳放和 DSP 耳机往往各自为战——有的只提供手机 App，有的需要网页版 WebHID，有的还要手工折腾第三方驱动。**AudioFlow** 将这些碎片化的控制入口收敛进一个**纯 Rust + GPUI 原生桌面应用**中：

- **极致轻量与原生质感**：基于 Zed 同款 GPU 加速框架 **GPUI + `gpui-kit`**，彻底摆脱浏览器内核（无 Electron、无 WebView2、无 Node.js），支持 Windows 11 **Mica / Acrylic / Tabbed** 窗口材质、**6 套自定义主题强调色**、**沉浸 / Bento 双布局**与瞬时无闪烁深浅色切换。
- **真正开箱即用的跨品牌硬件控制**：原生打通 **USB HID / USB-MIDI / USB 串口 / 蓝牙 SPP / Windows WinRT BLE / EP0** 六大传输通道；针对天使吉米（LUNA AT / LUNA / SPACE）与山灵 / ONIX / EarFun A 代小尾巴，现已**内置微软 WHQL 签名 `libusb-win32` 过滤驱动**，点一下即可完成安装或卸载，彻底告别手动找驱动和 Zadig。
- **面向发烧友与日常用户的效率工作流**：除专业双声道 PEQ 与实时频谱（RTA）外，还内置**全局快捷键、无焦点悬浮 HUD、游戏/进程自动切预设、DAC 专属防炸耳音量上限、自定义设备别名与单设备隐藏**。

---

## 📸 界面预览

<p align="center">
  <img src="./docs/screenshots/dashboard.jpg" alt="AudioFlow 设备控制台与硬件参数" width="100%" />
</p>
<p align="center"><em>设备控制台：PCM 采样率 / 位深切换、系统音量双向同步、推力增益、功放模式、DAC 数字滤波与 LED 开关</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./docs/screenshots/peq-studio.png" alt="AudioFlow 交互式硬件 PEQ 调音台" width="100%" /><br />
      <em>交互式 PEQ 调音台：对数频响曲线、实时频谱（RTA）、双声道独立调校、A/B 等响度盲测与分享卡片</em>
    </td>
    <td width="45%" align="center">
      <img src="./docs/screenshots/autoeq-library.png" alt="AudioFlow 在线 AutoEQ 曲库" width="100%" /><br />
      <em>内置 8,850+ AutoEQ 在线曲库、本地粘贴/导入及实测频响自动拟合</em>
    </td>
  </tr>
</table>

---

## ✨ 核心功能一览

### 🎛️ 交互式硬件 PEQ 调音台
- **所见即所得频响编辑**：对数频响曲线支持拖拽频点与增益、滚轮微调 Q 值、双击归零、单段 **Solo 独奏试听**、表格内联数字编辑，覆盖 `PK / LSQ / HSQ / LP / HP` 五种滤波器；频点默认全部启用，并支持一键全选 / 全停用。
- **左右独立双声道 PEQ**：在 RME ADI-2 与 AudioFlow DSP 等支持的设备上可一键切换联动 / 左声道 / 右声道独立调校，并支持左右曲线互拷。
- **实时频谱（RTA）与峰值电平表**：基于 Windows WASAPI 回环实时叠加频谱响应与电平监控，可在设置中开启「进入 PEQ 默认启用 RTA」。
- **专业调音辅助**：支持 **撤销 / 重做（`Ctrl+Z` / `Ctrl+Y`）**、一键按频点排序、单段归零、自动防削波前级（Auto Preamp）、**RAM 实时预览 + Flash 持久化写入**以及机身多槽位切换（FiiO `USER 1~3`、Topping `Profile 1~3`、Airoha `Custom 1~4`、iBasso Family A 等）。
- **A/B 等响度盲测对比**：一键对比曲线 A/B 或平直直通，自动计算感知响度差并补偿增益，消除「越大声越好听」的听感误判。
- **内置声学试听信号**：展开即可播放 **20 Hz–20 kHz 正弦扫频**（图表同步游标 + 一键在当前频点生成 `-3 dB` 陷波）、**粉红噪声**、**左右声道隔离** 与 **反相极性测试**；默认 `-24 dBFS` 柔顺淡入淡出防炸耳。
- **在线 8,850+ AutoEQ 曲库 & 实测曲线自动拟合**：支持离线秒搜与 AutoEQ `.txt` 导入导出；导入 REW / `squig.link` 实测 CSV 后可按 `6 / 8 / 10 / 16 kHz` 上限自动拟合 Harman IE/OE、IEF Neutral、JM-1、B&K 5128 DF、IEF 2025 或自定义目标曲线，提供响应/偏差视图与 RMSE 误差读数，并支持在设置中指定默认叠加参考曲线。
- **一键复制 / 导出 PNG 调音分享卡片**：自动排版设备名、频响曲线与各段参数，直接复制到剪贴板或保存为高清 PNG。

### 🔌 多品牌硬件控制 & 内置一键 EP0 驱动
- **按机型能力动态呈现**：推力增益（2/3 档）、DAC 数字滤波、功放模式（Class AB / Class H / 电子管 / 晶体管 / Boost / 单双 DAC）、左右声道平衡、麦克风增益与 ENC 降噪、LED 开关，以及 DRE、DEPOP、RME Crossfeed & 动态等响度、HPF、S/PDIF 输出、屏幕亮度与自动待机等进阶项。
- **内置 WHQL 签名 `libusb-win32` 过滤驱动（免手动折腾）**：天使吉米（LUNA AT / LUNA / SPACE）与山灵 / ONIX / EarFun A 代小尾巴插入后，直接在控制台或设置里**一键安装 / 卸载**，无需外部软件；平时以标准用户权限运行，仅在安装/卸载时触发一次 UAC。助手先校验已验证解码器允许名单，再按当前播放端点的 USB ContainerId 与设备实例精确挂载，避免误伤共享 PID 的其他设备。
- **自适应后台硬件同步**：自动回读机身实体按键与旋钮变化；窗口隐藏自动暂停、空闲自动退避降频、检测到外部变化后短时加速，亦可在设置中关闭以减少 USB 通信。
- **自研 AudioFlow DSP 系统软 EQ（实验性）**：让无硬件 EQ 的纯解码、入门小尾巴、板载声卡与普通蓝牙耳机同样拥有可自定义段数的双声道 PEQ（默认 10 段、最高 32 段，可逐段添加或删除）、实时参数切换与 15 ms 平滑过渡。该 APO 目前尚未签名，安装需管理员授权；在受保护音频环境中可能启用可回滚的兼容开关，还原设备或卸载时会恢复原始设置。

### ⚡ 全局热键、悬浮 HUD 与场景自动化
- **全局快捷键（7 组系统热键 + 任意预设热键）**：支持绑定「切换默认输出」「开关 PEQ」「切换增益」「静音」「音量 + / -（可自选 `1% / 2% / 5%` 步进）」「老板键显示/隐藏主窗口」以及任意场景预设，实时检测系统热键冲突。
- **原生无焦点悬浮 HUD**：基于 Win32 `UpdateLayeredWindow` 分层窗口，在全屏无边框游戏与打字时不抢夺焦点，支持顶部/底部位置与 `1.2s / 1.6s / 2.0s / 3.0s` 停留时长自定义。
- **进程 / 游戏自动切预设**：启动指定游戏或音乐播放器自动切换 EQ / 采样率 / 增益 / 音量，支持「仅前台窗口触发」与优先级排序，退出后无损恢复原状态。
- **插拔自动化 & 听觉保护**：支持插入解码自动切为默认输出、自动应用默认预设、拔出自动回退至指定音箱，以及**仅对硬件解码耳放生效的安全音量上限**（保护高敏耳塞防炸耳，不影响音箱）。
- **个性化与设备精细管理**：支持 **6 套主题强调色**、Windows 11 云母/亚克力材质、**自定义设备别名**（同步至侧边栏、仪表盘、托盘、HUD 与分享卡片）、**按设备独立隐藏/恢复**、记忆侧边栏折叠状态、跳过启动动画、音量提示音开关、跨分组逐项搜索、JSON 全量备份恢复与 **8 种界面语言**。

---

## 🎧 热门适配机型速览

> 完整支持清单、传输协议与能力矩阵请查看 [SUPPORTED_DEVICES.md](./SUPPORTED_DEVICES.md)。`device-db` 收录 **185** 个具名型号；对外所说的 **300+** 还包含 WalkPlay 等协议族按 VID / 名称匹配到的 OEM 与兼容机型。

| 类别 | 品牌 | 代表型号 |
|---|---|---|
| **便携小尾巴** | **EPZ** | **TP35 Pro**（✅ 实机全链路验证）、TP55、TP65、TP16、TP13 |
| **DSP 耳机线** | **水月雨 Moondrop** | **FreeDSP Mini**（✅ 实机全链路验证） |
| **便携小尾巴** | **天使吉米 Tanchjim** | LUNA AT（银之剑）、LUNA、LUNA II、SPACE、SPACE II、SPACE PRO / PRO AT、STARGATE II |
| **便携小尾巴** | **飞傲 / 翡声 / 雪漫天** | KA15、KA17、QX13、BTR13、BTR15、BTR17、JA11、JIEZI、Melody、Retro Nano |
| **便携小尾巴** | **水月雨 Moondrop** | 破晓 2（DAWN PRO 2）、水解 3（MOONRIVER 3）、Echo-A、Echo-B、Echo-BP |
| **便携小尾巴** | **山灵 / ONIX** | UA1~UA7、UP4 / UP5 / UP6、ONIX Alpha XI1、ONIX Beta XI2 |
| **便携小尾巴** | **艾巴索 / 海贝** | DC04 Pro / Ultra、DC07 Pro、DC-Elite、Nunchaku（双节棍）、Macaron、HiBy FC3~FC6 |
| **便携小尾巴** | **WalkPlay 生态** | CrinEar Protocol Max、NICEHCK Octave、TRN 黑珍珠、ddHiFi TC44Grip、达音科 DTC 500 X、AFUL SnowyNight Pro、JCally JM12 / JM20 Pro |
| **桌面一体机 / DSP** | **拓品 / 飞傲 / 山灵 / 海外** | 拓品 DX1 II / DX5 II / E50 II / D50 III / D90 III / Centaurus / DX9；飞傲 K13 R2R / K15 / K17 / K19；山灵 EH3 / EH50 / H2·H5·H7；Qudelix 5K / 5K+ / T71；RME ADI-2 DAC / Pro / 2/4 Pro SE；JDS Labs Element IV；miniDSP 2x4 HD / Flex；Fosi DS3 |
| **DSP 耳机 & 蓝牙耳机** | **多品牌** | 天使吉米 ONE / ZERO / BUNNY / FISSION / RITA / MINO / ECHO；水月雨 竹 2 DSP / FreeDSP / Rays / Edge ANC / Old Fashioned；飞傲 EH11 / EH13；Audeze Maxwell；AKG N9 Hybrid；Nothing Headphone (1)；EarFun Tune Pro；漫步者 W830NB |

| 传输通道 | 适用协议 / 典型代表 |
|---|---|
| **USB HID** | WalkPlay、FiiO、Moondrop、Topping、iBasso、HiBy、Qudelix、miniDSP、Fosi、KT Micro、Airoha |
| **USB EP0 (`libusb0`)** | Tanchjim ComTrue（LUNA / LUNA AT / SPACE）、Shanling / ONIX / EarFun A-Gen（内置 WHQL 签名一键驱动） |
| **USB-MIDI SysEx** | RME ADI-2 DAC / Pro / 2/4 Pro SE（含双声道 EQ、Crossfeed、动态等响度） |
| **USB Serial** | JDS Labs Element IV、FiiO DSP 串口机型 |
| **Bluetooth SPP / BLE** | 经典蓝牙 SPP 与 Windows WinRT BLE GATT（Airoha、FiiO、Qudelix、WalkPlay、Shanling GAIA 等） |

> **社区实机验证邀请**：持有标注 🟡 协议适配机型的烧友，欢迎通过 **设置 → 诊断与兼容 → 复制诊断报告**（已自动脱敏序列号与个人路径），在 [Issues](https://github.com/wyr12353/AudioFlow/issues/new/choose) 提交实测反馈或新设备适配申请！

---

## 📦 安装与快速上手

1. 前往 [GitHub Releases](https://github.com/wyr12353/AudioFlow/releases/latest) 下载最新的 Windows x64 安装包（`AudioFlow_x.x.x_x64-setup.exe`），内置自动更新与 `SHA256SUMS.txt` 完整性校验。安装包为当前用户安装到 `%LOCALAPPDATA%\AudioFlow`，安装、更新与日常运行都不需要管理员权限；只有启用/停用软 EQ 或安装内置兼容性驱动时才会请求一次 UAC。
2. 插入 USB 解码耳放 / 小尾巴或连接蓝牙耳机，启动 AudioFlow 即可自动识别设备并读取当前硬件状态。
3. 若使用天使吉米 LUNA AT / LUNA / SPACE 或山灵 A 代设备，点击控制台卡片内的「**一键安装内置驱动**」即可直接解锁硬件控制。
4. 若设备无内置硬件 EQ（纯解码、板载声卡、普通蓝牙耳机），可在设备卡片内为当前输出安装 **AudioFlow DSP（实验性）**，启用默认 10 段、最高 32 段的双声道 PEQ，并按需增减频段。APO 签名完成前，请将其视为实验功能；系统需预先安装 Microsoft Visual C++ 2015–2022 Redistributable (x64)。

---

## 🛠️ 从源码构建

### 环境要求
- Windows 10 / 11 (x64)
- [Rust](https://www.rust-lang.org/)（stable MSVC 工具链）
- 可选：[Inno Setup 6](https://jrsoftware.org/isinfo.php)（`ISCC.exe`，仅打包安装程序时需要）

```powershell
# 代码检查与全工作区单元测试
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 开发运行
cargo run -p audioflow-gpui

# 构建 Release 原生可执行文件
cargo build --release -p audioflow-gpui

# 可选：构建 Inno Setup 安装包（使用 Fat LTO 的 dist 构建产物）
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.6.8" installer\audioflow.iss
```

### 工作区结构

```text
AudioFlow/
├── crates/
│   ├── audioflow-core/       # 多品牌驱动协议、传输层、Windows 音频控制、PEQ 算法、RTA、场景与持久化
│   ├── audioflow-gpui/       # GPUI 原生界面、主题材质、全局热键、悬浮 HUD、系统托盘与后台调度器
│   ├── audioflow-apo-protocol/ # APO 与主程序共享的快照协议
│   ├── audioflow-dsp/        # 实时 PEQ 处理核心（供 APO 调用）
│   └── audioflow-apo-host/   # APO 端点诊断与探针工具
├── native/               # APO DLL、端点管理脚本与构建脚本
├── device-db/            # 185 个具名型号识别规则与能力元数据（协议族匹配覆盖 300+ 机型）
├── installer/            # Windows Inno Setup 安装脚本与语言文件
└── docs/                 # 多语言文档、协议说明与界面截图
```

- 构建与运行无需 Node.js、pnpm、Tauri CLI 或 WebView2 运行时。
- 用户设置、场景预设与自定义目标曲线保存在 `%APPDATA%\AudioFlow`，完全兼容旧版本配置。

---

## 🔒 安全与隐私设计

- **最小权限运行**：主程序始终以普通用户权限运行；仅内置 `libusb0` 驱动安装/卸载子进程单次触发 UAC。助手校验已验证设备允许名单，并按当前播放端点的 ContainerId / 设备实例精确挂载；提权文件暂存在受保护的 System32 临时目录。
- **自动更新校验**：内置更新器下载安装包前/后强制核验 `SHA256SUMS.txt`（通过 Windows CNG SHA-256）。
- **诊断报告自动脱敏**：复制诊断报告时自动移除设备序列号、HID 实例路径、端点 GUID 与本地用户目录路径。
- 详细安全策略请见 [SECURITY.md](./SECURITY.md)，贡献指南请见 [CONTRIBUTING.md](./CONTRIBUTING.md)。

---

## 🤝 致谢与许可

- 部分开源硬件协议研究参考了 [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ)、[minidsp-rs](https://github.com/mrene/minidsp-rs) 与 [AutoEQ](https://github.com/jaakkopasanen/AutoEq) 社区资料。
- 内置 EP0 过滤驱动组件来自开源 [libusb-win32](https://github.com/mcuee/libusb-win32)（LGPL-2.1，已附带完整许可文件）。
- 原生界面基于 [GPUI](https://github.com/zed-industries/gpui) 与 `gpui-kit` 构建。
- 本项目基于 [GPL-3.0](./LICENSE) 开源许可发布。
