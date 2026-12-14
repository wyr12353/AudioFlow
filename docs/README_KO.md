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
  <img src="https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/React-19-149eca?logo=react&logoColor=white" alt="React 19" />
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
  <strong>한국어</strong> ·
  <a href="./README_DE.md">Deutsch</a> ·
  <a href="./README_FR.md">Français</a> ·
  <a href="./README_ES.md">Español</a>
</p>

<p align="center">
  <a href="../SUPPORTED_DEVICES.md">📋 전체 지원 기기 목록 (300+)</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 설치 파일 다운로드</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 버그 제보 및 기기 요청</a>
</p>

# AudioFlow

**Tauri v2 + Rust + React 19** 기반으로 제작된 경량 **Windows 네이티브 USB DAC · 꼬다리 덱 · 거치형 앰프 · DSP 이어폰 · 무선 헤드폰 제어 센터**입니다. 제조사의 무거운 전용 프로그램 없이 단 **약 1.7 MB**의 네이티브 앱 하나로 **20개 이상 브랜드, 300개 이상 모델**의 하드웨어 파라메트릭 EQ(PEQ), DAC 칩 설정, 블루투스 무선 EQ, PCM 샘플레이트, 씬 프리셋 및 시스템 소프트웨어 EQ를 통합 관리할 수 있으며, **8개 UI 언어**를 기본 지원합니다.

---

## 📸 스크린샷

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="AudioFlow 장치 대시보드" width="100%" />
</p>
<p align="center"><em>장치 대시보드: PCM 샘플레이트 / 비트 심도 전환, Windows 볼륨 양방향 동기화, 게인, 앰프 모드, DAC 디지털 필터 및 LED 제어</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="AudioFlow 하드웨어 PEQ 스튜디오" width="100%" /><br />
      <em>대화형 하드웨어 PEQ 스튜디오: 로그 주파수 응답 편집기, 음량 보정 A/B 비교, 테스트 톤 및 PNG 공유 카드</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="AudioFlow 온라인 AutoEQ 라이브러리" width="100%" /><br />
      <em>8,850+ 온라인 AutoEQ 라이브러리, 텍스트 붙여넣기/가져오기 및 실측 FR 자동 피팅</em>
    </td>
  </tr>
</table>

---

## ✨ 주요 기능

- **대화형 하드웨어 PEQ 스튜디오**
  - 로그 주파수 응답 곡선: 노드 드래그로 주파수 및 게인 조절, 마우스 휠로 Q 값 미세 조정, 더블 클릭으로 초기화 (`PK / LSQ / HSQ / LP / HP` 지원)
  - **실행 취소 / 다시 실행 (`Ctrl+Z` / `Ctrl+Y`)**, 주파수순 정렬, 개별 밴드 초기화 및 빈 밴드로 복사
  - **하드웨어 다중 슬롯 전환**: FiiO (`USER 1–3`), Topping (`Profile 1–3`), Airoha (`Custom 1–4`), iBasso Family A 등의 내장 슬롯 직접 읽기/쓰기
  - **실시간 RAM 미리보기 + Flash 영구 저장** 및 자동 클리핑 방지 프리앰프(Auto Preamp)
  - **음량 매칭 A/B 블라인드 비교**: 음량 차이로 인한 착시를 제거하여 순수한 튜닝 변화만 비교
  - **원클릭 PNG 공유 카드 내보내기**: EQ 커브와 밴드 파라미터를 깔끔한 이미지 카드로 저장
- **내장 음향 테스트 톤 생성기**
  - PEQ 카드 내에서 **사인파 스윕 (20 Hz–20 kHz)**, **핑크 노이즈**, **좌/우 채널 테스트**, **역위상 테스트** 바로 실행
  - 스윕 시 그래프에 실시간 주파수 커서가 표시되며, 치찰음이나 공진 피크를 찾은 위치에 **원클릭 "-3 dB 노치 추가"** 지원
  - `-24 dBFS` 안전 시작 음량과 부드러운 페이드 인/아웃으로 청력 보호
- **온라인 AutoEQ 라이브러리 (8,850+ 기기) & 실측 FR 자동 피팅**
  - 온라인 AutoEQ 데이터베이스 캐싱 및 오프라인 즉시 검색, `squig.link` / `Equalizer APO` `.txt` 완벽 호환
  - REW / `squig.link` CSV 실측 데이터를 불러와 Harman IE 2019, OE 2018, IEF Neutral 2023 또는 사용자 지정 타겟에 자동 피팅 (편차 뷰 & RMSE 표시)
- **브랜드별 DAC / 앰프 전용 하드웨어 제어**
  - 게인 (2단 / 3단), DAC 디지털 필터, 앰프 동작 모드 (Class AB / Class H / 진공관 / 솔리드 스테이트 / Boost / 싱글·듀얼 DAC), 좌우 밸런스, 마이크 게인 & ENC 노이즈 감소, LED 켜기/끄기
  - 모델별 고급 기능: DRE, DEPOP, RME Crossfeed & Loudness, HPF, S/PDIF, 헤드폰/RCA 출력 전환, 화면 밝기, 자동 대기 등
- **유선 + 블루투스 무선 멀티 트랜스포트 엔진**
  - Windows 네이티브 USB HID, USB-MIDI (RME ADI-2), USB 시리얼 (JDS Labs Element IV / FiiO DSP), 클래식 블루투스 SPP, Windows WinRT BLE GATT, 패시브 `libusb0` (Tanchjim LUNA AT / Shanling A세대, 커널 드라이버 미포함) 지원
- **Windows Core Audio 네이티브 제어 & Equalizer APO 소프트 EQ**
  - 별도 드라이버 없이 PCM 포맷 전환 (최대 `32-bit / 384 kHz`), 기본 출력 장치 전환, 시스템 볼륨/음소거 양방향 실시간 동기화
  - **DAC 전용 안전 볼륨 상한**: 스피커 등은 제한하지 않고 하드웨어 DAC에 연결된 고감도 IEM만 보호
  - **원클릭 Equalizer APO 연동**: 하드웨어 EQ가 없는 순수 DAC, 꼬다리 덱, 내장 사운드, 일반 블루투스 헤드폰에서도 동일한 10밴드 PEQ 사용 가능
- **가볍고 쾌적한 네이티브 UX & 8개 언어 지원**
  - 약 **1.7 MB** 설치 파일, 비동기 고속 시작, 항상 위 고정 지원 프레임리스 창, 다크/라이트 테마, 트레이 빠른 메뉴, SHA-256 검증 자동 업데이트

---

## 📦 다운로드 및 소스 빌드

[GitHub Releases](https://github.com/wyr12353/AudioFlow/releases/latest)에서 최신 Windows 설치 파일(`AudioFlow_x.x.x_x64-setup.exe`)을 다운로드하거나 아래 명령어로 직접 빌드하세요:

```powershell
pnpm install
pnpm typecheck
pnpm test
pnpm build
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
pnpm tauri build
```

---

## 🤝 감사의 글 및 라이선스

- 오픈소스 하드웨어 프로토콜 연구는 [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ), [minidsp-rs](https://github.com/mrene/minidsp-rs), [AutoEQ](https://github.com/jaakkopasanen/AutoEq) 커뮤니티 자료를 참고했습니다.
- 본 프로젝트는 [GPL-3.0](../LICENSE) 라이선스로 배포됩니다.
