<p align="center">
  <img src="./docs/banner.jpg" alt="AudioFlow" width="100%" />
</p>

# AudioFlow

轻量级 **Windows 原生 USB 解码耳放 / 小尾巴控制中心**（基于 Tauri v2 + Rust + React 19），免驱直连主流品牌 USB HID 协议，一站式管理硬件参数均衡器（PEQ）、DAC 芯片寄存器、采样率/位深、场景预设与系统音量同步。

> Lightweight native Windows desktop control center for USB DACs, dongles, and headphone amplifiers built with **Tauri v2 (Rust + React/TypeScript)** and native Win32 Core Audio + HID APIs.

---

## 核心特性 / Features

- **硬件参数均衡器（PEQ）**
  - 交互式对数频响曲线图（拖拽调频点与增益、滚轮微调 Q 值、双击归零）
  - 支持 `PK / LSQ / HSQ / LP / HP` 滤波类型与自动防削波前级（Auto Preamp）
  - 支持 RAM 实时预览（对支持设备）与 Flash 持久化写入，一键还原/置平
  - 完整兼容 **AutoEQ / Equalizer APO / squig.link** `.txt` 曲线导入与导出
- **DAC 硬件芯片控制**（按设备能力动态显示）
  - 高/低推力增益（Low / High Gain）
  - DAC 数字滤波器（`FAST-LL` / `FAST-PC` / `SLOW-LL` / `SLOW-PC` / `NON-OS`）
  - 功放工作模式（`Class AB` / `Class H`）
  - 左右声道平衡、麦克风增益、LED 指示灯开关
- **Windows 系统音频原生控制**
  - 免驱切换 PCM 采样率与位深（支持高达 32-bit / 384 kHz）
  - 一键切换系统当前输出设备
  - 基于 `IAudioEndpointVolumeCallback` 的系统音量与静音**实时双向同步**
  - 解码耳放专属**安全音量上限保护**（防高推力小尾巴炸耳，不影响桌面音箱/显示器）
- **场景预设与热插拔自动化**
  - 打包保存采样率 + 硬件参数 + PEQ 曲线为场景预设
  - 支持设备插入自动应用默认预设、插入解码耳放自动切换输出设备
  - 支持配置全量备份/恢复（`.json`）
- **原生桌面体验**
  - 32px 自绘无边框标题栏（含窗口置顶）、可折叠侧边栏、深色/浅色/跟随系统主题（深色启动零白屏闪烁）
  - Win32 单实例保护、系统托盘常驻与自定义右键快捷菜单（场景预设 / 推力增益 / LED / 采样率）
  - 完整 6 分区独立设置页与实时跨分区搜索、内置设备 HID 诊断与品牌清单

---

## 支持的硬件品牌 / Supported Hardware

AudioFlow 采用插件式 `DacDriver` 架构，支持 **6 大原生 USB HID 驱动家族** + **Windows 通用音频层**：

| 驱动家族 | 覆盖品牌与代表型号 | 支持能力 |
|---|---|---|
| **WalkPlay 全家族**<br>*(19 VIDs / 10 Schemes)* | **EPZ** (TP35 Pro 等)、**天使吉米 Tanchjim** (Space Pro / Space II / LUNA II / Stargate II)、**原道 NICEHCK** (Octave / PureAural / TEARS DSP)、**CrinEar** (Protocol Max)、**水月雨** (DAWN PRO 2)、**Truthear** (KEYX)、**ddHiFi**、**JCally**、**Hi-Max / TTGK** 等 | 5–10 段 PEQ（RAM 预览 + Flash）、前级、高低增益、DAC 滤波、Class AB/H、声道平衡、麦增益、LED 开关 |
| **飞傲 FiiO / 翡声 / 雪漫天** | **FiiO** KA15 / KA17 / QX13 / QX11 / BTR13 / BTR17 / K13 R2R / K15 / K17 / K19、**JadeAudio** JA11 / JIEZI、**Snowsky** Melody / Tiny A/B | 5 / 10 / 31 段 PEQ、前级增益、EQ 开关、RAM 预览 + Flash 保存（含 KA17 / QX13 RBJ Q 值补偿） |
| **水月雨 Moondrop** *(双协议)* | **HID `0x4B`**: FreeDSP Pro / Mini / DAWN PRO2 / MOONRIVER 3 / Rays / Marigold / Echo A<br>**Conexant**: FreeDSP / ECHO-B | 8–9 段 PEQ；`0x4B` 系列额外支持高低增益、滤波、功放模式、平衡与 LED 开关 |
| **KT Micro (`KT02H20`)** | **水月雨** Chu II DSP / CDSP、**天使吉米** ONE / Bunny / Fission DSP、**Kiwi Ears** Allegro Mini / PRO / Chorus / S-Link、**JCally** JM12 | 5 段 PEQ、EQ 开关（含 Chorus/S-Link 寄存器重排、JM12 双倍频补偿与防锁死保护） |
| **拓品 Topping** | **DX1 II**、**DX5 II**、**E50 II** | 10–11 段双声道 PEQ、前级、EQ 开关；DX1 II 额外支持高低增益与平衡 |
| **弗西 Fosi Audio** | **DS3** 等 HID 协议解码耳放 | 8 段浮点 PEQ（RBJ Q 值补偿）、EQ 开关与 Flash 保存 |
| **Windows 通用音频层 + 软 EQ** | 任意 USB / 板载 / 蓝牙声卡（含纯解码 E70 VELVET、原道 NK1 Max、苹果官线等） | 采样率/位深切换、音量/静音双向同步、一键切输出；支持一键接入开源 **Equalizer APO** 解锁 10 段系统级软 EQ（Windows 共享模式生效） |

> **硬件验证说明 / Hardware Verification Note**：
> 本项目已在 **EPZ TP35 Pro（`VID 3302 : PID 43E6`, FW `v1.5`, WalkPlay Scheme 16）** 上完成全链路实机读写验证；其余品牌驱动严格依据开源协议规范实现并通过协议编解码与路由单元测试，欢迎持有对应设备的用户反馈实测结果。
>
> 📄 查看完整型号表与暂不支持型号说明：[SUPPORTED_DEVICES.md](./SUPPORTED_DEVICES.md)

---

## 安装与使用 / Download

前往 [Releases](https://github.com/wyr12353/AudioFlow/releases) 页面下载最新 Windows 安装包（`AudioFlow_x.x.x_x64-setup.exe`，约 1.5 MB，无需额外安装音频驱动）。

---

## 本地构建 / Build from Source

### 环境要求 / Prerequisites
- Windows 10 / 11 (x64)
- [Rust](https://www.rust-lang.org/) (stable MSVC toolchain)
- [Node.js](https://nodejs.org/) 20+ & [pnpm](https://pnpm.io/)

### 常用命令 / Commands

```powershell
# 安装前端依赖
pnpm install

# 前端类型检查
pnpm typecheck

# 后端静态检查与单元测试
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml

# 启动开发模式
pnpm tauri dev

# 构建 Release 可执行文件与 NSIS 安装包
pnpm tauri build
```

---

## 技术栈 / Tech Stack

- **Backend**: Rust, Tauri v2, Win32 Core Audio (`MMDevice` / `IPolicyConfig` / `IAudioEndpointVolumeCallback`), Win32 HID (`SetupAPI` / `hid.dll` Overlapped I/O)
- **Frontend**: React 19, TypeScript, Vite 6, Lucide Icons, Pure CSS Tokens

## 致谢 / Acknowledgements

多品牌 USB HID 协议参考了开源社区 [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ) 及相关音频逆向研究文档。

## License

[GPL-3.0](./LICENSE)
