# AudioFlow 内部设备库实现方案与维护规范

> 状态：已落地核心架构并扩展支持 `custom_device_db.json` 热加载（2026-12-25）
> 适用项目：AudioFlow，纯 Rust 原生应用（`audioflow-core` + `audioflow-gpui` / GPUI + `gpui-kit`）
> 内置设备库服务于源码、后端识别、规范命名与开发者参考表格；用户也可通过 `%APPDATA%\AudioFlow\custom_device_db.json` 在设置 → 诊断页热加载自定义覆盖规则。

---

## 1. 架构定位（单一事实来源 · 零生成漂移）

为避免同一型号在驱动、`state`、界面矢量图与外部表格间重复维护并漂移，AudioFlow 采用**极简单一事实来源**架构：

1. **结构化源数据 `device-db/*.json`**：按协议/品牌生态分组存放所有已核实的具名硬件型号，使用稳定 `model_id`（如 `epz.tp35-pro`、`qudelix.5k`、`fiio.eh11`），统一多传输变体（USB HID / USB-MIDI / USB 串口 / 内置 libusb0 EP0 / 蓝牙 SPP / 蓝牙 BLE）。
2. **Rust 内置静态引擎 + 可选热加载层 `crates/audioflow-core/src/device_db.rs`**：
   - 内置 8 份家族 JSON 通过编译期 `include_str!` 打包进二进制，零中间代码生成器、零生成文件漂移。
   - 运行时可选读取 `%APPDATA%\AudioFlow\custom_device_db.json`（单文件上限 4 MB、严格校验规则）作为优先覆盖层，并支持在「设置 → 诊断与兼容」中点击热重载。
   - 使用 `#[serde(deny_unknown_fields)]` 严格反序列化校验，并由 `cargo test` 守卫唯一 ID、合法十六进制、非空规则、无精确碰撞、共享 VID:PID 消歧、驱动矛盾回退与多传输夹具。
3. **核心层与 UI 最小契约**：
   - `audioflow-core` 通过 `UnifiedDevice.art_kind` 下发最终矢量图分类（`dongle` / `desktop` / `overear` / `iem` / `wireless` / `system` / `unknown`），并由 `device_db` 辅助生成规范展示名。
   - `audioflow-gpui` 界面彻底移除型号与品牌正则，只渲染 `device.art_kind`。
4. **一键导出参考表格 `scripts/export_device_table.py`**：
   - 直接读取 `device-db/*.json`，一键生成规范的 `docs/AudioFlow_支持设备列表.xlsx`（9 列：型号 ID、品牌、型号、常见别名、形态分类、矢量图、连接方式与驱动、PEQ 段数、验证状态），替代固定日期目录与合并单元格 CSV。

---

## 2. 目录结构

```text
device-db/
  walkplay.json           # WalkPlay / TTGK 具名型号（EPZ、Tanchjim TTGK、CrinEar、NICEHCK 等）
  fiio.json               # FiiO / JadeAudio / Snowsky（USB HID / USB Serial / SPP / BLE）
  moondrop.json           # Moondrop & OEM（HID 0x4B / Plain4b / Conexant / SPP Edge）
  ktmicro_tanchjim.json   # KT Micro (KT02H20) + Tanchjim ComTrue libusb0 + Tanchjim SPP
  shanling.json           # Shanling / ONIX / YBA / EarFun UA100（C/B/A/Legacy41/GAIA 全系）
  ibasso.json             # iBasso（Family A PEQ + Family B/C 硬件控制）
  desktop_dac.json        # Topping / Fosi / RME ADI-2 / JDS Labs / miniDSP
  portable_and_bt.json    # HiBy / Qudelix / Audeze / AKG / Nothing / EarFun / Edifier

crates/audioflow-core/src/device_db.rs  # 静态加载、specificity 匹配器、Windows 平台回退与全量单元测试
scripts/export_device_table.py          # 一键导出 docs/AudioFlow_支持设备列表.xlsx
docs/AudioFlow_支持设备列表.xlsx         # 自动生成的维护参考表格（请修改 device-db/*.json 后重新生成）
```

---

## 3. 数据模型（`schema_version: 1`）

### 3.1 Model

- `id`：永久稳定的小写标识符（`[a-z0-9.-]`），例如 `epz.tp35-pro`、`qudelix.5k`。发布后不复用。
- `brand`：规范品牌名。
- `name`：规范展示型号名。
- `aliases`：常见描述符/旧称别名（非空字符串数组）。
- `category`：必填，细粒度产品分类（`usb_dongle`、`bt_dac_amp`、`portable_dac_amp`、`bt_transmitter`、`desktop_dac_amp`、`desktop_speaker`、`dsp_cable`、`wired_dsp_iem`、`overear_headphone`、`tws_wireless`），供维护参考与 Excel 导出，并与 `art_kind` 保持一致性测试约束。
- `art_kind`：必填，矢量图分发形态，只允许 `dongle`、`desktop`、`overear`、`iem`、`wireless`（`system` 与 `unknown` 为运行时回退，禁止出现在设备库记录中）。
- `status`：`runtime`（参与运行分类）或 `catalog_only`（仅归档记录，不参与运行匹配）。
- `variants`：至少一个连接变体。

### 3.2 Variant & MatchRule

- `id`：型号内唯一变体 ID（如 `usb`、`usb_midi`、`usb_serial`、`libusb_ep0`、`spp`、`ble`）。
- `transport`：`usb_hid`、`usb_midi`、`usb_serial`、`libusb_ep0`、`spp`、`ble`。
- `driver_id`：与 `DriverRegistry` 驱动 `id()` 严格一致；分类时若与当前命中的驱动矛盾则拒绝绑定。
- `peq_bands`：硬件 PEQ 段数（无硬件 PEQ 为 `0`）。
- `match_rules`：纯结构化条件（不使用正则），支持：
  - `vids` / `pids`：`0x` 前缀十六进制字符串数组（可仅指定 `vids` + 名称，若指定 `pids` 则必须同时指定 `vids`）
  - `product_exact` / `product_prefix` / `product_any` / `product_all` / `product_none`
  - `manufacturer_or_product_any`
  - `usage_page` / `usage_any` / `report_ids` / `spp_uuids`
- `sources`：源码或测试符号引用（`path#symbol`），不依赖易漂移的行号。
- `verification`：`hardware_verified`（仅限真机实测通过的型号，当前为 `epz.tp35-pro` 与 `moondrop.freedsp-mini`）、`protocol_only`、`unverified`。

---

## 4. 分类与回退规则

1. **硬件控制设备**：
   - 先由 `DriverRegistry::match_device` 按既有注册顺序决定驱动与能力（设备库不改变驱动选择）。
   - `device_db::classify_hid` 按传输类型与 `driver_id` 过滤，对完整命中的规则按 specificity 评分；若多个不同 `model_id` 并列最高分，返回 `None`（绝不按文件顺序猜第一个）。
   - 未入库的匿名硬件（如 WalkPlay 未命名 OEM PID）安全回退为 `unknown`。
2. **非硬件控制的 Windows 通用播放端点**：
   - 读取 Windows Core Audio 原生属性 `PKEY_AudioEndpoint_FormFactor`（`audio_win.rs`）：扬声器 / 线路输出 / 显示器音频 / S/PDIF 映射为 `system`；其余未入库普通设备（含普通 3.5mm 耳机 / 耳麦）统一回退为 `unknown`。
   - 用户自定义设备照片优先级不变，位于矢量图之前。

---

## 5. 日常维护流程（新增 / 修改设备）

1. 编辑 `device-db/` 对应家族的 `.json` 文件（新增或更新记录，填写准确 `art_kind`、`match_rules`、`sources`）。
2. 运行工作区校验与单元测试：
   ```powershell
   cargo test -p audioflow-core device_db
   cargo clippy --workspace --all-targets -- -D warnings
   ```
3. 一键刷新开发者参考表格：
   ```powershell
   python scripts/export_device_table.py
   ```

---

## 6. 后续可选演进（按需独立迭代）

1. **统一规范展示名**：在确保无 VID/PID 蓝牙设备的 `device_images::device_image_key` 保留旧 `clean_endpoint_name` 哈希回退查找的前提下，优先使用 `device_db` 的 `canonical_name` 替代旧手写映射表，并对未入库匿名 OEM PID 保留兜底。
2. **协议参数渐进迁入**：未来若需把 `fiio.rs` / `ktmicro.rs` / `topping.rs` 的简单型号参数表收拢到设备库，需按单协议家族逐个建立迁移前后的黄金夹具再推进。
