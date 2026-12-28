<p align="center">
  <img src="./docs/promo/01-hero-overview.png" alt="AudioFlow — 原生 Windows 音频控制中心总览" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>🌐 <a href="./README_EN.md">Read in English (README_EN.md)</a></strong>
</p>

<p align="center">
  <strong>纯 Rust + GPUI 原生 GPU 加速的 Windows 解码耳放 / 小尾巴 / 蓝牙耳机控制中心</strong><br />
  免装臃肿厂商软件 · 零 WebView2 / Electron 依赖 · 一站式掌控 32 个品牌；设备库 195 个具名型号，协议覆盖 300+ 机型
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
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011%20(x64%20%7C%20ARM64)-0078d4?style=flat-square" alt="Platform" />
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
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 下载安装版 / 便携 ZIP（x64 & ARM64）</a> ·
  <a href="./SUPPORTED_DEVICES.md">📋 完整支持设备清单</a> ·
  <a href="./CHANGELOG.md">📝 更新日志</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 反馈与新设备适配</a>
</p>

<p align="center">
  <img src="./docs/promo/02-peq-autoeq-refit.png" alt="AudioFlow 交互式 PEQ、AutoEQ 曲线库与智能频段重拟合" width="100%" />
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
      <img src="./docs/screenshots/peq-studio.png" alt="AudioFlow 交互式硬件 PEQ 控制台" width="100%" /><br />
      <em>交互式 PEQ 控制台：对数频响曲线、实时频谱（RTA）、双声道独立调校、A/B 等响度盲测与分享卡片</em>
    </td>
    <td width="45%" align="center">
      <img src="./docs/screenshots/autoeq-library.png" alt="AudioFlow 在线 AutoEQ 曲线库" width="100%" /><br />
      <em>内置 8,850+ AutoEQ 在线曲线库、智能频段重拟合及实测频响自动拟合</em>
    </td>
  </tr>
</table>

---

## ✨ 核心功能一览

### 🎛️ 交互式 PEQ 控制台与独立耳机调音库
- **所见即所得频响编辑**：对数频响曲线支持拖拽频点与增益、**滚轮调 Q（按住 Shift 微调）**、**双击空白加段 / 双击节点归零**、**右键频段上下文菜单**、单段 **Solo 独奏试听**、`Ctrl+C` / `Ctrl+V` 剪贴板 AutoEQ 速传与表格内联数字编辑，覆盖 `PK / LSQ / HSQ / LP / HP` 五种滤波器；支持一键全选 / 全停用。
- **跨设备智能频段重拟合（Smart Band-Count Refit）**：导入在线 AutoEQ、粘贴文本或切换耳机预设时，若源曲线段数或滤波器类型超出目标设备硬件限制，自动在 220 点对数网格上重拟合并给出 RMSE 误差读数，保留等效听感。
- **独立耳机调音库（Headphone Library）**：独立持久化 `headphones.json`（纳入全量 JSON 备份），支持为每副耳机绑定专属安全音量上限覆盖与推荐增益；跨 DAC 一键切换耳机曲线而不干扰采样率、滤波或功放模式，同步集成至仪表盘浮层、PEQ 工具栏与系统托盘子菜单。
- **左右独立双声道 PEQ**：在 RME ADI-2 与 AudioFlow DSP 等支持的设备上可一键切换联动 / 左声道 / 右声道独立调校，并支持左右曲线互拷。
- **实时频谱（RTA）与峰值 / GR 电平表**：基于 Windows WASAPI 回环实时叠加频谱响应与峰值监控，在 AudioFlow DSP 下同步显示软限幅实时增益衰减（`GR -X.X dB`）。
- **专业调音辅助**：支持 **撤销 / 重做（`Ctrl+Z` / `Ctrl+Y`）**、一键按频点排序、自动防削波前级（Auto Preamp）、**RAM 实时预览 + Flash 持久化写入**以及机身多槽位切换（FiiO `USER 1~3`、Topping `Profile 1~3`（D900 为 10 槽、E50 II 不支持切槽）、Airoha `Custom 1~4`、iBasso Family A 等）。
- **A/B 等响度盲测对比**：一键对比曲线 A/B 或平直直通，自动计算感知响度差并补偿增益，消除「越大声越好听」的听感误判。
- **内置声学试听信号**：展开即可播放 **20 Hz–20 kHz 正弦扫频**（图表同步游标 + 一键在当前频点生成 `-3 dB` 陷波）、**粉红噪声**、**左右声道隔离** 与 **反相极性测试**；默认 `-24 dBFS` 柔顺淡入淡出防炸耳。
- **在线 8,850+ AutoEQ 曲线库 & 实测曲线自动拟合**：支持离线秒搜与 AutoEQ `.txt` 导入导出；导入 REW / `squig.link` 实测 CSV 后可按 `6 / 8 / 10 / 16 kHz` 上限自动拟合 Harman IE/OE、IEF Neutral、JM-1、B&K 5128 DF、IEF 2025 或自定义目标曲线，提供响应/偏差视图与 RMSE 误差读数。
- **一键复制 / 导出 PNG 调音分享卡片**：自动排版设备名、频响曲线与各段参数，直接复制到剪贴板或保存为高清 PNG。

### 🔌 多品牌硬件控制、AudioFlow DSP 音频增强与内置 EP0 驱动
- **按机型能力动态呈现**：推力增益（2/3 档）、DAC 数字滤波、功放模式（Class AB / Class H / 电子管 / 晶体管 / Boost / 单双 DAC）、左右声道平衡、麦克风增益与 ENC 降噪、LED 开关，以及 DRE、DEPOP、RME Crossfeed & 动态等响度、HPF、S/PDIF 输出、屏幕亮度与自动待机等进阶项。
- **内置 WHQL 签名 `libusb-win32` 过滤驱动（免手动折腾）**：天使吉米（LUNA AT / LUNA / SPACE）与山灵 / ONIX / EarFun A 代小尾巴插入后，直接在控制台或设置里**一键安装 / 卸载**，无需外部软件；平时以标准用户权限运行，仅在安装/卸载时触发一次 UAC。助手先校验已验证解码器允许名单，再按当前播放端点的 USB ContainerId 与设备实例精确挂载，避免误伤共享 PID 的其他设备。
- **自适应后台硬件同步**：自动回读机身实体按键与旋钮变化；窗口隐藏自动暂停、空闲自动退避降频、检测到外部变化后短时加速，亦可在设置中关闭以减少 USB 通信。
- **原生 AudioFlow DSP 系统软 EQ 与音频增强（APO Protocol v5）**：为无硬件 EQ 的纯解码、板载声卡、蓝牙耳机提供 1–32 段双声道 PEQ 与 15 ms 平滑过渡，同时内置 **分区 FFT 卷积器（支持加载 AutoEQ FIR / REW / 声场 `.wav` 脉冲响应，带干湿比与卷积增益）**、**防削波软限幅器（`-0.1 dBFS` + 实时 GR）**、**纯衰减 L/R 声道平衡（`-12..+12 dB`）**、**声道模式（立体声 / 单声道 / 左右互换）**、**BS2B 耳机交叉馈送** 与 **ISO-226 动态等响度补偿**；对 Tanchjim / Shanling / iBasso 等 **0-PEQ 硬件小尾巴支持「硬件控制 + 软 DSP 融合」模式**。APO 当前尚未通过 WHQL 签名，首次启用需管理员授权；在受保护音频环境中会启用可回滚的兼容开关，还原设备或卸载时自动恢复。

### ⚡ 全局热键、悬浮 HUD 与场景自动化
- **全局快捷键（7 组系统热键 + 任意预设热键）**：支持绑定「切换默认输出」「开关 PEQ」「切换增益」「静音」「音量 + / -（可自选 `1% / 2% / 5%` 步进）」「老板键显示/隐藏主窗口」以及任意场景预设，实时检测系统热键冲突。
- **原生无焦点悬浮 HUD**：基于 Win32 `UpdateLayeredWindow` 分层窗口，在全屏无边框游戏与打字时不抢夺焦点，支持顶部/底部位置与 `1.2s / 1.6s / 2.0s / 3.0s` 停留时长自定义。
- **进程 / 游戏自动切预设**：启动指定游戏或音乐播放器自动切换 EQ / 采样率 / 增益 / 音量，支持「仅前台窗口触发」与优先级排序，退出后无损恢复原状态。
- **插拔自动化 & 听觉保护**：支持插入解码自动切为默认输出、自动应用默认预设、拔出自动回退至指定音箱，以及**仅对硬件解码耳放生效的安全音量上限**（保护高敏耳塞防炸耳，不影响音箱）。
- **个性化与设备精细管理**：支持 **6 套主题强调色**、Windows 11 云母/亚克力材质、**自定义设备图片库**（支持主页图库快选与本地上传）、**自定义设备别名**（同步至侧边栏、仪表盘、托盘、HUD 与分享卡片）、**按设备独立隐藏/恢复**、记忆侧边栏折叠状态、跳过启动动画、音量提示音开关、跨分组逐项搜索、JSON 全量备份恢复与 **8 种界面语言**。

---

## 🎧 热门适配机型速览

> 完整支持清单、传输协议与能力矩阵请查看 [SUPPORTED_DEVICES.md](./SUPPORTED_DEVICES.md)。`device-db` 收录 **195** 个具名型号（32 个品牌）；对外所说的 **300+** 还包含 WalkPlay 等协议族按 VID / 名称匹配到的 OEM 与兼容机型。

| 类别 | 品牌 | 代表型号 |
|---|---|---|
| **便携小尾巴** | **EPZ** | **TP35 Pro**（✅ 实机全链路验证）、TP55、TP65、TP16、TP13 |
| **DSP 耳机线** | **水月雨 Moondrop** | **FreeDSP Mini**（✅ 实机全链路验证） |
| **便携小尾巴** | **天使吉米 Tanchjim** | LUNA AT（银之剑）、LUNA、LUNA II、SPACE、SPACE II、SPACE PRO / PRO AT、STARGATE II |
| **便携小尾巴** | **飞傲 / 翡声 / 雪漫天** | KA15、KA17、QX13、BTR13、BTR15、BTR17、JA11、JIEZI、Melody、Retro Nano |
| **便携小尾巴** | **水月雨 Moondrop** | 破晓 2（DAWN PRO 2）、水解 3（MOONRIVER 3）、Echo-A、Echo-B、Echo-BP |
| **便携小尾巴** | **山灵 / ONIX** | UA1~UA7、UP4 / UP5 / UP6、ONIX Alpha XI1、ONIX Beta XI2 |
| **便携小尾巴** | **艾巴索 / 海贝** | D18（Crotalus）、DC04 Pro / Ultra、DC07 Pro / Ultra、DC-Elite、Nunchaku（双节棍）、Macaron、HiBy FC3~FC6 |
| **便携小尾巴** | **WalkPlay 生态** | CrinEar Protocol Max、NICEHCK Octave、TRN 黑珍珠、ddHiFi TC44Grip、达音科 DTC 500 X、AFUL SnowyNight Pro、JCally JM12 / JM20 Pro |
| **桌面一体机 / DSP** | **拓品 / 双木三林 / 弗西 / 飞傲 / 山灵 / 海外** | 拓品 DX1 II / DX5 II / E50 II / D50 III / D90 III / Centaurus / DX9 Discrete / D900；SMSL SU-3 / D150；Fosi DS3 / ZH3 / ZH1 / C1 / C3；飞傲 DM15 R2R / K13 R2R / K15 / K17 / K19；山灵 EH3 / EH50 / H2·H5·H7；Qudelix 5K / 5K+ / T71；RME ADI-2 DAC / Pro / 2/4 Pro SE；JDS Labs Element IV；miniDSP 2x4 HD / Flex |
| **DSP 耳机 & 蓝牙耳机** | **多品牌** | 天使吉米 ONE / ZERO / BUNNY / FISSION / RITA / MINO / ECHO；水月雨 竹 2 DSP / FreeDSP / Rays / Edge ANC / Old Fashioned；飞傲 EH11 / EH13；Audeze Maxwell；AKG N9 Hybrid；Nothing Headphone (1)；EarFun Tune Pro；漫步者 W830NB |

| 传输通道 | 适用协议 / 典型代表 |
|---|---|
| **USB HID** | WalkPlay、FiiO、Moondrop、Topping、SMSL、Fosi、Shanling、iBasso、HiBy、Qudelix、miniDSP、KT Micro、Airoha |
| **USB EP0 (`libusb0`)** | Tanchjim ComTrue（LUNA / LUNA AT / SPACE）、Shanling / ONIX / EarFun A-Gen（内置 WHQL 签名一键驱动） |
| **USB-MIDI SysEx** | RME ADI-2 DAC / Pro / 2/4 Pro SE（含双声道 EQ、Crossfeed、动态等响度） |
| **USB Serial** | JDS Labs Element IV、FiiO DSP 串口机型 |
| **Bluetooth SPP / BLE** | 经典蓝牙 SPP 与 Windows WinRT BLE GATT（Airoha、FiiO、Qudelix、WalkPlay、Shanling GAIA 等） |

> **社区设备工具与实机验证**：在 **设置 → 诊断与兼容** 中内置 **社区设备探测仪**（只读扫描控制接口并一键复制 GitHub 适配报告）、**硬件实机验证器**（无损自动回读检测 + 人工确认清单导出）与 **`custom_device_db.json` 热加载**。欢迎持有 🟡 协议适配机型或未收录设备的烧友在 [Issues](https://github.com/wyr12353/AudioFlow/issues/new/choose) 提交反馈！

---

## 📦 安装与快速上手

1. 前往 [GitHub Releases](https://github.com/wyr12353/AudioFlow/releases/latest) 按系统架构（**Windows x64** / **Windows ARM64**）下载对应发行包（均附 `SHA256SUMS.txt` 校验）：
   - **安装版**：`AudioFlow_x.x.x_x64-setup.exe` / `AudioFlow_x.x.x_arm64-setup.exe`，安装到当前用户 `%LOCALAPPDATA%\AudioFlow`，支持应用内 SHA-256 校验自动更新；安装、更新与日常运行都不需要管理员权限，只有启用/停用软 EQ 或安装内置兼容性驱动时才会请求一次 UAC。
   - **绿色便携 ZIP 版**：`AudioFlow_x.x.x_x64.zip` / `AudioFlow_x.x.x_arm64.zip`，解压即用；内置 `portable.flag` 标记，配置、预设、耳机库与缓存自动保存在程序同目录 `data/` 下（删除 `portable.flag` 即恢复使用 `%APPDATA%\AudioFlow`）。
2. 插入 USB 解码耳放 / 小尾巴或连接蓝牙耳机，启动 AudioFlow 即可自动识别设备并读取当前硬件状态。
3. 若使用天使吉米 LUNA AT / LUNA / SPACE 或山灵 A 代设备，点击控制台卡片内的「**一键安装内置驱动**」即可直接解锁硬件控制（x64 与 ARM64 均内置对应架构的微软 WHQL 签名 `libusb-win32` 驱动）。
4. 若设备无内置硬件 EQ（纯解码、0-PEQ 硬件小尾巴、板载声卡、普通蓝牙耳机），可在设备卡片内为当前输出安装 **AudioFlow DSP**，启用 1–32 段双声道 PEQ、分区 FFT 卷积器（`.wav` IR）、防削波软限幅与 BS2B / 动态等响度等音频增强（系统需预先安装对应架构的 Microsoft Visual C++ 2015–2022 Redistributable）。

---

## 🛠️ 从源码构建

### 环境要求
- Windows 10 / 11（x64 或 ARM64）
- [Rust](https://www.rust-lang.org/)（stable MSVC 工具链）
- 可选：Visual Studio C++ 构建工具（构建原生 APO DLL）与 [Inno Setup 6](https://jrsoftware.org/isinfo.php)（`ISCC.exe`，打包安装程序时需要）

```powershell
# 代码检查与全工作区单元测试
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 开发运行
cargo run -p audioflow-gpui

# 构建 Release 原生可执行文件
cargo build --release -p audioflow-gpui

# 可选：构建完整发布产物与 Inno Setup 安装包（先编译原生 APO 与宿主工具；ARM64 下传入 -Arch arm64 与 /DAPP_ARCH=arm64）
./native/audioflow-apo/build-release.ps1 -Arch x64
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.8.4" /DAPP_ARCH=x64 installer\audioflow.iss
```

### 工作区结构

```text
AudioFlow/
├── crates/
│   ├── audioflow-core/         # 多品牌驱动协议、传输层、Windows 音频控制、PEQ 拟合、RTA、耳机库与持久化
│   ├── audioflow-gpui/         # GPUI 原生界面、主题材质、全局热键、悬浮 HUD、系统托盘与后台调度器
│   ├── audioflow-apo-protocol/ # APO 与主程序共享的 v5 快照与 IR 协议
│   ├── audioflow-dsp/          # 实时 DSP 处理核心（PEQ、分区 FFT 卷积器、软限幅、BS2B 交叉馈送、平衡、动态等响度）
│   └── audioflow-apo-host/     # APO 端点诊断与探针工具
├── native/               # APO DLL、端点管理脚本与构建脚本
├── device-db/            # 195 个具名型号识别规则与能力元数据（协议族匹配覆盖 300+ 机型）
├── installer/            # Windows Inno Setup 安装脚本（8 种安装界面语言：随附 3 个语言文件 + Inno 内置 5 种）
└── docs/                 # 多语言文档、设备库维护方案与界面截图
```

- 构建与运行无需 Node.js、pnpm、Tauri CLI 或 WebView2 运行时。
- 用户设置、场景预设、耳机调音库（`headphones.json`）、自定义目标曲线与可选 `custom_device_db.json` 均保存在 `%APPDATA%\AudioFlow`，完全兼容旧版本配置。

---

## 🔒 安全与隐私设计

- **最小权限运行**：主程序始终以普通用户权限运行；仅内置 `libusb0` 驱动与 APO 端点安装子进程按需触发一次 UAC。驱动助手校验已验证设备允许名单并按播放端点的 ContainerId / 设备实例精确挂载；APO DLL 经构建期内嵌 SHA-256 校验后复制到仅管理员可写的 `%ProgramData%\AudioFlow\APO` 受保护目录，快照目录配置显式加固 ACL。
- **自动更新校验**：内置更新器下载安装包前/后强制核验 `SHA256SUMS.txt`（通过 Windows CNG SHA-256）。
- **诊断报告自动脱敏**：复制诊断报告时自动移除设备序列号、HID 实例路径、端点 GUID 与本地用户目录路径。
- 详细安全策略请见 [SECURITY.md](./SECURITY.md)，贡献指南请见 [CONTRIBUTING.md](./CONTRIBUTING.md)。

---

## 🤝 致谢与许可

- 部分开源硬件协议研究参考了 [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ)、[minidsp-rs](https://github.com/mrene/minidsp-rs) 与 [AutoEQ](https://github.com/jaakkopasanen/AutoEq) 社区资料。
- 内置 EP0 过滤驱动组件来自开源 [libusb-win32](https://github.com/mcuee/libusb-win32)（LGPL-2.1，已附带完整许可文件）。
- 原生界面基于 [GPUI](https://github.com/zed-industries/gpui) 与 `gpui-kit` 构建。
- 本项目基于 [GPL-3.0](./LICENSE) 开源许可发布。
