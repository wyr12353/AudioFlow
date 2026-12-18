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
  <a href="./SUPPORTED_DEVICES.md">📋 Full Device Matrix (300+)</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 Download Installer</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 Report / Request Device</a>
</p>

# AudioFlow

A lightweight, native **Windows GPU-accelerated control center for USB DACs, dongles, desktop amps, DSP IEMs, wireless headphones, and system audio**, built entirely with **Rust, GPUI, and `gpui-kit`** with zero WebView2 dependency. Starting with v0.6.0, AudioFlow no longer uses Tauri, React, or a web frontend. Control hardware Parametric EQ (PEQ), DAC chip registers, Bluetooth EQ, PCM sample rates, scene profiles, and system-wide software EQ in one native app — with **8 built-in UI languages**.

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
      <em>Interactive Hardware PEQ Studio: log-frequency curve editor, loudness-matched A/B compare, acoustic test tones & PNG share cards</em>
    </td>
    <td width="45%" align="center">
      <img src="./docs/screenshots/autoeq-library.png" alt="AudioFlow Online AutoEQ Library" width="100%" /><br />
      <em>8,850+ Online AutoEQ Library, paste/file import & measured FR auto-fit</em>
    </td>
  </tr>
</table>

---

## ✨ Key Features

- **Interactive Hardware PEQ Studio**
  - Logarithmic frequency-response editor: drag nodes for frequency & gain, scroll wheel to adjust Q, double-click to reset; supports `PK / LSQ / HSQ / LP / HP`
  - **Undo / Redo (`Ctrl+Z` / `Ctrl+Y`)**, one-click frequency sorting, per-band reset & copy-to-unused-band
  - **Hardware Multi-Slot Switching**: switch directly between built-in device slots on FiiO (`USER 1–3`), Topping (`Profile 1–3`), Airoha (`Custom 1–4`), and iBasso Family A
  - **Live RAM Preview + Flash Commit** and automatic anti-clipping Preamp (Auto Preamp)
  - **Loudness-Matched A/B Compare**: perceptually level-match curve A against curve B (or flat bypass) to prevent loudness bias
  - **One-Click PNG Share Cards**: export clean, publication-ready EQ curve & parameter cards
- **Built-In Acoustic Test Tone Generator**
  - Collapsible toolbar inside the PEQ card powered by the native Rust audio engine: **Sine Sweep (20 Hz–20 kHz)**, **Pink Noise**, **Left / Right Channel Isolation**, and **Out-of-Phase Polarity Check**
  - Live vertical frequency cursor synced on the PEQ graph with **one-click "-3 dB Notch Here"** to immediately tame sibilance or ear-canal resonances
  - Ear-safe defaults: starts at `-24 dBFS` with smooth 45 ms gain ramping and auto-stops on device switch or panel close
- **Online AutoEQ Library (8,850+ Headphones) & Measured FR Auto-Fit**
  - Cached online AutoEQ database with instant offline search; full `squig.link` / `Equalizer APO` `.txt` import & export
  - Import REW / `squig.link` CSV measurements and auto-fit to Harman IE 2019, Harman OE 2018, IEF Neutral 2023, or custom targets with Deviation View & RMSE readout
- **Brand-Specific DAC & Amp Hardware Controls**
  - Gain (2-step / 3-step), DAC digital filters, amp/work modes (Class AB / Class H / Tube / Solid-State / Boost / Single-Dual DAC), channel balance, mic gain & ENC denoise, LED toggle
  - Model-specific features: DRE, DEPOP, RME Crossfeed & Loudness, HPF, S/PDIF toggle, Headphone/RCA output routing, brightness & auto-standby
- **Wired + Wireless Multi-Transport Engine**
  - Native Windows USB HID, USB-MIDI (RME ADI-2), USB Serial (JDS Labs Element IV / FiiO DSP), Classic Bluetooth SPP, Windows WinRT Bluetooth LE (BLE GATT), and passive `libusb0` (Tanchjim LUNA AT / Shanling A-Gen, zero bundled `.sys` drivers)
- **Native Windows Core Audio & Equalizer APO Soft EQ**
  - Driverless PCM format switching (up to `32-bit / 384 kHz`), one-click default output switching, real-time two-way volume & mute sync
  - **DAC-Only Safe Volume Ceiling**: protects sensitive IEMs on hardware DACs without limiting speakers or monitors
  - **One-Click Equalizer APO Integration**: unlocks the exact same 10-band PEQ studio for pure DACs (e.g. Topping E70 VELVET), Apple dongles, onboard audio, and generic Bluetooth headphones
- **Fast, Clean Native UX & Multi-Language Support**
  - Native NSIS installer, asynchronous device discovery, frameless titlebar with Always-on-Top, flicker-free Dark / Light / System themes, tray quick menu, JSON backup/restore, and SHA-256 verified auto-updates
  - **8 UI Languages**: 简体中文, 繁體中文, English, 日本語, 한국어, Deutsch, Français, Español

---

## 🎧 Popular Supported Devices

> See the complete **300+ device matrix** in [SUPPORTED_DEVICES.md](./SUPPORTED_DEVICES.md).

- **Portable DACs & Dongles**:
  - **EPZ**: **TP35 Pro** (✅ hardware-verified), TP55, TP65, TP16, TP13
  - **Tanchjim**: LUNA AT, LUNA, LUNA II, SPACE, SPACE II, SPACE PRO / PRO AT, STARGATE II
  - **FiiO / JadeAudio / Snowsky**: KA15, KA17, QX13, BTR13, BTR15, BTR17, JA11, JIEZI, Melody, Retro Nano
  - **Moondrop**: DAWN PRO 2, MOONRIVER 3, Echo-A, Echo-B, Echo-BP
  - **Shanling / ONIX**: UA1–UA7, UP4 / UP5 / UP6, ONIX Alpha XI1, ONIX Beta XI2
  - **iBasso / HiBy**: DC04 Pro / Ultra, DC07 Pro, DC-Elite, Nunchaku, Macaron, HiBy FC3–FC6
  - **WalkPlay Ecosystem**: CrinEar Protocol Max, NICEHCK Octave, TRN Black Pearl, ddHiFi TC44Grip, DUNU DTC 500 X, AFUL SnowyNight Pro, JCally JM12 / JM20 Pro
- **Desktop DACs / Amps / DSPs**:
  - **Topping**: DX1 II, DX5 II, E50 II, D50 III, D90 III / Discrete, Centaurus, DX9 Discrete
  - **FiiO / Shanling**: K13 R2R, K15, K17, K19, EH3, EH50, H2 / H5 / H7
  - **Pro / Enthusiast Desktop**: Qudelix 5K / 5K+ / T71, RME ADI-2 DAC / Pro / 2/4 Pro SE, JDS Labs Element IV, miniDSP 2x4 HD / Flex, Fosi Audio DS3
- **DSP IEMs & Wireless Headphones**:
  - **Tanchjim**: ONE DSP, ZERO / ULTIMA, BUNNY DSP / Gaming, FISSION, RITA, MINO, ECHO
  - **Moondrop**: Chu II DSP, FreeDSP / Pro / Mini, Rays, Edge ANC, Old Fashioned
  - **Wireless / Gaming**: FiiO EH11 / EH13, Audeze Maxwell, AKG N9 Hybrid, Nothing Headphone (1), EarFun Tune Pro, Edifier W830NB

> **Help Verify Hardware**: Own one of the protocol-adapted (🟡) devices? Open **Settings → Diagnostics → Copy Diagnostic Report** and share your test result via [GitHub Issues](https://github.com/wyr12353/AudioFlow/issues/new/choose)!

---

## 📦 Download & Quick Start

1. Download the latest Windows installer (`AudioFlow_x.x.x_x64-setup.exe`, with SHA-256 verified auto-updates) from [GitHub Releases](https://github.com/wyr12353/AudioFlow/releases/latest).
2. Plug in your USB DAC / dongle or connect your Bluetooth headphones — AudioFlow automatically discovers your device and reads its current hardware state.
3. For devices without built-in hardware EQ (pure DACs, onboard audio, or standard Bluetooth headphones), enable **Equalizer APO** in one click from the device card to unlock the same 10-band PEQ studio.

---

## 🛠️ Build from Source

### Prerequisites
- Windows 10 / 11 (x64)
- [Rust](https://www.rust-lang.org/) (stable MSVC toolchain)
- Optional: [NSIS](https://nsis.sourceforge.io/) (`makensis`) for building the installer

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo run -p audioflow-gpui
cargo build --release -p audioflow-gpui

New-Item -ItemType Directory -Force -Path installer\out
makensis /DAPP_VERSION="0.6.0" installer\audioflow.nsi
```

The workspace contains two crates:

- `audioflow-core`: device protocols and transports, Windows audio control, PEQ DSP, profiles, persistence, diagnostics, and updates.
- `audioflow-gpui`: the native GPUI application, views, platform integration, and background UI schedulers.

No Node.js, pnpm, Tauri CLI, React toolchain, or WebView2 runtime is required.

Settings and profiles remain in `%APPDATA%\AudioFlow`, so existing v0.5.x user data is reused by the native edition.

---

## 🤝 Acknowledgements & License

- Open hardware protocol research builds upon community efforts including [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs), and [AutoEQ](https://github.com/jaakkopasanen/AutoEQ).
- The native interface is built with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) and `gpui-kit`.
- Licensed under [GPL-3.0](./LICENSE).
