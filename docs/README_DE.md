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
  <img src="https://img.shields.io/badge/UI-GPUI%20%2B%20gpui--kit-24C8DB" alt="GPUI" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=white" alt="Rust 2021" />
  <a href="../LICENSE">
    <img src="https://img.shields.io/badge/License-GPL--3.0-97ca00" alt="License" />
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
  <a href="../SUPPORTED_DEVICES.md">📋 Unterstützte Geräte (300+)</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 Installer herunterladen</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 Fehler melden / Gerät anfragen</a>
</p>

# AudioFlow

Ein leichtgewichtiges, natives **Windows-Kontrollzentrum mit GPU-Beschleunigung für USB-DACs, Dongles, Desktop-Verstärker, DSP-IEMs und kabellose Kopfhörer**, entwickelt mit **Rust, GPUI und `gpui-kit`** und ohne WebView2-Abhängigkeit. Seit **v0.6.0** verwendet AudioFlow weder Tauri noch React oder ein Web-Frontend; Node.js, pnpm und eine Web-Build-Kette sind nicht erforderlich. Steuern Sie Hardware-Parametric-EQ (PEQ), DAC-Chip-Register, Bluetooth-EQ, PCM-Abtastraten, Szenen-Profile und systemweiten Software-EQ in einer einzigen nativen App — mit **8 integrierten UI-Sprachen**.

---

## 📸 Screenshots

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="AudioFlow Geräte-Dashboard" width="100%" />
</p>
<p align="center"><em>Geräte-Dashboard: PCM-Abtastrate / Bittiefe, bidirektionale Windows-Lautstärkesynchronisation, Gain, Verstärkermodus, DAC-Filter & LED-Steuerung</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="AudioFlow Interaktives Hardware-PEQ-Studio" width="100%" /><br />
      <em>Interaktives PEQ-Studio: Logarithmische Frequenzkurve, lautheitsangepasster A/B-Vergleich, Testtöne & PNG-Export</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="AudioFlow AutoEQ-Bibliothek" width="100%" /><br />
      <em>8.850+ AutoEQ-Online-Bibliothek, Text-/Datei-Import & automatische Anpassung gemessener Frequenzgänge</em>
    </td>
  </tr>
</table>

---

## ✨ Hauptfunktionen

- **Interaktives Hardware-PEQ-Studio**
  - Logarithmischer Frequenzgang-Editor: Punkte ziehen für Frequenz & Gain, Mausrad für Q-Faktor, Doppelklick zum Zurücksetzen (`PK / LSQ / HSQ / LP / HP`)
  - **Rückgängig / Wiederholen (`Ctrl+Z` / `Ctrl+Y`)**, Frequenzsortierung, Band-Reset & Kopieren in freie Bänder
  - **Hardware-Multi-Slot-Umschaltung**: Direkter Wechsel zwischen integrierten Slots bei FiiO (`USER 1–3`), Topping (`Profile 1–3`), Airoha (`Custom 1–4`) und iBasso Family A
  - **Live-RAM-Vorschau + Flash-Speicherung** und automatischer Anti-Clipping-Preamp (Auto Preamp)
  - **Lautheitsangepasster A/B-Blindvergleich**: Pegelausgleich zwischen Kurve A und B (oder Bypass) zur Vermeidung von Lautheits-Bias
  - **PNG-Share-Cards mit einem Klick**: Exportiert übersichtliche EQ-Kurven & Parameterkarten
- **Integrierter Akustik-Testtongenerator**
  - Direkt im PEQ-Bereich verfügbar: **Sinus-Sweep (20 Hz–20 kHz)**, **Rosa Rauschen**, **Links/Rechts-Kanaltrennung** und **Phasen-/Polaritätstest**
  - Synchronisierter Frequenz-Cursor auf dem PEQ-Graphen mit **„-3 dB Notch hier“-Button** zur sofortigen Beseitigung von Zischlauten oder Resonanzen
  - Gehörschonender Start bei `-24 dBFS` mit sanftem Ein-/Ausblenden
- **Online-AutoEQ-Bibliothek (8.850+ Kopfhörer) & Messkurven-Auto-Fit**
  - Zwischengespeicherte AutoEQ-Datenbank mit sofortiger Offline-Suche; vollständiger `.txt`-Import/Export für `squig.link` & `Equalizer APO`
  - Import von REW- / `squig.link`-CSV-Messungen mit automatischer Anpassung an Harman IE 2019, OE 2018, IEF Neutral 2023 oder eigene Zielkurven inkl. Abweichungsansicht & RMSE
- **Herstellerspezifische DAC- & Amp-Hardwaresteuerung**
  - Gain (2-/3-stufig), DAC-Digitalfilter, Verstärkermodus (Class AB / Class H / Röhre / Transistor / Boost / Single-Dual DAC), Kanalbalance, Mikrofon-Gain & ENC, LED-Steuerung
  - Modellspezifische Extras: DRE, DEPOP, RME Crossfeed & Loudness, HPF, S/PDIF, Kopfhörer-/RCA-Ausgang, Displayhelligkeit & Auto-Standby
- **Kabelgebundene + Kabellose Multi-Transport-Engine**
  - Natives Windows USB HID, USB-MIDI (RME ADI-2), USB Serial (JDS Labs Element IV / FiiO DSP), Classic Bluetooth SPP, Windows WinRT BLE GATT sowie passives `libusb0` (Tanchjim LUNA AT / Shanling A-Gen, ohne mitgelieferte Kernel-Treiber)
- **Native Windows Core Audio & Equalizer APO Soft-EQ**
  - Treiberloser PCM-Formatwechsel (bis `32-bit / 384 kHz`), Standard-Ausgabegerät per Klick wechseln, bidirektionale Lautstärke- & Mute-Synchronisation
  - **DAC-exklusives sicheres Lautstärkelimit**: Schützt empfindliche IEMs an Hardware-DACs, ohne Lautsprecher einzuschränken
  - **Equalizer APO-Integration mit einem Klick**: Schaltet dasselbe 10-Band-PEQ-Studio auch für reine DACs, Onboard-Audio und Standard-Bluetooth-Kopfhörer frei

---

## 📦 Download & Kompilierung

Laden Sie den aktuellen Windows-Installer (`AudioFlow_x.x.x_x64-setup.exe`) unter [GitHub Releases](https://github.com/wyr12353/AudioFlow/releases/latest) herunter oder kompilieren Sie selbst:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
New-Item -ItemType Directory -Force -Path installer\out
makensis /DAPP_VERSION="0.6.2" installer\audioflow.nsi
```

---

## 🤝 Danksagung & Lizenz

- Die Protokollimplementierung basiert unter anderem auf Community-Projekten wie [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs) und [AutoEQ](https://github.com/jaakkopasanen/AutoEq).
- Lizenziert unter der [GPL-3.0](../LICENSE).
