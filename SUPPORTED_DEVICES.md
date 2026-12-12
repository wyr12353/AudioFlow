# AudioFlow 已支持设备型号清单 / Supported Devices

本文档列出 **AudioFlow** 当前内置原生驱动支持的所有解码耳放 / 小尾巴 / DSP 耳机型号、匹配协议与支持能力，完全依据 [`src-tauri/src/drivers/`](./src-tauri/src/drivers/) 当前代码整理。

> **状态标识说明**
> - ✅ **已实机验证**：已在真实硬件上完成全链路读写与稳定性测试。
> - 🟡 **协议适配**：按开源 USB HID 协议规范实现并通过协议编解码/路由单元测试，欢迎持有设备的用户反馈实测结果。
> - 🔵 **Windows 通用音频层**：任意 Windows 音频设备均可使用（仅系统层控制：采样率/位深、音量/静音实时同步、默认输出切换），不支持硬件 PEQ 或芯片寄存器。

---

## 目录

- [一、WalkPlay / TTGK 协议家族](#一walkplay--ttgk-协议家族)
- [二、飞傲 FiiO / 翡声 JadeAudio / 雪漫天 Snowsky](#二飞傲-fiio--翡声-jadeaudio--雪漫天-snowsky)
- [三、水月雨 Moondrop（双协议）](#三水月雨-moondrop双协议)
- [四、KT Micro（KT02H20 方案）](#四kt-microkt02h20-方案)
- [五、拓品 Topping](#五拓品-topping)
- [六、弗西 Fosi Audio](#六弗西-fosi-audio)
- [七、山灵 Shanling（C 代 EH50 / P1 实验性支持）](#七山灵-shanlingc-代-eh50--p1-实验性支持)
- [八、艾巴索 iBasso（Family A PEQ + Family B/C 硬件控制）](#八艾巴索-ibassofamily-a-peq--family-bc-硬件控制)
- [九、RME ADI-2 系列（USB-MIDI SysEx）](#九rme-adi-2-系列usb-midi-sysex)
- [十、Audeze / AKG（Airoha RACE USB HID）](#十audeze--akgairoha-race-usb-hid)
- [十一、海贝 HiBy FC 系列（USB HID）](#十一海贝-hiby-fc-系列usb-hid)
- [十二、Qudelix 5K / 5K+ / T71（USB HID）](#十二qudelix-5k--5k--t71usb-hid)
- [十三、USB 串口设备（JDS Labs Element IV / FiiO USB DSP）](#十三usb-串口设备jds-labs-element-iv--fiio-usb-dsp)
- [十四、经典蓝牙 SPP 耳机（6 款）](#十四经典蓝牙-spp-耳机6-款)
- [十五、Windows 通用音频层](#十五windows-通用音频层)
- [十六、暂不支持硬件控制的常见型号](#十六暂不支持硬件控制的常见型号)
- [十七、反馈实测结果与申请新设备适配](#十七反馈实测结果与申请新设备适配)

---

## 一、WalkPlay / TTGK 协议家族

- **驱动模块**：`walkplay`（Report ID `0x4B`）
- **匹配规则**：命中以下 19 个官方 VID 之一（或 `0x2972:0x0104`，或厂商字段包含 `TTGK`）且设备暴露 HID Report ID `0x4B`：
  `0x0104`, `0x011B`, `0x011D`, `0x0661`, `0x0663`, `0x0666`, `0x0762`, `0x0909`, `0x0D8C`, `0x2FC6`, `0x3302`, `0x34BE`, `0x35D8`, `0x36A7`, `0x373B`, `0x60C1`, `0x60E1`, `0xB445`, `0xB44D`
- **通用能力**：PEQ（RAM 实时预览 + Flash 持久化）、全局前级、EQ 开关、DAC 数字滤波、功放工作模式（Class AB / Class H）、左右声道平衡、麦克风增益、LED 指示灯开关；其中 **Scheme 16 / Scheme 18** 额外支持高低推力增益切换（实际各项寄存器以硬件固件支持为准）。

### Scheme 方案能力对照

| Scheme | PEQ 段数 | 增益范围 | 支持滤波器类型 | 高低推力增益 |
|---|:---:|:---:|---|:---:|
| **Scheme 16** | 10 段 | ±10 dB | `PK / LSQ / HSQ / LP / HP` | 支持 |
| **Scheme 18** | 10 段 | ±10 dB | `PK / LSQ / HSQ / LP / HP` | 支持 |
| **Scheme 13** | 10 段 | ±10 dB | `PK / LSQ / HSQ / LP / HP` | — |
| **Scheme 20** | 10 段 | ±10 dB | `PK` | — |
| **Scheme 15** | 8 段 | ±10 dB | `PK / LSQ / HSQ / LP / HP` | — |
| **Scheme 11** | 8 段 | ±10 dB | `PK / LSQ / LP` | — |
| **Scheme 10 / 21** | 8 段 | ±10 dB | `PK` | — |
| **Scheme 19** | 6 段 | ±10 dB | `PK / LSQ / HSQ / LP / HP` | — |
| **Scheme 17** | 5 段 | ±10 dB | `PK / LSQ / HSQ / LP / HP` | — |
| **未列明 PID 兜底** | 8 段 | ±10 dB | `PK / LSQ / HSQ / LP / HP` | — |

### 已知匹配的消费级 HiFi 型号（按品牌整理）

| 品牌 | 型号 | VID : PID | 匹配方案 | 验证状态 |
|---|---|---|---|:---:|
| **EPZ** | **TP35 Pro** | `3302:43E6` | Scheme 16（10B） | ✅ 已实机验证 |
| **EPZ** | TP16 / TP55 / TP65 | `3302:4316` / `4383` / `4325` | Scheme 16（10B） | 🟡 |
| **EPZ** | TP13 / G10 / G20 / G20 Pro / G30 / T10 | `3302:13D4` / `1233` / `12CE` / `C217` / `128F` / `1281` | Scheme 11（8B） | 🟡 |
| **天使吉米 Tanchjim** | SPACE PRO / SPACE II / LUNA II | `3302:4367` / `4381` / `434A` | Scheme 16（10B） | 🟡 |
| **天使吉米 Tanchjim** | STARGATE II | 按型号名 `STARGATE` 匹配 | Scheme 15（8B） | 🟡 |
| **天使吉米 Tanchjim** | OLA II DSP / DSP M | `3302:C20C` / `129D` | Scheme 11（8B） | 🟡 |
| **原道 NICEHCK** | Octave | `3302:39C3` | Scheme 18（10B） | 🟡 |
| **原道 NICEHCK** | PureAural | `3302:4322` | Scheme 16（10B） | 🟡 |
| **原道 NICEHCK / YUANDAO** | TEARS DSP（白 / 黑） | `3302:1295` / `1296` | Scheme 11（8B） | 🟡 |
| **原道 NICEHCK / YUANDAO** | 弦雪 StringSnow / 泪 Tears / 十周年纪念版 | `3302:1291` / `129E` / `C200` | WalkPlay HID 兜底（8B） | 🟡 |
| **水月雨 Moondrop** | DAWN PRO 2（带空格型号名）/ MD-QT-042 | 按型号名匹配 | Scheme 15（8B） | 🟡 |
| **水月雨 Moondrop** | Quark2 / Muse Dash & Quarks2 / ECHO-A / MD-QT-033 | `3302:12DB` / `1269` / `12C5` / `13DC` | Scheme 11（8B） | 🟡 |
| **CrinEar** | Protocol Max | `3302:43CC` | Scheme 16（10B） | 🟡 |
| **CrinEar** | Protocol Micro | `3302:C20F` | Scheme 11（8B） | 🟡 |
| **ddHiFi** | TC44Grip | `3302:43DB` | Scheme 16（10B） | 🟡 |
| **ddHiFi** | Memory USB / ddHiFi DSP Cable - Memory | `3302:4357` | Scheme 15（8B） | 🟡 |
| **ddHiFi** | GS35 | `3302:3DCA` | Scheme 21（8B） | 🟡 |
| **Truthear** | KEYX | 按型号名 `KEYX` 匹配 | Scheme 15（8B） | 🟡 |
| **Truthear** | Truthear 4493S-2 | `3302:44D1` / `44D3` | Scheme 18（10B） | 🟡 |
| **达音科 DUNU** | DTC 500 X | `3302:4382` | Scheme 16（10B） | 🟡 |
| **达音科 DUNU** | Titan S2 / Titan X | `3302:128A` / `128B` | Scheme 11（8B） | 🟡 |
| **BGVP** | MX1 Pro / Herculis DAC&AMP | `3302:4324` / `431D` | Scheme 16（10B） | 🟡 |
| **BGVP** | MX1 | `3302:43EB` | Scheme 15（8B） | 🟡 |
| **BGVP** | C01 / M01 | `3302:1266` / `12CB` / `3DCD` | Scheme 11 / 21（8B） | 🟡 |
| **AFUL** | SnowyNight Pro | `3302:435D` | Scheme 16（10B） | 🟡 |
| **AFUL** | EMBER-01 | `3302:44D9` | Scheme 18（10B） | 🟡 |
| **凤鸣天音 Celest** | CD-10 PRO / CD-30 | `3302:43C8` / `39C4` | Scheme 16 / 18（10B） | 🟡 |
| **凤鸣天音 Celest** | CD-2 / CDE-1 / CD-3 | `3302:43E7` / `126B` / `2030` | Scheme 11（8B）/ 17（5B） | 🟡 |
| **铄耳 LETSHUOER** | DT04 / LC01 | `3302:435C` / `43EF` | Scheme 16（10B） | 🟡 |
| **天魁 TINHIFI** | Pulse Pro / T6 / C7 / AI MIC PRO | `3302:4366` / `1320` / `60C9` / `60E1` | Scheme 16 / 13（10B） | 🟡 |
| **天魁 TINHIFI** | C1 | `3302:1297` | Scheme 11（8B） | 🟡 |
| **开博尔 KAIBOER** | DA5 / DA7 | `3302:4351` / `4364` | Scheme 16（10B） | 🟡 |
| **兴戈 SIMGOT** | EG280 / DEW0S | `3302:1278` / `20E1` | Scheme 11（8B）/ 17（5B） | 🟡 |
| **TRN** | Black Pearl（黑珍珠） | `3302:43E8` | Scheme 16（10B） | 🟡 |
| **JCally** | JM20PRO | `3302:43C1` | Scheme 11（8B） | 🟡 |
| **DITA** | ANTE DAC | `3302:1272` | Scheme 11（8B） | 🟡 |
| **威泽 WHIZZER** | DA6+ / BEAT DAC | `3302:44D7` / `1237` | Scheme 18（10B）/ 11（8B） | 🟡 |
| **TWISTURA** | TWISTURA HiFi Audio | `3302:433F` | Scheme 16（10B） | 🟡 |
| **Tipsy** | KV70 / TC50 DSP / Turbo 5 | `3302:433C` / `C209` / `2048` / `2049` | Scheme 16 / 11 / 17 | 🟡 |
| **白牙 HAKUGEI** | Hakugei-DACpro / DSP.H.268 | `3302:43CF` / `C20A` | Scheme 16 / 11 | 🟡 |
| **I\O ACOUSTICS** | AURORA | `3302:43CD` | Scheme 16（10B） | 🟡 |
| **忘境 INTUAURA** | 1Pro | `3302:43D1` | Scheme 11（8B） | 🟡 |
| **EarAcoustic Audio** | Oshun DECO / Cipher / ET-01 | `3302:4312` / `127D` / `1298` | Scheme 16 / 11 | 🟡 |
| **Audiocular** | Aura / D11 / C18 | `3302:43C9` / `43D6` / `20EA` | Scheme 16 / 15 / 17 | 🟡 |
| **Keysion（轲勋）** | K1 / KSHF-01 / KSHF-02 / KSHF-02 Pro / D01/D02 | `3302:433D` / `98D4` / `43E4` / `43B1` / `128C` | Scheme 16 / 11 | 🟡 |
| **其他 WalkPlay / TTGK 品牌** | MUSE HiFi U3（`2043`）、BQEYZ C30（`20EC`）、Kiwi Ears AD1（`20E3`）、AZLA SMART DAC（`2010`）、SIVGA SM100（`124A`）、TFZ DSP / COCO-V1（`126A`/`124D`）、WLMOUSE HUAN（`1230`/`36A7:A862`）、PLEXTONE RX3+/M416/G28 Pro/G38/M762 Ultra、XIBERIA X-Blade/SHADOW 等 | 见上述 Scheme PID 表 | 对应 Scheme | 🟡 |

> **说明**：WalkPlay 协议已收录 300+ 个 TTGK 方案 PID（含公模/贴牌型号）；未在上表单独列出但同属 WalkPlay 生态（如 Hi-Max、JCally JM98 MAX、各类 `CS43131 / CS43198 / ES9039 HiFi DSP Audio` 尾巴）插入后均会自动识别。

---

## 二、飞傲 FiiO / 翡声 JadeAudio / 雪漫天 Snowsky

- **驱动模块**：`fiio`（`VID 0x2972` / `0x0A12`，自动排除 `0x2972:0x0104` 交由 WalkPlay 处理；Report ID `1 / 2 / 7`）
- **通用能力**：PEQ（`PK / LSQ / HSQ`，±12 dB）、全局前级、EQ 开关、RAM 实时预览 + Flash 持久化保存。

| 品牌 | 型号 | PEQ 段数 | 特殊适配说明 | 验证状态 |
|---|---|:---:|---|:---:|
| **飞傲 FiiO** | KA17 | 10 段 | Report ID 1，内置 RBJ Q 值补偿 | 🟡 |
| **飞傲 FiiO** | QX13 | 10 段 | Report ID 7，内置 RBJ Q 值补偿 | 🟡 |
| **飞傲 FiiO** | KA15 | 10 段 | Report ID 7，专属槽位映射（Slot 7 / 禁用 10） | 🟡 |
| **飞傲 FiiO** | BTR13 | 10 段 | Report ID 7（USB 模式） | 🟡 |
| **飞傲 FiiO** | BTR17 | 10 段 | Report ID 7，Save V2（`0x21`）持久化命令 | 🟡 |
| **飞傲 FiiO** | K19 / K17 | 31 段 | Report ID 7，Save V2（`0x21`） | 🟡 |
| **飞傲 FiiO** | K15 | 10 段 | Report ID 7（Slot 7 / 禁用 240） | 🟡 |
| **飞傲 FiiO** | BT11 / Air Link | 10 段 | Report ID 7 | 🟡 |
| **飞傲 FiiO** | LS-TC2 | 5 段 | Report ID 7 | 🟡 |
| **飞傲 FiiO** | K13 R2R / BR15 R2R / QX11 / FP3 / FG3 / FX17 / Q7 / Air Amp 等 | 10 段 | 按 `VID 0x2972 / 0x0A12` 自动探测 Report ID 接入 | 🟡 |
| **翡声 JadeAudio** | JA11 | 5 段 | Report ID 2（Slot 3 / 禁用 4） | 🟡 |
| **翡声 JadeAudio** | JIEZI | 5 段 | Report ID 2（Slot 160 / 禁用 240） | 🟡 |
| **雪漫天 Snowsky** | TINY A / TINY B | 5 段 | Report ID 7 | 🟡 |
| **雪漫天 Snowsky** | Melody / Retro Nano / Oak Nano | 10 段 | 通用 FiiO HID 自动接入 | 🟡 |

---

## 三、水月雨 Moondrop（双协议）

- **驱动模块**：`moondrop`（在驱动路由中优先于 WalkPlay 匹配精确产品名）

### 1. Moondrop HID `0x4B` 协议（8 段 PEQ + 硬件寄存器）

- **支持能力**：8 段 PEQ（RAM 实时预览 + Flash 保存）、高低推力增益、DAC 数字滤波、功放工作模式（Class AB / Class H）、左右声道平衡、LED 指示灯开关。

| 品牌 | 型号（USB 产品名） | 滤波器类型 | 增益范围 | 前级处理 | 验证状态 |
|---|---|---|:---:|---|:---:|
| **水月雨 Moondrop** | FreeDSP Pro / MOONRIVER 3 | `PK / LSQ / HSQ` | ±12 dB | 固件内置前级 | 🟡 |
| **水月雨 Moondrop** | Rays / AG Rays | `PK` | ±12 dB | 固件内置前级 | 🟡 |
| **水月雨 Moondrop** | Marigold | `PK` | ±6 dB | 软件/寄存器前级 | 🟡 |
| **水月雨 Moondrop** | Echo A | `PK` | ±12 dB | 软件/寄存器前级 | 🟡 |
| **水月雨 Moondrop** | FreeDSP Mini / DAWN PRO2（无空格）/ DHA15 | `PK / LSQ / HSQ` | ±12 dB | 软件/寄存器前级 | 🟡 |
| **合作 / OEM 型号** | Deco Audio System / INN Deco75-DH Audio / ddHiFi DSP IEM - Memory | `PK / LSQ / HSQ` | ±12 dB | 软件/寄存器前级 | 🟡 |

### 2. Conexant Freeman DSP 协议（Report ID `0x01`）

- **支持能力**：9 段 PEQ（`PK / LSQ / HSQ`，±12 dB，同步写入 `44.1 / 48 / 96 / 192 kHz` 四组采样率系数）、EQ 开关（硬件为只写模式，保存时直接写入）。

| 品牌 | 型号（USB 产品名） | PEQ 段数 | 验证状态 |
|---|---|:---:|:---:|
| **水月雨 Moondrop** | FreeDSP | 9 段 | 🟡 |
| **水月雨 Moondrop** | ECHO-B | 9 段 | 🟡 |

---

## 四、KT Micro（KT02H20 方案）

- **驱动模块**：`ktmicro`（`VID 0x31B2` + Report ID `0x4B`）
- **通用能力**：5 段 PEQ（±12 dB）、EQ 开关；由于芯片直接烧写 EEPROM，已禁用拖拽实时预览，改为点击「保存到设备」时写入以保护闪存。

| 品牌 | 型号 | 特殊适配说明 | 验证状态 |
|---|---|---|:---:|
| **水月雨 Moondrop** | Chu II DSP（`Chu2 DSP`）/ CDSP | `PK / LSQ / HSQ`，安全跳过 `0x66` 前级寄存器 | 🟡 |
| **天使吉米 Tanchjim** | ONE DSP | `PK / LSQ / HSQ` | 🟡 |
| **天使吉米 Tanchjim** | Bunny DSP / Fission DSP | `PK / LSQ / HSQ`，支持硬件前级寄存器 `0x66` | 🟡 |
| **Kiwi Ears** | Allegro Mini / Allegro PRO | `PK / LSQ / HSQ`，保护机制防音量锁死 | 🟡 |
| **Kiwi Ears** | Chorus（`PID 0x1132 / 0x3006`） | 专属寄存器映射（跳过 `0x3E` 幽灵寄存器） | 🟡 |
| **Kiwi Ears** | S-Link（`PID 0x3016`） | 专属非顺序寄存器映射 | 🟡 |
| **JCally** | JM12（`KT02H20 HIFI Audio`） | `PK` 滤波，内置 2× 频点时钟补偿 | 🟡 |
| **其他 KT02H20 设备** | 其他 `VID 0x31B2` 且带 Report ID `0x4B` 的小尾巴 | 5 段通用 KT02H20 映射自动接入 | 🟡 |

---

## 五、拓品 Topping

- **驱动模块**：`topping`（`VID 0x152A`，自动排除 Fosi / DS3；Report ID `0x00`）
- **通用能力**：双声道同步 PEQ（`PK / LSQ / HSQ / LP / HP`，±12 dB，点击保存时全量推送）、全局前级、EQ 开关。

| 品牌 | 型号 | PEQ 段数 | 额外硬件控制 | 验证状态 |
|---|---|:---:|---|:---:|
| **拓品 Topping** | DX1 II（含 `PID 0x8750`） | 11 段 | 高低增益、左右声道平衡 | 🟡 |
| **拓品 Topping** | DX5 II | 11 段 | — | 🟡 |
| **拓品 Topping** | E50 II | 10 段 | — | 🟡 |

---

## 六、弗西 Fosi Audio

- **驱动模块**：`fosi`（`VID 0x152A` 且设备名含 `FOSI` 或 `DS3`；Report ID `0x01`，Feature + Output Report）

| 品牌 | 型号 | PEQ 段数 | 支持能力 | 验证状态 |
|---|---|:---:|---|:---:|
| **弗西 Fosi Audio** | DS3 | 8 段 | 浮点 PEQ（`PK / LSQ / HSQ`，RBJ Q 值补偿）、EQ 开关、Flash 保存 | 🟡 |

---

## 七、山灵 Shanling（C 代 EH50 / P1 实验性支持）

- **驱动模块**：`shanling`（双通道：Report ID `0x01` 64 字节分片帧 + CBOR 图快照负责 31 段 PEQ；Report ID `0x03` 41 字节二进制帧负责硬件参数；匹配 `20B1:301F`、`2E3C:5745`、`2E3C:5746` 或产品名含 `Shanling EH50`）
- **通用能力**：31 段 PEQ（`PK / LSQ / HSQ / LP / HP`，±12 dB，Q 值上限自动收窄至 `10.0`，支持增量实时推送与 `BUSY_RETRY` 重试）、EQ 总开关、三档推力增益（低 / 中 / 高，EH50 按输出模式自动门控）、数字滤波（EH50 4 档 / 非 EH50 NOS·OS）、声道平衡（±12）、LED 指示灯开关。

| 品牌 | 型号 | VID : PID | PEQ 段数 | 验证状态 |
|---|---|---|:---:|:---:|
| **山灵 Shanling** | EH50 | `20B1:301F` / 型号名匹配 | 31 段 | 🟡 实验性适配（待真机验证） |
| **山灵 Shanling** | P1 系列 | `2E3C:5745` / `2E3C:5746` | 31 段 | 🟡 实验性适配（待真机验证） |

> 注：山灵 A 代小尾巴（UA1 / UA3 / UA4 / UA5 / UaMini / XB）使用非 HID 的 `controlTransfer(0x43, 0xA0)` 控制通道，在 Windows 上被音频驱动占用，暂不原生控制（可通过下方系统软 EQ 调节 10 段 PEQ）。

---

## 八、艾巴索 iBasso（Family A PEQ + Family B/C 硬件控制）

- **驱动模块**：
  - **Family A（10 段 PEQ）**：归入 `walkplay` 的 `IBASSO_SCHEME` 能力分支（`VID 0x0661`，PID `0x0881..0x0884`，Report ID `0x4B`，明文 `[3]=31` 10 段 PEQ + `[35]` 全局前级 + 槽位掩码提交 + Flash 保存）。
  - **Family B / C（纯硬件控制，无 PEQ）**：`ibasso`（Report ID `0x00`，`peqBands = 0`，前端自动隐藏 PEQ 卡片，仅显示硬件滤波 / 增益 / 平衡）。

| 家族 | 型号 | VID : PID | 帧长 / Report ID | 支持能力 | 验证状态 |
|---|---|---|---|:---:|:---:|
| **Family A** | **DC04 Ultra** | `0661:0883` / `0884` | 64B / `0x4B` | 10 段 PEQ + PreAmp + 硬件寄存器 | 🟡 |
| **Family A** | **Macchiato** | `0661:0881` / `0882` | 64B / `0x4B` | 10 段 PEQ + PreAmp + 硬件寄存器 | 🟡 |
| **Family B** | **Nunchaku / DC-Tonfa R2R** | `2FC6:F0B9` / `6011` | 8B / `0x00` | 滤波 / 高低增益 / 平衡（无 PEQ） | 🟡 |
| **Family B** | **DC07 Pro / DC-Elite** | `2FC6:F0B7` / `F0B5` | 8B / `0x00` | 滤波 / 三档增益 / 平衡（无 PEQ） | 🟡 |
| **Family C** | **Macaron / DC04 Pro** | `262A:1A0B` / `187F` | 16B / `0x00` | 双芯片寄存器：滤波 / 三档增益（无 PEQ） | 🟡 |

---

## 九、RME ADI-2 系列（USB-MIDI SysEx）

- **驱动模块**：`rme`（Win32 `winmm` 原生 USB-MIDI，免装 RME 私有驱动；按 MIDI 端口名含 `ADI-2` 匹配）
- **使用前提**：须在设备机身开启 **`SETUP → Options → Device Mode/DSD → MIDI Control = On`**。
- **能力与特性**：5 段参数均衡 + 2 段 Bass/Treble 搁架（共 7 段，±12 dB，步进 0.5 dB / Q 0.1，支持 Dual EQ 左右独立编解码）、DA 滤波、Phones 低/高推力参考电平、声道平衡；**修改后即时生效并持久化**（无独立保存按钮）。

| 品牌 | 型号 | SysEx Device ID | PEQ 段数 | 验证状态 |
|---|---|:---:|:---:|:---:|
| **RME** | ADI-2 DAC | `0x71` | 5+2 段 | 🟡 |
| **RME** | ADI-2 Pro | `0x72` | 5+2 段 | 🟡 |
| **RME** | ADI-2/4 Pro SE | `0x73` | 5+2 段 | 🟡 |

---

## 十、Audeze / AKG（Airoha RACE USB HID）

- **驱动模块**：`airoha`（USB HID 62 字节报告封装 Airoha RACE 帧：`OUT = 0x06 / IN = 0x07`；按 VID/PID 或产品名 `Maxwell` / `N9` 匹配）
- **支持能力**：10 段参数均衡（±12 dB，同步写入 6 组采样率 biquad 系数；EQ 索引 `0–104`，其中 `101–104` 为 4 个自定义槽）。

| 品牌 | 型号 | VID : PID | PEQ 段数 | 验证状态 |
|---|---|---|:---:|:---:|
| **Audeze** | Maxwell（USB 接收器） | `3329:4B18` / `4B19` | 10 段 | 🟡 |
| **AKG** | N9 Hybrid（USB 接收器） | `0ECB:20D9` | 10 段 | 🟡 |

---

## 十一、海贝 HiBy FC 系列（USB HID）

- **驱动模块**：`hiby`（`VID 0x32BB` PID `[4, 5, 8, 10]` 或 `VID 0x22E1`，要求 `usagePage 0xFF32`、`usage 3`、Report ID `5`、61 字节帧 + XOR 校验；自动探测 V1/V2 协议与 `GET_FUNCTION_LIST` 能力位掩码）
- **支持能力**：10 段参数均衡（`PK / LSQ / HSQ`，±12 dB）、全局前级、EQ 开关；写入后固定等待 30 ms 并执行回读校验。不触碰认证/固件升级通道。

| 品牌 | 型号 | VID : PID | PEQ 段数 | 验证状态 |
|---|---|---|:---:|:---:|
| **海贝 HiBy** | FC3 / FC4 / FC5 / FC6 | `32BB:0004` / `0005` / `0008` / `000A` | 10 段 | 🟡 |

---

## 十二、Qudelix 5K / 5K+ / T71（USB HID）

- **驱动模块**：`qudelix`（`usagePage 0xFF00`，TX Report ID `8` 回退 `7`，RX Report ID `9` 回退 `1`；**强制使用 HID 描述符动态探测的报告长度**，绝不硬编码 64 字节以避免 5K 总线掉线）
- **支持能力**：10 段（5K / 5K+）或 20 段（T71）参数均衡（`PK / LSQ / HSQ / LP / HP`，±12 dB）、全局前级、EQ 开关、V3 位流预设解析与保存。

| 品牌 | 型号 | PEQ 段数 | 验证状态 |
|---|---|:---:|:---:|
| **Qudelix** | 5K / 5K+（USB 模式） | 10 段 | 🟡 |
| **Qudelix** | T71（USB 模式） | 20 段 | 🟡 |

---

## 十三、USB 串口设备（JDS Labs Element IV / FiiO USB DSP）

- **驱动模块**：`jds_labs`、`fiio_serial`（基于 Windows `SetupAPI` 枚举 `USB\VID_xxxx&PID_xxxx` 虚拟串口）
- **安全约束**：通用串口芯片 `VID 0x1A86` **绝不单独匹配**，`fiio_serial` 严格要求 `PID == 0x55D3` 且设备名含 `FiiO / Jade / Snowsky / Audio DSP`。

| 品牌 | 型号 | VID : PID | 波特率 | 协议与能力 | 验证状态 |
|---|---|---|:---:|---|:---:|
| **JDS Labs** | Element IV | `152A:88FA` | 115200 | NUL 结尾 JSON RPC，10 段（±12 dB）+ PreAmp，即时保存 | 🟡 |
| **飞傲 FiiO** | USB Audio DSP 串口小尾巴 | `1A86:55D3` + 产品名双条件 | 57600 | `AA 0A / BB 0B ... EE` 10 段 PEQ（±12 dB）+ PreAmp + Flash 保存 | 🟡 |

---

## 十四、经典蓝牙 SPP 耳机（6 款）

- **驱动模块**：`tanchjim_rita`、`moondrop_edge`、`earfun_spp`、`edifier_spp`、`fiio_spp`、`nothing_spp`
- **动态端口发现**：Windows 蓝牙 SPP 分配的 COM 号在重配对后会变动；AudioFlow **绝不持久化 COM 号**，每次连接按 **`BTHENUM` 服务 UUID + 蓝牙设备名** 现查当前 `PortName`。

| 品牌 | 型号 | SPP Service UUID | 波特率 | 段数 / 范围 | 读写模式与限制 | 验证状态 |
|---|---|---|:---:|:---:|---|:---:|
| **天使吉米 Tanchjim** | Rita | 标准 SPP (`00001101-...`) | 9600 | 12 段 ±15 dB | 双向读写（`FF A1/A2`） | 🟡 |
| **水月雨 Moondrop** | Edge ANC | 标准 SPP (`00001101-...`) | 115200 | 5 段 ±12 dB | 双向读写（偏移增益编码）+ EQ 开关 | 🟡 |
| **飞傲 FiiO** | EH11 / EH13 | 标准 SPP (`00001101-...`) | 115200 | 10 段 ±20 dB | 双向读写（`F1 10` 帧，支持 PK/LSQ/HSQ） | 🟡 |
| **Nothing** | Headphone (1) | **私有 UUID** (`aeac4a03-...`) | 115200 | 8 段 ±12 dB | 双向读写 + PreAmp；**仅槽位 5（Custom）可写，槽 0–3 只读** | 🟡 |
| **EarFun** | Tune Pro | 标准 SPP (`00001101-...`) | 115200 | 10 段 ±12 dB | **仅支持写入（Write-Only）**，固定 Q，UI 自动隐藏读回按钮 | 🟡 |
| **漫步者 Edifier** | W830NB | 标准 SPP (`00001101-...`) | 115200 | 4 段 ±6 dB | **仅支持写入（Write-Only）**，频点吸附至 21 点验证表 | 🟡 |

---

## 十五、Windows 通用音频层

凡是 Windows 能识别为标准播放端点的设备（无需任何专用 HID 协议），均可在 AudioFlow 中直接管理：

- **覆盖范围**：任意免驱 USB 小尾巴、无硬件 EQ 的入门解码线（如苹果官方 Type-C 转 3.5mm、CX31993 通用小尾巴）、板载声卡、独立外置声卡、蓝牙耳机、显示器音频等。
- **支持功能**：
  - 切换 PCM 采样率与位深（按设备硬件能力动态枚举，最高支持 `32-bit / 384 kHz`）
  - 系统音量与静音实时双向同步
  - 一键设为系统当前输出设备
  - **系统级 10 段软 EQ（Equalizer APO 引擎）**：无硬件 EQ 芯片的设备可在设备页一键下载/安装开源 Equalizer APO（自动非破坏式挂载 `Include: audioflow.txt` 并按设备 GUID 隔离），解锁同款 10 段交互式 PEQ 曲线、AutoEQ 导入导出与场景预设（仅 Windows 共享模式生效，WASAPI 独占 / ASIO 会绕过）
  - 场景预设（保存与一键恢复采样率/位深及软 EQ 曲线）

---

## 十六、暂不支持硬件控制的常见型号

以下型号因硬件架构或私有非 HID 协议限制，目前插入后仅作为 **Windows 通用音频设备** 使用（可调采样率/音量/切换输出，并可一键启用 Equalizer APO 系统软 EQ）：

| 型号 | 原因说明 |
|---|---|
| **山灵 Shanling A 代小尾巴**（UA1 / UA1 Pro / UA3 / UA4 / UA5 / UaMini / XB） | 控制通道走非标准 `controlTransfer(0x43, 0xA0)` 且无硬件 PEQ；可使用 AudioFlow 内置系统软 EQ 调 10 段 PEQ |
| **山灵 UA6 / UA7 / UA1 II / EH1 / EH2 / ONIX XI2** | 机身无硬件参数均衡（仅增益/滤波/平衡） |
| **原道 NICEHCK NK1 / NK1 Max / NK1 Ultra** | 采用 `CX31993`（+ 模拟运放）纯硬件方案，无内置 DSP/EQ 与硬件控制接口 |
| **天使吉米 LUNA / LUNA AT「银之剑」** | 使用 ComTrue USB EP0 Vendor 控制传输而非标准 HID，且机身无硬件 PEQ（注：**LUNA II** 已切换至 WalkPlay HID，已支持） |
| **水月雨 Dawn Pro（一代）/ MoonRiver 2 Ti / Dawn 3.5** | ComTrue 非 HID 方案，无硬件 PEQ（注：**DAWN PRO 2 / MOONRIVER 3** 已切换至 HID，已支持） |
| **Creative Sound Blaster X5 / G6 / AE 系列** | 仅 10 段固定频点图形 EQ，不支持自由设置频点与 Q 值 |
| **苹果官方 Type-C 转 3.5mm 等纯转接线** | 无硬件 DSP/寄存器控制接口 |

---

## 十七、反馈实测结果与申请新设备适配

1. 打开 AudioFlow，进入 **设置 → 诊断与驱动**；
2. 点击 **复制诊断报告**（包含已连接设备的 `VID:PID`、固件版本、驱动命中状态与音频格式）；
3. 前往 [GitHub Issues](https://github.com/wyr12353/AudioFlow/issues) 提交设备型号与诊断报告，或反馈当前已适配型号的实机读写表现（如是否正常读写 PEQ / 增益 / 滤波 / 指示灯等）。
