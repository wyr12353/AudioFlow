<p align="center">
  <img src="./promo/01-hero-overview.png" alt="AudioFlow — Centre de contrôle audio Windows natif" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>Centre de contrôle Windows natif Rust + GPUI accéléré par GPU pour DAC USB, dongles, amplis et casques sans fil</strong><br />
  Zéro WebView2 / Electron · PEQ matériel, réglages DAC et audio système pour 31 marques ; 185 modèles nommés dans device-db, couverture protocole de 300+ appareils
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
  <a href="./README_DE.md">Deutsch</a> ·
  <strong>Français</strong> ·
  <a href="./README_ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 Installeur / ZIP Portable (x64 & ARM64)</a> ·
  <a href="../SUPPORTED_DEVICES.md">📋 Liste des appareils</a> ·
  <a href="../CHANGELOG.md">📝 Journal des modifications</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 Signaler / Demander un appareil</a>
</p>

<p align="center">
  <img src="./promo/02-peq-autoeq-refit.png" alt="AudioFlow Studio PEQ interactif, bibliothèque AutoEQ et réajustement intelligent" width="100%" />
</p>

---

## 📸 Aperçu de l'interface

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="Tableau de bord AudioFlow et contrôles matériels" width="100%" />
</p>
<p align="center"><em>Tableau de bord : fréquence d'échantillonnage / profondeur PCM, synchronisation bidirectionnelle du volume, gain, mode d'amplification, filtres DAC et LED</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="Studio PEQ interactif AudioFlow" width="100%" /><br />
      <em>Studio PEQ interactif : courbe de réponse logarithmique, RTA en temps réel, réglage indépendant G/D, test A/B à volume égal et cartes de partage</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="Bibliothèque AutoEQ en ligne AudioFlow" width="100%" /><br />
      <em>Bibliothèque AutoEQ en ligne intégrée (8 850+ profils), import/collage local et ajustement automatique sur mesure</em>
    </td>
  </tr>
</table>

---

## ✨ Fonctionnalités clés

- **Console PEQ interactive & Bibliothèque de casques** : courbe logarithmique glisser-déposer, molette pour le Q (Maj fin), double-clic pour ajouter une bande, menu contextuel clic droit, copier/coller AutoEQ (`Ctrl+C/V`), réajustement intelligent du nombre de bandes, bibliothèque de casques indépendante (`headphones.json` + sous-menu zone de notification + plafond de volume par casque), double canal G/D, RTA temps réel WASAPI, test A/B à sonie égale, signaux acoustiques, bibliothèque AutoEQ 8 850+, ajustement automatique CSV et cartes PNG.
- **Contrôle multimarque & pilote `libusb-win32` WHQL intégré** : USB HID, USB-MIDI (RME ADI-2), USB Série, Bluetooth SPP, WinRT BLE et EP0. Installation/désinstallation en un clic pour Tanchjim (LUNA AT / LUNA / SPACE) et Shanling / ONIX / EarFun A-Gen, sans droits admin au quotidien.
- **AudioFlow DSP — EQ système & améliorations audio (APO v5)** : PEQ double canal 10–32 bandes, convolueur FFT partitionné (réponses impulsionnelles `.wav` avec mixage Dry/Wet & gain), limiteur doux (`-0,1 dBFS` + GR en direct), balance G/D, mode Stéréo/Mono/Inversé, crossfeed BS2B, loudness dynamique ISO-226 et **fusion hybride sur les DAC matériels sans PEQ** (APO non signé ; approbation administrateur initiale et commutateur de compatibilité réversible).
- **Raccourcis globaux, HUD, outils communautaires & 8 langues** : 7 raccourcis globaux (changer de sortie, basculer PEQ, gain, muet, volume +/- avec pas réglable, afficher/masquer la fenêtre) + raccourcis par profil, HUD Win32 flottant, bascule auto par application, **Inspecteur d’appareils**, **Vérificateur matériel**, rechargement à chaud `custom_device_db.json`, sauvegarde JSON et mises à jour SHA-256.

---

## 📦 Téléchargement & Compilation

Téléchargez l'installeur **Windows x64** / **Windows ARM64** (`AudioFlow_x.x.x_{x64|arm64}-setup.exe`) ou l'archive portable ZIP (`AudioFlow_x.x.x_{x64|arm64}-portable.zip`, incluant `portable.flag` pour stocker vos données dans `data/` à côté de l'exécutable) sur [Releases](https://github.com/wyr12353/AudioFlow/releases/latest), ou compilez depuis les sources :

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
./native/audioflow-apo/build-release.ps1 -Arch x64
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.7.0" /DAPP_ARCH=x64 installer\audioflow.iss
```

---

## 🤝 Remerciements & Licence

- Inspiré des recherches communautaires [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs), [AutoEQ](https://github.com/jaakkopasanen/AutoEq) et [libusb-win32](https://github.com/mcuee/libusb-win32) (LGPL-2.1).
- Publié sous licence [GPL-3.0](../LICENSE).
