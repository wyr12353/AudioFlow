<p align="center">
  <img src="./promo/01-hero-overview.png" alt="AudioFlow — Windows 네이티브 오디오 제어 센터 개요" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>순수 Rust + GPUI 기반 Windows 네이티브 USB DAC / 꼬다리 / 무선 헤드폰 제어 센터</strong><br />
  WebView2 / Electron 불필요 · 31개 브랜드, device-db 185개 모델(프로토콜 지원 300+)의 하드웨어 PEQ와 시스템 오디오를 한 곳에서 제어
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
  <strong>한국어</strong> ·
  <a href="./README_DE.md">Deutsch</a> ·
  <a href="./README_FR.md">Français</a> ·
  <a href="./README_ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 설치 파일 / 포터블 ZIP 다운로드 (x64 & ARM64)</a> ·
  <a href="../SUPPORTED_DEVICES.md">📋 지원 기기 목록</a> ·
  <a href="../CHANGELOG.md">📝 변경 기록</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 제보 및 기기 요청</a>
</p>

<p align="center">
  <img src="./promo/02-peq-autoeq-refit.png" alt="AudioFlow 인터랙티브 PEQ, AutoEQ 라이브러리 및 스마트 밴드 리핏" width="100%" />
</p>

---

## 📸 인터페이스 미리보기

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="AudioFlow 장치 대시보드 및 하드웨어 제어" width="100%" />
</p>
<p align="center"><em>장치 대시보드: PCM 샘플레이트/비트 심도 전환, 시스템 볼륨 양방향 동기화, 게인, 앰프 모드, DAC 디지털 필터 및 LED 제어</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="AudioFlow 인터랙티브 PEQ 스튜디오" width="100%" /><br />
      <em>인터랙티브 PEQ 스튜디오: 로그 주파수 응답 곡선, 실시간 RTA, 좌우 독립 튜닝, 등음량 A/B 비교 및 공유 카드</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="AudioFlow 온라인 AutoEQ 라이브러리" width="100%" /><br />
      <em>8,850+ 온라인 AutoEQ 라이브러리, 로컬 붙여넣기/가져오기 및 실측 응답 자동 피팅</em>
    </td>
  </tr>
</table>

---

## ✨ 주요 기능

- **인터랙티브 PEQ 콘솔 & 독립 헤드폰 라이브러리**: 로그 그래프 드래그, 휠 Q 조절(Shift 미세 조정), 빈 공간 더블클릭 추가, 우클릭 메뉴, `Ctrl+C/V` AutoEQ 클립보드 전송, 스마트 밴드 수 리핏, 독립 헤드폰 라이브러리(`headphones.json` / 이어폰별 안전 볼륨 상한 / 트레이 하위 메뉴), 좌우 독립 듀얼 채널 PEQ, WASAPI 실시간 RTA, 등음량 A/B 비교, 내장 테스트 톤, 8,850+ AutoEQ 라이브러리 & 실측 FR 자동 피팅, PNG 공유 카드.
- **멀티 브랜드 제어 & WHQL 서명 내장 `libusb-win32` 원클릭 드라이버**: USB HID / USB-MIDI(RME ADI-2) / USB 시리얼 / 블루투스 SPP / WinRT BLE / EP0 기본 지원. Tanchjim(LUNA AT / LUNA / SPACE) 및 Shanling / ONIX / EarFun A-Gen 장치는 앱 내에서 원클릭으로 필터 드라이버를 설치/제거할 수 있습니다(평상시 비관리자 실행).
- **AudioFlow DSP 시스템 EQ 및 오디오 향상(APO v5)**: 10~32밴드 듀얼 채널 PEQ, 분할 FFT 컨볼버(`.wav` IR 로드 · Mix/게인 지원), 소프트 리미터(`-0.1 dBFS` + 실시간 GR), 좌우 밸런스, 스테레오/모노/좌우 반전, BS2B 크로스피드, ISO-226 동적 라우드니스 및 **0-PEQ 하드웨어 DAC 하이브리드 통합** 지원(미서명 APO로 최초 1회 관리자 승인 필요, 호환 스위치 자동 복원).
- **전역 단축키, HUD, 커뮤니티 도구 & 8개 언어**: 7가지 전역 단축키(출력 전환, PEQ, 게인, 음소거, 볼륨 증감 및 단계, 창 표시/숨기기) + 프로필 단축키, Win32 레이어드 HUD, 프로세스 자동 전환, **장치 탐색기**, **실기 하드웨어 검증기**, `custom_device_db.json` 핫 리로드, JSON 백업/복원, SHA-256 검증 자동 업데이트.

---

## 📦 다운로드 및 소스 빌드

[Releases](https://github.com/wyr12353/AudioFlow/releases/latest)에서 **Windows x64** / **Windows ARM64**용 설치 파일(`AudioFlow_x.x.x_{x64|arm64}-setup.exe`) 또는 포터블 ZIP(`AudioFlow_x.x.x_{x64|arm64}-portable.zip`, `portable.flag` 포함으로 실행 폴더 내 `data/`에 설정 저장)을 다운로드하거나 Rust로 직접 빌드하세요:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
./native/audioflow-apo/build-release.ps1 -Arch x64
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.8.0" /DAPP_ARCH=x64 installer\audioflow.iss
```

---

## 🤝 감사의 글 및 라이선스

- [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs), [AutoEQ](https://github.com/jaakkopasanen/AutoEq), [libusb-win32](https://github.com/mcuee/libusb-win32)(LGPL-2.1) 커뮤니티에 감사드립니다.
- [GPL-3.0](../LICENSE) 라이선스로 배포됩니다.
