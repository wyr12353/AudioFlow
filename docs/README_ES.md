<p align="center">
  <img src="./promo/01-hero-overview.png" alt="AudioFlow — Centro de control de audio nativo para Windows" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>Centro de control nativo de Windows en Rust + GPUI acelerado por GPU para DAC USB, dongles, amplificadores y auriculares inalámbricos</strong><br />
  Sin WebView2 ni Electron · PEQ por hardware, controles de chip y audio del sistema para 31 marcas; 185 modelos con nombre en device-db y cobertura de protocolo para 300+ dispositivos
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
  <a href="./README_FR.md">Français</a> ·
  <strong>Español</strong>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 Instalador / ZIP Portable (x64 & ARM64)</a> ·
  <a href="../SUPPORTED_DEVICES.md">📋 Lista de dispositivos</a> ·
  <a href="../CHANGELOG.md">📝 Registro de cambios</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 Informar / Solicitar dispositivo</a>
</p>

<p align="center">
  <img src="./promo/02-peq-autoeq-refit.png" alt="AudioFlow Estudio PEQ interactivo, biblioteca AutoEQ y reajuste inteligente" width="100%" />
</p>

---

## 📸 Vista previa de la interfaz

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="Panel de dispositivos y controles de hardware de AudioFlow" width="100%" />
</p>
<p align="center"><em>Panel de dispositivos: cambio de frecuencia/profundidad PCM, sincronización bidireccional de volumen, ganancia, modo de amplificación, filtros DAC y LED</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="Estudio PEQ interactivo de AudioFlow" width="100%" /><br />
      <em>Estudio PEQ interactivo: curva de respuesta logarítmica, RTA en tiempo real, ajuste independiente I/D, prueba A/B de igual sonoridad y tarjetas para compartir</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="Biblioteca AutoEQ en línea de AudioFlow" width="100%" /><br />
      <em>Biblioteca AutoEQ en línea integrada (8.850+ perfiles), importación/pegado local y ajuste automático de mediciones</em>
    </td>
  </tr>
</table>

---

## ✨ Características principales

- **Consola PEQ interactiva y Biblioteca de auriculares**: editor logarítmico con arrastre, rueda para Q (Mayús fino), doble clic para añadir banda, menú contextual clic derecho, copiar/pegar AutoEQ (`Ctrl+C/V`), reajuste inteligente de bandas, biblioteca independiente de auriculares (`headphones.json` + submenú de bandeja + límite de volumen por auricular), doble canal I/D, RTA en tiempo real WASAPI, comparación A/B de igual sonoridad, tonos de prueba, biblioteca AutoEQ 8.850+, ajuste automático FR y tarjetas PNG.
- **Control multimarca y controlador `libusb-win32` WHQL integrado**: USB HID, USB-MIDI (RME ADI-2), USB Serie, Bluetooth SPP, WinRT BLE y EP0. Instalación y desinstalación en un clic para Tanchjim (LUNA AT / LUNA / SPACE) y Shanling / ONIX / EarFun A-Gen, sin permisos de administrador en uso normal.
- **AudioFlow DSP — EQ de sistema y mejoras de audio (APO v5)**: PEQ estéreo de 10–32 bandas, convolucionador FFT particionado (respuestas de impulso `.wav` con mezcla Dry/Wet y ganancia), limitador suave (`-0,1 dBFS` + GR en vivo), balance I/D, modo Estéreo/Mono/Intercambio, crossfeed BS2B, sonoridad dinámica ISO-226 y **fusión híbrida en DAC de hardware sin PEQ** (APO sin firmar; requiere permiso de administrador la primera vez y conmutador de compatibilidad reversible).
- **Atajos globales, HUD, herramientas comunitarias y 8 idiomas**: 7 atajos globales (cambiar salida, activar PEQ, ganancia, silenciar, volumen +/- con paso configurable, mostrar/ocultar ventana) + atajos por perfil, HUD flotante Win32, cambio automático por aplicación, **Inspector de dispositivos**, **Verificador de hardware**, recarga en caliente `custom_device_db.json`, respaldo JSON y actualizaciones verificadas con SHA-256.

---

## 📦 Descarga y compilación desde el código fuente

Descarga el instalador para **Windows x64** / **Windows ARM64** (`AudioFlow_x.x.x_{x64|arm64}-setup.exe`) o el archivo ZIP portable (`AudioFlow_x.x.x_{x64|arm64}-portable.zip`, con `portable.flag` incluido para guardar la configuración en `data/` junto al ejecutable) desde [Releases](https://github.com/wyr12353/AudioFlow/releases/latest), o compila con Rust:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
./native/audioflow-apo/build-release.ps1 -Arch x64
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.7.0" /DAPP_ARCH=x64 installer\audioflow.iss
```

---

## 🤝 Agradecimientos y licencia

- Basado en la investigación abierta de [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs), [AutoEQ](https://github.com/jaakkopasanen/AutoEq) y [libusb-win32](https://github.com/mcuee/libusb-win32) (LGPL-2.1).
- Publicado bajo licencia [GPL-3.0](../LICENSE).
