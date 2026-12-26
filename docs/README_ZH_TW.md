<p align="center">
  <img src="./promo/01-hero-overview.png" alt="AudioFlow — 原生 Windows 音訊控制中心總覽" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>純 Rust + GPUI 原生 GPU 加速的 Windows DAC 耳擴 / 隨身耳擴 / 藍牙耳機控制中心</strong><br />
  免裝臃腫原廠軟體 · 零 WebView2 / Electron 依賴 · 一站式掌控 31 個品牌；裝置庫 185 個具名型號，協定覆蓋 300+ 機型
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
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 下載安裝檔 / 便攜 ZIP（x64 & ARM64）</a> ·
  <a href="../SUPPORTED_DEVICES.md">📋 完整支援機型清單</a> ·
  <a href="../CHANGELOG.md">📝 更新日誌</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 回報與新裝置適配</a>
</p>

<p align="center">
  <img src="./promo/02-peq-autoeq-refit.png" alt="AudioFlow 互動式 PEQ、AutoEQ 曲線庫與智慧頻段重擬合" width="100%" />
</p>

---

## 📸 介面預覽

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="AudioFlow 裝置控制台與硬體參數" width="100%" />
</p>
<p align="center"><em>裝置控制台：PCM 取樣率 / 位元深度切換、系統音量雙向同步、推力增益、擴大機模式、DAC 數位濾波與 LED 開關</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="AudioFlow 互動式硬體 PEQ 主控台" width="100%" /><br />
      <em>互動式 PEQ 主控台：對數頻響曲線、即時頻譜（RTA）、雙聲道獨立調校與 A/B 等響度盲測</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="AudioFlow 線上 AutoEQ 曲線庫" width="100%" /><br />
      <em>內建 8,850+ AutoEQ 線上曲線庫、智慧頻段重擬合與實測頻響自動擬合</em>
    </td>
  </tr>
</table>

---

## ✨ 核心特色

- **互動式 PEQ 主控台與獨立耳機調音庫**：拖曳調頻點與增益、滾輪微調 Q 值（Shift 微調）、雙擊空白加段、右鍵頻段選單、`Ctrl+C/V` 剪貼簿速傳、跨裝置智慧頻段重擬合、獨立耳機調音庫（`headphones.json` + 系統匣子選單 + 依耳機覆寫安全音量上限）、左右雙聲道獨立 EQ、WASAPI 即時頻譜（RTA）、A/B 等響度盲測、內建聲學試聽訊號、8,850+ AutoEQ 曲線庫、實測頻響自動擬合與 PNG 分享卡片。
- **多品牌硬體控制 & 內建 WHQL 簽章 `libusb-win32` 一鍵驅動**：原生支援 USB HID、USB-MIDI（RME ADI-2）、USB 序列埠、藍牙 SPP、Windows WinRT BLE GATT 與 EP0；天使吉米（LUNA AT / LUNA / SPACE）與山靈 / ONIX / EarFun A 代支援應用內一鍵安裝/移除篩選驅動，日常保持標準使用者權限；助手先檢驗已驗證裝置允許名單，再依目前播放端點的 USB ContainerId 與裝置實例精確掛載。
- **原生 AudioFlow DSP 系統軟 EQ 與音訊增強（APO v5）**：10–32 段雙聲道 PEQ、分區 FFT 卷積器（`.wav` IR 載入，支援干濕比與增益）、防削波軟限幅（`-0.1 dBFS` + 即時 GR）、純衰減 L/R 聲道平衡、立體聲/單聲道/左右互換、BS2B 耳機交叉饋送、ISO-226 動態等響度，並支援 **0-PEQ 硬體耳擴混合融合模式**（保留全部硬體控制同時掛載軟 DSP；APO 尚未簽章，首次啟用需管理員授權並使用可還原相容開關）。
- **全域快捷鍵、無焦點懸浮 HUD 與社群工具**：7 組全域快捷鍵（輸出切換、PEQ 開關、增益、靜音、音量增減與自訂步進、顯示/隱藏主視窗）+ 預設專屬快捷鍵；原生 Win32 分層懸浮 HUD 不搶遊戲焦點；支援前景/背景程式自動切換、插拔自動化、DAC 安全音量上限、**社群裝置探測儀**、**硬體實機驗證器**、`custom_device_db.json` 熱載入、JSON 備份還原與 8 種介面語言。

---

## 📦 安裝與從原始碼建置

前往 [Releases](https://github.com/wyr12353/AudioFlow/releases/latest) 依架構（**Windows x64** / **Windows ARM64**）下載安裝檔（`AudioFlow_x.x.x_{x64|arm64}-setup.exe`）或綠色便攜版（`AudioFlow_x.x.x_{x64|arm64}-portable.zip`，內附 `portable.flag`，資料自動存放於程式同目錄 `data/`），或使用 Rust 建置：

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
./native/audioflow-apo/build-release.ps1 -Arch x64
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.8.0" /DAPP_ARCH=x64 installer\audioflow.iss
```

---

## 🤝 致謝與授權

- 部分開源硬體協定參考了 [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ)、[minidsp-rs](https://github.com/mrene/minidsp-rs)、[AutoEQ](https://github.com/jaakkopasanen/AutoEq) 與 [libusb-win32](https://github.com/mcuee/libusb-win32)（LGPL-2.1）。
- 本專案基於 [GPL-3.0](../LICENSE) 開源授權條款釋出。
