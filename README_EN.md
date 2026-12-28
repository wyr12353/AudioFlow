<p align="center">
  <img src="./docs/promo/01-hero-overview.png" alt="AudioFlow — Native Windows Audio Control Center Overview" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>Native Rust + GPUI GPU-accelerated control center for USB DACs, dongles, desktop amps, DSP IEMs & wireless headphones on Windows</strong><br />
  No bloated vendor suites · Zero WebView2 / Electron runtime · Hardware PEQ, chip controls & system audio for 32 brands; 195 named models in device-db, with protocol coverage for 300+ devices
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
  <a href="./README.md">简体中文</a> ·
  <a href="./docs/README_ZH_TW.md">繁體中文</a> ·
  <strong>English</strong> ·
  <a href="./docs/README_JA.md">日本語</a> ·
  <a href="./docs/README_KO.md">한국어</a> ·
  <a href="./docs/README_DE.md">Deutsch</a> ·
  <a href="./docs/README_FR.md">Français</a> ·
  <a href="./docs/README_ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 Download Installer / Portable ZIP (x64 & ARM64)</a> ·
  <a href="./SUPPORTED_DEVICES.md">📋 Full Device Matrix</a> ·
  <a href="./CHANGELOG.md">📝 Changelog</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 Report / Request Device</a>
</p>

<p align="center">
  <img src="./docs/promo/02-peq-autoeq-refit.png" alt="AudioFlow Interactive PEQ Studio, AutoEQ Library & Smart Refit" width="100%" />
</p>

---

## Why AudioFlow?

Portable dongles, desktop DAC/amps, and DSP IEMs each come with fragmented tools — mobile-only apps, browser WebHID pages, or manual third-party driver setups. **AudioFlow** unifies them into one fast, native **Rust + GPUI** Windows application:

- **Fast, Native GPU UI**: Built with **GPUI + `gpui-kit`** (zero Electron, zero WebView2, zero Node.js). Supports Windows 11 **Mica / Acrylic / Tabbed** backdrop materials, **6 customizable accent colors**, **Immersive & Bento** dashboard layouts, and flicker-free Dark / Light / System themes.
- **True Multi-Brand & Multi-Transport Coverage**: Native **USB HID, USB-MIDI, USB Serial, Classic Bluetooth SPP, Windows WinRT BLE GATT, and USB EP0** engines. Includes a **built-in Microsoft WHQL-signed `libusb-win32` filter driver** for one-click install/uninstall on Tanchjim ComTrue (LUNA AT / LUNA / SPACE) and Shanling / ONIX / EarFun A-Gen dongles — no manual Zadig or vendor software needed.
- **Built for Audiophiles & Daily Productivity**: Dual-channel PEQ, real-time WASAPI loopback RTA spectrum, global hotkeys, non-activating floating HUD, per-app/game auto-switching profiles, DAC-only ear-safety volume ceiling, custom device aliases, and per-device hiding.

---

## 📸 Screenshots

<p align="center">
  <img src="./docs/screenshots/dashboard.jpg" alt="AudioFlow Device Dashboard & Hardware Controls" width="100%" />
</p>
<p align="center"><em>Device Dashboard: PCM sample rate / bit-depth switching, two-way Windows volume sync, gain, amp mode, DAC digital filters & LED control</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./docs/screenshots/peq-studio.png" alt="AudioFlow Interactive Hardware PEQ Studio" width="100%" /><br />
      <em>Interactive PEQ Studio: log-frequency editor, live RTA spectrum, dual-channel L/R EQ, loudness-matched A/B compare & PNG share cards</em>
    </td>
    <td width="45%" align="center">
      <img src="./docs/screenshots/autoeq-library.png" alt="AudioFlow Online AutoEQ Library" width="100%" /><br />
      <em>8,850+ Online AutoEQ Library, paste/file import & measured FR auto-fit</em>
    </td>
  </tr>
</table>

---

## ✨ Key Features

### 🎛️ Interactive PEQ Console & Independent Headphone Library
- **Direct-Manipulation Frequency Graph**: Drag nodes for frequency and gain, **scroll wheel for Q (Shift for fine control)**, **double-click empty graph to add / node to zero**, **right-click band context menu**, per-band **Solo audition**, `Ctrl+C` / `Ctrl+V` AutoEQ clipboard transfer, inline table editing, and `PK / LSQ / HSQ / LP / HP` filters.
- **Smart Band-Count Refit**: When an imported AutoEQ curve, pasted preset, or headphone tuning exceeds the target device's band count or filter types, AudioFlow automatically refits it onto a 220-point log grid with RMSE feedback.
- **Independent Headphone Library**: Persists `headphones.json` (included in JSON backups) with per-headphone safe volume cap overrides and recommended gain; switch headphone tunings across any DAC without altering DAC filters, sample rate, or amp mode — available from the dashboard popover, PEQ toolbar, Settings, and system tray submenu.
- **Independent Dual-Channel (L/R) PEQ**: Switch between Linked, Left, and Right channels with one-click L↔R copy on supported devices (such as RME ADI-2 and AudioFlow DSP).
- **Live Spectrum (RTA) & Peak / GR Meter**: Real-time WASAPI loopback FFT spectrum overlay, peak meter, and live Soft Limiter Gain Reduction (`GR -X.X dB`) readout under AudioFlow DSP.
- **Console Workflow**: **Undo / Redo (`Ctrl+Z` / `Ctrl+Y`)**, frequency sorting, Auto Preamp anti-clipping, **Live RAM Preview + Flash Commit**, and hardware multi-slot switching (FiiO `USER 1–3`, Topping `Profile 1–3` (D900: 10 slots; E50 II: no slot switching), Airoha `Custom 1–4`, iBasso Family A).
- **Loudness-Matched A/B Compare**: Perceptually level-match curve A vs. B (or flat bypass) so louder curves never bias your listening test, with configurable default loudness matching.
- **Built-In Acoustic Test Tone Generator**: **Sine Sweep (20 Hz–20 kHz)** with a live graph frequency cursor and one-click `-3 dB` notch creation, **Pink Noise**, **Left/Right isolation**, and **Out-of-Phase Polarity Check** — starting safely at `-24 dBFS` with smooth gain ramping.
- **8,850+ Online AutoEQ Library & Measured FR Auto-Fit**: Instant offline search once cached; full AutoEQ `.txt` import/export; auto-fit REW / `squig.link` CSV measurements (`6 / 8 / 10 / 16 kHz` ceiling) to Harman IE/OE, IEF Neutral, JM-1, B&K 5128 DF, IEF 2025, or custom saved target curves.
- **One-Click PNG Share Cards**: Copy directly to clipboard or export clean curve & parameter summary PNGs.

### 🔌 Multi-Brand Hardware Control, AudioFlow DSP & Built-In WHQL EP0 Driver
- **Dynamic Hardware Controls**: 2/3-step gain, DAC digital filters, amp/work modes (Class AB / Class H / Tube / Solid-State / Boost / Single-Dual DAC), channel balance, mic gain & ENC, LED switch, DRE, DEPOP, RME Crossfeed & Loudness, HPF, S/PDIF output, display brightness, and auto-standby.
- **Built-In WHQL-Signed `libusb-win32` Filter Driver**: One-click install & uninstall directly inside AudioFlow for Tanchjim (LUNA AT / LUNA / SPACE) and Shanling / ONIX / EarFun A-Gen dongles. The main app stays non-elevated; only the single-shot driver helper requests UAC. It first checks an allowlist of verified DACs, then attaches the filter to the selected playback endpoint's USB ContainerId and device instances so shared PIDs are not touched.
- **Adaptive Live Hardware Sync**: Automatically reflects physical DAC button/knob changes while pausing when hidden, backing off when idle, and boosting briefly after external changes (can also be toggled off in Settings).
- **Native AudioFlow DSP System EQ & Audio Enhancements (APO Protocol v5)**: Unlocks 1–32-band dual-channel PEQ with 15 ms smoothed transitions plus a **low-latency partitioned FFT Convolver (`.wav` impulse responses for AutoEQ FIR, REW, and HRIR with Wet/Dry mix & gain)**, **stereo-linked Soft Limiter (`-0.1 dBFS` + live GR)**, **attenuation-only L/R channel balance (`-12..+12 dB`)**, **channel mode (Stereo / Mono / L-R Swap)**, **BS2B headphone crossfeed**, and **ISO-226 dynamic loudness**. Also supports **Hybrid Fusion on 0-PEQ hardware DACs** (Tanchjim / Shanling / iBasso), keeping all native hardware controls alongside full Soft DSP. The APO is not WHQL-signed yet; initial setup requires administrator approval and enables a reversible compatibility switch on protected systems (automatically restored on endpoint restore or uninstall).

### ⚡ Global Hotkeys, Floating HUD & Automation
- **Global Hotkeys (7 System Actions + Per-Profile Hotkeys)**: Bind Cycle Output, Toggle PEQ, Cycle Gain, Toggle Mute, Volume Up / Down (custom `1% / 2% / 5%` step), Show / Hide Main Window, and any scene profile — with live system conflict detection.
- **Non-Activating Floating HUD**: Native Win32 `UpdateLayeredWindow` overlay that never steals focus from borderless fullscreen games or typing, with customizable Top/Bottom position and `1.2s–3.0s` hold duration.
- **Process / Game Auto-Switching**: Trigger profiles when specific apps launch or come to the foreground, with priority ordering and automatic state restoration on exit.
- **Plug Automation & Hearing Protection**: Auto-switch default output on DAC connect, auto-apply connect profiles, auto-fallback to speakers on unplug, and a **DAC-only Safe Volume Ceiling** that protects sensitive IEMs without limiting desktop speakers.
- **Deep Personalization**: 6 accent colors, Windows 11 Mica/Acrylic materials, **custom device image library** (quick-pick or local upload right from the dashboard), **custom device aliases** (synced across sidebar, dashboard, tray, HUD & share cards), **per-device hiding**, remembered collapsed sidebar, optional startup splash skip, volume chime toggle, cross-section per-item Settings search, full JSON backup/restore, and **8 built-in UI languages**.

---

## 🎧 Popular Supported Devices

> See the complete device matrix in [SUPPORTED_DEVICES.md](./SUPPORTED_DEVICES.md). `device-db` lists **195** named models across 32 brands; the public **300+** figure also includes OEM and compatible devices matched by protocol families such as WalkPlay.

| Category | Brands | Notable Models |
|---|---|---|
| **Portable Dongles** | **EPZ** | **TP35 Pro** (✅ hardware-verified), TP55, TP65, TP16, TP13 |
| **DSP IEMs** | **Moondrop** | **FreeDSP Mini** (✅ hardware-verified) |
| **Portable Dongles** | **Tanchjim** | LUNA AT, LUNA, LUNA II, SPACE, SPACE II, SPACE PRO / PRO AT, STARGATE II |
| **Portable Dongles** | **FiiO / JadeAudio / Snowsky** | KA15, KA17, QX13, BTR13, BTR15, BTR17, JA11, JIEZI, Melody, Retro Nano |
| **Portable Dongles** | **Moondrop** | DAWN PRO 2, MOONRIVER 3, Echo-A, Echo-B, Echo-BP |
| **Portable Dongles** | **Shanling / ONIX** | UA1–UA7, UP4 / UP5 / UP6, ONIX Alpha XI1, ONIX Beta XI2 |
| **Portable Dongles** | **iBasso / HiBy** | D18 (Crotalus), DC04 Pro / Ultra, DC07 Pro / Ultra, DC-Elite, Nunchaku, Macaron, HiBy FC3–FC6 |
| **Portable Dongles** | **WalkPlay Ecosystem** | CrinEar Protocol Max, NICEHCK Octave, TRN Black Pearl, ddHiFi TC44Grip, DUNU DTC 500 X, AFUL SnowyNight Pro, JCally JM12 / JM20 Pro |
| **Desktop DAC / DSP** | **Topping / SMSL / Fosi / FiiO / Shanling / Pro** | Topping DX1 II / DX5 II / E50 II / D50 III / D90 III / Centaurus / DX9 Discrete / D900; SMSL SU-3 / D150; Fosi DS3 / ZH3 / ZH1 / C1 / C3; FiiO DM15 R2R / K13 R2R / K15 / K17 / K19; Shanling EH3 / EH50 / H2·H5·H7; Qudelix 5K / 5K+ / T71; RME ADI-2 DAC / Pro / 2/4 Pro SE; JDS Labs Element IV; miniDSP 2x4 HD / Flex |
| **DSP IEMs & Wireless** | **Multi-Brand** | Tanchjim ONE / ZERO / BUNNY / FISSION / RITA / MINO / ECHO; Moondrop Chu II DSP / FreeDSP / Rays / Edge ANC / Old Fashioned; FiiO EH11 / EH13; Audeze Maxwell; AKG N9 Hybrid; Nothing Headphone (1); EarFun Tune Pro; Edifier W830NB |

| Transport | Protocols / Representative Devices |
|---|---|
| **USB HID** | WalkPlay, FiiO, Moondrop, Topping, SMSL, Fosi, Shanling, iBasso, HiBy, Qudelix, miniDSP, KT Micro, Airoha |
| **USB EP0 (`libusb0`)** | Tanchjim ComTrue (LUNA / LUNA AT / SPACE), Shanling / ONIX / EarFun A-Gen (built-in WHQL one-click driver) |
| **USB-MIDI SysEx** | RME ADI-2 DAC / Pro / 2/4 Pro SE (dual-channel EQ, Crossfeed, dynamic Loudness) |
| **USB Serial** | JDS Labs Element IV, FiiO USB DSP serial models |
| **Bluetooth SPP / BLE** | Classic Bluetooth SPP & Windows WinRT BLE GATT (Airoha, FiiO, Qudelix, WalkPlay, Shanling GAIA, Tanchjim) |

> **Community Device Tools & Verification**: Under **Settings → Diagnostics & Compatibility**, use the built-in **Device Inspector** (read-only interface scan + GitHub request report), **Hardware Verifier** (non-destructive live readback checks + manual checklist export), and **`custom_device_db.json` hot-reload** to test or submit devices via [GitHub Issues](https://github.com/wyr12353/AudioFlow/issues/new/choose)!

---

## 📦 Download & Quick Start

1. Download the build for your architecture (**Windows x64** or **Windows ARM64**, all verified in `SHA256SUMS.txt`) from [GitHub Releases](https://github.com/wyr12353/AudioFlow/releases/latest):
   - **Installer**: `AudioFlow_x.x.x_x64-setup.exe` / `AudioFlow_x.x.x_arm64-setup.exe` — installs per-user to `%LOCALAPPDATA%\AudioFlow` with SHA-256 verified in-app auto-updates. Installation, updates and normal use require no administrator rights; UAC is requested only when enabling soft EQ or installing the built-in compatibility driver.
   - **Portable ZIP**: `AudioFlow_x.x.x_x64.zip` / `AudioFlow_x.x.x_arm64.zip` — extract and run. Ships with a `portable.flag` marker so all settings, presets, headphone library, and caches stay inside `<exe_dir>/data/` (delete `portable.flag` to use `%APPDATA%\AudioFlow` instead).
2. Plug in your USB DAC / dongle or connect your Bluetooth headphones — AudioFlow automatically detects the device and reads its current hardware state.
3. For Tanchjim LUNA AT / LUNA / SPACE or Shanling A-Gen devices, click **Install Built-in Driver** on the device card to unlock hardware control in one click (native WHQL-signed `libusb-win32` binaries are bundled for both x64 and ARM64).
4. For devices without built-in hardware EQ (pure DACs, 0-PEQ dongles, onboard audio, Bluetooth headphones), install **AudioFlow DSP** from the device card to unlock 1–32-band dual-channel PEQ, partitioned FFT Convolver (`.wav` IR), soft limiter, BS2B crossfeed, L/R balance, and dynamic loudness (requires Microsoft Visual C++ 2015–2022 Redistributable matching your CPU architecture).

---

## 🛠️ Build from Source

### Prerequisites
- Windows 10 / 11 (x64 or ARM64)
- [Rust](https://www.rust-lang.org/) (stable MSVC toolchain)
- Optional: Visual Studio C++ Build Tools (for native APO DLL) & [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`ISCC.exe`) for packaging the installer

```powershell
# Lint & workspace unit tests
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Run in development
cargo run -p audioflow-gpui

# Build native Release binary
cargo build --release -p audioflow-gpui

# Optional: build full release assets & Inno Setup installer (pass -Arch arm64 and /DAPP_ARCH=arm64 on ARM64)
./native/audioflow-apo/build-release.ps1 -Arch x64
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.8.4" /DAPP_ARCH=x64 installer\audioflow.iss
```

### Workspace Layout

```text
AudioFlow/
├── crates/
│   ├── audioflow-core/         # Hardware drivers, transports, Windows Core Audio, PEQ refit, RTA, Headphone Library & storage
│   ├── audioflow-gpui/         # Native GPUI UI, theming, global hotkeys, floating HUD, tray & async coordinators
│   ├── audioflow-apo-protocol/ # v5 snapshot & IR protocol shared by the app and the APO
│   ├── audioflow-dsp/          # Real-time DSP core (PEQ, partitioned FFT convolver, soft limiter, BS2B crossfeed, balance & ISO-226 loudness)
│   └── audioflow-apo-host/     # On-demand APO endpoint probe and snapshot inspection CLI
├── native/               # APO DLL, endpoint manager script and build scripts
├── device-db/            # 195 named-model matching rules & capability specs (protocol families cover 300+ devices)
├── installer/            # Windows Inno Setup installer script (8 installer UI languages: 3 bundled .isl + 5 built into Inno)
└── docs/                 # Localized READMEs, device library maintenance plan & screenshots
```

No Node.js, pnpm, Tauri CLI, or WebView2 runtime is required. User data (`settings.json`, `profiles.json`, `headphones.json`, custom targets, and optional `custom_device_db.json`) is stored in `%APPDATA%\AudioFlow` and stays backwards-compatible across versions.

---

## 🔒 Security & Privacy

- **Least Privilege**: AudioFlow always runs non-elevated; only the single-shot built-in `libusb0` filter and APO endpoint helpers request UAC. The driver helper checks a verified-device allowlist and attaches only to the selected playback endpoint's ContainerId / device instances. The APO DLL is verified against build-time embedded SHA-256 digests and registered from an admin-only `%ProgramData%\AudioFlow\APO` copy, with hardened ACLs on the snapshot directory.
- **Verified Updates**: The built-in updater verifies `SHA256SUMS.txt` using Windows CNG SHA-256 before launching any update installer.
- **Privacy-Safe Diagnostics**: Diagnostic reports automatically redact serial numbers, HID instance paths, endpoint GUIDs, and local user paths.
- See [SECURITY.md](./SECURITY.md) and [CONTRIBUTING.md](./CONTRIBUTING.md) for details.

---

## 🤝 Acknowledgements & License

- Hardware protocol support builds upon open community research including [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs), and [AutoEQ](https://github.com/jaakkopasanen/AutoEq).
- Built-in EP0 filter driver binaries come from open-source [libusb-win32](https://github.com/mcuee/libusb-win32) (LGPL-2.1, license included).
- Native UI powered by [GPUI](https://github.com/zed-industries/gpui) and `gpui-kit`.
- Licensed under [GPL-3.0](./LICENSE).
