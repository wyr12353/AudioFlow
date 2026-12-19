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
  <a href="./README_FR.md">Français</a> ·
  <strong>Español</strong>
</p>

<p align="center">
  <a href="../SUPPORTED_DEVICES.md">📋 Lista de dispositivos compatibles (300+)</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 Descargar instalador</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 Reportar / Solicitar dispositivo</a>
</p>

# AudioFlow

Un **centro de control nativo y ligero para Windows, con aceleración por GPU, diseñado para DACs USB, dongles, amplificadores de escritorio, IEMs DSP y auriculares inalámbricos**, desarrollado con **Rust, GPUI y `gpui-kit`**, sin dependencia de WebView2. Desde **v0.6.0**, AudioFlow ya no usa Tauri, React ni un frontend web; Node.js, pnpm y una cadena de compilación web no son necesarios. Controla el ecualizador paramétrico por hardware (PEQ), registros del chip DAC, EQ por Bluetooth, frecuencias de muestreo PCM, perfiles y EQ por software del sistema en una sola aplicación nativa, con **8 idiomas de interfaz**.

---

## 📸 Capturas de pantalla

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="Panel de control de AudioFlow" width="100%" />
</p>
<p align="center"><em>Panel de dispositivo: cambio de frecuencia / profundidad de bits, sincronización bidireccional de volumen en Windows, ganancia, modo de amplificación, filtros DAC y LED</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="Estudio PEQ por hardware de AudioFlow" width="100%" /><br />
      <em>Estudio PEQ interactivo: curva logarítmica, comparación A/B igualada en sonoridad, tonos de prueba y tarjetas PNG</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="Biblioteca AutoEQ de AudioFlow" width="100%" /><br />
      <em>Biblioteca AutoEQ en línea (8.850+ auriculares), importación de texto/archivo y ajuste automático de mediciones</em>
    </td>
  </tr>
</table>

---

## ✨ Características principales

- **Estudio PEQ por hardware interactivo**
  - Editor de respuesta en frecuencia logarítmica: arrastra nodos para frecuencia y ganancia, usa la rueda para ajustar Q y haz doble clic para restablecer (`PK / LSQ / HSQ / LP / HP`)
  - **Deshacer / Rehacer (`Ctrl+Z` / `Ctrl+Y`)**, ordenación por frecuencia, reinicio por banda y copia a banda libre
  - **Cambio entre ranuras de hardware**: FiiO (`USER 1–3`), Topping (`Profile 1–3`), Airoha (`Custom 1–4`), iBasso Family A
  - **Vista previa en RAM en tiempo real + guardado en Flash** y preamplificador automático anticlipping (Auto Preamp)
  - **Comparación A/B igualada en sonoridad**: iguala el volumen percibido entre la curva A y B (o plano) para evitar sesgos de volumen
  - **Tarjetas PNG compartibles en un clic** con la curva y los parámetros formateados
- **Generador de tonos acústicos integrado**
  - **Barrido sinusoidal (20 Hz–20 kHz)**, **ruido rosa**, **aislamiento L/R** y **prueba de polaridad invertida** dentro de la tarjeta PEQ
  - Cursor vertical sincronizado en el gráfico con botón de **«Notch -3 dB aquí»** en un clic
  - Nivel inicial seguro de `-24 dBFS` con rampa suave de 45 ms
- **Biblioteca AutoEQ en línea (8.850+ modelos) y ajuste automático**
  - Base AutoEQ en caché para búsqueda instantánea sin conexión; importación y exportación `.txt` compatible con `squig.link` y `Equalizer APO`
  - Importación CSV de REW / `squig.link` con ajuste automático a Harman IE 2019, OE 2018, IEF Neutral 2023 o curva personalizada (vista de desviación y RMSE)
- **Controles de hardware específicos por marca**
  - Ganancia (2 o 3 niveles), filtros digitales DAC, modo de amplificación (Class AB / Class H / Válvulas / Estado sólido / Boost / Single-Dual DAC), balance L/R, ganancia de micrófono y ENC, LED
  - Funciones avanzadas según modelo: DRE, DEPOP, RME Crossfeed & Loudness, HPF, S/PDIF, salida auriculares/RCA, brillo y suspensión automática
- **Motor multitransporte con cable + inalámbrico**
  - USB HID nativo de Windows, USB-MIDI (RME ADI-2), USB Serie (JDS Labs Element IV / FiiO DSP), Bluetooth SPP clásico, Windows WinRT BLE GATT y `libusb0` pasivo (Tanchjim LUNA AT / Shanling Gen A, sin controladores de kernel incluidos)
- **Windows Core Audio y Equalizer APO**
  - Cambio de formato PCM sin controladores (hasta `32-bit / 384 kHz`), cambio de salida predeterminada y sincronización bidireccional de volumen
  - **Límite de volumen seguro exclusivo para DAC** para proteger IEMs sensibles sin limitar altavoces
  - **Integración con Equalizer APO en un clic** para disfrutar del mismo PEQ de 10 bandas en DACs puros, audio integrado y auriculares Bluetooth estándar

---

## 📦 Descarga y compilación

Descarga el último instalador para Windows (`AudioFlow_x.x.x_x64-setup.exe`) desde [GitHub Releases](https://github.com/wyr12353/AudioFlow/releases/latest) o compila desde el código fuente:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
New-Item -ItemType Directory -Force -Path installer\out
makensis /DAPP_VERSION="0.6.1" installer\audioflow.nsi
```

---

## 🤝 Agradecimientos y Licencia

- La investigación de protocolos abiertos se apoya en proyectos de la comunidad como [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs) y [AutoEQ](https://github.com/jaakkopasanen/AutoEq).
- Publicado bajo licencia [GPL-3.0](../LICENSE).
