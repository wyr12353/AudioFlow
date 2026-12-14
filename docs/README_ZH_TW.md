<p align="center">
  <img src="./banner.jpg" alt="AudioFlow" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">
    <img src="https://img.shields.io/github/v/release/wyr12353/AudioFlow?logo=github" alt="Latest Release" />
  </a>
  <a href="https://github.com/wyr12353/AudioFlow/actions/workflows/ci.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/wyr12353/AudioFlow/ci.yml?logo=githubactions&logoColor=white&label=CI" alt="CI Status" />
  </a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078d4" alt="Platform" />
  <img src="https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/React-19-149eca?logo=react&logoColor=white" alt="React 19" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=white" alt="Rust 2021" />
  <a href="../LICENSE">
    <img src="https://img.shields.io/badge/License-GPL--3.0-97ca00" alt="License" />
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
  <a href="../SUPPORTED_DEVICES.md">📋 完整支援機型清單 (300+)</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 下載安裝檔</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 回報與新裝置適配</a>
</p>

# AudioFlow

輕量級 **Windows 原生 DAC 耳擴 / 小尾巴 / 無線耳機控制中心**（基於 **Tauri v2 + Rust + React 19** 建置）。無需安裝原廠臃腫套件，僅約 **1.7 MB** 的原生桌面應用程式即可一站式管理 **20+ 品牌、300+ 型號** 的硬體參數等化器（PEQ）、晶片專屬功能開關、藍牙無線調音、取樣率 / 位元深度、場景預設與系統軟 EQ，並原生支援 **8 種介面語言**。

---

## 📸 介面預覽

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="AudioFlow 裝置控制台與硬體參數" width="100%" />
</p>
<p align="center"><em>裝置控制台：取樣率 / 位元深度切換、系統音量雙向同步、推力增益、功放模式、DAC 數位濾波與 LED 控制</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="AudioFlow 互動式硬體 PEQ 調音台" width="100%" /><br />
      <em>互動式硬體 PEQ 調音台：對數頻響曲線、A/B 等響度盲測、試聽訊號與分享卡片</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="AudioFlow 線上 AutoEQ 曲庫" width="100%" /><br />
      <em>內建 8,850+ AutoEQ 線上曲庫、本機貼上/匯入及實測頻響自動擬合</em>
    </td>
  </tr>
</table>

---

## ✨ 核心特色

- **互動式硬體 PEQ 調音台**
  - 對數頻響曲線圖：拖曳調頻點與增益、滾輪微調 Q 值、雙擊歸零，支援 `PK / LSQ / HSQ / LP / HP`
  - **復原 / 重做（`Ctrl+Z` / `Ctrl+Y`）**、一鍵依頻率排序、單段歸零與複製到空頻段
  - **機身多槽位切換**：FiiO（`USER 1~3`）、Topping（`Profile 1~3`）、Airoha（`Custom 1~4`）、iBasso Family A 等直接切換讀寫硬體預設槽
  - **RAM 即時預覽 + Flash 寫入儲存**、自動防削波前級（Auto Preamp）
  - **A/B 等響度盲測對比**：一鍵平直對比並自動補償響度差，消除「越大聲越好聽」的心理偏差
  - **一鍵匯出 PNG 調音分享卡片**：自動排版頻響曲線與各段參數，方便社群分享
- **內建聲學試聽訊號工具**
  - 無需外部軟體，在 PEQ 卡片內即可展開 **正弦波掃頻（20 Hz–20 kHz）**、**粉紅噪音**、**左右聲道測試** 與 **反相極性測試**
  - 掃頻時曲線圖同步顯示垂直頻率游標，定位齒音 / 共振峰後可 **一鍵在目前頻點建立 -3 dB 衰減頻段**
  - 預設 `-24 dBFS` 柔順淡入淡出保護聽力，切換裝置或收起工具列自動停止播放
- **線上 8,850+ AutoEQ 曲庫 & 實測曲線自動擬合**
  - 內建 AutoEQ 線上曲庫快取與離線秒搜，一鍵套用主流耳機調音；完整相容 `squig.link` / `Equalizer APO` `.txt` 匯入匯出
  - 支援匯入 REW / `squig.link` 實測頻響 CSV，自動擬合目標曲線（Harman IE / OE、IEF Neutral、自訂目標），支援響應視圖 / 偏差視圖切換與 RMSE 誤差顯示
- **多品牌晶片專屬硬體控制**（依機型能力動態顯示）
  - 推力增益（2 段 / 3 段）、DAC 數位濾波器、功放工作模式（Class AB / Class H / 真空管 / 電晶體 / Boost / 單雙 DAC）、左右聲道平衡、麥克風增益與降噪（ENC）、LED 指示燈
  - 進階特色功能：DRE 動態範圍增強、防爆音（DEPOP）、Crossfeed 交叉饋電、響度補償、高通濾波（HPF）、SPDIF 同軸輸出、耳機 / RCA 輸出切換、螢幕亮度與自動待機等
- **有線 + 藍牙無線全通道覆蓋**
  - 原生支援 USB HID、USB-MIDI（RME ADI-2）、USB 序列埠（JDS Labs / FiiO DSP）、經典藍牙 SPP、Windows 原生低功耗藍牙（BLE GATT）及被動 `libusb0`（LUNA AT / 山靈 A 代，零內建核心驅動）
- **Windows 系統音訊原生控制 & 系統級軟 EQ**
  - 免驅動切換 PCM 取樣率與位元深度（最高 `32-bit / 384 kHz`）、一鍵切換預設輸出、系統音量 / 靜音即時雙向同步
  - **DAC 專屬安全音量上限保護**：僅保護硬體 DAC 防炸耳，不影響喇叭與顯示器
  - **一鍵接入開源 Equalizer APO 軟 EQ**：無硬體 EQ 的入門小尾巴、純解碼、內建音效卡與一般藍牙耳機也能享有同款 10 段參數等化器
- **輕量原生桌面體驗 & 多語言支援**
  - 僅約 **1.7 MB** 安裝檔、秒開視窗非同步掃描、無邊框自繪標題列（支援視窗置頂）、深淺主題自適應（零白畫面閃爍）
  - 內建 **8 種介面語言**（简体中文 / 繁體中文 / English / 日本語 / 한국어 / Deutsch / Français / Español）

---

## 📦 安裝與從原始碼建置

前往 [Releases](https://github.com/wyr12353/AudioFlow/releases/latest) 下載最新 Windows 安裝檔（`AudioFlow_x.x.x_x64-setup.exe`），或使用以下指令建置：

```powershell
pnpm install
pnpm typecheck
pnpm test
pnpm build
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
pnpm tauri build
```

---

## 🤝 致謝與授權

- 部分開源硬體協定參考了 [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ)、[minidsp-rs](https://github.com/mrene/minidsp-rs) 及 [AutoEQ](https://github.com/jaakkopasanen/AutoEq) 社群資料。
- 本專案基於 [GPL-3.0](../LICENSE) 開源授權條款釋出。
