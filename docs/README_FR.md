<p align="center">
  <img src="./banner.jpg" alt="AudioFlow" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>Centre de contrôle Windows natif Rust + GPUI accéléré par GPU pour DAC USB, dongles, amplis et casques sans fil</strong><br />
  Zéro WebView2 / Electron · PEQ matériel, réglages DAC et audio système pour 20+ marques ; 185 modèles nommés dans device-db, couverture protocole de 300+ appareils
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
  <a href="./README_ZH_TW.md">繁體中文</a> ·
  <a href="../README_EN.md">English</a> ·
  <a href="./README_JA.md">日本語</a> ·
  <a href="./README_KO.md">한국어</a> ·
  <a href="./README_DE.md">Deutsch</a> ·
  <strong>Français</strong> ·
  <a href="./README_ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 Télécharger l'installeur</a> ·
  <a href="../SUPPORTED_DEVICES.md">📋 Liste des appareils</a> ·
  <a href="../CHANGELOG.md">📝 Journal des modifications</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 Signaler / Demander un appareil</a>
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

- **Studio PEQ interactif (Double canal G/D)** : courbe logarithmique glisser-déposer, molette pour le Q, écoute Solo par bande, spectre temps réel WASAPI (RTA), Annuler/Rétablir, Auto Preamp, aperçu RAM + sauvegarde Flash, changement de slots matériels, comparaison A/B à sonie égale, générateur de signaux acoustiques, bibliothèque AutoEQ 8 850+, ajustement automatique CSV et cartes PNG.
- **Contrôle multimarque & pilote `libusb-win32` WHQL intégré** : USB HID, USB-MIDI (RME ADI-2), USB Série, Bluetooth SPP, WinRT BLE et EP0. Installation/désinstallation en un clic pour Tanchjim (LUNA AT / LUNA / SPACE) et Shanling / ONIX / EarFun A-Gen, sans droits admin au quotidien. L’assistant vérifie d’abord la liste des DAC validés, puis attache le filtre au ContainerId USB et aux instances de l’endpoint de lecture sélectionné.
- **Raccourcis globaux, HUD sans perte de focus & automatisation** : 7 raccourcis globaux + raccourcis par profil, HUD Win32 flottant, bascule automatique par application/fenêtre au premier plan, plafond de volume de sécurité réservé aux DAC et EQ système AudioFlow DSP intégré (expérimental et non signé ; approbation administrateur requise la première fois et commutateur de compatibilité réversible).
- **Personnalisation poussée & 8 langues** : 6 couleurs d'accentuation, matériaux Windows 11 Mica/Acrylic, alias et masquage par périphérique, mémorisation de la barre latérale réduite, option d'ignorer l'écran de démarrage, sauvegarde JSON et mises à jour vérifiées SHA-256.

---

## 📦 Téléchargement & Compilation

Téléchargez `AudioFlow_x.x.x_x64-setup.exe` sur [Releases](https://github.com/wyr12353/AudioFlow/releases/latest) ou compilez depuis les sources :

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.6.8" installer\audioflow.iss
```

---

## 🤝 Remerciements & Licence

- Inspiré des recherches communautaires [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs), [AutoEQ](https://github.com/jaakkopasanen/AutoEq) et [libusb-win32](https://github.com/mcuee/libusb-win32) (LGPL-2.1).
- Publié sous licence [GPL-3.0](../LICENSE).
