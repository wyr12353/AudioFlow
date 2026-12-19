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
  <a href="./README_DE.md">Deutsch</a> ·
  <strong>Français</strong> ·
  <a href="./README_ES.md">Español</a>
</p>

<p align="center">
  <a href="../SUPPORTED_DEVICES.md">📋 Liste des appareils compatibles (300+)</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 Télécharger l'installateur</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 Signaler / Demander un appareil</a>
</p>

# AudioFlow

Un **centre de contrôle Windows natif et léger, accéléré par GPU, pour DAC USB, dongles, amplificateurs de bureau, écouteurs DSP et casques sans fil**, développé avec **Rust, GPUI et `gpui-kit`**, sans dépendance à WebView2. Depuis **v0.6.0**, AudioFlow n'utilise plus Tauri, React ni de frontend web ; Node.js, pnpm et une chaîne de build web ne sont pas nécessaires. Pilotez l'égaliseur paramétrique matériel (PEQ), les registres de puce DAC, l'EQ Bluetooth, les fréquences d'échantillonnage PCM, les profils et l'EQ logiciel système depuis une seule application native, avec **8 langues d'interface**.

---

## 📸 Aperçu

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="Tableau de bord AudioFlow" width="100%" />
</p>
<p align="center"><em>Tableau de bord : fréquence d'échantillonnage / profondeur de bits, synchronisation bidirectionnelle du volume Windows, gain, mode d'amplification, filtres DAC et LED</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="Studio PEQ matériel AudioFlow" width="100%" /><br />
      <em>Studio PEQ interactif : courbe logarithmique, comparaison A/B à volume égalisé, signaux de test et cartes de partage PNG</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="Bibliothèque AutoEQ AudioFlow" width="100%" /><br />
      <em>Bibliothèque AutoEQ en ligne (8 850+ casques), import texte/fichier et ajustement automatique sur mesures</em>
    </td>
  </tr>
</table>

---

## ✨ Fonctionnalités clés

- **Studio PEQ matériel interactif**
  - Éditeur de réponse en fréquence logarithmique : glissez-déposez fréquence et gain, molette pour le facteur Q, double-clic pour réinitialiser (`PK / LSQ / HSQ / LP / HP`)
  - **Annuler / Rétablir (`Ctrl+Z` / `Ctrl+Y`)**, tri par fréquence, réinitialisation par bande et copie vers bande libre
  - **Commutation multi-emplacements matériels** : FiiO (`USER 1–3`), Topping (`Profile 1–3`), Airoha (`Custom 1–4`), iBasso Family A
  - **Prévisualisation RAM en direct + écriture Flash** et préampli anti-écrêtage automatique (Auto Preamp)
  - **Comparaison A/B à sonie égale** : égalisation perceptive entre la courbe A et B (ou neutre) pour éviter le biais de volume
  - **Exportation de cartes PNG en un clic** pour partager facilement vos réglages
- **Générateur de signaux acoustiques intégré**
  - **Balayage sinusoïdal (20 Hz–20 kHz)**, **bruit rose**, **isolation gauche/droite** et **test de polarité hors phase** directement dans le panneau PEQ
  - Curseur de fréquence en direct sur le graphique avec bouton **« Notch -3 dB ici »** en un clic
  - Démarrage sécurisé à `-24 dBFS` avec rampe douce de 45 ms
- **Bibliothèque AutoEQ en ligne (8 850+ modèles) & Auto-Fit**
  - Base AutoEQ mise en cache pour recherche hors ligne instantanée ; import/export `.txt` compatible `squig.link` et `Equalizer APO`
  - Import CSV REW / `squig.link` avec ajustement automatique vers Harman IE 2019, OE 2018, IEF Neutral 2023 ou cible personnalisée (vue d'écart & RMSE)
- **Contrôles matériels dédiés par marque**
  - Gain (2 ou 3 niveaux), filtres numériques DAC, mode d'amplification (Class AB / Class H / Tube / Transistor / Boost / Single-Dual DAC), balance L/R, gain micro & réduction de bruit ENC, LED
  - Options avancées selon modèle : DRE, DEPOP, RME Crossfeed & Loudness, HPF, S/PDIF, sortie casque/RCA, luminosité et mise en veille
- **Moteur multi-transport filaire + sans fil**
  - USB HID natif Windows, USB-MIDI (RME ADI-2), USB Série (JDS Labs Element IV / FiiO DSP), Bluetooth SPP classique, Windows WinRT BLE GATT et `libusb0` passif (Tanchjim LUNA AT / Shanling Gen A, sans pilote noyau inclus)
- **Windows Core Audio & Equalizer APO**
  - Changement de format PCM sans pilote (jusqu'à `32-bit / 384 kHz`), sélection de la sortie par défaut, synchronisation bidirectionnelle du volume
  - **Plafond de volume sécurisé réservé aux DAC** pour protéger les intra-auriculaires sensibles
  - **Intégration Equalizer APO en un clic** pour offrir le même PEQ 10 bandes aux DAC purs, cartes mères et casques Bluetooth standards

---

## 📦 Téléchargement & compilation

Téléchargez le dernier installateur Windows (`AudioFlow_x.x.x_x64-setup.exe`) depuis [GitHub Releases](https://github.com/wyr12353/AudioFlow/releases/latest) ou compilez depuis les sources :

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
New-Item -ItemType Directory -Force -Path installer\out
makensis /DAPP_VERSION="0.6.1" installer\audioflow.nsi
```

---

## 🤝 Remerciements & Licence

- Les recherches sur les protocoles matériels ouverts s'appuient notamment sur [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs) et [AutoEQ](https://github.com/jaakkopasanen/AutoEq).
- Publié sous licence [GPL-3.0](../LICENSE).
