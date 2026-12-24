<p align="center">
  <img src="./banner.jpg" alt="AudioFlow" width="100%" />
</p>

<h1 align="center">AudioFlow</h1>

<p align="center">
  <strong>純 Rust + GPUI 製 Windows ネイティブ USB DAC / ドングル / ワイヤレスヘッドホン制御センター</strong><br />
  WebView2 / Electron 不要 · 20+ ブランド、device-db 185 機種（プロトコル対応 300+）のハードウェア PEQ とシステムオーディオを一元管理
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
  <strong>日本語</strong> ·
  <a href="./README_KO.md">한국어</a> ·
  <a href="./README_DE.md">Deutsch</a> ·
  <a href="./README_FR.md">Français</a> ·
  <a href="./README_ES.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/wyr12353/AudioFlow/releases/latest">📦 インストーラーをダウンロード</a> ·
  <a href="../SUPPORTED_DEVICES.md">📋 対応機種一覧</a> ·
  <a href="../CHANGELOG.md">📝 変更履歴</a> ·
  <a href="https://github.com/wyr12353/AudioFlow/issues/new/choose">🐛 バグ報告・対応リクエスト</a>
</p>

---

## 📸 インターフェースプレビュー

<p align="center">
  <img src="./screenshots/dashboard.jpg" alt="AudioFlow デバイスダッシュボードとハードウェア設定" width="100%" />
</p>
<p align="center"><em>デバイスダッシュボード：PCM サンプルレート／ビット深度切替、システム音量の双方向同期、ゲイン、アンプモード、DAC フィルター、LED 切替</em></p>

<table>
  <tr>
    <td width="55%" align="center">
      <img src="./screenshots/peq-studio.png" alt="AudioFlow インタラクティブ PEQ スタジオ" width="100%" /><br />
      <em>インタラクティブ PEQ スタジオ：対数周波数応答カーブ、リアルタイム RTA、左右独立調整、等ラウドネス A/B 比較、共有カード</em>
    </td>
    <td width="45%" align="center">
      <img src="./screenshots/autoeq-library.png" alt="AudioFlow オンライン AutoEQ ライブラリ" width="100%" /><br />
      <em>8,850+ のオンライン AutoEQ ライブラリ、ローカル貼付／インポート、測定カーブ自動フィッティング</em>
    </td>
  </tr>
</table>

---

## ✨ 主な機能

- **インタラクティブ PEQ スタジオ（左右独立デュアルチャンネル対応）**：対数グラフでのドラッグ編集・ホイール Q 調整・バンド単独 Solo 試聴・WASAPI リアルタイムスペクトラム（RTA）・元に戻す/やり直し・Auto Preamp・RAM ライブプレビュー + Flash 保存・本体スロット切替・ラウドネス補正 A/B 比較・内蔵テストトーン・8,850+ AutoEQ ライブラリ＆測定 FR 自動フィッティング・PNG シェアカード出力。
- **マルチブランド制御＆WHQL 署名 `libusb-win32` ワンクリック内蔵ドライバ**：USB HID / USB-MIDI（RME ADI-2）/ USB シリアル / Bluetooth SPP / WinRT BLE / EP0 にネイティブ対応。Tanchjim（LUNA AT / LUNA / SPACE）や Shanling / ONIX / EarFun A-Gen はアプリ内からワンクリックでフィルタドライバを導入・削除可能（通常起動は非管理者権限。ヘルパーは検証済み機器の許可リストを確認したうえで、現在の再生エンドポイントの USB ContainerId とデバイスインスタンスへ正確に装着します）。
- **グローバルホットキー・フォーカスを奪わない HUD・自動化**：7 種のグローバルホットキー（出力切替・PEQ・ゲイン・ミュート・音量増減＆ステップ設定・ウィンドウ表示切替）＋プロファイル別ホットキー、Win32 レイヤード HUD、アプリ/フォアグラウンド連動自動プロファイル切替、DAC 専用安全音量上限、AudioFlow DSP システム EQ 統合（実験的・未署名。初回のみ管理者承認が必要で、元に戻せる互換スイッチを使用）。
- **豊富なカスタマイズと 8 言語 UI**：6 種のアクセントカラー、Windows 11 Mica/Acrylic 素材、デバイス別名＆個別非表示、サイドバー折りたたみ記憶、起動スプラッシュ省略、JSON バックアップ/復元、SHA-256 検証付き自動更新。

---

## 📦 ダウンロード & ソースからビルド

[Releases](https://github.com/wyr12353/AudioFlow/releases/latest) から `AudioFlow_x.x.x_x64-setup.exe` を入手するか、Rust でビルドできます：

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p audioflow-gpui
cargo build --profile dist -p audioflow-gpui
iscc /DAPP_VERSION="0.6.8" installer\audioflow.iss
```

---

## 🤝 謝辞とライセンス

- [jeromeof/devicePEQ](https://github.com/jeromeof/devicePEQ)、[minidsp-rs](https://github.com/mrene/minidsp-rs)、[AutoEQ](https://github.com/jaakkopasanen/AutoEq)、[libusb-win32](https://github.com/mcuee/libusb-win32)（LGPL-2.1）に感謝します。
- 本プロジェクトは [GPL-3.0](../LICENSE) ライセンスで公開されています。
