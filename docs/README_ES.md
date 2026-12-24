<p align="center">
  <img src="./banner.jpg" alt="AudioFlow" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>Centro de control nativo de Windows en Rust + GPUI acelerado por GPU para DAC USB, dongles, amplificadores y auriculares inalámbricos</strong><br />
  Sin WebView2 ni Electron · PEQ por hardware, controles de chip y audio del sistema para 20+ marcas; 185 modelos con nombre en device-db y cobertura de protocolo para 300+ dispositivos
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
  <a href="./README_FR.md">Français</a> ·
  <strong>Español</strong>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 Descargar instalador</a> ·
  <a href="../SUPPORTED_DEVICES.md">📋 Lista de dispositivos</a> ·
  <a href="../CHANGELOG.md">📝 Registro de cambios</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 Informar / Solicitar dispositivo</a>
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

- **Estudio PEQ interactivo (Doble canal I/D)**: editor logarítmico con arrastre y rueda para Q, modo Solo por banda, espectro en tiempo real WASAPI (RTA), Deshacer/Rehacer, Auto Preamp, vista previa RAM + guardado en Flash, ranuras de hardware, comparación A/B con igualación de sonoridad, generador de tonos de prueba, biblioteca AutoEQ 8.850+, ajuste automático FR y tarjetas PNG.
- **Control multimarca y controlador `libusb-win32` WHQL integrado**: USB HID, USB-MIDI (RME ADI-2), USB Serie, Bluetooth SPP, WinRT BLE y EP0. Instalación y desinstalación en un clic para Tanchjim (LUNA AT / LUNA / SPACE) y Shanling / ONIX / EarFun A-Gen, sin permisos de administrador en uso normal. El asistente comprueba primero la lista de DAC verificados y luego adjunta el filtro al ContainerId USB y a las instancias del endpoint de reproducción seleccionado.
- **Atajos globales, HUD sin robo de foco y automatización**: 7 atajos globales + atajos por perfil, HUD flotante nativo Win32, cambio automático por aplicación/primer plano, límite de volumen seguro exclusivo para DAC y EQ del sistema AudioFlow DSP integrado (experimental y sin firmar; requiere aprobación de administrador la primera vez y un conmutador de compatibilidad reversible).
- **Personalización y 8 idiomas**: 6 colores de acento, materiales Windows 11 Mica/Acrylic, alias y ocultación individual de dispositivos, barra lateral contraída recordada, opción para omitir animación de inicio, respaldo JSON y actualizaciones verificadas con SHA-256.

---

## 📦 Descarga y compilación desde el código fuente

Descarga `AudioFlow_x.x.x_x64-setup.exe` desde [Releases](https://github.com/wyr12353/AudioFlow/releases/latest) o compila con Rust:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.6.8" installer\audioflow.iss
```

---

## 🤝 Agradecimientos y licencia

- Basado en la investigación abierta de [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs), [AutoEQ](https://github.com/jaakkopasanen/AutoEq) y [libusb-win32](https://github.com/mcuee/libusb-win32) (LGPL-2.1).
- Publicado bajo licencia [GPL-3.0](../LICENSE).
