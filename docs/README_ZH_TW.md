<p align="center">
  <img src="./banner.jpg" alt="AudioFlow" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>純 Rust + GPUI 原生 GPU 加速的 Windows DAC 耳擴 / 小尾巴 / 藍牙耳機控制中心</strong><br />
  免裝臃腫原廠軟體 · 零 WebView2 / Electron 依賴 · 一站式掌控 20+ 品牌；裝置庫 185 個具名型號，協定覆蓋 300+ 機型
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
  <a href="../LICENSE">
    <img src="https://img.shields.io/badge/License-GPL--3.0-97ca00?style=flat-square" alt="License" />
  </a>
</p>

<p align="center">
  <a href="../README.md">简体中文</a> ·
  <strong>繁體中文</strong> ·
  <a href="../README_EN.md">English</a> ·
  <a href="./README_JA.md">日本語</a> ·
  <a href="./README_KO.md">한국어</a> ·
  <a href="./README_DE.md">Deutsch</a> ·
  <a href="./README_FR.md">Français</a> ·
  <a href="./README_ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 下載最新安裝檔</a> ·
  <a href="../SUPPORTED_DEVICES.md">📋 完整支援機型清單</a> ·
  <a href="../CHANGELOG.md">📝 更新日誌</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 回報與新裝置適配</a>
</p>

---

## 📸 介面預覽

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="AudioFlow 裝置控制台與硬體參數" width="100%" />
</p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="AudioFlow 互動式硬體 PEQ 調音台" width="100%" /><br />
      <em>互動式 PEQ 調音台：對數頻響曲線、即時頻譜（RTA）、雙聲道獨立調校與 A/B 等響度盲測</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="AudioFlow 線上 AutoEQ 曲庫" width="100%" /><br />
      <em>內建 8,850+ AutoEQ 線上曲庫、本機匯入與實測頻響自動擬合</em>
    </td>
  </tr>
</table>

---

## ✨ 核心特色

- **互動式硬體 PEQ 調音台（支援左右雙聲道獨立 EQ）**：拖曳調頻點與增益、滾輪微調 Q 值、單段 Solo 獨奏、表格內聯編輯、WASAPI 即時頻譜（RTA）、復原/重做、Auto Preamp、RAM 即時預覽 + Flash 寫入、機身多槽位切換、A/B 等響度盲測、內建聲學試聽訊號、8,850+ AutoEQ 曲庫與 PNG 分享卡片。
- **多品牌硬體控制 & 內建 WHQL 簽章 `libusb-win32` 一鍵驅動**：原生支援 USB HID、USB-MIDI（RME ADI-2）、USB 序列埠、藍牙 SPP、Windows WinRT BLE GATT 與 EP0；天使吉米（LUNA AT / LUNA / SPACE）與山靈 / ONIX / EarFun A 代支援應用內一鍵安裝/移除過濾驅動，日常保持標準使用者權限；助手先檢驗已驗證裝置允許名單，再依目前播放端點的 USB ContainerId 與裝置實例精確掛載。
- **全域快捷鍵、無焦點懸浮 HUD 與自動化**：7 組全域快捷鍵（輸出切換、PEQ 開關、增益、靜音、音量增減與自訂步進、顯示/隱藏主視窗）+ 預設專屬熱鍵；原生 Win32 分層懸浮 HUD 不搶遊戲焦點；支援前景/背景程式自動切換場景預設、插拔自動化、DAC 專屬安全音量上限與 AudioFlow DSP 系統軟 EQ（實驗性、未簽章；首次需管理員授權，並使用可還原的相容開關）。
- **深度個人化與 8 種介面語言**：6 套主題強調色、Windows 11 Mica/Acrylic 材質、自訂裝置別名與單裝置隱藏/恢復、記憶側邊欄摺疊與跳過啟動動畫、JSON 備份還原與 SHA-256 驗證自動更新。

---

## 📦 安裝與從原始碼建置

前往 [Releases](https://github.com/wyr12353/AudioFlow/releases/latest) 下載最新 Windows x64 安裝檔（`AudioFlow_x.x.x_x64-setup.exe`），或使用 Rust 建置：

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.6.7" installer\audioflow.iss
```

---

## 🤝 致謝與授權

- 部分開源硬體協定參考了 [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ)、[minidsp-rs](https://github.com/mrene/minidsp-rs)、[AutoEQ](https://github.com/jaakkopasanen/AutoEq) 與 [libusb-win32](https://github.com/mcuee/libusb-win32)（LGPL-2.1）。
- 本專案基於 [GPL-3.0](../LICENSE) 開源授權條款釋出。
