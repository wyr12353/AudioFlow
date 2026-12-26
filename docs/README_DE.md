<p align="center">
  <img src="./promo/01-hero-overview.png" alt="AudioFlow — Natives Windows-Audiokontrollzentrum" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>Natives Rust + GPUI GPU-beschleunigtes Windows-Kontrollzentrum für USB-DACs, Dongles, Desktop-Amps & kabellose Kopfhörer</strong><br />
  Ohne WebView2 / Electron · Hardware-PEQ, Chip-Steuerung & Systemaudio für 31 Marken; 185 benannte Modelle in device-db, Protokollabdeckung für 300+ Geräte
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
  <a href="./README_ZH_TW.md">繁體中文</a> ·
  <a href="../README_EN.md">English</a> ·
  <a href="./README_JA.md">日本語</a> ·
  <a href="./README_KO.md">한국어</a> ·
  <strong>Deutsch</strong> ·
  <a href="./README_FR.md">Français</a> ·
  <a href="./README_ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 Installer / Portable ZIP (x64 & ARM64)</a> ·
  <a href="../SUPPORTED_DEVICES.md">📋 Geräteliste</a> ·
  <a href="../CHANGELOG.md">📝 Änderungsprotokoll</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 Problem / Gerät melden</a>
</p>

<p align="center">
  <img src="./promo/02-peq-autoeq-refit.png" alt="AudioFlow Interaktives PEQ-Studio, AutoEQ-Bibliothek & Smart-Refit" width="100%" />
</p>

---

## 📸 Oberfläche

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="AudioFlow Geräte-Dashboard und Hardware-Steuerung" width="100%" />
</p>
<p align="center"><em>Geräte-Dashboard: PCM-Abtastrate/Bittiefe, bidirektionale Systemlautstärke, Gain, Verstärkermodus, DAC-Digitalfilter und LED-Steuerung</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="AudioFlow Interaktives PEQ-Studio" width="100%" /><br />
      <em>Interaktives PEQ-Studio: Logarithmische Frequenzkurve, Echtzeit-RTA, getrennte L/R-Kanäle, pegelangepasster A/B-Vergleich und Share-Cards</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="AudioFlow Online-AutoEQ-Bibliothek" width="100%" /><br />
      <em>Integrierte Online-AutoEQ-Bibliothek (8.850+ Profile), lokaler Import/Einfügen und automatische Messkurven-Anpassung</em>
    </td>
  </tr>
</table>

---

## ✨ Hauptfunktionen

- **Interaktive PEQ-Konsole & Kopfhörer-Bibliothek**: Logarithmischer Kurveneditor mit Drag, Mausrad-Q (Shift fein), Doppelklick-Bandanlage, Rechtsklick-Kontextmenü, `Strg+C/V` AutoEQ-Zwischenablage, Smart-Band-Refit, eigenständiger Kopfhörer-Bibliothek (`headphones.json` + Tray-Untermenü + kopfhörerspezifisches Lautstärkelimit), Dual-Channel L/R, WASAPI Live-RTA, A/B-Lautheitsabgleich, Testtönen, 8.850+ AutoEQ-Bibliothek, FR-Auto-Fit & PNG-Share-Cards.
- **Multi-Brand-Steuerung & integrierter WHQL-`libusb-win32`-Treiber**: Nativ über USB HID, USB-MIDI (RME ADI-2), USB Serial, Bluetooth SPP, WinRT BLE & EP0. Ein-Klick-Installation/-Deinstallation des Filtertreibers für Tanchjim (LUNA AT / LUNA / SPACE) und Shanling / ONIX / EarFun A-Gen — ohne Administratorrechte im Normalbetrieb.
- **AudioFlow DSP System-EQ & Audioverbesserungen (APO v5)**: 10–32-Band-Dual-PEQ, partitionierter FFT-Convolver (`.wav`-Impulsantworten mit Dry/Wet-Mix & Gain), Soft-Limiter (`-0,1 dBFS` + Live-GR), L/R-Balance, Stereo/Mono/Swap, BS2B-Crossfeed, dynamische ISO-226-Loudness sowie **Hybrid-Fusion für 0-PEQ-Hardware-DACs** (noch unsigniert; einmalige Admin-Bestätigung und umkehrbarer Kompatibilitätsschalter).
- **Globale Hotkeys, HUD, Community-Tools & 8 Sprachen**: 7 globale Hotkeys (Ausgang wechseln, PEQ, Gain, Mute, Lautstärke +/- mit Schrittweite, Hauptfenster ein-/ausblenden) + Profil-Hotkeys, natives Win32-Layered-HUD, App-Auto-Profilwechsel, **Geräte-Inspektor**, **Live-Hardware-Verifizierer**, `custom_device_db.json`-Hot-Reload, JSON-Backup & SHA-256-verifizierte Updates.

---

## 📦 Download & Aus dem Quellcode bauen

Laden Sie aus den [Releases](https://github.com/wyr12353/AudioFlow/releases/latest) den **Windows x64**- oder **Windows ARM64**-Installer (`AudioFlow_x.x.x_{x64|arm64}-setup.exe`) bzw. das Portable-ZIP (`AudioFlow_x.x.x_{x64|arm64}-portable.zip` mit `portable.flag`, das Einstellungen direkt in `data/` neben der Exe speichert) herunter oder bauen Sie selbst:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
./native/audioflow-apo/build-release.ps1 -Arch x64
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.8.0" /DAPP_ARCH=x64 installer\audioflow.iss
```

---

## 🤝 Danksagung & Lizenz

- Basiert auf Community-Forschung von [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs), [AutoEQ](https://github.com/jaakkopasanen/AutoEq) und [libusb-win32](https://github.com/mcuee/libusb-win32) (LGPL-2.1).
- Veröffentlicht unter [GPL-3.0](../LICENSE).
