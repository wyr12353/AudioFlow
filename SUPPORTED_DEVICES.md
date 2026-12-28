# AudioFlow 已支持设备型号清单 / Supported Devices

本文档列出 **AudioFlow** 当前内置原生驱动支持的所有解码耳放 / 小尾巴 / DSP 耳机型号、匹配协议与支持能力，完全依据 [`crates/audioflow-core/src/drivers/`](./crates/audioflow-core/src/drivers/) 当前代码整理。

`device-db` 当前收录 **195** 个具名型号（32 个品牌）。对外所说的 **300+** 还包含 WalkPlay 等协议族按 VID / 产品名匹配、未逐条写入设备库的 OEM 与兼容机型。

> **状态标识说明**
> - ✅ **已实机验证**：已在真实硬件上完成全链路读写与稳定性测试。
> - 🟡 **协议适配**：按对应协议规范（USB HID / USB-MIDI / USB 串口 / 经典蓝牙 SPP / BLE GATT / 内置 WHQL `libusb0` EP0）实现并通过协议编解码/路由单元测试，欢迎持有设备的用户反馈实测结果。
> - 🔵 **Windows 通用音频层**：任意 Windows 音频设备均可使用（仅系统层控制：采样率/位深、音量/静音实时同步、默认输出切换），不支持硬件 PEQ 或芯片寄存器。

---

## 目录

- [一、WalkPlay / TTGK 协议家族](#一walkplay--ttgk-协议家族)
- [二、飞傲 FiiO / 翡声 JadeAudio / 雪漫天 Snowsky](#二飞傲-fiio--翡声-jadeaudio--雪漫天-snowsky)
- [三、水月雨 Moondrop（三协议）](#三水月雨-moondrop三协议)
- [四、KT Micro（KT02H20 方案）](#四kt-microkt02h20-方案)
- [五、拓品 Topping](#五拓品-topping)
- [六、弗西 Fosi Audio](#六弗西-fosi-audio)
- [七、双木三林 SMSL（32 段 WebHID PEQ）](#七双木三林-smsl32-段-webhid-peq)
- [八、山灵 Shanling / ONIX / YBA（全系 5 类协议 Beta 适配）](#八山灵-shanling--onix--yba全系-5-类协议-beta-适配)
- [九、艾巴索 iBasso（Family A PEQ + Family B/C 硬件控制）](#九艾巴索-ibassofamily-a-peq--family-bc-硬件控制)
- [十、RME ADI-2 系列（USB-MIDI SysEx）](#十rme-adi-2-系列usb-midi-sysex)
- [十一、Audeze / AKG（Airoha RACE USB HID）](#十一audeze--akgairoha-race-usb-hid)
- [十二、海贝 HiBy FC 系列（USB HID）](#十二海贝-hiby-fc-系列usb-hid)
- [十三、Qudelix 5K / 5K+ / T71（USB HID）](#十三qudelix-5k--5k--t71usb-hid)
- [十四、USB 串口设备（JDS Labs Element IV / FiiO USB DSP）](#十四usb-串口设备jds-labs-element-iv--fiio-usb-dsp)
- [十五、经典蓝牙 SPP 耳机（8 协议驱动 / 13+ 款）](#十五经典蓝牙-spp-耳机8-协议驱动--13-款)
- [十六、miniDSP（2x4 HD / DDRC-24 / Flex，USB HID）](#十六minidsp2x4-hd--ddrc-24--flexusb-hid)
- [十七、蓝牙低功耗 BLE GATT（Windows 原生 WinRT）](#十七蓝牙低功耗-ble-gattwindows-原生-winrt)
- [十八、Windows 通用音频层](#十八windows-通用音频层)
- [十九、天使吉米 ComTrue 系列（内置 WHQL libusb0 / EP0 通道）](#十九天使吉米-comtrue-系列内置-whql-libusb0--ep0-通道)
- [二十、暂不支持硬件控制的常见型号](#二十暂不支持硬件控制的常见型号)
- [二十一、反馈实测结果与申请新设备适配](#二十一反馈实测结果与申请新设备适配)

---

## 一、WalkPlay / TTGK 协议家族

- **驱动模块**：`walkplay`（Report ID `0x4B`）
- **匹配规则**：命中以下 19 个官方 VID 之一（或 `0x2972:0x0104`，或厂商字段包含 `TTGK`）且设备同时暴露 Input / Output HID Report ID `0x4B`：
  `0x0104`, `0x011B`, `0x011D`, `0x0661`, `0x0663`, `0x0666`, `0x0762`, `0x0909`, `0x0D8C`, `0x2FC6`, `0x3302`, `0x34BE`, `0x35D8`, `0x36A7`, `0x373B`, `0x60C1`, `0x60E1`, `0xB445`, `0xB44D`
- **通用能力**：PEQ（RAM 实时预览 + Flash 持久化）、全局前级、EQ 开关、DAC 数字滤波、功放工作模式（Class AB / Class H）、左右声道平衡、麦克风增益、LED 指示灯开关、设备硬件音量（0–60）与麦克风降噪（ENC）开关；其中 **Scheme 16 / Scheme 18** 额外支持高低推力增益切换，**TANCHJIM SPACE 系列与 iBasso Family A** 额外支持 DRE 开关（实际各项寄存器以硬件固件支持为准）。

### Scheme 方案能力对照

> 下表「支持滤波器类型」为 AudioFlow **写入/UI 开放**的类型集合（`filter_types_for_scheme`）；硬件固件中若存有上表之外的滤波类型，回读时会如实显示原类型，不会在读取阶段改写为 `PK`。

| Scheme | PEQ 段数 | 增益范围 | 支持滤波器类型（写入） | 高低推力增益 |
|---|:---:|:---:|---|:---:|
| **Scheme 16** | 10 段 | ±10 dB | `PK / LSQ / HSQ`（仅 `3302:43E6` TP35 Pro 额外开放 `LP / HP`） | 支持 |
| **Scheme 18** | 10 段 | ±10 dB | `PK / LSQ / HSQ` | 支持 |
| **Scheme 13** | 10 段 | ±10 dB | `PK / LSQ / HSQ` | — |
| **Scheme 20** | 10 段 | ±10 dB | `PK` | — |
| **Scheme 15** | 8 段 | ±10 dB | `PK / LSQ / HSQ` | — |
| **Scheme 11** | 8 段 | ±10 dB | `PK / LSQ / LP / HP` | — |
| **Scheme 10 / 21** | 8 段 | ±10 dB | `PK` | — |
| **Scheme 19** | 6 段 | ±10 dB | `PK / LSQ / HSQ` | — |
| **Scheme 17** | 5 段 | ±10 dB | `PK / LSQ / HSQ` | — |
| **未列明 PID 兜底** | 8 段 | ±10 dB | `PK / LSQ / HSQ / LP / HP` | — |

### 已知匹配的消费级 HiFi 型号（按品牌整理）

| 品牌 | 型号 | VID : PID | 匹配方案 | 验证状态 |
|---|---|---|---|:---:|
| **EPZ** | **TP35 Pro** | `3302:43E6` | Scheme 16（10B） | ✅ 已实机验证 |
| **EPZ** | TP16 / TP55 / TP65 | `3302:4316` / `4383` / `4325` | Scheme 16（10B） | 🟡 |
| **EPZ** | TP13 / G10 / G20 / G20 Pro / G30 / T10 | `3302:13D4` / `1233` / `12CE` / `C217` / `128F` / `1281` | Scheme 11（8B） | 🟡 |
| **天使吉米 Tanchjim** | SPACE PRO AT / SPACE PRO / SPACE II | `3302:4307` / `4367` / `4381` | Scheme 16（10B + DRE + Class AB/H，Space2Command 反向逻辑） | 🟡 |
| **天使吉米 Tanchjim** | LUNA II | `3302:434A` | Scheme 16（10B + Class AB/H；TANCHJIM TTGK 保存语义，无 DRE 开关） | 🟡 |
| **天使吉米 Tanchjim** | STARGATE II | `3302:43D4` / `F3D4` | Scheme 15（8B） | 🟡 |
| **天使吉米 Tanchjim** | OLA II DSP / PINTO / BUNNY FOR GAMING / BUNNY DSP+ / RITA DSP / RITA AT DSP / DSP M | `3302:C20C` / `C222` / `C226` / `C23C` / `C22A` / `C235` / `129D` | Scheme 11（8B，含 DSP M 专属保存帧） | 🟡 |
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

> **说明**：WalkPlay 协议当前共收录 369 个 TTGK 方案 PID（含公模/贴牌型号，分属 Scheme 10/11/13/15/16/17/18/19/20/21）；未在上表单独列出但同属 WalkPlay 生态（如 Hi-Max、JCally JM98 MAX、各类 `CS43131 / CS43198 / ES9039 HiFi DSP Audio` 尾巴）插入后均会自动识别。
>
> **TANCHJIM TTGK 补充说明**：PID 命中 `TANCHJIM_TTGK_PIDS` 或产品名含 `TANCHJIM` / `STARGATE` / `BUNNY FOR GAMING` 的机型不发送独立 EQ 开关命令，关闭 EQ 时直接写入全平直 PK 曲线；保存寄存器命令为 `4B 01 01 00 00`（`CMD_SAVE_REG`），其中 `3302:129D`（DSP M）使用专属保存帧 `4B 01 0A 04 00 00 FF FF`。

---

## 二、飞傲 FiiO / 翡声 JadeAudio / 雪漫天 Snowsky

- **驱动模块**：`fiio`（`VID 0x2972` / `0x0A12`，自动排除 `0x2972:0x0104` 交由 WalkPlay 处理；`VID 0x0A12` 仅在厂商/产品名明确含 `FiiO / Jade / Snowsky`（或 `BTR / BT11 / AIR LINK / UTWS / FW5 / FW3 / DM15`）且不含 `Qudelix` 时命中；Report ID `1 / 2 / 7`，内置 Dallas/Maxim CRC-8 校验；未列名型号按实际暴露的 Report ID 自动选择）
- **通用能力**：PEQ（`PK / LSQ / HSQ`，大部分型号另支持 `LP / HP`，不支持 `LP / HP` 的为 `BTR15 / ROO / KORA / JA11 / K17 / K17 R2R / K19 / LS-TC2 / FX25 / FP3 / Oak Nano`；`MAGE` 不支持 `HSQ`（仅 `PK / LSQ / LP / HP`）；普通机型 Q ≤ 8，`K17 / K17 R2R / K19` 为 Q `0.4–128`；增益范围多为 `-12..+12 dB`，标 `-24..+12 dB` 的型号见下表；仅 `BTR17 / K15 / K17 / K17 R2R / K19` 使用 `Save V2 (0x21)`，其余默认 `Save V1 (0x19)`）、全局前级（K17/K17 R2R/K19 除外）、EQ 开关、RAM 实时预览 + Flash 持久化保存、设备硬件音量（10/31 段机型 0–120 / 5 段机型 0–60，`0x02`）；**硬件控制寄存器（已按 `fiiocontrol.fiio.com` 核对）**：5 档 DAC 数字滤波（`0x04`）、声道平衡 ±12（`0x07`）、LED 指示灯开关（`0x06`）、固件版本读取（`0x0B`）。官方网页还有 `BP` / `AP` 类型与游戏槽位，AudioFlow 仅开放上述滤波类型。
  > 注：`fiiocontrol.fiio.com` 官方 WebHID 协议未开放增益、桌面模式与充电开关命令，当前仅开放官方 WebHID 已验证的硬件寄存器。

| 品牌 | 型号 | PEQ 段数 | 特殊适配说明 | 验证状态 |
|---|---|:---:|---|:---:|
| **飞傲 FiiO** | KA17 | 10 段 | Report ID 1，USER1=4 / USER2=8 / USER3=9 / BYPASS=10，内置 RBJ Q 值补偿，Save V1（`0x19`） | 🟡 |
| **飞傲 FiiO** | QX13 | 10 段 | Report ID 7，Save V1（`0x19`），槽位 160–169 / 禁用 240，`-24..+12 dB`，内置 RBJ 峰化 Q 与架式频率补偿 | 🟡 |
| **飞傲 FiiO** | KA15 | 10 段 | Report ID 7，USER1–3 = 160–162 / 禁用 10，Save V1（`0x19`） | 🟡 |
| **飞傲 FiiO** | BTR13 / BTR15 | 10 段 | Report ID 7（USB 模式，Slot 7–9 / 禁用 11；BTR15 不支持 LP/HP） | 🟡 |
| **飞傲 FiiO** | BTR17 / BTR19 / BTR25 | 10 段 | Report ID 7，`-24..+12 dB`，槽位 160–169；**仅 BTR17 用 Save V2（`0x21`）**，BTR19 / BTR25 用 Save V1（`0x19`） | 🟡 |
| **飞傲 FiiO** | K19 / K17 / K17 R2R | 31 段 | Report ID 7，Save V2（`0x21`），用户槽 7–16（`writable_slot` 7）/ 禁用 17，Q 0.4–128，`-24..+12 dB`（无全局前级、仅 `PK / LSQ / HSQ`） | 🟡 |
| **飞傲 FiiO** | K15 | 10 段 | Report ID 7，Save V1（`0x19`），槽位 160–169 / 禁用 255，`-24..+12 dB` | 🟡 |
| **飞傲 FiiO** | BT11 / Air Link | 10 段 | Report ID 7（Slot 7 / 禁用 11） | 🟡 |
| **飞傲 FiiO** | LS-TC2（`FIIO DSP Audio`） | 5 段 | Report ID 7 | 🟡 |
| **飞傲 FiiO** | DM15 / DM15 R2R | 10 段 | 官方驱动 PID `2972:0153/0154/0163/0164`（Report ID 7，`USER1–10 = 160–169` / 禁用 240；亦兼容串口 `1A86:55D3`） | 🟡 |
| **飞傲 FiiO** | K13 / K13 R2R / BR15 R2R / QX11 / AIR AMP / FP3 / FG3 / FX17 / FX25 / JD1 GAMING / KG13 / JK13 / TS13 / GAME ENGINE (MINI) 等 | 10 段 | 按 `VID 0x2972 / 0x0A12` 自动探测 Report ID；FP3 不支持 LP/HP，FG3 / FX25 / JD1 GAMING / KG13 与 Retro Nano、Trustblu 同为 `-12..+12 dB`、Save V1 | 🟡 |
| **翡声 JadeAudio** | JA11 | 5 段 | Report ID 2（Slot 3 / 禁用 4，不支持 LP/HP） | 🟡 |
| **翡声 JadeAudio** | JIEZI / ROO / Trustblu | 5 / 5 / 10 段 | JIEZI：Report ID 2（5 段，支持 LP/HP，槽位 160–162）；ROO：Report ID 7（5 段，不支持 LP/HP，槽位 160–169）；Trustblu：Report ID 7（10 段，`-12..+12 dB`，槽位 160–169）；禁用均 240 | 🟡 |
| **雪漫天 Snowsky** | TINY A / TINY B / KORA | 5 段 | Report ID 7（TINY 支持 LP/HP、槽位 160–162；KORA 不支持 LP/HP、槽位 160–169；禁用均 240） | 🟡 |
| **雪漫天 Snowsky** | Melody / MAGE / Retro Nano / Oak Nano | 10 段 | Melody 走通用 FiiO HID 自动接入；Oak Nano 不支持 LP/HP（通用分支 `-24..+12 dB`、单槽 160）；MAGE 使用 Save V1（`0x19`）`-24..+12 dB`、不支持 HSQ、槽位 160–162；Retro Nano 为 `-12..+12 dB` / Save V1 / 禁用 11 | 🟡 |

---

## 三、水月雨 Moondrop（三协议）

- **驱动模块**：`moondrop`（支持 `VID 0x35D8` 官方 PID 精确表及产品名匹配，优先于 WalkPlay；`Old Fashioned` `35D8:0122` 自动交由 `ktmicro` 处理；Conexant 子协议仅按产品名 `FreeDSP` / `ECHO-B` 精确匹配，并要求暴露 Report ID `0x01` 或输出报告 ≥ 61 字节）

### 1. Moondrop HID `0x4B` Biquad 协议（8 段 PEQ + 硬件寄存器）

- **支持能力**：8 段 PEQ（RAM 实时预览 + Flash 保存）、高低推力增益、DAC 数字滤波、功放工作模式（Class AB / Class H）、左右声道平衡、LED 指示灯开关（无独立 EQ 开关）。

| 品牌 | 型号（USB 产品名 / VID:PID） | 滤波器类型 | 增益范围 | 前级处理 | 验证状态 |
|---|---|---|:---:|---|:---:|
| **水月雨 Moondrop** | FreeDSP Pro (`35D8:98D3`) / MOONRIVER 3 (`35D8:43DA`) | `PK / LSQ / HSQ` | ±12 dB | 固件内置前级 | 🟡 |
| **水月雨 Moondrop** | Rays (`35D8:011B`) / AG Rays (`35D8:011E`) | `PK` | ±12 dB | 固件内置前级 | 🟡 |
| **水月雨 Moondrop** | Marigold (`35D8:011C`) | `PK` | ±6 dB | 寄存器前级 | 🟡 |
| **水月雨 Moondrop** | Echo A / POSITION (`35D8:0123`) / E.S. combo (`35D8:98D5`) | `PK` | ±12 dB | 寄存器前级 | 🟡 |
| **水月雨 Moondrop** | **FreeDSP Mini** (`35D8:98D4`) | `PK / LSQ / HSQ` | ±12 dB | 寄存器前级 + 全局增益（`-30..+6 dB`） | ✅ 已实机验证 |
| **水月雨 Moondrop** | DAWN PRO2 (`35D8:011D`) / DHA15 (`35D8:0120`) | `PK / LSQ / HSQ` | ±12 dB | 寄存器前级 + 全局增益（`-30..+6 dB`） | 🟡 |
| **合作 / OEM 型号** | ddHiFi BLUE ROSE (`35D8:0131`) | `PK / LSQ / HSQ` | `-15..+12 dB` | 寄存器前级 | 🟡 |
| **合作 / OEM 型号** | Deco Audio System (`35D8:012B`) / INN Deco75-DH Audio (`35D8:012A`) / ddHiFi DSP IEM - Memory | `PK / LSQ / HSQ` | ±12 dB | 寄存器前级 | 🟡 |

### 2. Moondrop HID `0x4B` 明文 PEQ 协议（`Plain4b`，8 / 10 / 32 段）

- **支持能力**：双向读写明文 PEQ（`PK / LSQ / HSQ / LP / HP`，±12 dB）、Pre-Gain、Flash 保存（Echo-BP 写入后发送 `0x60` 提交）；不支持 DAC 滤波 / 增益模式 / 声道平衡 / LED 等硬件寄存器，也无独立 EQ 开关（Echo-BP 的 Pre-Gain 范围为 `-80..0 dB`）。

| 品牌 | 型号（VID:PID） | PEQ 段数 | 特殊说明 | 验证状态 |
|---|---|:---:|---|:---:|
| **水月雨 Moondrop** | MM3A (`35D8:012E`) | 8 段 | `Im` 明文帧 | 🟡 |
| **水月雨 Moondrop** | Gaming Maestro (`35D8:012D`) / GM01 Pro (`35D8:0133`) | 10 段 | `Mm` 明文帧 | 🟡 |
| **水月雨 Moondrop** | Echo-BP (`35D8:0F05`) | 32 段 | `payload_offset = 20`，`EQ_COMMIT = 0x60`，Pre-Gain `-80..0 dB` | 🟡 |

### 3. Conexant Freeman DSP 协议（Report ID `0x01`）

- **支持能力**：9 段固定频点 PEQ（`PK / LSQ / HSQ`，±12 dB，写入时同步计算并下发 `44.1 / 48 / 96 / 192 kHz` 四组采样率系数）、EQ 开关（随保存写入）。**该协议为只写模式（`write_only`）**：无法从设备回读当前曲线，读取时返回平直 9 段基线，点击保存会直接覆盖设备内 EQ（保存前 UI 会二次确认）。

| 品牌 | 型号（USB 产品名） | PEQ 段数 | 验证状态 |
|---|---|:---:|:---:|
| **水月雨 Moondrop** | FreeDSP | 9 段 | 🟡 |
| **水月雨 Moondrop** | ECHO-B | 9 段 | 🟡 |

---

## 四、KT Micro（KT02H20 方案）

- **驱动模块**：`ktmicro`（`VID 0x31B2` 且暴露 Input / Output Report ID `0x4B`；另接管 `35D8:0122` 或产品名含 `OLD FASHIONED` 的 Moondrop Old Fashioned）
- **通用能力**：5 段 PEQ（`PK / LSQ / HSQ`，±12 dB；Old Fashioned 为 `-12..+3 dB`，JCally JM12 仅 `PK`）、EQ 开关；仅 BUNNY DSP / FISSION DSP 支持硬件前级寄存器 `0x66`（其余机型隐藏全局前级以保护音量）；由于芯片直接烧写 EEPROM，已禁用拖拽实时预览，改为点击「保存到设备」时写入以保护闪存。

| 品牌 | 型号 | 特殊适配说明 | 验证状态 |
|---|---|---|:---:|
| **水月雨 Moondrop** | Chu II DSP（`Chu2 DSP`）/ CDSP | `PK / LSQ / HSQ`，安全跳过 `0x66` 前级寄存器 | 🟡 |
| **水月雨 Moondrop** | Old Fashioned (`35D8:0122`) | `PK / LSQ / HSQ`，增益范围 `-12..+3 dB`（KT Micro `sd` 协议） | 🟡 |
| **天使吉米 Tanchjim** | ONE DSP / ZERO DSP / TANYA DSP | `PK / LSQ / HSQ`，内置 2× 频点时钟补偿（`VID 31B2:0111 / 1113`） | 🟡 |
| **天使吉米 Tanchjim** | ZERO ULTIMA / FOLA / EA FORCE / NORA / ORIGIN AT / DSP S | `PK / LSQ / HSQ`（标准 1× 频点，含 `0113 / 1113 / 1121 / 1123 / 1124`） | 🟡 |
| **天使吉米 Tanchjim** | BUNNY DSP / FISSION DSP（含 Rational HiFi 版） | `PK / LSQ / HSQ`，支持硬件前级寄存器 `0x66`（`1112 / 1119 / 0101`） | 🟡 |
| **Kiwi Ears** | Allegro Mini / Allegro PRO | `PK / LSQ / HSQ`，保护机制防音量锁死 | 🟡 |
| **Kiwi Ears** | Chorus（`PID 0x1132 / 0x3006`） | 专属寄存器映射（跳过 `0x3E` 幽灵寄存器） | 🟡 |
| **Kiwi Ears** | S-Link（`PID 0x3016`） | 专属非顺序寄存器映射 | 🟡 |
| **JCally** | JM12（`KT02H20 HIFI Audio`） | `PK` 滤波，内置 2× 频点时钟补偿 | 🟡 |
| **其他 KT02H20 设备** | 其他 `VID 0x31B2` 且带 Report ID `0x4B` 的小尾巴 | 5 段通用 KT02H20 映射自动接入 | 🟡 |

---

## 五、拓品 Topping

- **驱动模块**：`topping`（`VID 0x152A`，要求 HID 输入/输出报告长度均 ≥ 16 字节，Report ID `0x00`；自动排除产品名含 FOSI / STEPSENSE / DS3 / ZH3 / ZH1 / SMSL / SU-3 / D150 / JDS / ELEMENT、PID `0x88FA`（JDS Labs Element IV），以及无硬件 PEQ 的老型号 `E70 VELVET / E70 / E30 II / D10 / D30 / DX3 Pro+ / D70 Pro / D90SE / D90LE / L50 / E50（一代）`；型号匹配器另排除 `SU3` 以防误伤共享方案；未列名但 PID 为 `0x8750` 的其他 Topping 设备会以通用 `Topping HID`（11 段）接入）
- **通用能力**：双声道同步 PEQ（`PK / LSQ / HSQ / LP / HP`，±12 dB，Q ≤ 20 / D900 为 Q ≤ 15；点击保存时全量推送并自动触发实时预览）、全局前级、EQ 开关、3 个 Profile 预设槽位（D900 支持 10 个 Profile 预设槽位；E50 II 不支持切槽、仅当前活动 profile 可写）。

| 品牌 | 型号 | PEQ 段数 | 额外硬件控制 | 验证状态 |
|---|---|:---:|---|:---:|
| **拓品 Topping** | DX1 II（含 `PID 0x8750`） | 11 段 | 高低增益、DAC 数字滤波（`0x7300`，8 档 F1–F8）、左右声道平衡、输出通道（HP / Line / Balanced）、输入源（USB / Optical）、Line Out 模式（Preamp / Pure DAC）、屏幕亮度、自动待机、硬件静音 | 🟡 |
| **拓品 Topping** | DX5 II | 11 段 | — | 🟡 |
| **拓品 Topping** | E50 II | 10 段 | — | 🟡 |
| **拓品 Topping** | D50 III | 10 段 | — | 🟡 |
| **拓品 Topping** | D90 III / D90 III Discrete | 10 段 | — | 🟡 |
| **拓品 Topping** | Centaurus（半人马座 R2R） | 10 段 | — | 🟡 |
| **拓品 Topping** | DX9 Discrete | 10 段 | — | 🟡 |
| **拓品 Topping** | D900（`152A:8750` 或 `0x152A` 下产品名含 `D900`） | 10 段 | 10 个 Profile 预设槽位（`0x710C` 状态快照、`0x7132` PEQ 开关、`0x7134` 心跳、第 11 保留段自动补齐）、输出模式（DAC / Preamp / All）、输出电平（4V / 5V）、输出相位、硬件静音 | 🟡 |

---

## 六、弗西 Fosi Audio

- **驱动模块**：`fosi`（`VID 0x152A / 0x152B`，Report ID `0x01` / 63 字节 `0x77` 协议族；按型号与 PID 精确路由 `DS3` / `ZH3` / `ZH1` / `C1` / `C3`，自动排除 `0x80D5` UAC1、`0x8750` Topping、`0x88FA` JDS、SMSL 以及尚未适配的 `Q8 / DA30 / K9 / MD3`）

| 品牌 | 型号 | VID : PID | PEQ 段数 | 支持能力 | 验证状态 |
|---|---|---|:---:|---|:---:|
| **弗西 Fosi Audio** | DS3 | `152A:8751` / `889B` / `88DB` | 8 / 32 段 | 浮点 PEQ（`PK / LSQ / HSQ`，±12 dB，Q ≤ 10，RBJ Q 补偿 + 架式频率预畸变；`0xA6` 固件版本查询 + `0x91` 模式计数，v1.4.15+ 自定义模式自动解锁 32 段）、自定义槽位（默认 Custom 1–5 = 槽 7–11；固件支持 `0x91` 动态模式计数时按 `(total, predefined)` 动态生成合法槽位列表）、EQ 开关（含 `0x9D` 状态校验）、Flash 保存 | 🟡 |
| **弗西 Fosi Audio** | ZH3 | `152A:889B`（产品名 `ZH3`） | 8 段 | 浮点 PEQ（`PK / LSQ / HSQ`，±12 dB，Q ≤ 10，Output Report 发包 + Feature Report 回读）、`0x8A`/`0x8B` 模式切换、Custom 1–4 槽位（6–9）、EQ 开关、Flash 保存 | 🟡 |
| **弗西 Fosi Audio** | ZH1 | `152A:8988` / `8989` | 8 段 | 浮点 PEQ（`PK / LSQ / HSQ`，±12 dB，Q ≤ 10，`0x77` 参数读写 + `55 AA 00 EE 39 10` 透传帧读写 `PEQ_MODE`）、Custom 1–4 槽位（6–9）、EQ 开关、Flash 保存 | 🟡 |
| **弗西 Fosi Audio** | C1（StepSense C1） | `152A/152B:26C1` / `27C1` | 10 段 | FPS PEQ（`0xB5..0xBA` + `0xC6/0xC7`，`PK / LSQ / HSQ / LP / HP`，±12 dB，Q ≤ 10，前级 `-30..0 dB`，写入即生效）、Custom 1–10 槽位（0–9）、无损保留 StepSense FPS / DRC 开关状态 | 🟡 |
| **弗西 Fosi Audio** | C3 | `152A/152B:889C / 20C1 / 21C1`、`152A:8D77 / 8977`、`152B:26C3 / 27C3` | 10 段 | FPS PEQ（`0xB5..0xBA` + `0xC6/0xC7`，`PK / LSQ / HSQ / LP / HP`，±12 dB，Q ≤ 10，全局前级 `±12 dB`，写入即生效）、Custom 1–10 槽位（0–9）、无损保留 StepSense FPS / DRC 开关状态 | 🟡 |

> 注：C1 / C3 的 FPS 段参数（`0xB9`）与前级（`0xC6`）按官方 `cc.fosiaudio.com` FPS 控制器（`_t` / `pt`）为直写即时生效（官方写完即 `0xBA` / `0xC7` 回读校验，无独立 FPS Flash 保存命令；切模式 `0xB7` 经 `0xB8` 回读确认、模块开关 `0xB5` 经 `0xB6` 验证后才返回成功）。C1（固件 ≥ 1.3.0）/ C3（固件 ≥ 1.6.0）硬件最多支持 20 个 FPS 自定义槽，AudioFlow 当前开放前 10 个（`0..9`）。
>
> 注：Fosi Audio **Q8 / DA30 / K9** 已显式隔离以防误落入 DS3；**DS1**（ComTrue `2FC6:F823`）与 **DS2**（Savitech `262A:0001`）无硬件 PEQ，归入第二十章「Windows 通用音频 + AudioFlow DSP 软 EQ」。

---

## 七、双木三林 SMSL（32 段 WebHID PEQ）

- **驱动模块**：`smsl`（依据官方 `smsl-audio.com/peq/` SYS // 02 协议实现：`VID 0x20B1` PID `0x0016 / 0x0017 / 0x0018`，或共享 `152A:889B` 且品牌/产品名含 `SMSL / SU-3 / D150`，严格不抢占 Fosi 设备；Report ID `0x01`，`0x77` 63 字节帧，Output Report 发送 + Input Report 接收并兼容 Feature Report 回退）
- **通用能力**：最高 **32 段**参数均衡（`0xB4` / `0xB3` 动态读写 `8 / 16 / 24 / 32` 段档位，`PK / LSQ / HSQ / LP / HP`，增益 `-24..+12 dB`，Q `0.1..12`，带宽字段写入 `freq / q`；禁用段写 `type=0` 并保留频段自身 gain/freq/Q）、`0x91` 动态用户槽位（按 `0x91` `(total, preset)` 动态生成，默认 Custom 1–4 = 6–9）、EQ 开关（`0x9D`/`0x9E`）、Flash 保存（`0x92`）、固件版本查询（`0xA6`）。回读固定按 32 段网格暴露（补齐段为禁用默认），启用更高段保存时会先请求 `0xB3` 切档并校验 `0xB3` 响应（状态 0 且段数一致，最长 1.2s），保存 `0x92`（最长等待 8s 且状态字节为 0）与开关 `0x9D`（最长 1s 且状态 0、使能一致）均经 ACK 校验。官方网页切档会重算并回写全部用户模式，AudioFlow 切档时仅写入当前目标自定义槽，不在 AudioFlow 内重算回写其它用户槽（避免批量刷写 Flash）。官方协议另有 `BP(5)` / `AP(1)` 滤波码，AudioFlow 仅开放上述 5 类。

| 品牌 | 型号 | VID : PID | PEQ 段数 | 验证状态 |
|---|---|---|:---:|:---:|
| **双木三林 SMSL** | SU-3 | `20B1:0016`–`0018` / `152A:889B` | 32 段（支持 8/16/24/32 动态段数） | 🟡 |
| **双木三林 SMSL** | D150 | `20B1:0016`–`0018` / `152A:889B` | 32 段（支持 8/16/24/32 动态段数） | 🟡 |

> 注：SMSL **R100 / PL500**（`dsptuner.com` 10 段 R-2R 平台）使用混淆 JS + WASM 封装协议，**D400 MK2** 未出现在 SMSL 官方 Web PEQ 列表，暂以 Windows 通用音频 + AudioFlow DSP 软 EQ 支持。

---

## 八、山灵 Shanling / ONIX / YBA（全系 5 类协议 Beta 适配）

所有山灵协议字节均通过 `EddictPlayer.apk` v2.3.8 静态逆向核实，当前均标记为 **Beta（待真机验证）**。共用 `20B1:301F` 的型号均按 USB 产品名严格隔离，避免误命中。

1. **C 代 USB HID（`shanling`，零驱动）**：`EH50` / `YBA P1`（`20B1:301F` 产品名门控，及 `2E3C:5745` / `2E3C:5746`）— 31 段 PEQ（±12 dB，Q≤10）+ 三档增益 / 滤波（EH50 4 档、YBA P1 2 档）/ 平衡 / LED / 设备硬件音量（0–100）；修改即时生效并持久化（无独立保存按钮）。
2. **Legacy41 USB HID（`shanling_legacy41`，零驱动）**：41 字节 Report ID `0x01` 硬件控制 — 增益、5 档滤波、声道平衡（±12）、设备硬件音量（0–100）、双/单 DAC（UA6 / UA6 II）或电子管/晶体管模式 + DRE（UA7 / ONIX Beta XI2）；UA1 II 无工作模式 / DRE 控制。修改即时生效并持久化。
3. **B 代 `C7 A3` USB HID（`shanling_bgen`，Beta）**：`EH3 / H0 / H2 / H5 / H7 / ONIX XP1 / ONIX XP10`（`20B1:301F` 产品名匹配，Report ID `0` 8 字节）— 增益（H2 为高低两档，其余为三档）、5 档滤波、声道平衡（±12）、设备硬件音量（0–100）。修改即时生效并持久化。
4. **经典蓝牙 GAIA v2（`shanling_gaia`，零驱动 RFCOMM/SPP）**：支持 GAIA UUID `00001107-d102-11e1-9b23-00025b00a5a5` 与标准 SPP — **5/10 段硬件 GEQ（仅 `PK`，±12 dB，Q≤2）+ 硬件增益 / 滤波 / 平衡 / 双单 DAC / EQ 开关**；UP4 / UP6 为三档增益，UP5 为两档，UP5 / UP6 支持平衡（分别 ±10 / ±6）与单双 DAC 切换。修改即时生效并持久化。
5. **A 代 ComTrue EP0（`shanling_agen`，内置 WHQL `libusb0` 一键驱动）**：复用 `tanchjim_luna` 的 `libusb0` Win32 `DeviceIoControl` 通道（`0x43/0xA0` + `0xC3/0xA1`, `wIndex=0x09A0`）。插入后可在 AudioFlow 控制台或设置内一键安装/卸载内置的微软 WHQL 签名 `libusb-win32` 过滤驱动（仅精确挂载到允许名单内的目标播放端点），未安装时自动降级为 Windows 通用音频并可启用 AudioFlow DSP 系统软 EQ。匹配型号：UA1 / UA1 Pro / UA1s / UA1 Plus / UA2 / UA2 Plus / UA3 / UA4 / ONIX Alpha XI1 / UA5 / EarFun UA100；UA1 / UA1 Pro 为只写模式，UA1 / UA1 Pro / UA2 平衡范围 ±20（其余 ±12），三者不提供硬件音量（其余机型支持 0–100）。

| 品牌 | 型号 | 通道 / 标识 | 硬件 EQ / 控制能力 | 验证状态 |
|---|---|---|---|---|
| **山灵 / YBA** | EH50 / YBA P1 / P1 系列 | HID `20B1:301F` (名控) / `2E3C:5745·5746` | 31 段 PEQ + 增益 / 滤波 / 平衡 / LED / 音量 | 🟡 Beta |
| **山灵 / ONIX** | UA6 / UA6 II / UA7 / ONIX Beta XI2 / UA1 II | HID 41B `20B1:303A·3039·3021·3033` / `26B6:60C1` | 硬件增益 / 滤波 / 平衡 / 音量 / DAC·电子管 / DRE（UA1 II 仅增益 · 滤波 · 平衡 · 音量） | 🟡 Beta |
| **山灵 / ONIX** | EH3 / H0 / H2 / H5 / H7 / ONIX XP1 / XP10 | HID C7A3 `20B1:301F` (名控) | 硬件增益 / 滤波 / 平衡 / 音量 | 🟡 Beta |
| **山灵 / ONIX** | UP2 / UP4 / UP4(22) | 蓝牙 GAIA SPP | 5 段硬件 GEQ + 滤波 / 增益(UP4) | 🟡 Beta |
| **山灵 / ONIX** | UP5 / UP6 / MW200 / BA1 / ONIX BT10 | 蓝牙 GAIA SPP | 10 段硬件 GEQ + 滤波 / 增益·平衡·双DAC(UP5/6) | 🟡 Beta |
| **山灵 / ONIX / EarFun** | UA1 / UA1 Pro / UA1s / UA1 Plus / UA2 / UA2 Plus / UA3 / UA4 / ONIX Alpha XI1 / UA5 / EarFun UA100 | 内置 `libusb0` EP0 | 硬件增益 / 滤波 / 平衡（UA1 / UA1 Pro / UA2 为 ±20，其余 ±12）/ 音量（UA1 / UA1 Pro / UA2 除外）；UA1 / UA1 Pro 只写 | 🟡 Beta |

> 注：`EH1` / `EH2` 在官方 EddictPlayer 中仅存在固件 OTA 通道而无音频参数命令；`UA Mini` 为原始 EEPROM/I2C 寄存器写通道，出于安全考量暂不开放写入；无硬件 PEQ 的型号均支持与 AudioFlow DSP 无缝融合（保留全部硬件控制并挂载 1–32 段双声道 PEQ 与音频增强）。

---

## 九、艾巴索 iBasso（Family A PEQ + Family B/C 硬件控制）

- **驱动模块**：
  - **Family A（10 段 PEQ）**：归入 `walkplay` 的 `IBASSO_SCHEME` 能力分支（`VID 0x0661`，PID `0x0881..0x0886` 及产品名 `D18 / D18 HiFi / D18 7.1`，Report ID `0x4B`，明文 `[3]=31` 10 段 PEQ + `[35]` 全局前级 + 槽位掩码提交 + Flash 保存）。
  - **Family B / C（纯硬件控制 + 混合软 EQ 融合）**：`ibasso`（Report ID `0x00`，`peqBands = 0`，要求输出报告 ≥ 8 字节；未安装 AudioFlow DSP 时仅展示硬件滤波 / 增益 / 平衡 / 工作模式 / 附加开关，启用 AudioFlow DSP 后自动以「硬件控制 + 软 DSP 融合」模式挂载 1–32 段双声道 PEQ 与音频增强）。
- **Family A 补充**：另提供 3 个自定义 PEQ 槽位（Custom 1–3）、设备硬件音量（0–100）、录音输入（Mic）开关；DC04 Ultra / Macchiato 配备 S/PDIF 同轴输出、DRE、Class AB/H 与 ±3 平衡；**D18** 配备独立 **DAC 增益（Low / High）+ 三档耳放增益（Low / Med / High）** 与 ±10 平衡（无 S/PDIF、DRE 与 Class AB/H 工作模式）。
- **Family B 补充**：Nunchaku / DC-Tonfa R2R / DC07 Pro / **DC07 Ultra** 声道平衡范围均为 ±10（中心偏移 `+10`）；Nunchaku 支持 HPF 开关与电子管 / AB 工作模式；DC07 Pro 支持 HPF 与 S/PDIF 输出开关；**DC07 Ultra** 在 DC07 Pro 基础上新增 **DAC x4 / x6 模式** 与 **三态 DRE（OFF / ON / Optimization）**（自动排除 UAC1 模式）；DC-Elite 无增益 / 平衡控制，提供 2 档滤波与 3 档 DSD 滤波（DSD Low / Mid / High）；Nunchaku / DC-Tonfa R2R / DC07 Pro / DC07 Ultra 提供设备硬件音量（0–100）。
- **Family C 补充**：三档增益（低 / 中 / 高）+ Normal / Boost 输出模式，仅 DC04 Pro 读取 FPGA 固件版本。

| 家族 | 型号 | VID : PID | 帧长 / Report ID | 支持能力 | 验证状态 |
|---|---|---|---|:---:|:---:|
| **Family A** | **D18（Crotalus）** | `0661:0885` / `0886`（或 `D18` 产品名） | 64B / `0x4B` | 10 段 PEQ + PreAmp + EQ 开关 + 5 档滤波 / **DAC 增益(2 档) + 耳放增益(3 档)** / 平衡(±10) / 音量 / 录音输入 | 🟡 |
| **Family A** | **DC04 Ultra** | `0661:0883` / `0884` | 64B / `0x4B` | 10 段 PEQ + PreAmp + EQ 开关 + 滤波 / 三档增益 / 平衡(±3) / DRE / Class AB·H | 🟡 |
| **Family A** | **Macchiato** | `0661:0881` / `0882` | 64B / `0x4B` | 10 段 PEQ + PreAmp + EQ 开关 + 滤波 / 三档增益 / 平衡(±3) / DRE / Class AB·H | 🟡 |
| **Family B** | **DC07 Ultra** | `2FC6:F124`（或 `DC07 Ultra` 产品名，排除 UAC1） | 8B / `0x00` | 5 档滤波 + HPF / 三档增益 / 平衡(±10) / 音量 / S/PDIF / **DAC x4·x6 模式** / **三态 DRE（OFF/ON/Opt）**（无 PEQ） | 🟡 |
| **Family B** | **Nunchaku** | `2FC6:F0B9` | 8B / `0x00` | 滤波（保留 hpFilter + HPF 开关）/ 高低增益 / 平衡(±10) / 音量 / **电子管·AB 模式**（无 PEQ） | 🟡 |
| **Family B** | **DC-Tonfa R2R** | `2FC6:6011` | 8B / `0x00` | 滤波 / 高低增益 / 平衡(±10) / 音量（无 PEQ） | 🟡 |
| **Family B** | **DC07 Pro** | `2FC6:F0B7` | 8B / `0x00` | 滤波（保留 hpFilter + HPF 开关）/ 三档增益 / 平衡(±10) / 音量 / S/PDIF 输出（无 PEQ） | 🟡 |
| **Family B** | **DC-Elite** | `2FC6:F0B5` | 8B / `0x00` | 2 档滤波（FastPC / SlowPC，保留 dsdFilter / 3 档 DSD 滤波）；无增益 / 平衡控制（无 PEQ） | 🟡 |
| **Family C** | **Macaron / DC04 Pro** | `262A:1A0B` / `187F` | 16B / `0x00` | 双芯片寄存器：滤波 / 三档增益 / **Normal·Boost 输出模式** + DC04 Pro 固件版本（无 PEQ） | 🟡 |

---

## 十、RME ADI-2 系列（USB-MIDI SysEx）

- **驱动模块**：`rme`（Win32 `winmm` 原生 USB-MIDI，免装 RME 私有驱动；按 MIDI 端口名含 `ADI-2` 匹配）
- **使用前提**：须在设备机身开启 **`SETUP → Options → Device Mode/DSD → MIDI Control = On`**。
- **能力与特性**：5 段参数均衡 + 2 段 Bass/Treble 搁架（共 7 段，±12 dB，步进 0.5 dB / Q 0.1，支持 Dual EQ 左右独立编解码与 EQ 总开关；分段滤波器与 Q/频率范围：Band 1 支持 `PK / LSQ / HP / LP`，Band 5 支持 `PK / HSQ / LP`，Band 2–4 固定 `PK`（Band 1–5 Q `0.5–9.9`、频点 `20–20,000 Hz`），Band 6–7 为固定 Bass(`LSQ`) / Treble(`HSQ`) 搁架（Q `0.5–1.5`，频点分别 `20–150 Hz` / `3–10 kHz`））、DA 滤波（6 档：SD Sharp / SD Slow / Sharp / Slow / NOS / SD LD）、输出通道（DAC：Phones / Line Out；Pro 系列：Phones 1/2、Line Out、Phones 3/4）、Crossfeed（Off / 1–5）、Loudness 动态等响度（开关 + 低频 / 高频补偿 + 低音量基准）、Auto Ref Level、Mono、Polarity、Dim（-20 dB）、AutoDark 自动息屏、Phones 低/高推力参考电平、声道平衡（±100）；**修改后即时生效并持久化**（无独立保存按钮）；各段对应固定物理槽位（Bass/Treble 槽位角色固定，不支持按频率排序；分段类型与范围限制同时作用于编辑器与跨型号 Profile 应用）。

| 品牌 | 型号 | SysEx Device ID | PEQ 段数 | 验证状态 |
|---|---|:---:|:---:|:---:|
| **RME** | ADI-2 DAC | `0x71` | 5+2 段 | 🟡 |
| **RME** | ADI-2 Pro | `0x72` | 5+2 段 | 🟡 |
| **RME** | ADI-2/4 Pro SE | `0x73` | 5+2 段 | 🟡 |

---

## 十一、Audeze / AKG（Airoha RACE USB HID）

- **驱动模块**：`airoha` / `airoha_hid`（USB HID 62 字节报告封装 Airoha RACE 帧：`OUT = 0x06 / IN = 0x07`，输出报告 ≥ 62B；Audeze 按 `VID 0x3329` 或产品名含 `Maxwell` 匹配，AKG 仅按 `0ECB:20D9` 精确匹配，不按名称匹配 `N9`）
- **支持能力**：10 段参数均衡（保守仅开放 `PK`，±12 dB，Q ≤ 10，原厂 `AirohaPeqLibrary.dll` 仅实现 Type 0 PK 与 XPF；同步写入 4 组采样率 `44.1 / 48 / 88.2 / 96 kHz` biquad 系数；EQ 索引 `0–104`，其中 `101–104` 为 4 个自定义槽 Custom 1–4）；写帧 `0x4F` 与保存帧 `0x50` 按 Audeze 抓包重建（具体语义与槽位字节仍待真机确认；无 EQ 开关与全局前级）。

| 品牌 | 型号 | VID : PID | PEQ 段数 | 验证状态 |
|---|---|---|:---:|:---:|
| **Audeze** | Maxwell（USB 接收器） | `3329:4B18` / `4B19` | 10 段 | 🟡 |
| **AKG** | N9 Hybrid（USB 接收器） | `0ECB:20D9` | 10 段 | 🟡 |

---

## 十二、海贝 HiBy FC 系列（USB HID）

- **驱动模块**：`hiby`（`VID 0x32BB` PID `[4, 5, 8, 10]` 或 `VID 0x22E1`（任意 PID），要求 `usagePage 0xFF32`、`usage 3`（描述符未给出时为 `0`）、Report ID `5`、61 字节帧 + XOR 校验；自动探测 V1/V2 协议与 `GET_FUNCTION_LIST` 能力位掩码）
- **支持能力**：10 段参数均衡（`PK / LSQ / HSQ`，±12 dB）、全局前级、EQ 开关、**电源模式（Normal / Power Save）**、**灯光/屏幕自动熄灭开关**、**MQA 解码开关**、**显示模式（Off / VU Meter / Spectrum）**、**散热风扇（Off / On / Auto，仅协议 V2）**；写入后固定等待 30 ms 并执行回读校验，修改即时生效（无独立保存按钮）。不触碰认证/固件升级通道。

| 品牌 | 型号 | VID : PID | PEQ 段数 | 验证状态 |
|---|---|---|:---:|:---:|
| **海贝 HiBy** | FC3 / FC4 / FC5 / FC6 | `32BB:0004` / `0005` / `0008` / `000A` | 10 段 | 🟡 |

---

## 十三、Qudelix 5K / 5K+ / T71（USB HID）

- **驱动模块**：`qudelix`（`usagePage 0xFF00` 且产品名或厂商名含 `Qudelix`，输出报告长度 ≥ 8；TX Report ID `8` 回退 `7`，RX Report ID `9` 回退 `1`；产品名含 `T71` 按 20 段处理，其余为 10 段；**强制使用 HID 描述符动态探测的报告长度**，绝不硬编码 64 字节以避免 5K 总线掉线）
- **支持能力**：10 段（5K / 5K+）或 20 段（T71）参数均衡（`PK / LSQ / HSQ / LP / HP`，±12 dB）、全局前级、EQ 开关、RAM 实时预览、V3 位流预设解析与保存。

| 品牌 | 型号 | PEQ 段数 | 验证状态 |
|---|---|:---:|:---:|
| **Qudelix** | 5K / 5K+（USB 模式） | 10 段 | 🟡 |
| **Qudelix** | T71（USB 模式） | 20 段 | 🟡 |

---

## 十四、USB 串口设备（JDS Labs Element IV / FiiO USB DSP）

- **驱动模块**：`jds_labs`、`fiio_serial`（基于 Windows `SetupAPI` 枚举 `USB\VID_xxxx&PID_xxxx` 虚拟串口）
- **安全约束**：通用串口芯片 `VID 0x1A86` **绝不单独匹配**，`fiio_serial` 严格要求 `PID == 0x55D3` 且厂商或产品名含 `FiiO / Jade / Snowsky / DM15`。

| 品牌 | 型号 | VID : PID | 波特率 | 协议与能力 | 验证状态 |
|---|---|---|:---:|---|:---:|
| **JDS Labs** | Element IV | `152A:88FA` | 19200 | NUL 结尾 JSON RPC，12 段（支持逐段自由切换 `PK / LSQ / HSQ` 并兼容旧固件 10 段布局，±30 dB，Q ≤ 50 / 架式二段 Q ≤ 3）+ PreAmp（`-30..+3 dB`）+ EQ 开关 + EQ 输出通道（Headphone / RCA），即时保存 | 🟡 |
| **飞傲 FiiO** | USB Audio DSP 串口小尾巴 / **DM15 R2R**（便携 R2R CD/USB DAC） | `1A86:55D3` + 名称双条件（亦兼容 HID `2972:0163/0164` · `0153/0154`） | 57600 | `AA 0A / BB 0B ... EE` 10 段 PEQ（±12 dB，`PK / LSQ / HSQ`，Q ≤ 10，USER1–10 = 160–169，BYPASS = 240）+ PreAmp + EQ 开关 + RAM 实时预览 + Flash 保存 | 🟡 |

---

## 十五、经典蓝牙 SPP 耳机（8 协议驱动 / 13+ 款）

- **驱动模块**：`tanchjim_rita`、`tanchjim_mino`、`tanchjim_echo`、`moondrop_edge`、`earfun_spp`、`edifier_spp`、`fiio_spp`、`nothing_spp`（本节 `spp_peq` 共 8 个驱动模块；加上第八章的山灵 `shanling_gaia`，注册表内经典蓝牙 SPP 驱动共 9 路）
- **动态端口发现**：Windows 蓝牙 SPP 分配的 COM 号在重配对后会变动；AudioFlow **绝不持久化 COM 号**，每次连接按 **`BTHENUM` 服务 UUID + 蓝牙设备名** 现查当前 `PortName`。

| 品牌 | 型号 | SPP Service UUID | 波特率 | 段数 / 范围 | 读写模式与限制 | 验证状态 |
|---|---|---|:---:|:---:|---|:---:|
| **天使吉米 Tanchjim** | RITA / RITA AT / RITA 初音未来版 | 标准 SPP (`00001101-...`) | 9600 | 12 段 ±15 dB | 双向读写（`FF A1/A2`）+ DAC 全局前级（`0F/2F`） | 🟡 |
| **天使吉米 Tanchjim** | SOVA | 标准 SPP (`00001101-...`) | 9600 | 9 段 ±15 dB | 双向读写（`FF A1/A2`）+ DAC 全局前级（`0F/2F`） | 🟡 |
| **天使吉米 Tanchjim** | REVO | 标准 SPP (`00001101-...`) | 9600 | 8 段 ±15 dB | 双向读写（`FF A1/A2`）+ DAC 全局前级（`0F/2F`） | 🟡 |
| **天使吉米 Tanchjim** | MINO / MINO i / MINO AT | 标准 SPP (`00001101-...`) | 9600 | 10 段 ±12 dB | 双向读写（`11 00 00` / `01 01 00`，+12 dB 偏移编码） | 🟡 |
| **天使吉米 Tanchjim** | ECHO | 标准 SPP / GAIA UUID | 115200 | 5 段 ±10 dB | 双向读写（GAIA v3 `0x001D`，Q 1–15，EQ 开关 `0x3F/0x00` + 固件版本） | 🟡 |
| **水月雨 Moondrop** | Edge ANC | 标准 SPP (`00001101-...`) | 115200 | 5 段 ±12 dB | 双向读写（偏移增益编码）+ EQ 开关 | 🟡 |
| **飞傲 FiiO** | EH11 / EH13 | 标准 SPP (`00001101-...`) | 115200 | 10 段 ±20 dB | 双向读写（`F1 10` 帧，支持 PK/LSQ/HSQ） | 🟡 |
| **Nothing** | Headphone (1) | **私有 UUID** (`aeac4a03-dff5-498f-843a-34487cf133eb`) 或名称含 `Nothing` + `Headphone` | 115200 | 8 段 ±12 dB | 双向读写（`PK / LSQ / HSQ`）+ PreAmp；**仅槽位 5（Custom）可写，槽 0–3 只读** | 🟡 |
| **EarFun** | Tune Pro | 标准 SPP (`00001101-...`) | 115200 | 10 段 ±12 dB | **仅支持写入（Write-Only）**，固定 Q，UI 自动隐藏读回按钮 | 🟡 |
| **漫步者 Edifier** | W830NB | 标准 SPP (`00001101-...`) | 115200 | 4 段 ±6 dB | **仅支持写入（Write-Only）**，频点吸附至 21 点验证表 | 🟡 |

> **通用说明**：除 FiiO EH11/EH13 与 Nothing Headphone (1) 支持 `PK / LSQ / HSQ` 外，其余 SPP 驱动仅支持 `PK` 滤波器；RITA / SOVA / REVO / MINO / Nothing 的 Q 上限为 20，ECHO 为 15，Edge 为 15.9，FiiO EH11·EH13 / EarFun 为 10，Edifier 为 5；非只写机型支持 RAM 实时预览并在修改后即时写入生效（无独立保存按钮）；EarFun / Edifier 为只写模式，读取时返回平直基线，保存前 UI 会二次确认。

---

## 十六、miniDSP（2x4 HD / DDRC-24 / Flex，USB HID）

- **驱动模块**：`minidsp`（`VID 0x2752`，Report ID `0x00`，64 字节累加和帧 `[len, payload..., sum_csum]`，按 `minidsp-rs` 开源协议实现）
- **匹配规则**：仅要求 `VID 0x2752` 且 HID 输入或输出报告长度 ≥ 64 字节；产品名含 `Flex` / `DDRC` / `2X4` 仅用于显示标签、输入源选项与初始 DSP 采样率（`DDRC` / `DIRAC` 初始按 48 kHz，其余 96 kHz），连接后按硬件 ID（`0x31`）与 EEPROM DSP 版本（`0xFFA1`）自动校正为 `96 kHz`（2x4 HD / Flex）或 `48 kHz`（DDRC-24 / Flex DL）；其他同 VID 且 64 字节报告达标的 miniDSP 设备会以通用 `miniDSP HID` 标签接入。
- **通用能力**：左右输入通道（`Input 1 & 2`）同步写入 10 段 IEEE-754 浮点 Biquad PEQ（`PK / LSQ / HSQ / LP / HP`，±12 dB，Q ≤ 20，按上述自动识别的 DSP 采样率计算系数）、输入前级增益、单段 Bypass（`0x19`）；另提供硬件总音量（-127.5..0 dB，步进 0.5 dB）、机身预设槽 1–4、输入源（Analog / TOSLINK / USB，Flex 另有 S/PDIF、Bluetooth）、硬件总静音、Dirac Live 校正开关（`Flex` / `DDRC` / `DIRAC` 机型）。修改后由 DSP 即时生效并持久保持在当前预设槽位。
- **只写限制**：PEQ 写入为只写模式（`write_only`），无法回读机身当前 PEQ 曲线（读取时显示为平直基线，保存前 UI 会二次确认），首次保存会覆盖设备内既有 EQ；预设槽位、音量、输入源、静音等状态可从机身回读。

| 品牌 | 型号 | VID : PID | DSP 采样率 | PEQ 段数 | 验证状态 |
|---|---|---|:---:|:---:|:---:|
| **miniDSP** | 2x4 HD / DDRC-24 | `2752:0011` / `0044` | 96 kHz（DDRC-24 / Dirac 为 48 kHz） | 10 段（双通道同步） | 🟡 |
| **miniDSP** | Flex / Flex Balanced / Flex Digital / Flex DL | `2752:*`（任意 PID，产品名含 `Flex`） | 96 kHz（Flex DL / Dirac 为 48 kHz） | 10 段（双通道同步） | 🟡 |

---

## 十七、蓝牙低功耗 BLE GATT（Windows 原生 WinRT）

- **传输层**：`ble_io`（基于 Windows 原生 `Windows.Devices.Bluetooth.GenericAttributeProfile` WinRT API，零第三方驱动；仅枚举已在 Windows 蓝牙设置中配对且命中白名单的音频设备，不触发后台广播扫描）
- **已验证协议驱动**：`qudelix_ble`、`fiio_ble`、`airoha_ble`、`walkplay_ble`

| 品牌 | 型号 | GATT Service UUID | 段数 / 范围 | 支持能力与说明 | 验证状态 |
|---|---|---|:---:|---|:---:|
| **Qudelix** | 5K / 5K+ / T71（无线模式） | `00001100-d102-...-00025b00a5a5` | 10 / 20 段 ±12 dB | 双向读写 V3 预设、PreAmp、EQ 开关、Flash 保存（自动协商 `0xF001 / 0xF003`） | 🟡 |
| **飞傲 FiiO** | EH11 / EH13（BLE 模式） | `00001100-04a5-...-40ed981a04a5` | 10 段 ±20 dB | 双向读写 `F1 10` PEQ（`PK/LSQ/HSQ`）+ EQ 开关（`03 01 / 13 01`） | 🟡 |
| **Audeze** | Maxwell（无线蓝牙模式） | `5052494d-2dab-...-6f6861424c45` | 10 段 ±12 dB | 双向读写 Airoha BLE 193B PEQ 帧（`PK/LSQ/HSQ`） | 🟡 |
| **WalkPlay / TTGK** | BLE 小尾巴（如 `CB1300-BLE`、`CS43198-TFT-BLE`、`Audio_BLE`） | `0xFF12` / `0xAB00` | 8 段 ±10 dB | **只写模式**（安全使用 `0x0A` + `0x04` 提交，绝不发 `0x05/0x17`）；支持 PEQ（`PK / LSQ / HSQ`）+ PreAmp + 5 档滤波（0-based）+ 增益模式（低 / 高）+ 麦克风增益 + 麦克风降噪（ENC）开关 | 🟡 |

> **BLE 匹配说明**：BLE 设备按配对后的蓝牙名称匹配——Qudelix 名称含 `Qudelix`（含 `T71` 为 20 段，其余 10 段）；FiiO 名称同时含 `FiiO` 与 `EH11` / `EH13`；Audeze 名称含 `Maxwell` 或 `Audeze`；WalkPlay 名称等于 `Audio_BLE` 或含 `-BLE` / `WITH BLE` / `WALKPLAY`。
> 注：飞傲 App 端私有 BLE 硬件控制（如 KA15/BTR17 桌面模式与充电开关）、水月雨 TWS BLE（Space Travel / Robin）与山灵 BLE 目前尚无公开核实的 GATT 命令表，暂未盲目硬编码；`ble_io` 通道已就绪，后续抓包验证后即可快速接入。

---

## 十八、Windows 通用音频层

凡是 Windows 能识别为标准播放端点的设备（无需任何专用 HID 协议），均可在 AudioFlow 中直接管理：

- **覆盖范围**：任意免驱 USB 小尾巴、无硬件 EQ 的入门解码线（如苹果官方 Type-C 转 3.5mm、CX31993 通用小尾巴）、板载声卡、独立外置声卡、蓝牙耳机、显示器音频等。
- **支持功能**：
  - 切换 PCM 采样率与位深（按设备硬件能力动态枚举，最高支持 `32-bit / 384 kHz`）
  - 系统音量与静音实时双向同步
  - 一键设为系统当前输出设备
  - **系统级双声道软 EQ 与音频增强（AudioFlow DSP 引擎）**：无硬件 EQ 芯片的设备（以及 0-PEQ 硬件小尾巴）可在设备卡片内一键启用 **AudioFlow DSP**，解锁 1–32 段可增减双声道 PEQ、15 ms 平滑过渡、防削波软限幅（`-0.1 dBFS` + 实时 GR）、L/R 声道平衡、声道模式、BS2B 耳机交叉馈送、ISO-226 动态等响度、AutoEQ 导入导出与耳机调音库（仅 Windows 共享模式生效，WASAPI 独占 / ASIO 会绕过；APO 尚未签名，启用时需一次 UAC）
  - 场景预设与耳机调音库（保存与一键恢复采样率/位深、软 EQ 曲线及音频增强状态）

---

## 十九、天使吉米 ComTrue 系列（内置 WHQL libusb0 / EP0 通道）

- **驱动模块**：`tanchjim_luna`（通过 `libusb0` 过滤驱动的 Win32 `DeviceIoControl` EP0 通道通信，USB 控制传输 `0x43/0xA0` + `0xC3/0xA1`；**内置微软 WHQL 签名 `libusb-win32` 过滤驱动，应用内一键安装/卸载**，仅精确挂载到允许名单内的目标播放端点）
- **匹配规则**：枚举 `VID 0x2FC6` 设备，PID 为 `0xF070`（SPACE）/ `0xF072`（LUNA）/ `0xF0F0`（LUNA AT）
- **支持能力**：DAC 数字滤波（5 档）、高低增益、功放工作模式（Class AB / Class H）、声道平衡（±30）、LED 指示灯开关、DRE 开关、DEPOP 防爆音开关；机身无硬件 PEQ（启用 AudioFlow DSP 后自动进入「硬件控制 + 软 DSP 融合」模式，同时拥有全部硬件控制与 1–32 段双声道 PEQ）。修改后即时生效并持久化（无独立保存按钮）。

| 品牌 | 型号 | VID : PID | 硬件控制能力 | 验证状态 |
|---|---|---|---|---|
| **天使吉米 Tanchjim** | SPACE | `2FC6:F070` | 滤波 / 高低增益 / Class AB·H / 平衡(±30) / LED / DRE / DEPOP（支持软 DSP 融合） | 🟡 |
| **天使吉米 Tanchjim** | LUNA | `2FC6:F072` | 滤波 / 高低增益 / Class AB·H / 平衡(±30) / LED / DRE / DEPOP（支持软 DSP 融合） | 🟡 |
| **天使吉米 Tanchjim** | LUNA AT「银之剑」 | `2FC6:F0F0` | 滤波 / 高低增益 / Class AB·H / 平衡(±30) / LED / DRE / DEPOP（支持软 DSP 融合） | 🟡 |

> 首次插入且尚未安装 `libusb0` 过滤驱动时，控制台卡片会直接提供「一键安装内置驱动」按钮；未安装前以 Windows 通用音频设备方式运行（同样可启用 AudioFlow DSP）。

---

## 二十、暂不支持硬件控制的常见型号

以下型号因硬件架构或私有非 HID 协议限制，目前插入后仅作为 **Windows 通用音频设备** 使用（可调采样率/音量/切换输出，并可一键启用 AudioFlow DSP 系统软 EQ）：

| 型号 | 原因说明 |
|---|---|
| **拓品 Topping E70 VELVET / E70 / E30 II / D10 / D30 / DX3 Pro+ / D70 Pro / D90SE / D90LE / E50（一代）** | 无内置 USB PEQ DSP（不支持 Topping Tune），驱动已显式排除以防共享 `PID 0x8750` 误识别；可使用自研 AudioFlow DSP 系统软 EQ 调 1–32 段双声道 PEQ |
| **山灵 Shanling EH1 / EH2 / UA Mini** | `EH1 / EH2` 仅含固件 OTA 通道；`UA Mini` 为原始 EEPROM/I2C 写寄存器通道（出于安全不写入）；均可用自研 AudioFlow DSP 系统软 EQ 调 1–32 段双声道 PEQ |
| **原道 NICEHCK NK1 / NK1 Max / NK1 Ultra** | 采用 `CX31993`（+ 模拟运放）纯硬件方案，无内置 DSP/EQ 与硬件控制接口 |
| **天使吉米 NEXUS（桌面声卡）** | NEXUS (`152A:8979`) 为多通道专业桌面声卡，暂不原生控制（可通过自研 AudioFlow DSP 系统软 EQ 调节 1–32 段双声道 PEQ）；注：**ECHO（蓝牙）**已通过 GAIA v3 SPP 原生适配 |
| **水月雨 Dawn Pro（一代）/ MoonRiver 2 Ti / Dawn 3.5** | ComTrue 非 HID 方案，无硬件 PEQ（注：**DAWN PRO 2 / MOONRIVER 3** 已切换至 HID，已支持） |
| **弗西 Fosi Audio DS1 / DS2（2024）** | `DS1`（`2FC6:F823` ComTrue）与 `DS2`（`262A:0001` Savitech）无硬件 PEQ 与原厂控制协议；**Q8 / DA30 / K9 / MD3** 暂未适配并已显式隔离，可使用 AudioFlow DSP 系统软 EQ |
| **双木三林 SMSL R100 / PL500 / D400 MK2** | `R100 / PL500` 使用 WASM 封装协议，`D400 MK2` 未列入官方 Web PEQ；暂以 Windows 通用音频 + AudioFlow DSP 软 EQ 支持 |
| **艾巴索 iBasso DC07 Ultra（UAC1 模式）** | 官方 UacManager 在 UAC1 模式下不开放 HID 控制会话（UAC2 模式已原生支持）；已显式排除 UAC1 名称以防误匹配 |
| **Creative Sound Blaster X5 / G6 / AE 系列** | 仅 10 段固定频点图形 EQ，不支持自由设置频点与 Q 值 |
| **iFi Audio / xDuoo / Cayin / Hidizs / Hifiman / Schiit / Chord / Gustard / Questyle / Aune 等无公开 USB PEQ 协议机型** | 机身物理旋钮/菜单控制或暂无公开 USB/WebHID PEQ 协议；插入后均作为 Windows 通用音频设备管理，并可一键启用 AudioFlow DSP 解锁 1–32 段双声道 PEQ 与音频增强 |
| **苹果官方 Type-C 转 3.5mm 等纯转接线** | 无硬件 DSP/寄存器控制接口 |

---

## 二十一、反馈实测结果与申请新设备适配

1. 打开 AudioFlow，进入 **设置 → 诊断与兼容**（英文界面：Settings → Diagnostics & Compatibility）；
2. **申请新设备适配**：点击 **打开设备探测仪**，自动只读扫描多传输控制接口描述元并提示协议族，点击 **复制 GitHub 报告** 提交至 [新设备适配模板](https://github.com/wyr12353/AudioFlow/issues/new?template=device-request.yml)；
3. **提交实机验证反馈**：连接已协议适配（🟡）设备，点击 **运行实机验证** 完成无损自动回读检测与人工确认清单，点击 **复制 GitHub 验证报告** 提交至 [实机验证模板](https://github.com/wyr12353/AudioFlow/issues/new?template=hardware-verification.yml)；
4. **本地自定义设备识别规则**：也可在 `%APPDATA%\AudioFlow\custom_device_db.json` 中编写自定义型号识别/命名/图标规则，点击 **热重载自定义库** 即时验证。
