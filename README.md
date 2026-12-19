<p align="center">
  <img src="./docs/banner.jpg" alt="AudioFlow" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">
    <img src="https://img.shields.io/github/v/release/wyr12353/AudioFlow?logo=github" alt="Latest Release" />
  </a>
  <a href="https://github.com/wyr12353/AudioFlow/actions/workflows/ci.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/wyr12353/AudioFlow/ci.yml?logo=githubactions&logoColor=white&label=CI" alt="CI Status" />
  </a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078d4" alt="Platform" />
  <img src="https://img.shields.io/badge/UI-GPUI%20%2B%20gpui--kit-24C8DB" alt="GPUI" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=white" alt="Rust 2021" />
  <a href="./LICENSE">
    <img src="https://img.shields.io/badge/License-GPL--3.0-97ca00" alt="License" />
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
  <a href="./SUPPORTED_DEVICES.md">📋 完整支持机型清单 (300+)</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 下载安装包</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 反馈与设备适配</a>
</p>

# AudioFlow

轻量级 **Windows 纯 Rust 原生 GPU 加速解码耳放 / 小尾巴 / 无线耳机控制中心**（基于 **GPUI + `gpui-kit` + Rust** 构建，零 WebView2 依赖）。从 **v0.6.0** 起，界面与桌面宿主已从 Tauri + React 完整迁移为原生 GPUI，不再包含 Node.js、pnpm 或 Web 前端构建链。免装厂商臃肿客户端，一个原生桌面应用即可一站式管理 **20+ 品牌、300+ 型号** 的硬件参数均衡器（PEQ）、芯片专属功能开关、蓝牙无线调音、采样率 / 位深、场景预设与系统软 EQ，并原生支持 **8 种界面语言**。

---

## 📸 界面预览

<p align="center">
  <img src="./docs/screenshots/dashboard.jpg" alt="AudioFlow 设备控制台与硬件参数" width="100%" />
</p>
<p align="center"><em>设备控制台：采样率 / 位深切换、系统音量双向同步、推力增益、功放模式、DAC 数字滤波与 LED 控制</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./docs/screenshots/peq-studio.png" alt="AudioFlow 交互式硬件 PEQ 调音台" width="100%" /><br />
      <em>交互式硬件 PEQ 调音台：对数频响曲线、A/B 等响度盲测、试听信号与分享卡片</em>
    </td>
    <td width="45%" align="center">
      <img src="./docs/screenshots/autoeq-library.png" alt="AudioFlow 在线 AutoEQ 曲库" width="100%" /><br />
      <em>内置 8,850+ AutoEQ 在线曲库、本地粘贴/导入及实测频响自动拟合</em>
    </td>
  </tr>
</table>

---

## ✨ 核心特性

- **交互式硬件 PEQ 调音台**
  - 对数频响曲线图：拖拽调频点与增益、滚轮微调 Q 值、双击归零，支持 `PK / LSQ / HSQ / LP / HP`
  - **撤销 / 重做（`Ctrl+Z` / `Ctrl+Y`）**、一键按频率排序、单段归零与复制到空频段
  - **机身多槽位切换**：飞傲（`USER 1~3`）、拓品（`Profile 1~3`）、Airoha（`Custom 1~4`）、艾巴索 Family A 等直接切换读写硬件预设槽
  - **RAM 实时预览 + Flash 持久化写入**、自动防削波前级（Auto Preamp）
  - **A/B 等响度盲测对比**：一键平直对比并自动补偿响度差，消除「响一点就更好听」的心理偏差
  - **一键导出 PNG 调音分享卡片**：自动排版频响曲线与各段参数，方便社区分享
- **内置声学试听信号工具**
  - 无需外部软件，在 PEQ 卡片内即可展开 **正弦波扫频（20 Hz–20 kHz）**、**粉红噪声**、**左右声道测试** 与 **反相极性测试**
  - 扫频时曲线图同步显示垂直频率游标，定位齿音 / 共振峰后可 **一键在当前频点创建 -3 dB 衰减频段**
  - 默认 `-24 dBFS` 软淡入淡出防炸耳保护，切设备或收起工具条自动停声
- **在线 8,850+ AutoEQ 曲库 & 实测曲线自动拟合**
  - 内置 AutoEQ 在线曲库缓存与离线秒搜，一键套用主流耳机调音；完整兼容 `squig.link` / `Equalizer APO` `.txt` 导入导出
  - 支持导入 REW / `squig.link` 实测频响 CSV，自动拟合目标曲线（Harman IE / OE、IEF Neutral、自定义目标），支持响应视图 / 偏差视图切换与 RMSE 误差显示
- **多品牌芯片专属硬件控制**（按机型能力动态展示）
  - 推力增益（2 档 / 3 档）、DAC 数字滤波器、功放工作模式（Class AB / Class H / 电子管 / 晶体管 / Boost / 单双 DAC）、左右声道平衡、麦克风增益与降噪（ENC）、LED 指示灯
  - 进阶特色功能：DRE 动态范围增强、防爆音（DEPOP）、Crossfeed 交叉馈电、响度补偿、高通滤波（HPF）、SPDIF 同轴输出、耳机 / RCA 输出切换、屏幕亮度与自动待机等
- **有线 + 蓝牙无线全通道覆盖**
  - 原生支持 USB HID、USB-MIDI（RME ADI-2）、USB 串口（JDS Labs / FiiO DSP）、经典蓝牙 SPP、Windows 原生蓝牙低功耗（BLE GATT）及被动 `libusb0`（LUNA AT / 山灵 A 代，零内置内核驱动）
- **Windows 系统音频原生控制 & 系统级软 EQ**
  - 免驱切换 PCM 采样率与位深（最高 `32-bit / 384 kHz`）、一键切换默认输出、系统音量 / 静音实时双向同步
  - **解码耳放专属安全音量上限保护**：仅保护硬件解码耳放防炸耳，不影响音箱与显示器
  - **一键接入开源 Equalizer APO 软 EQ**：无硬件 EQ 的入门解码线、纯解码（如 E70 VELVET）、板载声卡与蓝牙耳机同样拥有同款 10 段参量均衡器
- **轻量原生桌面体验 & 多语言支持**
  - 原生 NSIS 安装包、异步设备扫描、无边框自绘标题栏（支持置顶）、深浅主题自适应（零白屏闪烁）
  - 内置 **8 种界面语言**（简体中文 / 繁體中文 / English / 日本語 / 한국어 / Deutsch / Français / Español）
  - 系统托盘快捷菜单、单实例保护、场景预设全量备份/恢复、内置安全校验自动更新（支持 `SHA256SUMS.txt` 核验）

---

## 🎧 热门适配机型速览

> 查看全部 **300+ 型号** 与详细能力对照请访问 [SUPPORTED_DEVICES.md](./SUPPORTED_DEVICES.md)。

| 类别 | 品牌 | 热门代表型号 |
|---|---|---|
| **小尾巴 / 便携解码** | **EPZ** | **TP35 Pro**（✅ 实机全链路验证）、TP55、TP65、TP16、TP13 |
| **小尾巴 / 便携解码** | **天使吉米 Tanchjim** | LUNA AT（银之剑）、LUNA、LUNA II、SPACE、SPACE II、SPACE PRO / PRO AT、STARGATE II |
| **小尾巴 / 便携解码** | **飞傲 / 翡声 / 雪漫天** | KA15、KA17、QX13、BTR13、BTR15、BTR17、JA11、JIEZI、Melody、Retro Nano |
| **小尾巴 / 便携解码** | **水月雨 Moondrop** | 破晓 2（DAWN PRO 2）、水解 3（MOONRIVER 3）、Echo-A、Echo-B、Echo-BP |
| **小尾巴 / 便携解码** | **山灵 / ONIX** | UA1~UA7、UP4 / UP5 / UP6、ONIX Alpha XI1、ONIX Beta XI2 |
| **小尾巴 / 便携解码** | **艾巴索 / 海贝** | DC04 Pro / Ultra、DC07 Pro、DC-Elite、Nunchaku（双节棍）、Macaron、HiBy FC3~FC6 |
| **小尾巴 / 便携解码** | **WalkPlay 生态** | CrinEar Protocol Max、NICEHCK Octave、TRN 黑珍珠、ddHiFi TC44Grip、达音科 DTC 500 X、AFUL SnowyNight Pro、JCally JM12 / JM20 Pro |
| **桌面一体机 / 专业 DSP** | **拓品 / 飞傲 / 山灵 / 海外** | 拓品 DX1 II / DX5 II / E50 II / D50 III / D90 III / Centaurus / DX9；飞傲 K13 R2R / K15 / K17 / K19；山灵 EH3 / EH50 / H2·H5·H7；Qudelix 5K / 5K+ / T71；RME ADI-2 DAC / Pro / 2/4 Pro SE；JDS Labs Element IV；miniDSP 2x4 HD / Flex；Fosi DS3 |
| **有线 DSP & 蓝牙耳机** | **多品牌** | 天使吉米 ONE / ZERO / BUNNY / FISSION / RITA / MINO / ECHO；水月雨 竹 2 DSP / FreeDSP / Rays / Edge ANC / Old Fashioned；飞傲 EH11 / EH13；Audeze Maxwell；AKG N9 Hybrid；Nothing Headphone (1)；EarFun Tune Pro；漫步者 W830NB |

> **社区实机验证邀请**：未标注 ✅ 的型号均基于公开协议规范与单元测试实现。欢迎持有对应设备的烧友通过 **设置 → 诊断与驱动 → 复制诊断报告**，在 [Issues](https://github.com/wyr12353/AudioFlow/issues/new/choose) 反馈实测结果或提交新设备适配请求！

---

## 📦 安装与快速上手

1. 前往 [Releases](https://github.com/wyr12353/AudioFlow/releases/latest) 下载最新的 Windows 安装包（`AudioFlow_x.x.x_x64-setup.exe`，支持自动更新与 SHA-256 完整性校验）。
2. 插入你的 USB 解码耳放 / 小尾巴或连接蓝牙耳机，启动 AudioFlow 即可自动识别设备并读取当前硬件状态。
3. 如设备无内置硬件 EQ（如纯解码、板载声卡或普通蓝牙耳机），可在设备卡片内一键接入 **Equalizer APO** 启用同等 10 段参量均衡器。

---

## 🛠️ 从源码构建

### 环境要求
- Windows 10 / 11 (x64)
- [Rust](https://www.rust-lang.org/) (stable MSVC toolchain)
- 可选：[NSIS](https://nsis.sourceforge.io/)（`makensis`，用于构建 Windows 安装包）

```powershell
# 静态检查与单元测试（audioflow-core + audioflow-gpui）
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 启动开发运行
cargo run -p audioflow-gpui

# 构建 Release 原生可执行文件
cargo build --release -p audioflow-gpui

# 可选：构建 NSIS 安装包
New-Item -ItemType Directory -Force -Path installer\out
makensis /DAPP_VERSION="0.6.2" installer\audioflow.nsi
```

工作区由两个 crate 组成：

- `audioflow-core`：设备协议与传输层、Windows 音频控制、PEQ DSP、场景配置、持久化、诊断和更新。
- `audioflow-gpui`：GPUI 原生应用、界面、Windows 平台集成和后台任务调度器。

构建和运行不再需要 Node.js、pnpm、Tauri CLI、React 工具链或 WebView2 运行时。用户配置仍保存在 `%APPDATA%\AudioFlow`，原生版会继续使用 v0.5.x 已有设置与场景配置。

完整变更记录见 [CHANGELOG.md](./CHANGELOG.md)。

---

## 🤝 致谢与许可

- 部分开源硬件协议参考了 [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ)、[minidsp-rs](https://github.com/mrene/minidsp-rs) 及 [AutoEQ](https://github.com/jaakkopasanen/AutoEq) 社区资料。
- 原生界面基于 [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) 与 `gpui-kit` 构建。
- 本项目基于 [GPL-3.0](./LICENSE) 开源许可发布。
