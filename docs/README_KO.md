<p align="center">
  <img src="./banner.jpg" alt="AudioFlow" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>순수 Rust + GPUI 기반 Windows 네이티브 USB DAC / 꼬다리 / 무선 헤드폰 제어 센터</strong><br />
  WebView2 / Electron 불필요 · 20+ 브랜드, device-db 185개 모델(프로토콜 지원 300+)의 하드웨어 PEQ와 시스템 오디오를 한 곳에서 제어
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
  <strong>한국어</strong> ·
  <a href="./README_DE.md">Deutsch</a> ·
  <a href="./README_FR.md">Français</a> ·
  <a href="./README_ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 설치 파일 다운로드</a> ·
  <a href="../SUPPORTED_DEVICES.md">📋 지원 기기 목록</a> ·
  <a href="../CHANGELOG.md">📝 변경 기록</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 제보 및 기기 요청</a>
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

- **인터랙티브 PEQ 스튜디오 (좌/우 독립 듀얼 채널 지원)**: 로그 주파수 그래프 드래그 편집, 휠 Q 조절, 밴드 Solo 청음, WASAPI 실시간 스펙트럼(RTA), 실행 취소/다시 실행, Auto Preamp, RAM 실시간 미리보기 + Flash 저장, 하드웨어 슬롯 전환, 음량 매칭 A/B 비교, 내장 테스트 톤, 8,850+ AutoEQ 라이브러리 및 측정 FR 자동 피팅, PNG 공유 카드.
- **멀티 브랜드 제어 & WHQL 서명 내장 `libusb-win32` 원클릭 드라이버**: USB HID / USB-MIDI(RME ADI-2) / USB 시리얼 / 블루투스 SPP / WinRT BLE / EP0 기본 지원. Tanchjim(LUNA AT / LUNA / SPACE) 및 Shanling / ONIX / EarFun A-Gen 장치는 앱 내에서 원클릭으로 필터 드라이버를 설치/제거할 수 있습니다(평상시 비관리자 실행. 도우미는 검증된 장치 허용 목록을 확인한 뒤 현재 재생 엔드포인트의 USB ContainerId와 장치 인스턴스에 정확히 연결합니다).
- **전역 단축키, 포커스 비간섭 HUD 및 자동화**: 7가지 전역 단축키(출력 전환, PEQ, 게인, 음소거, 볼륨 조절 및 단계 설정, 창 표시/숨기기) + 프로필 단축키, Win32 레이어드 HUD, 프로세스/포그라운드 앱 자동 프로필 전환, DAC 전용 안전 볼륨 상한, AudioFlow DSP 시스템 EQ 통합(실험적·미서명. 최초 1회 관리자 승인이 필요하며 되돌릴 수 있는 호환 스위치를 사용합니다).
- **풍부한 개인화 & 8개 언어 지원**: 6가지 강조 색상, Windows 11 Mica/Acrylic 재질, 장치 별칭 및 개별 숨기기, 사이드바 접힘 기억, 시작 애니메이션 건너뛰기, JSON 백업/복원, SHA-256 검증 자동 업데이트.

---

## 📦 다운로드 및 소스 빌드

[Releases](https://github.com/wyr12353/AudioFlow/releases/latest)에서 `AudioFlow_x.x.x_x64-setup.exe`를 다운로드하거나 Rust로 직접 빌드하세요:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.6.8" installer\audioflow.iss
```

---

## 🤝 감사의 글 및 라이선스

- [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs), [AutoEQ](https://github.com/jaakkopasanen/AutoEq), [libusb-win32](https://github.com/mcuee/libusb-win32)(LGPL-2.1) 커뮤니티에 감사드립니다.
- [GPL-3.0](../LICENSE) 라이선스로 배포됩니다.
